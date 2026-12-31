//! Liste des appareils Bluetooth capables d'envoyer du son (A2DP source) et leurs
//! AudioPlaybackConnection. Toutes les mutations se font sur le fil d'interface.

use crate::app::app;
pub use crate::common::{DevState, Device};
use crate::rt::{changed, off_ui, on_ui, spawn, topic, within};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationUpdate, DeviceWatcher};
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::Media::Audio::{AudioPlaybackConnection, AudioPlaybackConnectionOpenResultStatus, AudioPlaybackConnectionState};
use windows::core::{HSTRING, Interface};

struct Entry {
    name: String,
    present: bool,
    state: DevState,
    last_error: Option<String>,
    connection: Option<AudioPlaybackConnection>,
    /// Numéro de la tentative en cours : une tentative remplacée ou annulée ne s'installe pas.
    attempt: u64,
    /// Déconnecté volontairement : on ne retente pas automatiquement.
    user_disconnected: bool,
    connected_at: Instant,
    /// Dernier échec écrit au journal : les reconnexions automatiques ne le répètent pas toutes les 20 s.
    logged_error: Option<String>,
    /// Échecs depuis la dernière connexion : les premiers sont retentés vite.
    failures: u32,
    /// Dernière fermeture de notre côté.
    closed_at: Option<Instant>,
}

/// Le temps que le téléphone libère le lien A2DP : rouvert plus tôt, le nouveau tombe avec l'ancien.
const RELEASE: Duration = Duration::from_millis(1500);

/// Après une coupure le téléphone est souvent encore là : quelques essais rapprochés avant la minuterie normale.
const QUICK_RETRIES: u32 = 5;

pub struct Devices {
    entries: RefCell<HashMap<String, Entry>>,
    watcher: Option<DeviceWatcher>,
    retry: slint::Timer,
}

