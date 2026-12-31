//! Fenêtres du panneau et du menu sous Windows : posées comme les paramètres rapides de Windows 11
//! (acrylique DWM, coins arrondis, ouverture glissée au-dessus de la barre des tâches).

use super::{Action, FlyoutWindow, MenuWindow, Theme, Ui, menu_entries};
use crate::app::app;
use crate::rt::later;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, ModelRc, PhysicalPosition, VecModel};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmGetWindowAttribute, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow, PtInRect};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::{ABM_GETTASKBARPOS, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, FindWindowExW, GWL_EXSTYLE, GWL_STYLE, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, SetForegroundWindow,
    SetWindowLongPtrW, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU,
};

use windows::core::w;

const ABE_LEFT: u32 = 0;
const ABE_TOP: u32 = 1;
const ABE_RIGHT: u32 = 2;
const OPEN_MS: f64 = 260.0;
const CLOSE_MS: f64 = 140.0;
const MENU_MS: f64 = 180.0;
const AWAY: Duration = Duration::from_millis(300); // barre cachée : le temps de passer de l'icône au panneau

#[derive(Clone, Copy, Default)]
struct Placement {
    edge: u32,
    /// Coin d'ancrage (pixels physiques) : droite/bas, droite/haut ou gauche/bas selon le bord.
    ax: i32,
    ay: i32,
    /// Décalage de départ de l'animation.
    dx: i32,
    dy: i32,
    /// Taille attendue tant que la fenêtre n'a pas encore sa vraie taille.
    w: i32,
    h: i32,
}

#[derive(Clone, Copy)]
struct Anim {
    start: Instant,
    closing: bool,
}

pub const NATIVE_WINDOW: bool = false;

pub struct State {
    menu: MenuWindow,
    menu_actions: RefCell<Vec<Option<Action>>>,
    place: Cell<Placement>,
    anim: Cell<Option<Anim>>,
    timer: slint::Timer,
    last_hidden: Cell<Option<Instant>>,
    menu_visible: Cell<bool>,
    menu_anim: slint::Timer,
    // Surveillance pendant l'affichage : clic dehors, barre des tâches cachée
    watch: slint::Timer,
    button_down: Cell<bool>,
    bar_seen: Cell<bool>,
    away_since: Cell<Option<Instant>>,
}

impl State {
    pub fn new(flyout: &FlyoutWindow) -> State {
        let menu = MenuWindow::new().expect("menu");
        // Perte du focus (clic ailleurs) : le panneau se ferme, comme les paramètres rapides
        flyout.window().on_winit_window_event(|_, e| {
            if matches!(e, winit::event::WindowEvent::Focused(false)) {
                later(|| app().ui.hide_flyout(true));
            }
            EventResult::Propagate
        });

        menu.on_activated(|i| {
            let a = app();
            a.ui.hide_menu();
            let action = a.ui.os.menu_actions.borrow_mut().get_mut(i as usize).and_then(|x| x.take());
            if let Some(f) = action {
                later(f);
            }
        });
        menu.on_escape(|| app().ui.hide_menu());
        menu.window().on_winit_window_event(|_, e| {
            if matches!(e, winit::event::WindowEvent::Focused(false)) {
                later(|| app().ui.hide_menu());
            }
            EventResult::Propagate
        });
        State {
            menu,
            menu_actions: RefCell::new(Vec::new()),
            place: Cell::new(Placement::default()),
            anim: Cell::new(None),
            timer: slint::Timer::default(),
            last_hidden: Cell::new(None),
            menu_visible: Cell::new(false),
            menu_anim: slint::Timer::default(),
            watch: slint::Timer::default(),
            button_down: Cell::new(false),
            bar_seen: Cell::new(false),
            away_since: Cell::new(None),
        }
    }
}

pub fn icon_font() -> &'static str {
    if std::path::Path::new(r"C:\Windows\Fonts\SegoeIcons.ttf").exists() { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" }
}

pub fn acrylic() -> bool {
    os_build() >= 22621 // DWMWA_SYSTEMBACKDROP_TYPE
}

