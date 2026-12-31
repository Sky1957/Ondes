//! Thème de Windows 11 : clair / sombre (applis et barre des tâches) et couleur d'accent.

use std::cell::Cell;
use windows::UI::ViewManagement::{UIColorType, UISettings};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub taskbar_dark: bool,
    pub accent: (u8, u8, u8),
}

thread_local! {
    static CURRENT: Cell<Theme> = Cell::new(load());
}

pub fn get() -> Theme {
    CURRENT.with(|c| c.get())
}

/// Relit le thème ; vrai s'il a changé.
pub fn reload() -> bool {
    let t = load();
    CURRENT.with(|c| {
        let old = c.get();
        c.set(t);
        old.dark != t.dark || old.taskbar_dark != t.taskbar_dark || old.accent != t.accent
    })
}

pub fn warning() -> (u8, u8, u8) {
    if get().dark { (252, 225, 0) } else { (157, 93, 0) }
}

fn load() -> Theme {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let get = |name: &str| key.as_ref().ok().and_then(|k| k.get_value::<u32, _>(name).ok());
    let dark = get("AppsUseLightTheme") == Some(0);
    let taskbar_dark = get("SystemUsesLightTheme") != Some(1);
    // Windows 11 utilise une teinte plus claire de l'accent en sombre, plus foncée en clair.
    let accent = UISettings::new()
        .and_then(|ui| ui.GetColorValue(if dark { UIColorType::AccentLight2 } else { UIColorType::AccentDark1 }))
        .map(|c| (c.R, c.G, c.B))
        .unwrap_or(if dark { (96, 205, 255) } else { (0, 95, 184) });
    Theme { dark, taskbar_dark, accent }
}
