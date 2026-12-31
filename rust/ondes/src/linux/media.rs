//! Musique du téléphone (iPhone ou Android) par AVRCP, via BlueZ : titre, commandes, volume réel, batterie.

use crate::app::app;
use crate::bluez::{self, Phone};
pub use crate::common::{Command, MediaInfo};
use crate::rt::{changed, spawn, topic};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

/// Durée de vie d'une commande demandée sans liaison : au-delà, l'exécuter surprendrait.
const QUEUE_LIFE: Duration = Duration::from_secs(8);
/// Le temps que le téléphone confirme un volume demandé ; d'ici là on affiche la demande.
const VOLUME_ECHO: Duration = Duration::from_millis(1500);

#[derive(Default)]
pub struct Media {
    queued: Cell<Option<(Command, Instant)>>,
    wanted: Cell<Option<(i32, Instant)>>,
    pumping: Cell<bool>,
    refused: RefCell<Option<String>>,
}

fn to_percent(v: u16) -> i32 {
    (f64::from(v) * 100.0 / 127.0).round() as i32
}

fn from_percent(p: i32) -> u16 {
    (f64::from(p.clamp(0, 100)) * 127.0 / 100.0).round() as u16
}

impl Media {
    pub fn new() -> Media {
        Media::default()
    }

    pub fn start(&self) {}
    pub fn ensure(&self) {}
    pub fn shutdown(&self) {}

    fn phone(&self) -> Option<(Phone, Instant)> {
        app().devices.current()
    }

    pub fn info(&self) -> MediaInfo {
        let Some((phone, read_at)) = self.phone() else { return MediaInfo::default() };
        let m = phone.player.unwrap_or_default();
        let since = if m.playing { read_at.elapsed().as_secs_f64() } else { 0.0 };
        MediaInfo {
            available: phone.control,
            playing: m.playing,
            app: m.app,
            title: m.title,
            artist: m.artist,
            album: m.album,
            elapsed: (m.elapsed + since).min(m.duration.unwrap_or(f64::MAX)),
            duration: m.duration,
            rate: if m.playing { 1.0 } else { 0.0 },
            volume: phone.volume.map(|v| self.wanted.get().filter(|(_, t)| t.elapsed() < VOLUME_ECHO).map_or(to_percent(v), |(w, _)| w)),
            shuffle: m.shuffle,
            repeat: m.repeat,
            battery: phone.battery,
            device_name: Some(phone.name),
            ..Default::default()
        }
    }

    pub fn available(&self) -> bool {
        self.phone().is_some_and(|(p, _)| p.control)
    }

    pub fn hint(&self) -> Option<&'static str> {
        None
    }

    /// Nouvel état lu : la commande en attente part si le téléphone est revenu.
    pub fn on_sync(&self) {
        if self.available() {
            if let Some((cmd, _)) = self.queued.take().filter(|(_, t)| t.elapsed() < QUEUE_LIFE) {
                self.send(cmd);
            }
        }
        let volume = self.info().volume;
        app().volume.on_phone_volume(volume);
    }

    pub fn send(&self, cmd: Command) {
        match cmd {
            Command::VolumeUp => return self.step_volume(6),
            Command::VolumeDown => return self.step_volume(-6),
            _ => {}
        }
        let Some((phone, _)) = self.phone().filter(|(p, _)| p.control) else {
            return self.queued.set(Some((cmd, Instant::now())));
        };
        spawn(async move {
            let e = match run(&phone, cmd).await {
                Ok(()) => return,
                Err(e) => format!("commande {cmd:?} refusée ({e})"),
            };
            // La même erreur n'est écrite qu'une fois : une touche maintenue remplirait le journal
            if app().media.refused.replace(Some(e.clone())).as_ref() != Some(&e) {
                crate::log::write("media", &e);
            }
        });
    }

    /// Monte / baisse le volume du téléphone.
    pub fn step_volume(&self, delta_percent: i32) {
        if let Some(v) = self.info().volume {
            self.set_volume(v + delta_percent);
        }
    }

    /// Règle le volume du téléphone ; un curseur glissé n'envoie que la dernière valeur.
    pub fn set_volume(&self, percent: i32) {
        let percent = percent.clamp(0, 100);
        self.wanted.set(Some((percent, Instant::now())));
        app().volume.on_phone_volume(Some(percent));
        changed(topic::MEDIA);
        if self.pumping.replace(true) {
            return;
        }
        spawn(async {
            let a = app();
            let mut sent = None;
            while let Some((want, _)) = a.media.wanted.get().filter(|(w, _)| Some(*w) != sent) {
                sent = Some(want);
                let Some(transport) = a.media.phone().and_then(|(p, _)| p.transport) else { break };
                if let Err(e) = bluez::set(&transport, bluez::TRANSPORT, "Volume", from_percent(want).into()).await {
                    crate::log::write("media", &format!("volume refusé ({e})"));
                    a.media.wanted.set(None);
                    changed(topic::MEDIA);
                }
            }
            a.media.pumping.set(false);
        });
    }

    // ---------- Appels : BlueZ ne les expose pas ----------

    pub fn answer_call(&self, _accept: bool) {}
    pub fn hang_up(&self) {}
    pub fn ancs_log(&self) -> Vec<String> {
        Vec::new()
    }
}

async fn run(phone: &Phone, cmd: Command) -> zbus::Result<()> {
    // Sans lecteur annoncé (certaines apps), la télécommande de base suffit pour lire et changer de piste
    let (path, interface) = match &phone.player {
        Some(p) => (p.path.as_str(), bluez::PLAYER),
        None => (phone.path.as_str(), bluez::CONTROL),
    };
    let player = phone.player.clone().unwrap_or_default();
    let method = match cmd {
        Command::Play => "Play",
        Command::Pause => "Pause",
        Command::TogglePlayPause if player.playing => "Pause",
        Command::TogglePlayPause => "Play",
        Command::Next => "Next",
        Command::Previous => "Previous",
        Command::AdvanceShuffleMode if player.shuffle.is_some() => {
            return bluez::set(path, interface, "Shuffle", if player.shuffle == Some(0) { "alltracks" } else { "off" }.into()).await;
        }
        Command::AdvanceRepeatMode if player.repeat.is_some() => {
            let next = match player.repeat {
                Some(0) => "alltracks",
                Some(2) => "singletrack",
                _ => "off",
            };
            return bluez::set(path, interface, "Repeat", next.into()).await;
        }
        _ => return Err(zbus::Error::Unsupported), // j'aime, sauts de 30 s : inconnus d'AVRCP
    };
    bluez::call(path, interface, method).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_survives_the_round_trip() {
        for p in 0..=100 {
            assert_eq!(to_percent(from_percent(p)), p);
        }
        assert_eq!((from_percent(-5), from_percent(300)), (0, 127));
    }
}
