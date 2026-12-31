//! Le PC se présente au téléphone comme une petite télécommande Bluetooth (HID « Consumer Control »,
//! comme les touches spéciales d'un clavier pour iPad). Sert surtout à lancer Siri : iOS réagit
//! à l'usage « Commande vocale » maintenu, exactement comme la touche Siri d'un clavier.
//! Un téléphone Android, lui, se pilote entièrement par ces touches (lecture, pistes, assistant vocal).
//! Aucune touche de clavier classique n'est déclarée : le clavier à l'écran de l'iPhone reste disponible.

use crate::app::app;
use crate::rt::{buffer, changed, off_ui, on_ui, spawn, topic};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::BluetoothError;
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristicProperties, GattLocalCharacteristic, GattLocalCharacteristicParameters, GattLocalDescriptorParameters, GattProtectionLevel,
    GattProtocolError, GattReadRequestedEventArgs, GattServiceProvider, GattServiceUuids, GattSubscribedClient, GattWriteOption,
    GattWriteRequestedEventArgs,
};
use windows::Foundation::TypedEventHandler;
use windows::core::{GUID, IInspectable};

pub const SIRI: u8 = 1;
pub mod key {
    pub const PLAY_PAUSE: u8 = 2;
    pub const NEXT: u8 = 4;
    pub const PREVIOUS: u8 = 8;
    pub const VOLUME_UP: u8 = 16;
    pub const VOLUME_DOWN: u8 = 32;
}

/// iOS ne lance Siri qu'au-delà d'un appui d'environ une seconde.
const SIRI_MINIMUM_HOLD: Duration = Duration::from_millis(1300);

/// Descripteur HID : 7 boutons d'1 bit (page Consumer) + 1 bit de bourrage, rapport n° 1
const REPORT_MAP: [u8; 37] = [
    0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x01, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x07, 0x09, 0xCF, 0x09, 0xCD, 0x09, 0xB5,
    0x09, 0xB6, 0x09, 0xE9, 0x09, 0xEA, 0x09, 0xE2, 0x81, 0x02, 0x95, 0x01, 0x81, 0x03, 0xC0,
];

/// Partagé avec les gestionnaires Bluetooth (autres fils).
#[derive(Default)]
struct Shared {
    held: AtomicU8,
    /// Identifiant Bluetooth (ou sa fin) du seul appareil autorisé à recevoir nos touches.
    allowed: Mutex<Option<String>>,
    /// Le téléphone est abonné au rapport HID (relu par `refresh_listening`).
    listening: AtomicBool,
}

fn is_client(id: &str, allowed: &str) -> bool {
    !allowed.is_empty() && id.to_lowercase().ends_with(&allowed.to_lowercase())
}

/// N'importe quel appareil proche pourrait s'abonner au service : on ne parle qu'au téléphone appairé.
fn allowed_clients(report: &GattLocalCharacteristic, allowed: &str) -> Vec<GattSubscribedClient> {
    let Ok(list) = report.SubscribedClients() else { return Vec::new() };
    (0..list.Size().unwrap_or(0))
        .filter_map(|i| list.GetAt(i).ok())
        .filter(|c| c.Session().and_then(|s| s.DeviceId()).and_then(|d| d.Id()).map(|id| is_client(&id.to_string_lossy(), allowed)).unwrap_or(false))
        .collect()
}

pub struct Remote {
    shared: Arc<Shared>,
    started: Cell<bool>,
    paused: Cell<bool>,
    provider: RefCell<Option<GattServiceProvider>>,
    report: RefCell<Option<GattLocalCharacteristic>>,
    siri_down_at: Cell<Option<Instant>>,
    siri_release_pending: Cell<bool>,
}

fn uuid16(id: u16) -> GUID {
    GUID::from_u128(((id as u128) << 96) | 0x0000_0000_0000_1000_8000_00805f9b34fb)
}

impl Remote {
    pub fn new() -> Remote {
        Remote {
            shared: Arc::new(Shared::default()),
            started: Cell::new(false),
            paused: Cell::new(false),
            provider: RefCell::new(None),
            report: RefCell::new(None),
            siri_down_at: Cell::new(None),
            siri_release_pending: Cell::new(false),
        }
    }

    /// À jour à chaque changement de téléphone (appelé par l'app).
    pub fn set_allowed(&self, id: Option<String>) {
        if std::mem::replace(&mut *self.shared.allowed.lock().unwrap(), id.clone()) != id {
            self.refresh_listening();
        }
    }

    fn allowed(&self) -> Option<String> {
        self.shared.allowed.lock().unwrap().clone()
    }

