//! Volume du son du téléphone sur ce PC. Windows le joue comme une session audio à part
//! (« Microphone (Nom A2DP SNK) », hébergée par svchost) : on règle cette session, pas le volume général.
//! Fil d'interface uniquement.

use crate::app::app;
use crate::devices::DevState;
use crate::rt::{changed, topic};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateExpired, IAudioSessionControl, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume,
    eMultimedia, eRender,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::core::Interface;

struct Found {
    session: IAudioSessionControl,
    for_id: String,
}

pub struct Volume {
    enumerator: Option<IMMDeviceEnumerator>,
    found: RefCell<Option<Found>>,
    last_lookup: Cell<Option<Instant>>,
    /// Volume 0–100, ou None si aucun téléphone ne joue de son sur le PC.
    pub level: Cell<Option<i32>>,
    pub muted: Cell<bool>,
    silence: Cell<bool>,
    poll: slint::Timer,
}

impl Volume {
    pub fn new() -> Volume {
        Volume {
            enumerator: crate::audio::enumerator().ok(),
            found: RefCell::new(None),
            last_lookup: Cell::new(None),
            level: Cell::new(None),
            muted: Cell::new(false),
            silence: Cell::new(false),
            poll: slint::Timer::default(),
        }
    }

    pub fn start(&self) {
        self.poll.start(slint::TimerMode::Repeated, Duration::from_millis(600), || app().volume.refresh());
    }

    fn simple(&self) -> Option<ISimpleAudioVolume> {
        self.session().and_then(|s| s.cast::<ISimpleAudioVolume>().ok())
    }

    pub fn set(&self, level: i32) {
        let Some(v) = self.simple() else { return };
        let level = level.clamp(0, 100);
        let r = (|| -> windows::core::Result<()> {
            unsafe { v.SetMasterVolume(level as f32 / 100.0, std::ptr::null()) }?;
            if level > 0 && unsafe { v.GetMute() }?.as_bool() {
                unsafe { v.SetMute(false, std::ptr::null()) }?;
            }
            Ok(())
        })();
        if r.is_err() {
            self.drop_session();
        }
        self.refresh();
    }

    pub fn step(&self, delta: i32) {
        if let Some(l) = self.level.get() {
            self.set(l + delta);
        }
    }

    pub fn toggle_mute(&self) {
        let Some(v) = self.simple() else { return };
        // Coupé automatiquement (volume à 0) : l'appui garde le son coupé, mais par l'utilisateur cette fois
        if auto_muted() {
            set_auto_muted(false);
        } else {
            let m = unsafe { v.GetMute() }.map(|b| b.as_bool()).unwrap_or(false);
            if unsafe { v.SetMute(!m, std::ptr::null()) }.is_err() {
                self.drop_session();
            }
        }
        self.refresh();
    }

    /// Coupe la session tant que le volume du téléphone est à 0, puis rétablit le son (sauf coupure manuelle).
    pub fn silence(&self, on: bool) {
        if self.silence.replace(on) != on {
            self.refresh();
        }
    }

    /// Son réellement reçu du téléphone : crête 0–1 de la session, ou None s'il n'y a aucune session
    /// active (connexion ouverte mais aucun flux audio).
    pub fn peak(&self) -> Option<f32> {
        let s = self.session()?;
        if !is_active(&s) {
            return None;
        }
        match s.cast::<IAudioMeterInformation>().and_then(|m| unsafe { m.GetPeakValue() }) {
            Ok(p) => Some(p),
            Err(_) => {
                self.drop_session();
                None
            }
        }
    }

    /// Relit le volume (il peut aussi changer depuis le mélangeur de volume de Windows).
    pub fn refresh(&self) {
        let mut level = None;
        let mut muted = false;
        if let Some(v) = self.simple() {
            let r = (|| -> windows::core::Result<()> {
                let mute = unsafe { v.GetMute() }?.as_bool();
                if self.silence.get() && !mute {
                    unsafe { v.SetMute(true, std::ptr::null()) }?;
                    set_auto_muted(true);
                } else if !self.silence.get() && auto_muted() {
                    if mute {
                        unsafe { v.SetMute(false, std::ptr::null()) }?;
                    }
                    set_auto_muted(false);
                }
                level = Some((unsafe { v.GetMasterVolume() }? * 100.0).round() as i32);
                muted = unsafe { v.GetMute() }?.as_bool() && !auto_muted();
                Ok(())
            })();
            if r.is_err() {
                self.drop_session();
                level = None;
                muted = false;
            }
        }
        if level != self.level.get() || muted != self.muted.get() {
            self.level.set(level);
            self.muted.set(muted);
            changed(topic::VOLUME);
        }
    }

