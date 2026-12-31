//! Surveillance propre à Windows : son qui n'arrive pas malgré la connexion, téléphone Android qui joue ou non,
//! icône à sortir du menu « ^ ».

use crate::app::app;
use crate::devices::DevState;
use crate::media::Command;
use crate::rt::{spawn, topic};
use std::cell::Cell;
use std::time::{Duration, Instant};

pub struct Watch {
    audio_watch: slint::Timer,
    silent_ms: Cell<u32>,
    heal_window: Cell<Option<Instant>>,
    heal_attempts: Cell<u32>,
    /// Du son est arrivé depuis la dernière reconnexion automatique.
    heal_heard: Cell<bool>,
    /// Connexion (son heure d'ouverture) qui a déjà apporté du son.
    heard_on: Cell<Option<Instant>>,
    promote: slint::Timer,
    promote_attempts: Cell<u32>,
    /// Dernier instant où du son est arrivé d'un téléphone Android : lui ne dit pas s'il joue.
    sound_at: Cell<Option<Instant>>,
    sound_shown: Cell<bool>,
}

impl Watch {
    pub fn new() -> Watch {
        Watch {
            audio_watch: slint::Timer::default(),
            silent_ms: Cell::new(0),
            heal_window: Cell::new(None),
            heal_attempts: Cell::new(0),
            heal_heard: Cell::new(true),
            heard_on: Cell::new(None),
            promote: slint::Timer::default(),
            promote_attempts: Cell::new(0),
            sound_at: Cell::new(None),
            sound_shown: Cell::new(false),
        }
    }