    /// Le téléphone écoute nos touches (il s'est abonné au rapport HID).
    pub fn available(&self) -> bool {
        self.shared.listening.load(Ordering::SeqCst)
    }

    fn refresh_listening(&self) {
        let (report, allowed, shared) = (self.report.borrow().clone(), self.allowed(), self.shared.clone());
        off_ui(move || {
            let on = matches!((&report, &allowed), (Some(r), Some(a)) if !allowed_clients(r, a).is_empty());
            if shared.listening.swap(on, Ordering::SeqCst) != on {
                on_ui(|| changed(topic::REMOTE));
            }
        });
    }

    pub fn siri_active(&self) -> bool {
        self.shared.held.load(Ordering::SeqCst) & SIRI != 0
    }

    /// Publie la télécommande ; appelé seulement une fois un téléphone appairé trouvé.
    pub fn ensure_started(&self) {
        if self.started.replace(true) {
            if let Some(p) = self.provider.borrow().as_ref().filter(|_| !self.paused.get()) {
                crate::media::keep_advertising(p);
            }
            self.refresh_listening();
            return;
        }
        spawn(async {
            let r = &app().remote;
            let _ = r.start().await;
            if r.provider.borrow().is_none() {
                r.started.set(false); // Bluetooth indisponible (démarrage de Windows…) : on réessaiera
            }
        });
    }

    async fn start(&self) -> windows::core::Result<()> {
        let created = GattServiceProvider::CreateAsync(GattServiceUuids::HumanInterfaceDevice()?)?.await?;
        if created.Error()? != BluetoothError::Success {
            return Ok(());
        }
        let provider = created.ServiceProvider()?;
        let service = provider.Service()?;
        let enc = GattProtectionLevel::EncryptionRequired;
        let add = |uuid: u16, props: GattCharacteristicProperties, value: Option<&[u8]>, writable: bool| {
            let service = service.clone();
            let value = value.map(|v| v.to_vec());
            async move {
                let p = GattLocalCharacteristicParameters::new()?;
                p.SetCharacteristicProperties(props)?;
                p.SetReadProtectionLevel(enc)?;
                p.SetWriteProtectionLevel(enc)?;
                if let Some(v) = value {
                    p.SetStaticValue(&buffer(&v)?)?;
                }
                let r = service.CreateCharacteristicAsync(uuid16(uuid), &p)?.await?;
                if r.Error()? != BluetoothError::Success {
                    return Ok::<_, windows::core::Error>(None);
                }
                let c = r.Characteristic()?;
                if writable {
                    c.WriteRequested(&TypedEventHandler::<GattLocalCharacteristic, GattWriteRequestedEventArgs>::new(|_, e| {
                        let e = e.ok()?;
                        let deferral = e.GetDeferral()?;
                        if let Ok(req) = e.GetRequestAsync().and_then(|op| op.join()) {
                            if req.Option()? == GattWriteOption::WriteWithResponse {
                                let _ = req.Respond();
                            }
                        }
                        deferral.Complete()
                    }))?;
                }
                Ok(Some(c))
            }
        };
        use GattCharacteristicProperties as P;
        add(0x2A4A, P::Read, Some(&[0x11, 0x01, 0x00, 0x02]), false).await?; // HID Information
        add(0x2A4B, P::Read, Some(&REPORT_MAP), false).await?; // Report Map
        add(0x2A4E, P::Read | P::WriteWithoutResponse, Some(&[0x01]), true).await?; // Protocol Mode
        add(0x2A4C, P::WriteWithoutResponse, None, true).await?; // HID Control Point
        let Some(report) = add(0x2A4D, P::Read | P::Notify, None, false).await? else { return Ok(()) };

        let shared = self.shared.clone();
        report.ReadRequested(&TypedEventHandler::<GattLocalCharacteristic, GattReadRequestedEventArgs>::new(move |_, e| {
            let e = e.ok()?;
            let deferral = e.GetDeferral()?;
            if let Ok(req) = e.GetRequestAsync().and_then(|op| op.join()) {
                // Lecture de l'état des touches : réservée à l'iPhone appairé
                let who = e.Session().and_then(|s| s.DeviceId()).and_then(|d| d.Id()).map(|s| s.to_string_lossy()).unwrap_or_default();
                let allowed = shared.allowed.lock().unwrap().clone();
                if allowed.map(|a| is_client(&who, &a)).unwrap_or(false) {
                    let _ = req.RespondWithValue(&buffer(&[shared.held.load(Ordering::SeqCst)])?);
                } else {
                    let _ = req.RespondWithProtocolError(GattProtocolError::InsufficientAuthorization()?);
                }
            }
            deferral.Complete()
        }))?;
        let d = GattLocalDescriptorParameters::new()?;
        d.SetStaticValue(&buffer(&[1, 1])?)?;
        d.SetReadProtectionLevel(enc)?;
        report.CreateDescriptorAsync(uuid16(0x2908), &d)?.await?; // Report Reference
        report.SubscribedClientsChanged(&TypedEventHandler::<GattLocalCharacteristic, IInspectable>::new(|_, _| {
            on_ui(|| app().remote.refresh_listening());
            Ok(())
        }))?;

        if !self.paused.get() {
            provider.StartAdvertisingWithParameters(&crate::media::advertising()?)?;
        }
        *self.report.borrow_mut() = Some(report);
        *self.provider.borrow_mut() = Some(provider);
        self.refresh_listening();
        Ok(())
    }