    fn session(&self) -> Option<IAudioSessionControl> {
        let Some(target) = app().devices.list().into_iter().find(|d| d.state == DevState::Connected) else {
            self.drop_session();
            return None;
        };
        let since = self.last_lookup.get().map(|t| t.elapsed()).unwrap_or(Duration::MAX);
        {
            let found = self.found.borrow();
            if let Some(f) = found.as_ref().filter(|f| f.for_id == target.id && still_alive(&f.session)) {
                // Une session au repos peut être l'ancienne (la sortie du téléphone a changé) : on revérifie de temps en temps
                if is_active(&f.session) || since < Duration::from_secs(3) {
                    return Some(f.session.clone());
                }
            } else if found.is_none() && since < Duration::from_secs(2) {
                // Recherche limitée : l'énumération des sessions coûte un peu.
                return None;
            }
        }
        self.last_lookup.set(Some(Instant::now()));
        let session = self.find(&target.name);
        *self.found.borrow_mut() = session.clone().map(|s| Found { session: s, for_id: target.id });
        session
    }

    /// Windows garde une session par sortie déjà utilisée (haut-parleurs, casque…) : on prend celle qui joue,
    /// sinon celle de la sortie par défaut, en préférant le nom de l'appareil.
    fn find(&self, device_name: &str) -> Option<IAudioSessionControl> {
        let e = self.enumerator.as_ref()?;
        let output = unsafe { e.GetDefaultAudioEndpoint(eRender, eMultimedia) }.ok().and_then(|d| crate::audio::id(&d));
        let wanted = device_name.to_lowercase();
        let mut best: Option<(i32, IAudioSessionControl)> = None;
        for dev in crate::audio::active(e, eRender) {
            let dev_id = crate::audio::id(&dev);
            let Ok(mgr) = (unsafe { dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }) else { continue };
            let Ok(list) = (unsafe { mgr.GetSessionEnumerator() }) else { continue };
            for i in 0..unsafe { list.GetCount() }.unwrap_or(0) {
                let Ok(s) = (unsafe { list.GetSession(i) }) else { continue };
                let name = unsafe { s.GetDisplayName() }.map(crate::audio::take).unwrap_or_default().to_lowercase();
                if !name.contains("a2dp") {
                    continue;
                }
                let score = if is_active(&s) { 4 } else { 0 } + if dev_id.is_some() && dev_id == output { 2 } else { 0 } + i32::from(name.contains(&wanted));
                if best.as_ref().map(|(b, _)| score > *b).unwrap_or(true) {
                    best = Some((score, s));
                }
            }
        }
        best.map(|(_, s)| s)
    }

    fn drop_session(&self) {
        *self.found.borrow_mut() = None;
    }

    pub fn shutdown(&self) {
        self.poll.stop();
        self.drop_session();
    }
}

fn still_alive(s: &IAudioSessionControl) -> bool {
    unsafe { s.GetState() }.map(|st| st != AudioSessionStateExpired).unwrap_or(false)
}

fn is_active(s: &IAudioSessionControl) -> bool {
    unsafe { s.GetState() }.map(|st| st == AudioSessionStateActive).unwrap_or(false)
}

/// La coupure vient de nous (volume du téléphone à 0), pas de l'utilisateur. Mémorisé dans les réglages :
/// Windows garde la session coupée d'un lancement à l'autre, et sans ça un Ondes relancé la prendrait pour
/// une coupure manuelle et ne rendrait jamais le son.
fn auto_muted() -> bool {
    app().settings.borrow().phone_auto_muted
}

fn set_auto_muted(v: bool) {
    let a = app();
    let mut s = a.settings.borrow_mut();
    if s.phone_auto_muted != v {
        s.phone_auto_muted = v;
        s.save();
    }
}