fn os_build() -> u32 {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"))
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

impl Ui {
    pub(super) fn apply_window_theme(&self, set: impl Fn(Theme)) {
        set(self.os.menu.global::<Theme>());
        if self.visible.get() {
            if let Some(h) = hwnd(self.flyout.window()) {
                style(h);
            }
        }
    }

    // ---------- Fermeture automatique ----------

    /// La perte de focus ne suffit pas : Windows refuse parfois le focus à l'ouverture, et la barre
    /// des tâches qui se cache n'envoie aucun message.
    fn start_watch(&self) {
        mouse_buttons(); // oublie le clic qui vient d'ouvrir la fenêtre
        self.os.button_down.set(false);
        self.os.bar_seen.set(false);
        self.os.away_since.set(None);
        self.os.watch.start(slint::TimerMode::Repeated, Duration::from_millis(30), || app().ui.watch_tick());
    }

    fn watch_tick(&self) {
        let menu = self.os.menu_visible.get();
        if !menu && !self.visible.get() {
            return self.os.watch.stop();
        }
        let Some(h) = hwnd(if menu { self.os.menu.window() } else { self.flyout.window() }) else { return };
        let mut r = RECT::default();
        if unsafe { GetWindowRect(h, &mut r) }.is_err() {
            return;
        }
        let inside = unsafe { PtInRect(&r, cursor()) }.as_bool();
        let (down, tapped) = mouse_buttons();
        // Seul l'appui compte : un curseur de volume tiré hors du panneau ne le ferme pas
        let pressed = tapped || (down && !self.os.button_down.get());
        self.os.button_down.set(down);

        let bar_shown = taskbar_shown(h);
        self.os.bar_seen.set(self.os.bar_seen.get() || bar_shown); // ouvert par le Stream Deck barre cachée : on reste ouvert
        let away = self.os.bar_seen.get() && !bar_shown && !inside && !down;
        self.os.away_since.set(if away { self.os.away_since.get().or(Some(Instant::now())) } else { None });

        if (pressed && !inside) || self.os.away_since.get().map(|t| t.elapsed() >= AWAY).unwrap_or(false) {
            if menu { self.hide_menu() } else { self.hide_flyout(true) }
        } else if !menu {
            let m = app().media.info();
            if m.available {
                self.fill_progress(&m);
            }
        }
    }

    // ---------- Affichage & position ----------

    pub fn toggle_flyout(&self) {
        if self.os.anim.get().map(|a| a.closing).unwrap_or(false) {
            return;
        }
        if self.visible.get() {
            return self.hide_flyout(true);
        }
        // Le clic sur l'icône a déjà fermé le panneau (perte de focus) : ne pas le rouvrir aussitôt.
        if self.os.last_hidden.get().map(|t| t.elapsed() < Duration::from_millis(300)).unwrap_or(false) {
            return;
        }
        self.show_flyout();
    }

    pub fn show_flyout(&self) {
        if self.os.anim.get().map(|a| a.closing).unwrap_or(false) {
            self.finish_hide();
        }
        if self.visible.get() {
            if let Some(h) = hwnd(self.flyout.window()) {
                force_foreground(h);
            }
            return;
        }
        self.hide_menu();
        self.visible.set(true);
        self.fill();

        let (monitor, work, scale) = monitor_at(cursor());
        let px = |dip: f64| (dip * scale).round() as i32;
        // Ancrage sur la barre des tâches (même masquée automatiquement) de cet écran.
        let (tb, edge) = taskbar_on(monitor, work, px(48.0));
        let (margin, slide) = (px(12.0), px(36.0));
        let mut p = match edge {
            ABE_TOP => Placement { ax: work.right - margin, ay: tb.bottom + margin, dy: -slide, ..Default::default() },
            ABE_LEFT => Placement { ax: tb.right + margin, ay: work.bottom - margin, dx: -slide, ..Default::default() },
            ABE_RIGHT => Placement { ax: tb.left - margin, ay: work.bottom - margin, dx: slide, ..Default::default() },
            _ => Placement { ax: work.right - margin, ay: tb.top - margin, dy: slide, ..Default::default() },
        };
        p.edge = edge;
        p.w = px(360.0);
        p.h = px(self.flyout.get_content_height() as f64);
        self.os.place.set(p);
        let (x, y) = final_for(&p, p.w, p.h);
        self.flyout.window().set_position(PhysicalPosition::new(x + p.dx, y + p.dy));
        let _ = self.flyout.show();
        self.flyout.window().set_position(PhysicalPosition::new(x + p.dx, y + p.dy));
        if let Some(h) = hwnd(self.flyout.window()) {
            style(h);
            force_foreground(h); // ouvert depuis le Stream Deck : Windows refuse sinon le focus
        }
        self.start_anim(false);
        self.start_watch();
    }

    pub fn hide_flyout(&self, animate: bool) {
        if !self.visible.get() {
            return;
        }
        self.os.last_hidden.set(Some(Instant::now()));
        let closing = self.os.anim.get().map(|a| a.closing).unwrap_or(false);
        if animate && !closing {
            return self.start_anim(true);
        }
        if closing && animate {
            return;
        }
        self.finish_hide();
    }

    fn finish_hide(&self) {
        self.os.timer.stop();
        self.os.anim.set(None);
        let _ = self.flyout.hide();
        self.visible.set(false);
        self.flyout.set_about(false);
        self.os.last_hidden.set(Some(Instant::now()));
    }

    fn start_anim(&self, closing: bool) {
        self.os.anim.set(Some(Anim { start: Instant::now(), closing }));
        self.os.timer.start(slint::TimerMode::Repeated, Duration::from_millis(8), || app().ui.anim_frame());
    }

    fn anim_frame(&self) {
        let Some(anim) = self.os.anim.get() else { return self.os.timer.stop() };
        let t = (anim.start.elapsed().as_secs_f64() * 1000.0 / if anim.closing { CLOSE_MS } else { OPEN_MS }).min(1.0);
        // Ouverture : ease-out ; fermeture : ease-in, comme les animations système
        let k = if anim.closing { t * t * t } else { (1.0 - t).powi(4) };
        let p = self.os.place.get();
        let (x, y) = self.current_final();
        self.flyout.window().set_position(PhysicalPosition::new(x + (p.dx as f64 * k) as i32, y + (p.dy as f64 * k) as i32));
        if t >= 1.0 {
            if anim.closing {
                return self.finish_hide();
            }
            self.os.anim.set(None);
            self.os.timer.stop();
        }
    }

    /// Position finale d'après la taille réelle actuelle de la fenêtre.
    fn current_final(&self) -> (i32, i32) {
        let p = self.os.place.get();
        let s = self.flyout.window().size();
        let (w, h) = if s.width > 0 && s.height > 0 { (s.width as i32, s.height as i32) } else { (p.w, p.h) };
        final_for(&p, w, h)
    }

    pub(super) fn reposition(&self) {
        if self.visible.get() && self.os.anim.get().is_none() {
            let (x, y) = self.current_final();
            self.flyout.window().set_position(PhysicalPosition::new(x, y));
        }
    }

    // ---------- Menu ----------

    pub fn show_menu(&self) {
        self.hide_flyout(false);
        let (data, actions) = menu_entries();
        self.os.menu.set_entries(ModelRc::new(VecModel::from(data)));
        *self.os.menu_actions.borrow_mut() = actions;

        let c = cursor();
        let (x, y, slide) = self.menu_place(c);
        self.os.menu.window().set_position(PhysicalPosition::new(x, y + slide));
        let _ = self.os.menu.show();
        let (x, y, slide) = self.menu_place(c);
        self.os.menu.window().set_position(PhysicalPosition::new(x, y + slide));
        self.os.menu_visible.set(true);
        if let Some(hw) = hwnd(self.os.menu.window()) {
            style(hw);
            force_foreground(hw);
        }
        self.start_watch();
        let start = Instant::now();
        self.os.menu_anim.start(slint::TimerMode::Repeated, Duration::from_millis(8), move || {
            let a = app();
            let t = (start.elapsed().as_secs_f64() * 1000.0 / MENU_MS).min(1.0);
            let k = (1.0 - t).powi(3);
            let (x, y, slide) = a.ui.menu_place(c);
            a.ui.os.menu.window().set_position(PhysicalPosition::new(x, y + (slide as f64 * k) as i32));
            if t >= 1.0 {
                a.ui.os.menu_anim.stop();
            }
        });
    }

    /// Position du menu au-dessus du curseur, comme les menus de la zone de notification, et décalage de départ.
    /// Relue à chaque image : la taille n'est connue qu'une fois les lignes créées, après le premier affichage.
    fn menu_place(&self, c: POINT) -> (i32, i32, i32) {
        let (_, work, scale) = monitor_at(c);
        let w = (self.os.menu.get_content_width() as f64 * scale).ceil() as i32;
        let h = (self.os.menu.get_content_height() as f64 * scale).ceil() as i32;
        let (mut x, mut y) = (c.x, c.y - h);
        if x + w > work.right {
            x = c.x - w;
        }
        if y < work.top {
            y = c.y;
        }
        x = x.clamp(work.left, work.left.max(work.right - w));
        y = y.clamp(work.top, work.top.max(work.bottom - h));
        (x, y, (8.0 * scale) as i32 * if y < c.y { 1 } else { -1 })
    }

    pub fn hide_menu(&self) {
        if self.os.menu_visible.replace(false) {
            self.os.menu_anim.stop();
            let _ = self.os.menu.hide();
        }
    }

    pub fn hide_all(&self) {
        self.hide_menu();
        self.hide_flyout(false);
    }
}

fn hwnd(w: &slint::Window) -> Option<HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Acrylique DWM des menus, coins arrondis, contour, sans menu système ni bouton de barre des tâches.
fn style(h: HWND) {
    let dark = crate::theme::get().dark;
    unsafe {
        let st = GetWindowLongPtrW(h, GWL_STYLE);
        SetWindowLongPtrW(h, GWL_STYLE, st & !((WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0) as isize));
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize));
        let set = |attr: i32, v: i32| {
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(attr), &v as *const i32 as *const _, 4);
        };
        set(20, dark as i32); // DWMWA_USE_IMMERSIVE_DARK_MODE
        set(33, 2); // DWMWA_WINDOW_CORNER_PREFERENCE : arrondi
        set(34, if dark { 0x383838 } else { 0xD5D5D5 }); // DWMWA_BORDER_COLOR, contour mesuré sur les vrais paramètres rapides
        if os_build() >= 22621 {
            set(38, 3); // DWMWA_SYSTEMBACKDROP_TYPE = acrylique des menus / paramètres rapides
        }
        let _ = DwmExtendFrameIntoClientArea(h, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 });
    }
}

