//! Contenu du panneau et du menu. La fenêtre elle-même dépend du système : ui_win.rs (posée comme les
//! paramètres rapides de Windows 11) ou linux/ui.rs (fenêtre ordinaire).

use crate::app::app;
use crate::devices::DevState;
use crate::rt::later;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

#[cfg_attr(windows, path = "ui_win.rs")]
#[cfg_attr(target_os = "linux", path = "linux/ui.rs")]
mod os;

slint::include_modules!();

pub type Action = Box<dyn Fn()>;

pub struct Ui {
    flyout: FlyoutWindow,
    follow: slint::Timer,
    visible: Cell<bool>,
    art_id: RefCell<Option<String>>,
    /// Fenêtre et menu propres au système.
    os: os::State,
}

fn rgb((r, g, b): (u8, u8, u8)) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}

impl Ui {
    pub fn new() -> Ui {
        let flyout = FlyoutWindow::new().expect("panneau");

        flyout.on_tile_main(|id| app().devices.toggle(&id));
        flyout.on_tile_auto(|id| {
            let a = app();
            a.devices.set_auto(&id, !a.devices.is_auto(&id));
        });
        flyout.on_add_device(|| {
            app().ui.hide_flyout(true);
            crate::os::open_bluetooth_settings();
        });
        flyout.on_play(|| app().media.send(crate::media::Command::TogglePlayPause));
        flyout.on_prev(|| app().media.send(crate::media::Command::Previous));
        flyout.on_next(|| app().media.send(crate::media::Command::Next));
        flyout.on_shuffle(|| app().media.send(crate::media::Command::AdvanceShuffleMode));
        flyout.on_repeat(|| app().media.send(crate::media::Command::AdvanceRepeatMode));
        flyout.on_open_page(|| {
            app().ui.hide_flyout(true);
            crate::rt::spawn(async {
                if let Some(p) = app().artwork.resolve_page().await.filter(|p| crate::search::is_allowed_page_url(p)) {
                    crate::browser::open(&p);
                }
            });
        });
        flyout.on_siri_down(|| app().remote.siri_down());
        flyout.on_siri_up(|| app().remote.siri_up());
        flyout.on_mute(|| app().volume.toggle_mute());
        flyout.on_volume_changed(|v| {
            let a = app();
            // Vrai volume de l'iPhone quand AMS est disponible, sinon volume du flux sur le PC
            if use_phone_volume() { a.media.set_volume(v as i32) } else { a.volume.set(v as i32) }
        });
        flyout.on_toggle_startup(|| app().toggle_start_with_windows());
        flyout.on_toggle_notify(|| app().toggle_notifications());
        flyout.on_settings(|| {
            app().ui.hide_flyout(true);
            crate::os::open_bluetooth_settings();
        });
        flyout.set_version(env!("CARGO_PKG_VERSION").into());
        flyout.on_about_toggled(|| app().ui.refresh()); // la hauteur change
        flyout.on_open_repository(|| {
            app().ui.hide_flyout(true);
            crate::browser::open(env!("CARGO_PKG_REPOSITORY"));
        });
        flyout.on_report_bug(|| {
            app().ui.hide_flyout(true);
            crate::browser::open(concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new/choose"));
        });
        flyout.on_quit(|| later(|| app().quit()));
        flyout.on_escape(|| app().ui.hide_flyout(true));
        let os = os::State::new(&flyout);
        let ui = Ui {
            flyout,
            follow: slint::Timer::default(),
            visible: Cell::new(false),
            art_id: RefCell::new(None),
            os,
        };
        ui.apply_theme();
        ui
    }

    pub fn apply_theme(&self) {
        let t = crate::theme::get();
        let set = |g: Theme| {
            g.set_dark(t.dark);
            g.set_acrylic(os::acrylic());
            g.set_native_window(os::NATIVE_WINDOW);
            g.set_accent(rgb(t.accent));
            g.set_warning(rgb(crate::theme::warning()));
            g.set_icon_font(os::icon_font().into());
        };
        set(self.flyout.global::<Theme>());
        self.apply_window_theme(set);
        *self.art_id.borrow_mut() = None; // la teinte de la carte dépend du thème
        self.refresh();
    }

    pub fn show_about(&self) {
        self.flyout.set_about(true); // avant l'affichage : la fenêtre s'ouvre à la bonne hauteur
        self.show_flyout();
    }

    // ---------- Contenu ----------

    /// Met le panneau à jour (seulement s'il est affiché : il est rempli à l'ouverture).
    pub fn refresh(&self) {
        if !self.visible.get() {
            return;
        }
        self.fill();
        // Hauteur modifiée (appareil ajouté…) : le panneau reste collé à la barre des tâches
        self.follow.start(slint::TimerMode::SingleShot, Duration::from_millis(30), || app().ui.reposition());
    }

    fn fill(&self) {
        let a = app();
        let f = &self.flyout;
        let devices = a.devices.list();
        let m = a.media.info();
        let settings = a.settings.borrow();

        // Carte « lecture en cours » de l'iPhone
        f.set_media_visible(m.available);
        if m.available {
            let dev = m.device_name.clone().unwrap_or_default();
            f.set_media_app(match m.app.as_deref().filter(|s| !s.is_empty()) {
                None => if dev.is_empty() { "Téléphone".into() } else { dev.into() },
                Some(app_name) => format!("{app_name} · {dev}").into(),
            });
            f.set_media_title(m.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| if m.basic && m.playing { "Lecture en cours".into() } else { "Aucune lecture".into() }).into());
            f.set_media_artist(m.artist.clone().unwrap_or_default().into());
            f.set_playing(m.playing);
            f.set_shuffle_mode(m.shuffle.map(i32::from).unwrap_or(-1));
            f.set_repeat_mode(m.repeat.map(i32::from).unwrap_or(-1));
            self.fill_progress(&m);
            f.set_siri_visible(a.remote.available());
            f.set_siri_active(a.remote.siri_active());
            match m.battery {
                Some(b) => {
                    f.set_battery_text(format!("{b} %").into());
                    // Glyphes batterie Segoe Fluent : E850 (vide) … E859, E83F (pleine)
                    let g = if b >= 95 { '\u{E83F}' } else { char::from_u32(0xE850 + (b / 10).clamp(0, 9) as u32).unwrap_or(' ') };
                    f.set_battery_glyph(g.to_string().into());
                    f.set_battery_low(b <= 20);
                }
                None => f.set_battery_text("".into()),
            }
        }

        // Pochette et teinte de la carte
        let art = a.artwork.s.borrow();
        let rendered = art.rendered.clone().filter(|_| settings.online_artwork);
        f.set_has_art(rendered.is_some());
        if art.id != *self.art_id.borrow() || rendered.is_none() {
            *self.art_id.borrow_mut() = art.id.clone();
            match &rendered {
                Some(r) => {
                    let (w, h, px) = &r.panel;
                    f.set_art(slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(px, *w, *h)));
                    match r.accent {
                        Some(acc) => {
                            let (ta, tb, border) = tint(acc, crate::theme::get().dark);
                            f.set_tinted(true);
                            f.set_tint_a(ta);
                            f.set_tint_b(tb);
                            f.set_tint_border(border);
                        }
                        None => f.set_tinted(false),
                    }
                }
                None => {
                    f.set_art(slint::Image::default());
                    f.set_tinted(false);
                }
            }
        }
        drop(art);

