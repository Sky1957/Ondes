//! Téléphones appairés avec BlueZ : connexion, reconnexion automatique, état affiché. Fil d'interface.

use crate::app::app;
use crate::bluez::{self, Phone};
pub use crate::common::{DevState, Device};
use crate::rt::{changed, spawn, topic, within};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

const NO_RECEIVER: &str =
    "Le téléphone est relié, mais ce PC ne sait pas recevoir de son Bluetooth : installez le module Bluetooth de PipeWire (libspa-0.2-bluetooth, pipewire-audio…) ou de PulseAudio (pulseaudio-module-bluetooth).";

/// Après une coupure le téléphone est souvent encore là : quelques essais rapprochés avant la minuterie normale.
const QUICK_RETRIES: u32 = 5;

struct Entry {
    phone: Phone,
    connecting: bool,
    error: Option<String>,
    /// Numéro de la tentative en cours : une tentative remplacée ou annulée ne change plus rien.
    attempt: u64,
    /// Déconnecté volontairement : on ne retente pas automatiquement.
    user_disconnected: bool,
    /// Prévenir une fois connecté.
    announce: bool,
    connected_at: Instant,
    failures: u32,
    /// Dernier échec écrit au journal : les reconnexions automatiques ne le répètent pas.
    logged_error: Option<String>,
}

impl Entry {
    fn state(&self) -> DevState {
        if self.phone.audio {
            DevState::Connected
        } else if self.connecting {
            DevState::Connecting
        } else if self.error.is_some() {
            DevState::Error
        } else {
            DevState::Disconnected
        }
    }
}

pub struct Devices {
    entries: RefCell<Vec<Entry>>,
    problem: RefCell<Option<String>>,
    /// Dernière lecture de BlueZ (la position du morceau date de là).
    synced: Cell<Instant>,
    retry: slint::Timer,
}

impl Devices {
    pub fn new() -> Devices {
        Devices { entries: RefCell::new(Vec::new()), problem: RefCell::new(None), synced: Cell::new(Instant::now()), retry: slint::Timer::default() }
    }

    pub fn start(&self) {
        bluez::start();
        let secs = app().settings.borrow().retry_seconds.max(5) as u64;
        self.retry.start(slint::TimerMode::Repeated, Duration::from_secs(secs), || app().devices.retry_auto_connect());
    }

    pub fn list(&self) -> Vec<Device> {
        let entries = self.entries.borrow();
        entries.iter().map(|e| Device { id: e.phone.path.clone(), name: e.phone.name.clone(), state: e.state(), last_error: e.error.clone(), connected_at: e.connected_at }).collect()
    }

    pub fn get(&self, id: &str) -> Option<Device> {
        self.list().into_iter().find(|d| d.id == id)
    }

    /// Ce qui empêche le Bluetooth de marcher (éteint, BlueZ absent…).
    pub fn problem(&self) -> Option<String> {
        self.problem.borrow().clone()
    }

    /// Le téléphone à piloter : celui qui envoie le son, sinon celui dont la télécommande est reliée.
    pub fn current(&self) -> Option<(Phone, Instant)> {
        let entries = self.entries.borrow();
        let e = entries.iter().find(|e| e.phone.audio).or_else(|| entries.iter().find(|e| e.phone.control))?;
        Some((e.phone.clone(), self.synced.get()))
    }

    pub fn is_auto(&self, id: &str) -> bool {
        app().settings.borrow().is_auto(id)
    }

    fn with<T>(&self, id: &str, f: impl FnOnce(&mut Entry) -> T) -> Option<T> {
        self.entries.borrow_mut().iter_mut().find(|e| e.phone.path == id).map(f)
    }

