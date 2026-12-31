//! Icône de la zone de notification (Shell_NotifyIcon) et fenêtre cachée qui reçoit ses messages,
//! ainsi que « APBCPlus.ShowMe » (2e lancement), TaskbarCreated (Explorer relancé) et les changements de thème.

use crate::app::app;
use crate::icon::{State, draw, look};
use crate::rt::later;
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject, HBITMAP};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, HICON, ICONINFO, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, WINDOW_EX_STYLE,
    WM_APP, WM_CONTEXTMENU, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_SETTINGCHANGE, WNDCLASSW, WS_POPUP,
};
use windows::core::w;

const CALLBACK: u32 = WM_APP + 1;
const NIN_SELECT: u32 = 0x400;
const NIN_KEYSELECT: u32 = 0x401;
const NIN_BALLOONUSERCLICK: u32 = 0x405;

thread_local! {
    static SHOW_ME: Cell<u32> = const { Cell::new(0) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

pub struct Tray {
    hwnd: HWND,
    icon: Cell<Option<HICON>>,
    added: Cell<bool>,
    /// Dernier affichage : l'Explorateur n'est rappelé que si l'icône ou l'infobulle change (l'appel attend sa réponse).
    shown: RefCell<Option<(State, bool, u32, String)>>,
}

impl Tray {
    pub fn new() -> Tray {
        unsafe {
            SHOW_ME.with(|c| c.set(RegisterWindowMessageW(w!("APBCPlus.ShowMe"))));
            TASKBAR_CREATED.with(|c| c.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
            let instance = GetModuleHandleW(None).unwrap_or_default();
            let class = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: instance.into(), lpszClassName: w!("OndesTray"), ..Default::default() };
            RegisterClassW(&class);
            // Fenêtre de premier niveau cachée (une fenêtre « message-only » ne reçoit pas les messages diffusés)
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("OndesTray"), w!("Ondes"), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance.into()), None).unwrap_or_default();
            Tray { hwnd, icon: Cell::new(None), added: Cell::new(false), shown: RefCell::new(None) }
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() }
    }

    /// Icône et infobulle d'après l'état des appareils (ajoute l'icône si besoin).
    pub fn update(&self) {
        let (state, tip) = look();

        let dark = crate::theme::get().taskbar_dark;
        let shown = Some((state, dark, unsafe { GetDpiForSystem() }, tip.clone()));
        if self.added.get() && *self.shown.borrow() == shown {
            return;
        }
        let icon = render(state, dark);
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
        d.uCallbackMessage = CALLBACK;
        d.hIcon = icon.unwrap_or_default();
        copy(&mut d.szTip, &tip);
        unsafe {
            if self.added.get() && Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() {
            } else if Shell_NotifyIconW(NIM_ADD, &d).as_bool() {
                self.added.set(true);
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
            *self.shown.borrow_mut() = shown.filter(|_| self.added.get());
            if let Some(old) = self.icon.replace(icon) {
                let _ = DestroyIcon(old);
            }
        }
    }

    pub fn balloon(&self, title: &str, message: &str, warning: bool) {
        let mut d = self.data();
        d.uFlags = NIF_INFO;
        copy(&mut d.szInfoTitle, title);
        copy(&mut d.szInfo, message);
        d.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    pub fn remove(&self) {
        if self.added.replace(false) {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            }
        }
    }
}

/// Copie tronquée (avec zéro final) dans un tampon UTF-16 fixe.
fn copy(dst: &mut [u16], s: &str) {
    let wide: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..wide.len()].copy_from_slice(&wide);
    dst[wide.len()] = 0;
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Différé : l'app peut être en train d'appeler Shell_NotifyIcon (messages envoyés en retour)
    if msg == CALLBACK {
        match (lparam.0 as u32) & 0xFFFF {
            NIN_SELECT | NIN_KEYSELECT => later(|| app().ui.toggle_flyout()),
            WM_CONTEXTMENU => later(|| app().ui.show_menu()),
            NIN_BALLOONUSERCLICK => later(|| app().ui.show_flyout()),
            _ => {}
        }
        return LRESULT(0);
    }
    if msg == SHOW_ME.with(|c| c.get()) {
        later(|| app().ui.show_flyout());
        return LRESULT(0);
    }
    if msg == TASKBAR_CREATED.with(|c| c.get()) {
        // Explorer relancé : l'icône a disparu, on la remet
        later(|| {
            let a = app();
            a.tray.added.set(false);
            a.tray.update();
        });
        return LRESULT(0);
    }
    match msg {
        WM_SETTINGCHANGE => later(|| {
            if crate::theme::reload() {
                let a = app();
                a.tray.update();
                a.ui.apply_theme();
            }
        }),
        WM_DISPLAYCHANGE | WM_DPICHANGED => later(|| app().tray.update()),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

// ---------- Dessin ----------

/// Icône monochrome façon Windows 11 (blanche ou noire selon la barre des tâches) + pastille d'état.
fn render(state: State, taskbar_dark: bool) -> Option<HICON> {
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) }.max(16) as u32;
    let rgba = draw(size, state, taskbar_dark)?;
    to_hicon(size, &rgba)
}

fn to_hicon(size: u32, rgba: &[u8]) -> Option<HICON> {
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32), // de haut en bas
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color: HBITMAP = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, rgba.len());
        for (d, s) in dst.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], s[3]]); // BGRA
        }
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), hbmMask: mask, hbmColor: color, ..Default::default() };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}