        // Tuiles
        let mut tiles: Vec<TileData> = devices
            .iter()
            .map(|d| TileData {
                id: d.id.clone().into(),
                name: d.name.clone().into(),
                add: false,
                on: matches!(d.state, DevState::Connected | DevState::Connecting),
                connecting: d.state == DevState::Connecting,
                auto: a.devices.is_auto(&d.id),
            })
            .collect();
        if devices.len() < 3 {
            tiles.push(TileData { name: "Ajouter un appareil".into(), add: true, ..Default::default() });
        }
        set_model(&f.get_tiles(), tiles, |m| f.set_tiles(m));

        // Section d'état
        let line = |glyph: &str, title: &str, text: &str, warn: bool| StatusData { glyph: glyph.into(), title: title.into(), text: text.into(), warn };
        let mut statuses = Vec::new();
        if devices.is_empty() {
            statuses.push(match a.devices.problem() {
                Some(p) => line("\u{E7BA}", "Bluetooth indisponible", &p, true),
                None => line("\u{E702}", "Aucun appareil appairé", "Appairez votre téléphone dans les paramètres Bluetooth, puis revenez ici.", false),
            });
        }
        for d in devices.iter().filter(|d| d.state != DevState::Disconnected) {
            statuses.push(match d.state {
                DevState::Connected => line("\u{E8D6}", &d.name, "Connecté · le son sort sur ce PC", false),
                DevState::Connecting => line("\u{E895}", &d.name, "Connexion…", false),
                _ => line("\u{E7BA}", &d.name, d.last_error.as_deref().unwrap_or("Erreur"), true),
            });
        }
        if let Some(hint) = a.media.hint() {
            statuses.push(line("\u{E8EA}", "Commandes de musique", hint, false));
        }
        if !devices.is_empty() && statuses.is_empty() {
            statuses.push(line("\u{E8D6}", "Aucun appareil connecté", "Cliquez sur la tuile du téléphone pour recevoir son son.", false));
        }
        set_model(&f.get_statuses(), statuses, |m| f.set_statuses(m));