/// Donne le focus à la fenêtre même quand l'ordre vient d'ailleurs (Stream Deck…) : on se rattache
/// brièvement à la file d'entrée de l'application au premier plan, sinon Windows bloque la demande.
fn force_foreground(h: HWND) {
    unsafe {
        let fg = GetForegroundWindow();
        if fg == h {
            return;
        }
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
    }
}

/// Boutons de la souris : (l'un est enfoncé, l'un a été enfoncé depuis la dernière lecture).
fn mouse_buttons() -> (bool, bool) {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().fold((false, false), |(down, tapped), k| {
        let s = unsafe { GetAsyncKeyState(k.0 as i32) };
        (down || s < 0, tapped || s & 1 != 0)
    })
}

/// La barre des tâches de l'écran de cette fenêtre est affichée. Masquée automatiquement, Windows 11 la rend
/// invisible (« cloaked ») sans la déplacer. Chaque écran a la sienne.
// shortcut: Windows 10 la glisse hors de l'écran à la place, comparer aussi son rectangle s'il faut le gérer
fn taskbar_shown(h: HWND) -> bool {
    unsafe {
        let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
            let mut prev = None;
            while let Ok(bar) = FindWindowExW(None, prev, class, None) {
                if MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST) == mon {
                    let mut cloaked = 0u32;
                    let _ = DwmGetWindowAttribute(bar, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
                    return cloaked == 0;
                }
                prev = Some(bar);
            }
        }
        false
    }
}

