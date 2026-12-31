//! Démarrage et arrêt propres à Windows (version Linux : linux/os.rs).

use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoIncrementMTAUsage, CoInitializeEx};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, GetCurrentProcessId, TerminateProcess};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, MB_ICONERROR, MB_OK, MessageBoxW, PostMessageW, RegisterWindowMessageW, SW_SHOWNORMAL};
use windows::core::{HSTRING, w};

/// Verrou d'instance unique (gardé jusqu'à la fin du processus).
static MUTEX: AtomicIsize = AtomicIsize::new(0);

/// Prépare le processus ; faux s'il doit s'arrêter là (Ondes déjà lancé, Windows trop ancien).
pub fn prepare(start_hidden: bool) -> bool {
    // Fil d'interface en STA (presse-papiers, glisser-déposer de winit) : jamais MTA ici
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = CoIncrementMTAUsage(); // pour rt::off_ui
    }
    let mutex = unsafe { CreateMutexW(None, true, w!(r"Local\APBCPlus.SingleInstance")) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // Une instance tourne déjà : on lui demande d'afficher son panneau (pas si c'est l'addon qui nous lance).
        if !start_hidden {
            broadcast_show();
        }
        return false;
    }
    MUTEX.store(mutex.map(|m| m.0 as isize).unwrap_or(0), Ordering::SeqCst);

    let supported = windows::Foundation::Metadata::ApiInformation::IsTypePresent(&HSTRING::from("Windows.Media.Audio.AudioPlaybackConnection")).unwrap_or(false);
    if !supported {
        unsafe {
            MessageBoxW(None, w!("Cette application nécessite Windows 10 version 2004 (build 19041) ou plus récent."), w!("Ondes"), MB_OK | MB_ICONERROR);
        }
    }
    supported
}

/// Fenêtres sans bouton dans la barre des tâches.
pub fn select_backend() {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .with_winit_window_attributes_hook(|attrs| {
            use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
            attrs.with_skip_taskbar(true)
        })
        .select()
        .expect("interface");
}

pub fn started() {
    std::thread::spawn(watch_ui);
}

/// Ouvre une adresse avec le programme associé (ms-settings:…, https:…).
pub fn open_uri(uri: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(uri), None, None, SW_SHOWNORMAL);
    }
}

pub fn open_bluetooth_settings() {
    open_uri("ms-settings:bluetooth");
}

/// Fin immédiate. Surtout pas de sortie normale : Windows libérerait alors nos objets Bluetooth pendant l'arrêt du
/// processus et peut y rester bloqué pour toujours. Cet Ondes fantôme garde la liaison avec l'iPhone, et le suivant
/// reçoit le son sans pouvoir commander la musique.
pub fn exit_now() -> ! {
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::abort()
}

/// Interface figée plus de 20 s : plus rien ne répond (icône, Stream Deck), Ondes se relance tout seul.
fn watch_ui() {
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::Duration;
    loop {
        let (tx, rx) = channel();
        crate::rt::on_ui(move || {
            let _ = tx.send(());
        });
        // Compté en attentes d'une seconde, pas à l'horloge : la mise en veille du PC n'est pas un gel
        let mut waited = 0;
        while rx.recv_timeout(Duration::from_secs(1)) == Err(RecvTimeoutError::Timeout) {
            waited += 1;
            if waited == 20 {
                crate::log::write("app", "interface figée depuis 20 s : Ondes se relance");
                unsafe {
                    let _ = CloseHandle(HANDLE(MUTEX.load(Ordering::SeqCst) as *mut _)); // sinon le nouveau se croirait en double
                }
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).arg("--tray").spawn();
                }
                exit_now();
            }
        }
        if waited > 0 {
            crate::log::write("app", &format!("interface bloquée {waited} s"));
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Cède notre droit de premier plan à l'instance Ondes déjà lancée (et à elle seule), puis lui demande de s'afficher.
fn broadcast_show() {
    unsafe {
        let me = GetCurrentProcessId();
        let exe = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase())).unwrap_or_default();
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
                if e.th32ProcessID != me && String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase() == exe {
                    let _ = AllowSetForegroundWindow(e.th32ProcessID);
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        let msg = RegisterWindowMessageW(w!("APBCPlus.ShowMe"));
        let _ = PostMessageW(Some(HWND(0xffff as *mut _)), msg, WPARAM(0), LPARAM(0));
    }
}
