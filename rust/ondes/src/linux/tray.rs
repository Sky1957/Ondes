//! Icône de la barre du bureau (StatusNotifierItem : KDE, XFCE, Cinnamon, MATE… et GNOME avec l'extension
//! AppIndicator) et notifications. Sans icône possible, relancer Ondes affiche sa fenêtre.

use crate::app::app;
use crate::icon::{State, draw, look};
use crate::rt::{on_ui, spawn};
use crate::ui::{Action, menu_entries};
use ksni::TrayMethods;
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use zbus::zvariant::Value;

#[derive(Clone, PartialEq)]
struct Line {
    text: String,
    checked: bool,
    enabled: bool,
    separator: bool,
}

#[derive(Clone, PartialEq)]
struct Look {
    state: State,
    dark: bool,
    tip: String,
    menu: Vec<Line>,
}

impl ksni::Tray for Look {
    fn id(&self) -> String {
        "ondes".into()
    }
    fn title(&self) -> String {
        "Ondes".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [22u32, 32, 48]
            .into_iter()
            .filter_map(|size| {
                let mut data = draw(size, self.state, self.dark)?;
                data.chunks_exact_mut(4).for_each(|p| p.rotate_right(1)); // RGBA → ARGB
                Some(ksni::Icon { width: size as i32, height: size as i32, data })
            })
            .collect()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: self.tip.clone(), ..Default::default() }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        on_ui(|| app().ui.toggle_flyout());
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.menu
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let label = l.text.replace('_', "__"); // « _ » seul soulignerait la lettre suivante
                let run = Box::new(move |_: &mut Self| on_ui(move || app().tray.run(i)));
                if l.separator {
                    MenuItem::Separator
                } else if l.checked {
                    CheckmarkItem { label, enabled: l.enabled, checked: true, activate: run, ..Default::default() }.into()
                } else {
                    StandardItem { label, enabled: l.enabled, activate: run, ..Default::default() }.into()
                }
            })
            .collect()
    }
}

#[derive(Default)]
pub struct Tray {
    handle: RefCell<Option<ksni::Handle<Look>>>,
    starting: Cell<bool>,
    shown: RefCell<Option<Look>>,
    actions: RefCell<Vec<Option<Action>>>,
}

impl Tray {
    pub fn new() -> Tray {
        Tray::default()
    }

    /// Icône, infobulle et menu d'après l'état des appareils (ajoute l'icône si besoin).
    pub fn update(&self) {
        let (state, tip) = look();
        let (entries, actions) = menu_entries();
        let menu = entries.into_iter().map(|e| Line { text: e.text.into(), checked: e.checked, enabled: e.enabled, separator: e.separator }).collect();
        *self.actions.borrow_mut() = actions;
        let now = Look { state, dark: crate::theme::get().taskbar_dark, tip, menu };
        if self.shown.replace(Some(now.clone())).as_ref() == Some(&now) {
            return;
        }
        if let Some(h) = self.handle.borrow().clone() {
            spawn(async move {
                h.update(move |t| *t = now).await;
            });
        } else if !self.starting.replace(true) {
            spawn(async move {
                // Pas encore de barre (ouverture de session) : l'icône viendra avec elle
                match now.assume_sni_available(true).spawn().await {
                    Ok(h) => {
                        *app().tray.handle.borrow_mut() = Some(h);
                        *app().tray.shown.borrow_mut() = None; // l'état a pu changer pendant l'ajout
                        app().tray.update();
                    }
                    Err(e) => crate::log::write("app", &format!("icône de la barre indisponible ({e})")),
                }
            });
        }
    }

    fn run(&self, i: usize) {
        let action = self.actions.borrow_mut().get_mut(i).and_then(|a| a.take());
        if let Some(f) = action {
            f();
            *self.shown.borrow_mut() = None; // l'action a été prise : le menu en redonne une
            self.update();
        }
    }

    pub fn balloon(&self, title: &str, message: &str, warning: bool) {
        let (title, message) = (title.to_string(), message.replace('&', "&amp;").replace('<', "&lt;"));
        tokio::spawn(async move {
            let hints = HashMap::from([("urgency", Value::from(1u8)), ("desktop-entry", Value::from("ondes"))]);
            let icon = if warning { "dialog-warning" } else { "ondes" };
            let args = ("Ondes", 0u32, icon, title, message, Vec::<String>::new(), hints, -1i32);
            let sent: zbus::Result<()> = async {
                let c = zbus::Connection::session().await?;
                c.call_method(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications", Some("org.freedesktop.Notifications"), "Notify", &args).await?;
                Ok(())
            }
            .await;
            if let Err(e) = sent {
                crate::log::write("app", &format!("notification impossible ({e})"));
            }
        });
    }

    /// L'icône disparaît avec le processus.
    pub fn remove(&self) {}
}