    pub fn start(&self) {
        // Connexion ouverte mais aucun son (le téléphone n'envoie pas son flux) : on reconnecte tout seul
        self.audio_watch.start(slint::TimerMode::Repeated, Duration::from_millis(500), || app().watch.check_audio());
        // Une fois par nom d'exe (le renommage en « Ondes » crée une nouvelle icône côté Windows)
        let done = app().settings.borrow().tray_icon_promoted_exe.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(&exe_file_name()));
        if !done {
            self.promote.start(slint::TimerMode::Repeated, Duration::from_secs(4), || app().watch.try_promote_tray_icon());
        }
    }

    pub fn stop(&self) {
        self.audio_watch.stop();
        self.promote.stop();
    }

    // ---------- Surveillance du son ----------

    /// Du son arrive du téléphone (les blancs entre deux morceaux ne comptent pas comme une pause).
    pub fn sound_heard(&self) -> bool {
        self.sound_at.get().is_some_and(|t| t.elapsed() < Duration::from_millis(1700))
    }

    /// Le lien peut rester ouvert alors que l'iPhone n'envoie plus de son (silence numérique total).
    /// Si l'iPhone dit jouer (AMS, position qui avance) avec du volume mais que rien n'arrive sur le PC
    /// pendant 6 s (3 s sur une connexion qui n'a encore rien apporté), on ferme et rouvre la connexion, puis on relance la lecture (iOS la met en pause
    /// quand le lien tombe). Deux essais max toutes les 2 minutes, et plus aucun tant que le son n'est pas revenu :
    /// l'iPhone joue sans doute ailleurs (AirPods…), chaque reconnexion lui couperait sa musique.
    fn check_audio(&self) {
        let a = app();
        let d = a.devices.list().into_iter().find(|x| x.state == DevState::Connected);
        let m = a.media.info();
        if m.basic {
            if a.volume.peak().is_some_and(|p| p >= 0.0001) {
                self.sound_at.set(Some(Instant::now()));
            }
            if self.sound_heard() != m.playing || self.sound_shown.replace(m.playing) != m.playing {
                crate::rt::changed(topic::MEDIA);
            }
        }
        let should_play = d.as_ref().map(|d| d.connected_at.elapsed() > Duration::from_secs(2)).unwrap_or(false)
            && m.available
            && m.playing
            && m.rate > 0.0
            && m.volume.unwrap_or(0) > 0
            && !a.volume.muted.get();
        if !should_play {
            self.silent_ms.set(0);
            return;
        }
        let silent = a.volume.peak().map(|p| p < 0.0001).unwrap_or(true);
        self.silent_ms.set(if silent { self.silent_ms.get() + 500 } else { 0 });
        if !silent {
            self.heal_heard.set(true);
            self.heard_on.set(d.as_ref().map(|d| d.connected_at));
        }
        // Un vrai silence dans un morceau peut durer ; rien du tout depuis l'ouverture, c'est le lien qui est muet
        let limit = if self.heard_on.get() == d.as_ref().map(|d| d.connected_at) { 6000 } else { 3000 };
        if self.silent_ms.get() < limit {
            return;
        }
        self.silent_ms.set(0);
        if self.heal_heard.get() && self.heal_window.get().map(|t| t.elapsed() > Duration::from_secs(120)).unwrap_or(true) {
            self.heal_window.set(Some(Instant::now()));
            self.heal_attempts.set(0);
        }
        if self.heal_attempts.get() >= 2 {
            return;
        }
        self.heal_attempts.set(self.heal_attempts.get() + 1);
        self.heal_heard.set(false);
        crate::log::write("audio", &format!("aucun son reçu depuis {} s alors que l'iPhone joue : reconnexion", limit / 1000));
        let id = d.unwrap().id;
        let healing = Instant::now();
        spawn(async move {
            let a = app();
            a.devices.reconnect(id.clone()).await;
            if a.devices.get(&id).map(|d| d.state) != Some(DevState::Connected) {
                return;
            }
            crate::rt::sleep(800).await; // le temps que l'iPhone bascule sa sortie vers le PC
            // Lecture ou pause demandée entre-temps : c'est elle qui compte
            let asked = a.media.s.borrow().playback_asked.is_some_and(|t| t > healing);
            if a.media.available() && !asked {
                a.media.send(Command::Play); // « Lecture » (pas bascule) : sans effet si ça joue déjà
            }
        });
    }

    // ---------- Icône toujours visible ----------

    /// Windows 11 range les nouvelles icônes dans le menu « ^ ». Au premier lancement on demande
    /// à l'afficher directement dans la barre des tâches (l'utilisateur peut toujours la masquer ensuite).
    fn try_promote_tray_icon(&self) {
        self.promote_attempts.set(self.promote_attempts.get() + 1);
        if self.promote_attempts.get() > 15 {
            return self.promote.stop();
        }
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let Ok(root) = hkcu.open_subkey(r"Control Panel\NotifyIconSettings") else { return self.promote.stop() }; // pas Windows 11
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        for name in root.enum_keys().flatten() {
            let Ok(key) = root.open_subkey_with_flags(&name, winreg::enums::KEY_READ | winreg::enums::KEY_SET_VALUE) else { continue };
            // Chemin exact (Windows peut l'écrire avec un dossier connu : « {GUID}\reste\du\chemin »)
            let Ok(path) = key.get_value::<String, _>("ExecutablePath") else { continue };
            if !resolve_known_folder(&path).eq_ignore_ascii_case(&exe) {
                continue;
            }
            let _ = key.set_value("IsPromoted", &1u32);
            let a = app();
            let mut s = a.settings.borrow_mut();
            s.tray_icon_promoted_exe = Some(exe_file_name());
            s.save();
            return self.promote.stop();
        }
    }
}

fn exe_file_name() -> String {
    std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "Ondes.exe".into())
}

/// « {GUID-de-dossier-connu}\x\y.exe » → chemin complet.
fn resolve_known_folder(path: &str) -> String {
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    if path.len() < 39 || !path.starts_with('{') || !path.is_char_boundary(38) {
        return path.to_string();
    }
    let Ok(folder) = windows::core::GUID::try_from(&path[1..37]) else { return path.to_string() };
    match unsafe { SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None) } {
        Ok(p) => std::path::Path::new(&crate::audio::take(p)).join(&path[39..]).display().to_string(),
        Err(_) => path.to_string(),
    }
}
