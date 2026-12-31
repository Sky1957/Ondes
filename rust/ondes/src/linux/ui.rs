//! Fenêtre du panneau sous Linux : une fenêtre ordinaire. Wayland interdit aux applications de se placer
//! elles-mêmes près de la barre ; c'est le bureau qui la pose. La fermer laisse Ondes dans la barre.

use super::{FlyoutWindow, Theme, Ui};
use crate::app::app;
use crate::rt::later;
use slint::ComponentHandle;
use slint::winit_030::WinitWindowAccessor;
use std::time::Duration;

pub const NATIVE_WINDOW: bool = true;

pub struct State {
    progress: slint::Timer,
}

impl State {
    pub fn new(flyout: &FlyoutWindow) -> State {
        flyout.window().on_close_requested(|| {
            later(|| app().ui.hide_flyout(true));
            slint::CloseRequestResponse::KeepWindowShown
        });
        State { progress: slint::Timer::default() }
    }
}

pub fn icon_font() -> &'static str {
    "Ondes Icons"
}

pub fn acrylic() -> bool {
    false
}

impl Ui {
    pub(super) fn apply_window_theme(&self, _set: impl Fn(Theme)) {}

    pub(super) fn reposition(&self) {}

    pub fn toggle_flyout(&self) {
        if self.visible.get() { self.hide_flyout(true) } else { self.show_flyout() }
    }

    pub fn show_flyout(&self) {
        if !self.visible.replace(true) {
            self.fill();
            if let Err(e) = self.flyout.show() {
                crate::log::write("app", &format!("fenêtre impossible à afficher ({e})"));
                return self.visible.set(false);
            }
            self.os.progress.start(slint::TimerMode::Repeated, Duration::from_millis(500), || {
                let m = app().media.info();
                if m.available {
                    app().ui.fill_progress(&m);
                }
            });
        }
        self.flyout.window().with_winit_window(|w| w.focus_window());
    }

    pub fn hide_flyout(&self, _animate: bool) {
        if self.visible.replace(false) {
            self.os.progress.stop();
            let _ = self.flyout.hide();
            self.flyout.set_about(false);
        }
    }

    pub fn hide_all(&self) {
        self.hide_flyout(false);
    }
}