impl Devices {
    pub fn new() -> Devices {
        let watcher = AudioPlaybackConnection::GetDeviceSelector().and_then(|s| DeviceInformation::CreateWatcherAqsFilter(&s)).ok();
        if let Some(w) = &watcher {
            let _ = w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(|_, info| {
                if let Some(info) = info.as_ref() {
                    let id = info.Id().map(|s| s.to_string_lossy()).unwrap_or_default();
                    let name = info.Name().map(|s| s.to_string_lossy()).unwrap_or_default();
                    on_ui(move || app().devices.on_added(id, name));
                }
                Ok(())
            }));
            let _ = w.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(|_, upd| {
                if let Some(upd) = upd.as_ref() {
                    let id = upd.Id().map(|s| s.to_string_lossy()).unwrap_or_default();
                    let key = HSTRING::from("System.ItemNameDisplay");
                    let name = upd
                        .Properties()
                        .ok()
                        .filter(|p| p.HasKey(&key).unwrap_or(false))
                        .and_then(|p| p.Lookup(&key).ok())
                        .and_then(|v| v.cast::<IPropertyValue>().ok())
                        .and_then(|v| v.GetString().ok())
                        .map(|s| s.to_string_lossy());
                    if let Some(name) = name {
                        on_ui(move || app().devices.on_renamed(id, name));
                    }
                }
                Ok(())
            }));
            let _ = w.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(|_, upd| {
                if let Some(upd) = upd.as_ref() {
                    let id = upd.Id().map(|s| s.to_string_lossy()).unwrap_or_default();
                    on_ui(move || app().devices.on_removed(id));
                }
                Ok(())
            }));
        }
        Devices { entries: RefCell::new(HashMap::new()), watcher, retry: slint::Timer::default() }
    }

    pub fn start(&self) {
        if let Some(w) = &self.watcher {
            let _ = w.Start();
        }
        let secs = app().settings.borrow().retry_seconds.max(5) as u64;
        self.retry.start(slint::TimerMode::Repeated, Duration::from_secs(secs), || app().devices.retry_auto_connect());
    }

    /// Appareils présents, triés par nom.
    pub fn list(&self) -> Vec<Device> {
        let mut v: Vec<Device> = self
            .entries
            .borrow()
            .iter()
            .filter(|(_, e)| e.present)
            .map(|(id, e)| Device { id: id.clone(), name: e.name.clone(), state: e.state, last_error: e.last_error.clone(), connected_at: e.connected_at })
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    pub fn get(&self, id: &str) -> Option<Device> {
        self.list().into_iter().find(|d| d.id == id)
    }

    /// Ce qui empêche le Bluetooth de marcher : Windows ne le dit pas ici.
    pub fn problem(&self) -> Option<String> {
        None
    }

    pub fn is_auto(&self, id: &str) -> bool {
        app().settings.borrow().is_auto(id)
    }

    fn on_added(&self, id: String, name: String) {
        let connect = {
            let mut entries = self.entries.borrow_mut();
            let e = entries.entry(id.clone()).or_insert_with(|| Entry {
                name: String::new(),
                present: false,
                state: DevState::Disconnected,
                last_error: None,
                connection: None,
                attempt: 0,
                user_disconnected: false,
                connected_at: Instant::now(),
                logged_error: None,
                failures: 0,
                closed_at: None,
            });
            e.name = if name.trim().is_empty() { id.clone() } else { name };
            e.present = true;
            e.state == DevState::Disconnected
        };
        changed(topic::DEVICES);
        if connect && self.is_auto(&id) {
            self.connect(&id, true);
        }
    }

    fn on_renamed(&self, id: String, name: String) {
        if let Some(e) = self.entries.borrow_mut().get_mut(&id) {
            e.name = name;
        } else {
            return;
        }
        changed(topic::DEVICES);
    }

    fn on_removed(&self, id: String) {
        {
            let mut entries = self.entries.borrow_mut();
            let Some(e) = entries.get_mut(&id) else { return };
            close(e);
            e.attempt += 1; // une tentative en cours ne doit pas marquer « Échec » un appareil parti
            e.present = false;
            e.state = DevState::Disconnected;
        }
        changed(topic::DEVICES);
    }

    pub fn set_auto(&self, id: &str, auto: bool) {
        let Some(d) = self.get(id) else { return };
        crate::log::write("audio", &format!("{} : connexion automatique {}", d.name, if auto { "activée" } else { "désactivée" }));
        {
            let a = app();
            let mut s = a.settings.borrow_mut();
            s.set_auto(id, auto);
            s.save();
        }
        changed(topic::DEVICES);
        if auto && matches!(d.state, DevState::Disconnected | DevState::Error) {
            if let Some(e) = self.entries.borrow_mut().get_mut(id) {
                e.user_disconnected = false;
            }
            self.connect(id, false);
        }
    }

    /// Bascule : déconnecte un appareil connecté (ou en cours), connecte les autres.
    pub fn toggle(&self, id: &str) {
        match self.get(id).map(|d| d.state) {
            Some(DevState::Connected | DevState::Connecting) => self.disconnect(id),
            Some(_) => self.connect(id, false),
            None => {}
        }
    }

    pub fn connect(&self, id: &str, silent: bool) {
        let id = id.to_string();
        let announce = !silent || self.is_auto(&id);
        spawn(async move { app().devices.connect_async(id, silent, announce).await });
    }

    /// `silent` : pas de notification d'échec ; `announce` : notification une fois connecté.
    async fn connect_async(&self, id: String, silent: bool, announce: bool) {
        let (attempt, wait) = {
            let mut entries = self.entries.borrow_mut();
            let Some(e) = entries.get_mut(&id) else { return };
            if matches!(e.state, DevState::Connecting | DevState::Connected) {
                return;
            }
            e.user_disconnected = false;
            e.state = DevState::Connecting;
            e.last_error = None;
            e.attempt += 1;
            (e.attempt, e.closed_at.map(|t| RELEASE.saturating_sub(t.elapsed())).unwrap_or_default())
        };
        // Une connexion audio démarre : la musique, la batterie et Siri reprennent aussi
        app().on_connecting();
        changed(topic::DEVICES);

        if !wait.is_zero() {
            crate::rt::sleep(wait.as_millis() as u64).await;
            if self.entries.borrow().get(&id).map(|e| e.attempt) != Some(attempt) {
                return; // annulée entre-temps
            }
        }

        // Windows abandonne au bout de 30 s ; au-delà il ne répondra plus, et « Connexion… » resterait affiché pour toujours
        let result: Result<bool, String> = within(40, async {
            let conn = AudioPlaybackConnection::TryCreateFromId(&HSTRING::from(&id))
                .map_err(|_| "Impossible de créer la connexion audio pour cet appareil.".to_string())?;
            let (hid, hattempt) = (id.clone(), attempt);
            let _ = conn.StateChanged(&TypedEventHandler::<AudioPlaybackConnection, windows::core::IInspectable>::new(move |sender, _| {
                let closed = sender.as_ref().and_then(|s| s.State().ok()) == Some(AudioPlaybackConnectionState::Closed);
                if closed {
                    let (id, attempt) = (hid.clone(), hattempt);
                    on_ui(move || app().devices.on_closed(&id, attempt));
                }
                Ok(())
            }));
            {
                let mut entries = self.entries.borrow_mut();
                match entries.get_mut(&id) {
                    Some(e) if e.attempt == attempt => e.connection = Some(conn.clone()),
                    _ => {
                        let _ = conn.Close();
                        return Ok(false);
                    }
                }
            }
            conn.StartAsync().map_err(|e| e.message())?.await.map_err(|e| e.message())?;
            let r = conn.OpenAsync().map_err(|e| e.message())?.await.map_err(|e| e.message())?;
            if !self.current(&id, attempt) {
                return Ok(false); // annulé entre-temps
            }
            let status = r.Status().map_err(|e| e.message())?;
            if status == AudioPlaybackConnectionOpenResultStatus::Success {
                return Ok(true);
            }
            Err(match status {
                AudioPlaybackConnectionOpenResultStatus::RequestTimedOut => "Délai dépassé : le téléphone est-il allumé, à portée et avec le Bluetooth activé ?".into(),
                AudioPlaybackConnectionOpenResultStatus::DeniedBySystem => "Refusé par Windows (un autre appareil utilise peut-être déjà la connexion).".into(),
                _ => format!("Échec inconnu ({}).", r.ExtendedError().map(|e| windows::core::Error::from(e).message()).ok().filter(|m| !m.trim().is_empty()).unwrap_or_else(|| "pas de détail".into())),
            })
        })
        .await
        .unwrap_or_else(|| Err("Windows n'a pas répondu : nouvel essai automatique.".into()));

        let name = self.entries.borrow().get(&id).map(|e| e.name.clone()).unwrap_or_default();
        match result {
            Ok(false) => {}
            Ok(true) => {
                if let Some(e) = self.entries.borrow_mut().get_mut(&id) {
                    e.state = DevState::Connected;
                    e.connected_at = Instant::now();
                    e.logged_error = None;
                    e.failures = 0;
                }
                crate::log::write("audio", &format!("{name} : connecté"));
                changed(topic::DEVICES);
                if announce {
                    app().notify(&name, "Connecté — le son du téléphone sort maintenant sur ce PC.", false);
                }
            }
            Err(message) => {
                let (repeated, soon) = {
                    let mut entries = self.entries.borrow_mut();
                    let Some(e) = entries.get_mut(&id) else { return };
                    if e.attempt != attempt {
                        return; // remplacée par une autre tentative
                    }
                    close(e);
                    e.state = DevState::Error;
                    e.last_error = Some(message.clone());
                    e.failures += 1;
                    (e.logged_error.replace(message.clone()).as_ref() == Some(&message), e.failures <= QUICK_RETRIES)
                };
                if soon {
                    retry_in(2000);
                }
                if !repeated {
                    crate::log::write("audio", &format!("{name} : échec ({message})"));
                }
                changed(topic::DEVICES);
                if !silent {
                    app().notify(&name, &message, true);
                }
            }
        }
    }

    fn current(&self, id: &str, attempt: u64) -> bool {
        self.entries.borrow().get(id).map(|e| e.attempt == attempt && e.connection.is_some()).unwrap_or(false)
    }

    /// Ferme puis rouvre la connexion audio, sans notification : c'est ce qui débloque un téléphone
    /// connecté qui n'envoie pas de son.
    pub async fn reconnect(&self, id: String) {
        let attempt = {
            let mut entries = self.entries.borrow_mut();
            let Some(e) = entries.get_mut(&id) else { return };
            if e.state != DevState::Connected {
                return;
            }
            close(e);
            e.attempt += 1;
            e.state = DevState::Connecting;
            e.attempt
        };
        changed(topic::DEVICES);
        crate::rt::sleep(RELEASE.as_millis() as u64).await;
        {
            let mut entries = self.entries.borrow_mut();
            let Some(e) = entries.get_mut(&id) else { return };
            if e.state != DevState::Connecting || e.attempt != attempt || e.connection.is_some() || e.user_disconnected {
                return;
            }
            e.state = DevState::Disconnected;
        }
        self.connect_async(id, true, false).await;
    }

    pub fn disconnect(&self, id: &str) {
        {
            let mut entries = self.entries.borrow_mut();
            let Some(e) = entries.get_mut(id) else { return };
            e.user_disconnected = true;
            e.attempt += 1;
            close(e);
            e.state = DevState::Disconnected;
            e.last_error = None;
        }
        changed(topic::DEVICES);
        // Déconnecter le téléphone dans Ondes le déconnecte vraiment du PC (musique, batterie, Siri, appels)
        app().on_user_disconnected();
    }

    fn on_closed(&self, id: &str, attempt: u64) {
        let (name, auto_retry) = {
            let mut entries = self.entries.borrow_mut();
            let Some(e) = entries.get_mut(id) else { return };
            // L'échec d'ouverture est géré dans connect_async
            if e.attempt != attempt || e.connection.is_none() || e.state != DevState::Connected {
                return;
            }
            close(e);
            e.state = DevState::Disconnected;
            (e.name.clone(), !e.user_disconnected)
        };
        crate::log::write("audio", &format!("{name} : connexion perdue"));
        retry_in(1000);
        changed(topic::DEVICES);
        let msg = if self.is_auto(id) && auto_retry { "Connexion perdue — reconnexion automatique en cours…" } else { "Déconnecté." };
        app().notify(&name, msg, false);
    }

    /// Connecte les appareils en automatique qui ne le sont pas (minuterie, réglages relus).
    pub fn retry_auto_connect(&self) {
        let todo: Vec<String> = {
            let entries = self.entries.borrow();
            entries
                .iter()
                .filter(|(id, e)| e.present && !e.user_disconnected && matches!(e.state, DevState::Disconnected | DevState::Error) && self.is_auto(id))
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in todo {
            self.connect(&id, true);
        }
    }

    pub fn shutdown(&self) {
        self.retry.stop();
        if let Some(w) = &self.watcher {
            let _ = w.Stop();
        }
        for e in self.entries.borrow_mut().values_mut() {
            if let Some(c) = e.connection.take() {
                let _ = c.Close();
            }
        }
    }
}

/// iPhone ou autre téléphone (Android…) ? L'identifiant Windows porte le fabricant annoncé en Bluetooth :
/// « VID&0001004c » = Apple. Un appareil sans fabricant (« LOCALMFG ») n'est pas un iPhone, qui l'annonce toujours.
pub fn is_apple(id: &str) -> bool {
    id.to_lowercase().contains("_vid&0001004c")
}

/// Fin de l'identifiant basse énergie du même téléphone (« -aa:bb:cc:dd:ee:ff »), d'après l'adresse
/// Bluetooth contenue dans l'identifiant audio (« …&0&AABBCCDDEEFF_C00000000#… »).
pub fn le_suffix(id: &str) -> Option<String> {
    let end = id.find("_C0000")?;
    let mac = id.get(end.checked_sub(12)?..end)?.to_lowercase();
    if !mac.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let pairs: Vec<&str> = (0..6).map(|i| &mac[i * 2..i * 2 + 2]).collect();
    Some(format!("-{}", pairs.join(":")))
}

fn close(e: &mut Entry) {
    if let Some(c) = e.connection.take() {
        e.closed_at = Some(Instant::now());
        off_ui(move || {
            let _ = c.Close();
        });
    }
}

fn retry_in(ms: u64) {
    slint::Timer::single_shot(Duration::from_millis(ms), || app().devices.retry_auto_connect());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_iphone_from_android() {
        let id = |maker: &str| format!(r"\\?\BTHENUM#{{0000110a-0000-1000-8000-00805f9b34fb}}_{maker}#8&8c06fec&0&A1B2C3D4E5F6_C00000000#{{6994ad04-93ef-11d0-a3cc-00a0c9223196}}\SNK");
        assert!(is_apple(&id("VID&0001004c_PID&761b")));
        assert!(!is_apple(&id("VID&00010075_PID&0100"))); // Samsung
        assert!(!is_apple(&id("LOCALMFG&0002")));
        assert_eq!(le_suffix(&id("LOCALMFG&0002")).as_deref(), Some("-a1:b2:c3:d4:e5:f6"));
        assert_eq!(le_suffix("autre"), None);
    }
}
