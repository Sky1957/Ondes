//! Thème du bureau : clair / sombre et couleur d'accent, par le portail commun à GNOME, KDE et aux autres.

use crate::app::app;
use crate::rt::on_ui;
use futures_util::StreamExt;
use std::cell::Cell;
use zbus::zvariant::{OwnedValue, Structure, Value};
use zbus::{Connection, MatchRule, MessageStream};

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub taskbar_dark: bool,
    pub accent: (u8, u8, u8),
}

thread_local! {
    static CURRENT: Cell<Theme> = Cell::new(theme(None, None));
}

pub fn get() -> Theme {
    CURRENT.with(|c| c.get())
}

pub fn warning() -> (u8, u8, u8) {
    if get().dark { (252, 225, 0) } else { (157, 93, 0) }
}

/// `scheme` : 1 = sombre, 2 = clair, 0 = sans préférence (clair) ; None = pas de portail (sombre).
fn theme(scheme: Option<u32>, accent: Option<(f64, f64, f64)>) -> Theme {
    let dark = matches!(scheme, None | Some(1));
    // Teinte éclaircie en sombre, foncée en clair : le texte posé dessus reste lisible
    let shade = |v: f64| (if dark { v + (1.0 - v) * 0.35 } else { v * 0.8 } * 255.0).round() as u8;
    let accent = accent
        .filter(|(r, g, b)| [r, g, b].iter().all(|v| (0.0..=1.0).contains(*v))) // hors bornes = pas d'accent choisi
        .map(|(r, g, b)| (shade(r), shade(g), shade(b)))
        .unwrap_or(if dark { (96, 205, 255) } else { (0, 95, 184) });
    // La barre de GNOME est sombre même en thème clair
    let gnome = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_lowercase().contains("gnome"));
    Theme { dark, taskbar_dark: dark || gnome, accent }
}

/// Lit le thème, puis suit ses changements.
pub fn watch() {
    tokio::spawn(async {
        let _ = follow().await; // pas de portail : on garde le thème sombre
    });
}

async fn follow() -> zbus::Result<()> {
    let c = Connection::session().await?;
    let rule = MatchRule::builder().msg_type(zbus::message::Type::Signal).interface("org.freedesktop.portal.Settings")?.member("SettingChanged")?.build();
    let mut changes = MessageStream::for_match_rule(rule, &c, None).await?;
    loop {
        let scheme = read(&c, "color-scheme").await.and_then(|v| v.downcast_ref::<u32>().ok());
        let accent = read(&c, "accent-color").await.and_then(|v| <(f64, f64, f64)>::try_from(v.downcast_ref::<Structure>().ok()?.try_clone().ok()?).ok());
        let t = theme(scheme, accent);
        on_ui(move || {
            if CURRENT.with(|c| c.replace(t)) != t {
                app().tray.update();
                app().ui.apply_theme();
            }
        });
        if changes.next().await.is_none() {
            return Ok(());
        }
    }
}

async fn read(c: &Connection, key: &str) -> Option<OwnedValue> {
    let m = c
        .call_method(Some("org.freedesktop.portal.Desktop"), "/org/freedesktop/portal/desktop", Some("org.freedesktop.portal.Settings"), "Read", &("org.freedesktop.appearance", key))
        .await
        .ok()?;
    let v: OwnedValue = m.body().deserialize().ok()?;
    // « Read » emballe la valeur une fois de trop
    match &*v {
        Value::Value(inner) => inner.try_to_owned().ok(),
        _ => Some(v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_desktop() {
        assert!(theme(Some(1), None).dark && theme(None, None).dark && !theme(Some(0), None).dark);
        assert_eq!(theme(Some(2), Some((-1.0, 0.0, 0.0))).accent, (0, 95, 184));
        assert_eq!(theme(Some(2), Some((1.0, 0.5, 0.0))).accent, (204, 102, 0));
    }
}
