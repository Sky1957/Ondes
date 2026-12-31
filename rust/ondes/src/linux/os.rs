//! Démarrage et arrêt propres à Linux (version Windows : os.rs).

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Prépare le processus ; faux s'il doit s'arrêter là (Ondes déjà lancé, pas d'écran).
pub fn prepare(start_hidden: bool) -> bool {
    // Une instance répond déjà sur le canal de contrôle : on lui demande d'afficher son panneau
    if let Ok(mut s) = UnixStream::connect(crate::control::socket_path()) {
        if !start_hidden {
            let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
            let _ = s.write_all(b"{\"cmd\":\"show\"}\n");
            let _ = s.read(&mut [0u8; 64]); // la commande a été exécutée
        }
        return false;
    }
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if !set("DISPLAY") && !set("WAYLAND_DISPLAY") && !set("WAYLAND_SOCKET") {
        eprintln!("Ondes a besoin d'une session graphique (X11 ou Wayland).");
        return false;
    }
    true
}

/// Présente dans l'environnement : dessiner sans OpenGL.
const NO_OPENGL: &str = "ONDES_SANS_OPENGL";

/// Les bibliothèques d'OpenGL sont là. Sans libwayland-egl, Slint s'arrêterait net au lieu de s'en passer.
fn has_opengl() -> bool {
    let found = |names: &[&std::ffi::CStr]| names.iter().any(|n| !unsafe { libc::dlopen(n.as_ptr(), libc::RTLD_LAZY) }.is_null());
    let wayland = ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()));
    found(&[c"libEGL.so.1", c"libGL.so.1"]) && (!wayland || found(&[c"libwayland-egl.so.1", c"libwayland-egl.so"]))
}

/// OpenGL présent mais inutilisable (machine virtuelle, vieux pilote) : on repart en rendu logiciel.
pub fn retry_without_opengl() {
    use std::os::unix::process::CommandExt;
    if std::env::var_os(NO_OPENGL).is_none() {
        if let Ok(exe) = std::env::current_exe() {
            let e = Command::new(exe).args(std::env::args_os().skip(1)).env(NO_OPENGL, "1").exec();
            crate::log::write("app", &format!("relance impossible ({e})"));
        }
    }
}

pub fn select_backend() {
    let mut selector = slint::BackendSelector::new().backend_name("winit".into());
    if std::env::var_os(NO_OPENGL).is_some() || !has_opengl() {
        crate::log::write("app", "OpenGL indisponible : rendu logiciel");
        selector = selector.renderer_name("software".into());
    }
    if let Err(e) = selector.select() {
        crate::log::write("app", &format!("affichage impossible ({e})"));
        eprintln!("Ondes : affichage impossible ({e})");
        std::process::exit(1);
    }
    let _ = slint::set_xdg_app_id("ondes"); // relie la fenêtre à ondes.desktop (nom et icône)
}

pub fn started() {
    crate::theme::watch();
}

pub fn exit_now() -> ! {
    let _ = std::fs::remove_file(crate::control::socket_path());
    std::process::exit(0)
}

/// Lance un programme sans l'attendre ; faux s'il n'existe pas.
fn launch(program: &str, args: &[&str]) -> bool {
    let child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    child
        .map(|mut c| {
            std::thread::spawn(move || c.wait()); // sinon il resterait « zombie » une fois fermé
        })
        .is_ok()
}

pub fn open_uri(uri: &str) {
    if !launch("xdg-open", &[uri]) {
        crate::log::write("app", "xdg-open introuvable : installez xdg-utils");
    }
}

/// Réglages Bluetooth du bureau en cours, sinon le premier outil trouvé.
pub fn open_bluetooth_settings() {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    let mut tools: Vec<(&str, &[&str])> = vec![
        ("gnome-control-center", &["bluetooth"]),
        ("systemsettings", &["kcm_bluetooth"]),
        ("systemsettings5", &["kcm_bluetooth"]),
        ("cosmic-settings", &["bluetooth"]),
        ("blueman-manager", &[]),
        ("blueberry", &[]),
        ("overskride", &[]),
    ];
    let first = if desktop.contains("kde") { "systemsettings" } else if desktop.contains("gnome") || desktop.contains("unity") { "gnome-control-center" } else if desktop.contains("cosmic") { "cosmic" } else { "blue" };
    tools.sort_by_key(|(name, _)| !name.starts_with(first));
    if !tools.iter().any(|(name, args)| launch(name, args)) {
        crate::app::app().notify("Paramètres Bluetooth", "Aucun outil Bluetooth trouvé : installez blueman, ou appairez avec bluetoothctl.", true);
    }
}
