//! L'application : tous les services, câblés entre eux sur le fil d'interface.

use crate::artwork::Artwork;
use crate::control::Control;
use crate::devices::Devices;
use crate::discord::{Discord, Snapshot, is_valid_client_id};
use crate::media::Media;
use crate::remote::Remote;
use crate::rt::topic;
use crate::settings::{self, Settings};
use crate::volume::Volume;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub struct App {
    pub settings: RefCell<Settings>,
    pub devices: Devices,
    pub volume: Volume,
    pub media: Media,
    pub artwork: Artwork,
    pub remote: Remote,
    pub discord: Discord,
    pub control: Control,
    pub ui: crate::ui::Ui,
    pub tray: crate::tray::Tray,
    #[cfg(windows)]
    pub watch: crate::watch::Watch,
    reload: slint::Timer,
    reload_tries: Cell<u32>,
    announced_call: RefCell<Option<String>>,
    battery_warned: Cell<bool>,
    quitting: Cell<bool>,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// L'application (fil d'interface uniquement).
pub fn app() -> Rc<App> {
    APP.with(|a| a.borrow().clone()).expect("app non démarrée")
}

/// Changements regroupés (un appel par tour de boucle, voir rt::changed).
pub fn on_changed(t: u32) {
    let Some(a) = APP.with(|a| a.borrow().clone()) else { return };
    if a.quitting.get() {
        return;
    }
    if t & topic::MEDIA != 0 {
        let m = a.media.info();
        // Volume de l'iPhone à 0 : Windows joue quand même un filet de son, on coupe donc aussi la session sur le PC
        a.volume.silence(m.available && m.volume == Some(0));
        a.artwork.on_media_changed();
        a.announce_call(&m);
        let (warned, fire) = battery_alert(a.battery_warned.get(), m.battery);
        a.battery_warned.set(warned);
        if fire {
            a.notify("Batterie faible", &format!("{} : {} %", m.device_name.as_deref().unwrap_or("iPhone"), m.battery.unwrap_or(0)), true);
        }
    }
    if t & topic::DEVICES != 0 {
        a.media.ensure(); // l'iPhone vient d'être trouvé : sans attendre la minuterie de 5 s
    }
    if t & (topic::DEVICES | topic::MEDIA | topic::SETTINGS) != 0 {
        a.tray.update();
        #[cfg(windows)]
        a.remote.set_allowed(a.media.remote_target());
    }
    if t & (topic::MEDIA | topic::ARTWORK | topic::SETTINGS) != 0 {
        a.push_discord();
    }
    a.ui.refresh();
    a.control.broadcast();
}

pub fn start(start_hidden: bool) {
    let settings = Settings::load();
    crate::log::write(
        "app",
        &format!(
            "Ondes {} démarré{} ; réglages {}",
            env!("CARGO_PKG_VERSION"),
            if start_hidden { " avec la session" } else { "" },
            if settings.loaded { "lus" } else { "illisibles pour l'instant" }
        ),
    );
    let a = Rc::new(App {
        settings: RefCell::new(settings),
        devices: Devices::new(),
        volume: Volume::new(),
        media: Media::new(),
        artwork: Artwork::new(),
        remote: Remote::new(),
        discord: Discord::start(),
        control: Control::new(),
        ui: crate::ui::Ui::new(),
        tray: crate::tray::Tray::new(),
        #[cfg(windows)]
        watch: crate::watch::Watch::new(),
        reload: slint::Timer::default(),
        reload_tries: Cell::new(0),
        announced_call: RefCell::new(None),
        battery_warned: Cell::new(false),
        quitting: Cell::new(false),
    });
    APP.with(|s| *s.borrow_mut() = Some(a.clone()));

    a.tray.update();
    a.devices.start();
    a.volume.start();
    a.media.start();
    a.artwork.start();
    // Canal local pour les télécommandes (addon Stream Deck…)
    a.control.start();
    #[cfg(windows)]
    crate::control::publish_exe_path();
    a.push_discord();

    #[cfg(windows)]
    a.watch.start();
    // « Lancer avec Windows » : garde le chemin à jour si l'exe a été renommé ou déplacé
    if settings::start_with_windows() {
        settings::set_start_with_windows(true);
    }

    // Réglages illisibles au démarrage (début de session Windows…) : on les relit dès que possible,
    // puis on rattrape ce qui en dépend (connexion automatique, statut Discord, pochettes)
    if !a.settings.borrow().loaded {
        a.reload.start(slint::TimerMode::Repeated, Duration::from_secs(3), || {
            let a = app();
            let ok = a.settings.borrow_mut().try_reload();
            if ok {
                a.reload.stop();
                a.devices.retry_auto_connect();
                a.discord.refresh();
                a.artwork.refresh();
                crate::rt::changed(topic::SETTINGS);
            } else {
                a.reload_tries.set(a.reload_tries.get() + 1);
                if a.reload_tries.get() >= 200 {
                    a.reload.stop(); // 10 minutes : on abandonne
                }
            }
        });
    }

    if !start_hidden {
        // Premier lancement manuel : on montre le panneau pour signaler où vit l'app.
        slint::Timer::single_shot(Duration::from_millis(500), || app().ui.show_flyout());
    }
}

impl App {
    // ---------- Liens entre services ----------

    #[cfg(windows)]
    pub fn on_connecting(&self) {
        self.media.resume();
        self.remote.resume();
    }

    /// Déconnecter le téléphone dans Ondes le déconnecte vraiment du PC (son, musique, batterie, Siri, appels).
    #[cfg(windows)]
    pub fn on_user_disconnected(&self) {
        self.media.suspend();
        self.remote.pause();
    }

    pub fn notify(&self, title: &str, message: &str, error: bool) {
        if self.settings.borrow().notifications {
            self.tray.balloon(title, message, error);
        }
    }

    pub fn toggle_panel(&self) {
        self.ui.toggle_flyout();
    }

    /// Appel entrant : une notification par appel, dès que le nom de l'appelant est connu.
    fn announce_call(&self, m: &crate::media::MediaInfo) {
        let mut announced = self.announced_call.borrow_mut();
        if !m.ringing {
            *announced = None;
            return;
        }
        if m.caller.is_none() && m.caller_pending {
            return; // le nom arrive : une seule notification, avec lui
        }
        let who = m.caller.clone().unwrap_or_else(|| "Numéro inconnu".into());
        if announced.as_ref() == Some(&who) || (m.caller.is_none() && announced.is_some()) {
            return;
        }
        *announced = Some(who.clone());
        if self.settings.borrow().notifications {
            self.tray.balloon("Appel entrant", &who, false);
        }
    }

    /// Application Discord utilisée : celle de l'app de musique si configurée, sinon celle des réglages.
    fn discord_client_id(&self) -> Option<String> {
        let s = self.settings.borrow();
        let app_name = self.media.info().app;
        if let Some(id) = app_name.as_deref().and_then(|a| s.discord_app_for(a)).filter(|id| is_valid_client_id(Some(id))) {
            return Some(id.clone());
        }
        if is_valid_client_id(s.discord_client_id.as_deref()) { s.discord_client_id.clone() } else { Some(crate::settings::DEFAULT_DISCORD_CLIENT_ID.into()) }
    }

    pub fn discord_enabled(&self) -> bool {
        self.settings.borrow().discord_presence && is_valid_client_id(self.discord_client_id().as_deref())
    }

    fn push_discord(&self) {
        let m = self.media.info();
        let art = self.artwork.s.borrow();
        self.discord.push(Snapshot {
            presence: self.settings.borrow().discord_presence,
            client_id: self.discord_client_id(),
            available: m.available,
            playing: m.playing,
            title: m.title,
            artist: m.artist,
            album: m.album,
            app: m.app,
            elapsed: m.elapsed,
            rate: m.rate,
            at: Some(Instant::now()),
            duration: m.duration,
            image_url: art.image_url.clone().filter(|_| !self.artwork.pending()), // sinon celle du morceau précédent
            apple_url: art.apple_url.clone().filter(|_| !self.artwork.link_pending()),
            art_pending: self.artwork.pending() || self.artwork.link_pending(),
            refresh: 0,
        });
    }

    // ---------- Menu ----------

    pub fn toggle_start_with_windows(&self) {
        settings::set_start_with_windows(!settings::start_with_windows());
        crate::rt::changed(topic::SETTINGS);
    }

    pub fn toggle_notifications(&self) {
        let mut s = self.settings.borrow_mut();
        s.notifications = !s.notifications;
        s.save();
        drop(s);
        crate::rt::changed(topic::SETTINGS);
    }

    pub fn toggle_online_artwork(&self) {
        let mut s = self.settings.borrow_mut();
        s.online_artwork = !s.online_artwork;
        s.save();
        drop(s);
        self.artwork.refresh();
        crate::rt::changed(topic::SETTINGS);
    }

    pub fn toggle_discord(&self) {
        let mut s = self.settings.borrow_mut();
        s.discord_presence = !s.discord_presence;
        s.save();
        drop(s);
        self.discord.refresh();
        crate::rt::changed(topic::SETTINGS);
    }

    pub fn quit(&self) {
        if self.quitting.replace(true) {
            return;
        }
        // Une fermeture Bluetooth qui ne revient pas ne doit pas empêcher de quitter
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(3));
            crate::os::exit_now();
        });
        self.ui.hide_all();
        #[cfg(windows)]
        self.watch.stop();
        self.reload.stop();
        self.tray.remove();
        self.volume.shutdown();
        self.media.shutdown();
        self.artwork.shutdown();
        self.remote.shutdown();
        self.devices.shutdown();
        let _ = slint::quit_event_loop();
    }
}

pub const LOW_BATTERY: i32 = 20;

/// Batterie faible : (déjà prévenu, prévenir maintenant). Une alerte au passage sous 20 %,
/// réarmée au-dessus de 25 % (pas d'alerte en boucle autour de 20 %) ; téléphone absent : rien ne change.
fn battery_alert(warned: bool, level: Option<i32>) -> (bool, bool) {
    match level {
        Some(l) if l <= LOW_BATTERY => (true, !warned),
        Some(l) if l > LOW_BATTERY + 5 => (false, false),
        _ => (warned, false),
    }
}

#[cfg(test)]
mod battery_tests {
    use super::battery_alert;

    #[test]
    fn low_battery_alerts_once() {
        assert_eq!(battery_alert(false, Some(50)), (false, false));
        assert_eq!(battery_alert(false, Some(20)), (true, true));
        assert_eq!(battery_alert(true, Some(19)), (true, false));
        assert_eq!(battery_alert(true, None), (true, false));
        assert_eq!(battery_alert(true, Some(23)), (true, false));
        assert_eq!(battery_alert(true, Some(26)), (false, false));
    }
}