    /// Nouvel état lu par BlueZ.
    pub fn sync(&self, read: Result<Vec<Phone>, String>) {
        let (phones, problem) = match read {
            Ok(p) => (p, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        self.synced.set(Instant::now());
        let mut different = self.problem.replace(problem.clone()) != problem;
        if different {
            if let Some(p) = &problem {
                crate::log::write("bluetooth", p);
            }
        }
        let (mut appeared, mut connected, mut lost) = (Vec::new(), Vec::new(), Vec::new());
        {
            let mut entries = self.entries.borrow_mut();
            let before = entries.len();
            entries.retain(|e| phones.iter().any(|p| p.path == e.phone.path));
            different |= entries.len() != before;
            for p in phones {
                let Some(e) = entries.iter_mut().find(|e| e.phone.path == p.path) else {
                    appeared.push((p.path.clone(), p.audio, p.name.clone()));
                    entries.push(Entry { phone: p, connecting: false, error: None, attempt: 0, user_disconnected: false, announce: false, connected_at: Instant::now(), failures: 0, logged_error: None });
                    different = true;
                    continue;
                };
                if e.phone == p {
                    continue;
                }
                different = true;
                let was = std::mem::replace(&mut e.phone, p).audio;
                if e.phone.audio && !was {
                    e.connected_at = Instant::now();
                    (e.connecting, e.error, e.logged_error, e.failures, e.user_disconnected) = (false, None, None, 0, false);
                    connected.push((e.phone.name.clone(), std::mem::take(&mut e.announce) || self.is_auto(&e.phone.path)));
                } else if was && !e.phone.audio && !e.user_disconnected {
                    lost.push((e.phone.path.clone(), e.phone.name.clone()));
                }
            }
            entries.sort_by(|a, b| a.phone.name.cmp(&b.phone.name));
        }
        for (name, announce) in connected {
            crate::log::write("audio", &format!("{name} : connecté"));
            if announce {
                app().notify(&name, "Connecté — le son du téléphone sort maintenant sur ce PC.", false);
            }
        }
        for (id, name) in lost {
            crate::log::write("audio", &format!("{name} : connexion perdue"));
            app().notify(&name, if self.is_auto(&id) { "Connexion perdue — reconnexion automatique en cours…" } else { "Déconnecté." }, false);
            retry_in(1000);
        }
        for (id, audio, name) in appeared {
            if audio {
                crate::log::write("audio", &format!("{name} : déjà connecté"));
            } else if self.is_auto(&id) {
                self.connect(&id, true);
            }
        }
        if different {
            app().media.on_sync();
            changed(topic::DEVICES | topic::MEDIA);
        }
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
        spawn(async move { app().devices.connect_async(id, silent).await });
    }

    /// `silent` : pas de notification d'échec.
    async fn connect_async(&self, id: String, silent: bool) {
        let started = self.with(&id, |e| {
            if e.phone.audio || e.connecting {
                return None;
            }
            (e.connecting, e.error, e.user_disconnected, e.announce) = (true, None, false, !silent);
            e.attempt += 1;
            Some((e.attempt, e.phone.linked, e.phone.name.clone()))
        });
        let Some(Some((attempt, linked, name))) = started else { return };
        changed(topic::DEVICES);

        let result = within(40, self.open(&id, linked)).await.unwrap_or_else(|| Err("Le Bluetooth n'a pas répondu : nouvel essai automatique.".into()));
        if self.with(&id, |e| e.attempt == attempt) != Some(true) {
            return; // annulée ou remplacée entre-temps
        }
        let outcome = self.with(&id, |e| {
            e.connecting = false;
            let message = result.err().filter(|_| !e.phone.audio)?;
            e.error = Some(message.clone());
            e.failures += 1;
            Some((e.logged_error.replace(message.clone()).as_ref() == Some(&message), e.failures <= QUICK_RETRIES, message))
        });
        if let Some(Some((repeated, soon, message))) = outcome {
            if soon {
                retry_in(2000);
            }
            if !repeated {
                crate::log::write("audio", &format!("{name} : échec ({message})"));
            }
            if !silent {
                app().notify(&name, &message, true);
            }
        }
        changed(topic::DEVICES);
    }

    async fn open(&self, id: &str, linked: bool) -> Result<(), String> {
        // Appareil de confiance : le téléphone peut se reconnecter seul, sans question à chaque fois
        let _ = bluez::set(id, bluez::DEVICE, "Trusted", true.into()).await;
        if !linked {
            bluez::call(id, bluez::DEVICE, "Connect").await.or_else(|e| explain(&e))?;
        }
        // Relié, mais le son peut suivre un peu après, ou devoir être demandé
        for step in 0..80 {
            if self.with(id, |e| e.phone.audio) != Some(false) {
                return Ok(());
            }
            if step == if linked { 0 } else { 20 } {
                bluez::connect_profile(id, bluez::AUDIO_SOURCE).await.or_else(|e| explain(&e))?;
            }
            crate::rt::sleep(100).await;
        }
        Err(NO_RECEIVER.into())
    }

    pub fn disconnect(&self, id: &str) {
        self.with(id, |e| {
            (e.user_disconnected, e.connecting, e.error) = (true, false, None);
            e.attempt += 1;
        });
        changed(topic::DEVICES);
        let id = id.to_string();
        spawn(async move {
            if let Err(e) = bluez::call(&id, bluez::DEVICE, "Disconnect").await {
                crate::log::write("audio", &format!("déconnexion refusée ({e})"));
            }
        });
    }

    /// Connecte les appareils en automatique qui ne le sont pas (minuterie, réglages relus).
    pub fn retry_auto_connect(&self) {
        let todo: Vec<String> = {
            let entries = self.entries.borrow();
            entries.iter().filter(|e| !e.phone.audio && !e.connecting && !e.user_disconnected && self.is_auto(&e.phone.path)).map(|e| e.phone.path.clone()).collect()
        };
        for id in todo {
            self.connect(&id, true);
        }
    }

    /// Le téléphone reste relié : c'est le système qui joue son son, pas Ondes.
    pub fn shutdown(&self) {
        self.retry.stop();
    }
}

fn retry_in(ms: u64) {
    slint::Timer::single_shot(Duration::from_millis(ms), || app().devices.retry_auto_connect());
}

/// Erreur de BlueZ en clair ; Ok si ce n'en est pas une (déjà connecté, connexion déjà en cours).
fn explain(e: &zbus::Error) -> Result<(), String> {
    let zbus::Error::MethodError(name, detail, _) = e else { return Err(e.to_string()) };
    explain_bluez(name.as_str(), detail.as_deref().unwrap_or(""))
}

fn explain_bluez(name: &str, detail: &str) -> Result<(), String> {
    let has = |words: &[&str]| words.iter().any(|w| detail.to_lowercase().contains(w));
    if name.ends_with(".AlreadyConnected") || name.ends_with(".InProgress") || has(&["already-connected", "already connected", "in progress", "busy"]) {
        return Ok(());
    }
    Err(if has(&["profile-unavailable", "protocol not available"]) || name.ends_with(".NotAvailable") {
        NO_RECEIVER.into()
    } else if has(&["page-timeout", "host is down", "timeout", "timed out", "no route"]) || name.ends_with(".NoReply") {
        "Délai dépassé : le téléphone est-il allumé, à portée et avec le Bluetooth activé ?".into()
    } else if has(&["key-missing", "authentication", "refused", "aborted"]) {
        "Refusé par le téléphone : supprimez l'association des deux côtés, puis appairez-les de nouveau.".into()
    } else if name.ends_with(".NotReady") {
        "Le Bluetooth est éteint : activez-le dans les paramètres.".into()
    } else {
        format!("Échec de la connexion ({}).", if detail.is_empty() { name } else { detail })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_errors() {
        assert!(explain_bluez("org.bluez.Error.AlreadyConnected", "").is_ok());
        assert!(explain_bluez("org.bluez.Error.Failed", "br-connection-page-timeout").unwrap_err().contains("à portée"));
        assert_eq!(explain_bluez("org.bluez.Error.Failed", "br-connection-profile-unavailable").unwrap_err(), NO_RECEIVER);
        assert!(explain_bluez("org.bluez.Error.Failed", "bizarre").unwrap_err().contains("bizarre"));
    }
}