fn cursor() -> POINT {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

/// Écran du point : (zone de l'écran, zone de travail, échelle).
fn monitor_at(p: POINT) -> (RECT, RECT, f64) {
    unsafe {
        let mon = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_err() || dx == 0 {
            dx = 96; // échec : échelle 100 %
        }
        (mi.rcMonitor, mi.rcWork, dx as f64 / 96.0)
    }
}

fn final_for(p: &Placement, w: i32, h: i32) -> (i32, i32) {
    match p.edge {
        ABE_TOP => (p.ax - w, p.ay),
        ABE_LEFT => (p.ax, p.ay - h),
        _ => (p.ax - w, p.ay - h),
    }
}

/// Barre des tâches de cet écran (même masquée automatiquement) et son bord.
fn taskbar_on(monitor: RECT, work: RECT, default_height: i32) -> (RECT, u32) {
    let mut abd = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
    if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) } != 0 {
        let r = abd.rc;
        if r.left < monitor.right && r.right > monitor.left && r.top < monitor.bottom && r.bottom > monitor.top {
            return (r, abd.uEdge);
        }
    }
    // Écran secondaire : on déduit la barre de la zone de travail.
    let m = monitor;
    if work.top > m.top {
        return (RECT { left: m.left, top: m.top, right: m.right, bottom: work.top }, ABE_TOP);
    }
    if work.left > m.left {
        return (RECT { left: m.left, top: m.top, right: work.left, bottom: m.bottom }, ABE_LEFT);
    }
    if work.right < m.right {
        return (RECT { left: work.right, top: m.top, right: m.right, bottom: m.bottom }, ABE_RIGHT);
    }
    let top = if work.bottom < m.bottom { work.bottom } else { m.bottom - default_height };
    (RECT { left: m.left, top, right: m.right, bottom: m.bottom }, 3)
}