        // Volume du son du téléphone (iPhone via AMS si disponible, sinon flux sur le PC)
        let shown = if use_phone_volume() { m.volume } else { a.volume.level.get() };
        f.set_volume_visible(shown.is_some());
        if let Some(level) = shown {
            if !f.get_volume_dragging() {
                f.set_volume(level as f32);
            }
            let muted = a.volume.muted.get();
            // Mêmes glyphes que le volume des paramètres rapides
            let g = if muted || level == 0 { "\u{E74F}" } else if level < 34 { "\u{E993}" } else if level < 67 { "\u{E994}" } else { "\u{E995}" };
            f.set_mute_glyph(g.into());
        }

        f.set_startup(crate::settings::start_with_windows());
        f.set_notify(settings.notifications);
    }

    fn fill_progress(&self, m: &crate::media::MediaInfo) {
        let duration = m.duration.filter(|d| *d > 0.0).unwrap_or(0.0);
        self.flyout.set_progress((m.elapsed / duration.max(1.0)).clamp(0.0, 1.0) as f32);
        self.flyout.set_elapsed_text(crate::discord::clock(m.elapsed).into());
        self.flyout.set_duration_text(if duration > 0.0 { crate::discord::clock(duration).into() } else { "".into() });
    }

}

fn use_phone_volume() -> bool {
    let a = app();
    a.media.available() && a.media.info().volume.is_some()
}

/// Remplace le contenu d'un modèle (le même VecModel est réutilisé pour garder l'état des éléments).
fn set_model<T: Clone + 'static>(current: &ModelRc<T>, items: Vec<T>, set: impl FnOnce(ModelRc<T>)) {
    match current.as_any().downcast_ref::<VecModel<T>>() {
        Some(v) => v.set_vec(items),
        None => set(ModelRc::new(Rc::new(VecModel::from(items)))),
    }
}

/// Thème dynamique : la carte prend la couleur dominante de la pochette (léger voile et bordure).
fn tint((r, g, b): (u8, u8, u8), dark: bool) -> (slint::Color, slint::Color, slint::Color) {
    let (ta, tr, tg, tb) = if dark { (15u8, 255u8, 255u8, 255u8) } else { (180, 255, 255, 255) };
    let mix = |k: f32| {
        let c = |t: u8, a: u8| (t as f32 + (a as f32 - t as f32) * k) as u8;
        slint::Color::from_argb_u8(ta.max(90), c(tr, r), c(tg, g), c(tb, b))
    };
    (mix(0.30), mix(0.08), slint::Color::from_argb_u8(0xB0, r, g, b))
}

pub fn menu_entries() -> (Vec<MenuData>, Vec<Option<Action>>) {
    let a = app();
    let mut items: Vec<(MenuData, Option<Action>)> = Vec::new();
    fn item(items: &mut Vec<(MenuData, Option<Action>)>, text: &str, checked: bool, action: Option<Action>) {
        items.push((MenuData { text: text.into(), checked, enabled: action.is_some(), separator: false }, action));
    }
    let separator = |items: &mut Vec<(MenuData, Option<Action>)>| items.push((MenuData { separator: true, ..Default::default() }, None));
    let devices = a.devices.list();
    if devices.is_empty() {
        item(&mut items, "Aucun appareil appairé", false, None);
    }
    for d in devices {
        let text = if d.state == DevState::Connecting { format!("{} (connexion…)", d.name) } else { d.name.clone() };
        let id = d.id.clone();
        item(&mut items, &text, d.state == DevState::Connected, Some(Box::new(move || app().devices.toggle(&id))));
    }
    separator(&mut items);
    item(&mut items, "Ouvrir le panneau", false, Some(Box::new(|| app().ui.show_flyout())));
    item(&mut items, "Paramètres Bluetooth", false, Some(Box::new(|| crate::os::open_bluetooth_settings())));
    item(&mut items, crate::settings::START_LABEL, crate::settings::start_with_windows(), Some(Box::new(|| app().toggle_start_with_windows())));
    let s = a.settings.borrow();
    item(&mut items, "Pochettes en ligne (Apple, Deezer)", s.online_artwork, Some(Box::new(|| app().toggle_online_artwork())));
    separator(&mut items);
    if crate::discord::is_valid_client_id(s.discord_client_id.as_deref()) {
        let state = a.discord.state(a.discord_enabled());
        item(&mut items, &format!("Statut Discord (musique) · {state}"), s.discord_presence, Some(Box::new(|| app().toggle_discord())));
    }
    drop(s);
    item(&mut items, "À propos", false, Some(Box::new(|| app().ui.show_about())));
    item(&mut items, "Quitter", false, Some(Box::new(|| app().quit())));
    items.into_iter().unzip()
}
