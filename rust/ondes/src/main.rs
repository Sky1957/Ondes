//! Ondes : le son (et la musique, Siri, les appels) de votre téléphone sur ce PC, en Bluetooth.
//! Windows et Linux partagent l'interface et la logique ; `src/linux/` remplace les modules liés au système.
#![windows_subsystem = "windows"]

mod app;
mod artwork;
mod common;
mod control;
mod discord;
mod icon;
mod log;
mod rt;
mod search;
mod settings;
mod ui;

#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod calls;
#[cfg(windows)]
mod watch;
#[cfg(target_os = "linux")]
#[path = "linux/bluez.rs"]
mod bluez;

#[cfg_attr(target_os = "linux", path = "linux/browser.rs")]
mod browser;
#[cfg_attr(target_os = "linux", path = "linux/devices.rs")]
mod devices;
#[cfg_attr(target_os = "linux", path = "linux/media.rs")]
mod media;
#[cfg_attr(target_os = "linux", path = "linux/os.rs")]
mod os;
#[cfg_attr(target_os = "linux", path = "linux/remote.rs")]
mod remote;
#[cfg_attr(target_os = "linux", path = "linux/theme.rs")]
mod theme;
#[cfg_attr(target_os = "linux", path = "linux/tray.rs")]
mod tray;
#[cfg_attr(target_os = "linux", path = "linux/volume.rs")]
mod volume;

fn main() {
    let start_hidden = std::env::args().skip(1).any(|a| a.eq_ignore_ascii_case("--tray"));
    if !os::prepare(start_hidden) {
        return;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio");
    let _guard = runtime.enter(); // tokio::time / tokio::spawn utilisables depuis le fil d'interface

    os::select_backend();
    app::start(start_hidden);
    os::started();
    if let Err(e) = slint::run_event_loop_until_quit() {
        log::write("app", &format!("affichage interrompu ({e})"));
        #[cfg(target_os = "linux")]
        os::retry_without_opengl();
    }
    os::exit_now();
}