    // ---------- Touches ----------

    pub fn tap(&self, key: u8) {
        spawn(async move {
            let r = &app().remote;
            r.send(r.shared.held.load(Ordering::SeqCst) | key).await;
            crate::rt::sleep(if key == SIRI { SIRI_MINIMUM_HOLD.as_millis() as u64 } else { 90 }).await;
            r.send(r.shared.held.load(Ordering::SeqCst) & !key).await;
        });
    }

    /// Touche Siri enfoncée : Siri écoute tant qu'on ne relâche pas.
    pub fn siri_down(&self) {
        self.siri_release_pending.set(false);
        self.siri_down_at.set(Some(Instant::now()));
        let held = self.shared.held.fetch_or(SIRI, Ordering::SeqCst) | SIRI;
        spawn(async move { app().remote.send(held).await });
        changed(topic::REMOTE);
    }

    /// Touche Siri relâchée ; un appui trop court est prolongé pour que Siri démarre.
    pub fn siri_up(&self) {
        if !self.siri_active() {
            return;
        }
        self.siri_release_pending.set(true);
        let remaining = SIRI_MINIMUM_HOLD.saturating_sub(self.siri_down_at.get().map(|t| t.elapsed()).unwrap_or(SIRI_MINIMUM_HOLD));
        spawn(async move {
            let r = &app().remote;
            if !remaining.is_zero() {
                crate::rt::sleep(remaining.as_millis() as u64).await;
            }
            if !r.siri_release_pending.get() {
                return; // ré-appuyée entre-temps
            }
            let held = r.shared.held.fetch_and(!SIRI, Ordering::SeqCst) & !SIRI;
            r.send(held).await;
            changed(topic::REMOTE);
        });
    }

    async fn send(&self, state: u8) {
        let (Some(report), Some(allowed)) = (self.report.borrow().clone(), self.allowed()) else { return };
        let Ok(value) = buffer(&[state]) else { return };
        for client in allowed_clients(&report, &allowed) {
            if let Ok(op) = report.NotifyValueForSubscribedClientAsync(&value, &client) {
                let _ = op.await;
            }
        }
    }

    /// Téléphone déconnecté volontairement : la télécommande cesse de s'annoncer.
    pub fn pause(&self) {
        self.paused.set(true);
        if let Some(p) = self.provider.borrow().as_ref() {
            let _ = p.StopAdvertising();
        }
        // L'iPhone reste connecté à notre service (comme à un clavier) : on ferme sa session
        if let Some(report) = self.report.borrow().clone() {
            off_ui(move || {
                if let Ok(list) = report.SubscribedClients() {
                    for i in 0..list.Size().unwrap_or(0) {
                        if let Ok(s) = list.GetAt(i).and_then(|c| c.Session()) {
                            let _ = s.Close();
                        }
                    }
                }
            });
        }
    }

    pub fn resume(&self) {
        if !self.paused.replace(false) {
            return;
        }
        if let (Some(p), Ok(params)) = (self.provider.borrow().as_ref(), crate::media::advertising()) {
            let _ = p.StartAdvertisingWithParameters(&params);
        }
    }

    pub fn shutdown(&self) {
        if let Some(p) = self.provider.borrow().as_ref() {
            let _ = p.StopAdvertising();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn uuid16() {
        assert_eq!(format!("{:?}", super::uuid16(0x2A4D)), "00002A4D-0000-1000-8000-00805F9B34FB");
    }

    #[test]
    fn only_the_paired_phone_gets_keys() {
        let id = "BluetoothLE#BluetoothLE00:11:22:33:44:55-A1:b2:c3:d4:e5:f6";
        assert!(super::is_client(id, id));
        assert!(super::is_client(id, "-a1:b2:c3:d4:e5:f6"));
        assert!(!super::is_client(id, "-00:11:22:33:44:55"));
        assert!(!super::is_client(id, ""));
    }
}
