//! Télécommande locale : tube nommé \\.\pipe\APBCPlus (addon Stream Deck, StreamForge), ou sous Linux
//! le socket $XDG_RUNTIME_DIR/ondes.sock.
//! Protocole : une ligne JSON par message (identique à la version C#).
//!   → {"cmd":"subscribe"} | {"cmd":"status"} | {"cmd":"toggle","id":"…"} | {"cmd":"connect"} | {"cmd":"disconnect"}
//!     | {"cmd":"auto","id":"…"} | {"cmd":"panel"} | {"cmd":"show"} | {"cmd":"volume","delta":5} | {"cmd":"volume","value":40} | {"cmd":"mute"}
//!     | {"cmd":"media","action":"toggle|play|pause|next|previous|skipforward|skipbackward|shuffle|repeat|like"}
//!     | {"cmd":"siri","action":"down|up|tap"} | {"cmd":"call","action":"accept|decline|hangup|silence|up|down"}
//!     | {"cmd":"cover"} | {"cmd":"artwork"} | {"cmd":"open"} | {"cmd":"diag"} | {"cmd":"log"}
//!   ← {"type":"status",…} après chaque commande, et à chaque changement pour les abonnés.

use crate::app::app;
use crate::devices::{DevState, Device};
use crate::media::Command;
use base64::Engine;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Semaphore, mpsc, oneshot};

#[cfg(windows)]
pub const PIPE_NAME: &str = r"\\.\pipe\APBCPlus";

// Garde-fous : le tube n'accepte que l'utilisateur courant, mais on borne quand même ce qu'un client
// peut demander, pour qu'un programme fautif ne puisse pas saturer l'app.
const MAX_CLIENTS: usize = 8;
const MAX_LINE_BYTES: usize = 8 * 1024;
const MAX_COMMANDS_PER_SECOND: f64 = 40.0;
const COMMANDS: &[&str] = &[
    "subscribe", "status", "toggle", "connect", "disconnect", "auto", "volume", "mute", "media", "siri", "artwork", "panel", "show", "call", "diag", "open", "log", "cover",
];
const ACTIONS: &[&str] = &["toggle", "play", "pause", "next", "previous", "down", "up", "tap", "skipforward", "skipbackward", "shuffle", "repeat", "like", "accept", "decline", "hangup", "silence"];

type Subscribers = Arc<Mutex<Vec<(u64, mpsc::Sender<String>)>>>;

pub struct Control {
    subscribers: Subscribers,
}

/// Commande validée (liste blanche, valeurs bornées).
#[derive(Debug, PartialEq)]
struct Request {
    cmd: String,
    id: Option<String>,
    delta: Option<i32>,
    value: Option<i32>,
    action: Option<String>,
}

fn parse(line: &str) -> Option<Request> {
    let v: Value = serde_json::from_str(line).ok()?;
    let o = v.as_object()?;
    let s = |k: &str| o.get(k).and_then(|x| x.as_str()).map(|x| x.to_string());
    let n = |k: &str| o.get(k).and_then(|x| x.as_i64()).filter(|x| i32::try_from(*x).is_ok()).map(|x| x as i32);
    let cmd = s("cmd").unwrap_or_else(|| "status".into());
    if !COMMANDS.contains(&cmd.as_str()) {
        return None;
    }
    Some(Request {
        cmd,
        id: s("id").filter(|i| i.len() <= 512),
        delta: n("delta").map(|d| d.clamp(-100, 100)),
        value: n("value").map(|d| d.clamp(0, 100)),
        action: s("action").filter(|a| ACTIONS.contains(&a.as_str())),
    })
}

/// Écrit le chemin de l'exe pour que l'addon puisse lancer l'app si elle est fermée.
#[cfg(windows)]
pub fn publish_exe_path() {
    let dir = crate::settings::data_dir();
    let r = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("app-path.txt"), std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()));
    if let Err(e) = r {
        crate::log::write("app", &format!("app-path.txt non écrit ({e})"));
    }
}

impl Control {
    pub fn new() -> Control {
        Control { subscribers: Arc::default() }
    }

    pub fn start(&self) {
        let subs = self.subscribers.clone();
        tokio::spawn(accept_loop(subs));
    }

    /// Renvoie l'état à tous les abonnés (changement venu d'ailleurs).
    pub fn broadcast(&self) {
        let list = self.subscribers.lock().unwrap().clone();
        if list.is_empty() {
            return;
        }
        let json = status();
        for (_, tx) in list {
            let _ = tx.try_send(json.clone()); // client qui ne lit plus : le message est perdu, pas accumulé
        }
    }
}

/// Exécuté sur le fil d'interface.
fn execute(r: Request, client: u64, tx: mpsc::Sender<String>, subs: &Subscribers) -> String {
    let a = app();
    let device = find(r.id.as_deref());
    match (r.cmd.as_str(), device) {
        ("subscribe", _) => {
            let mut s = subs.lock().unwrap();
            if !s.iter().any(|(c, _)| *c == client) {
                s.push((client, tx));
            }
        }
        ("toggle", Some(d)) => {
            if matches!(d.state, DevState::Connected | DevState::Connecting) {
                a.devices.disconnect(&d.id);
            } else {
                a.devices.connect(&d.id, false);
            }
        }
        ("connect", Some(d)) => a.devices.connect(&d.id, false),
        ("disconnect", Some(d)) => a.devices.disconnect(&d.id),
        ("auto", Some(d)) => a.devices.set_auto(&d.id, !a.devices.is_auto(&d.id)),
        ("volume", _) => {
            if a.media.available() && a.media.info().volume.is_some() {
                match r.value {
                    Some(v) => a.media.set_volume(v),
                    None => a.media.step_volume(r.delta.unwrap_or(6)),
                }
            } else {
                match r.value {
                    Some(v) => a.volume.set(v),
                    None => a.volume.step(r.delta.unwrap_or(5)),
                }
            }
        }
        ("media", _) => a.media.send(match r.action.as_deref() {
            Some("play") => Command::Play,
            Some("pause") => Command::Pause,
            Some("next") => Command::Next,
            Some("previous") => Command::Previous,
            Some("skipforward") => Command::SkipForward,
            Some("skipbackward") => Command::SkipBackward,
            Some("shuffle") => Command::AdvanceShuffleMode,
            Some("repeat") => Command::AdvanceRepeatMode,
            Some("like") => Command::LikeTrack,
            _ => Command::TogglePlayPause,
        }),
        ("mute", _) => a.volume.toggle_mute(),
        // Maintenir pour parler : « down » à l'appui, « up » au relâchement ; « tap » = appui simple
        ("siri", _) => match r.action.as_deref() {
            Some("down") => a.remote.siri_down(),
            Some("up") => a.remote.siri_up(),
            _ => a.remote.tap(crate::remote::SIRI),
        },
        // Images lourdes : envoyées seulement sur demande (l'état ne porte que leur identifiant)
        ("artwork", _) => {
            let s = a.artwork.s.borrow();
            let r = s.rendered.as_ref();
            return json!({ "type": "artwork", "id": s.id, "playing": r.map(|r| &r.key_playing), "paused": r.map(|r| &r.key_paused) }).to_string();
        }
        ("call", _) => {
            match r.action.as_deref() {
                Some(act @ ("accept" | "decline")) => a.media.answer_call(act == "accept"),
                Some("hangup") => a.media.hang_up(),
                // Volume de l'iPhone par AMS (les touches volume HID sont ignorées par iOS) ; pendant la sonnerie,
                // comme les boutons du téléphone, ça la coupe
                // shortcut: effet en appel non vérifié sur un vrai appel, à confirmer (sinon retirer ces touches)
                Some("silence" | "down") => a.media.send(Command::VolumeDown),
                Some("up") => a.media.send(Command::VolumeUp),
                _ => {}
            }
        }
        // Ouvre la page du morceau en cours (seuls Apple Music, Deezer et MusicBrainz sont acceptés)
        ("open", _) => crate::rt::spawn(async {
            match app().artwork.resolve_page().await {
                None => app().toggle_panel(),
                Some(p) if crate::search::is_allowed_page_url(&p) => crate::browser::open(&p),
                _ => {}
            }
        }),
        // Diagnostic des appels : derniers événements de notification de l'iPhone
        ("diag", _) => return json!({ "type": "diag", "ancs": a.media.ancs_log() }).to_string(),
        // Pochette d'origine du morceau en cours (overlays de StreamForge), null si inconnue
        ("cover", _) => {
            let s = a.artwork.s.borrow();
            let img = s.image.as_ref();
            let mime = if img.map(|i| i.starts_with(&[0x89, 0x50])).unwrap_or(false) { "image/png" } else { "image/jpeg" };
            return json!({ "type": "cover", "id": s.id, "mime": mime, "data": img.map(|i| base64::engine::general_purpose::STANDARD.encode(i.as_slice())) }).to_string();
        }
        // Fin du journal de l'app (démarrage, réglages, Discord, connexions)
        ("log", _) => return json!({ "type": "log", "lines": crate::log::tail(80) }).to_string(),
        ("panel", _) => a.toggle_panel(),
        ("show", _) => a.ui.show_flyout(),
        _ => {}
    }
    status()
}

fn find(id: Option<&str>) -> Option<Device> {
    let devices = app().devices.list();
    if let Some(id) = id.filter(|i| !i.is_empty()) {
        return devices.iter().find(|d| d.id == id).or_else(|| devices.iter().find(|d| d.name == id)).cloned();
    }
    let a = app();
    devices
        .iter()
        .find(|d| d.state == DevState::Connected)
        .or_else(|| devices.iter().find(|d| a.devices.is_auto(&d.id)))
        .or(devices.first())
        .cloned()
}

pub fn status() -> String {
    let a = app();
    let m = a.media.info();
    let phone_volume = m.available && m.volume.is_some();
    let art = a.artwork.s.borrow();
    let devices: Vec<Value> = a
        .devices
        .list()
        .iter()
        .map(|d| json!({ "id": d.id, "name": d.name, "state": d.state.as_str(), "auto": a.devices.is_auto(&d.id), "error": d.last_error }))
        .collect();
    let presence = a.discord_enabled();
    json!({
        "type": "status",
        "volume": if phone_volume { m.volume } else { a.volume.level.get() },
        "phoneVolume": phone_volume,
        "battery": m.battery,
        "siri": { "available": a.remote.available(), "active": a.remote.siri_active() },
        "media": {
            "available": m.available, "basic": m.basic, "playing": m.playing, "title": m.title, "artist": m.artist, "album": m.album, "app": m.app,
            "artworkId": art.id, "elapsed": (m.elapsed * 100.0).round() / 100.0, "rate": m.rate, "duration": m.duration, "accent": a.artwork.accent_hex(),
            "shuffle": m.shuffle, "repeat": m.repeat,
        },
        "call": { "available": m.calls_available, "ringing": m.ringing, "active": m.in_call, "caller": m.caller },
        "muted": a.volume.muted.get(),
        "discord": a.discord.status_json(presence),
        "devices": devices,
    })
    .to_string()
}

// ---------- Tube ----------

async fn accept_loop(subs: Subscribers) {
    let slots = Arc::new(Semaphore::new(MAX_CLIENTS));
    let mut listener = transport::Listener::default();
    let mut next_id = 0u64;
    loop {
        // Une place libre avant d'ouvrir une nouvelle instance du tube : 8 clients au maximum
        let Ok(permit) = slots.clone().acquire_owned().await else { return };
        let server = match listener.accept().await {
            Ok(s) => s,
            Err(e) => {
                crate::log::write("app", &format!("canal de contrôle indisponible ({e})"));
                drop(permit);
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
        };
        next_id += 1;
        let (id, subs) = (next_id, subs.clone());
        tokio::spawn(async move {
            handle_client(server, id, &subs).await;
            subs.lock().unwrap().retain(|(c, _)| *c != id);
            drop(permit);
        });
    }
}

async fn handle_client(pipe: impl AsyncRead + AsyncWrite + Send + 'static, client: u64, subs: &Subscribers) {
    let (mut reader, mut writer) = tokio::io::split(pipe);
    let (tx, mut rx) = mpsc::channel::<String>(64);
    // Un client qui ne lit plus ne doit pas bloquer les envois : 5 s maximum par écriture, puis on coupe
    let mut write_task = tokio::spawn(async move {
        while let Some(json) = rx.recv().await {
            let line = json + "\n";
            match tokio::time::timeout(Duration::from_secs(5), async {
                writer.write_all(line.as_bytes()).await?;
                writer.flush().await
            })
            .await
            {
                Ok(Ok(())) => {}
                _ => break,
            }
        }
    });
    let mut tokens = MAX_COMMANDS_PER_SECOND;
    let mut last = Instant::now();
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 1024];
    'read: loop {
        let n = tokio::select! {
            r = reader.read(&mut chunk) => match r {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            },
            // Envoi abandonné (client bloqué, mise en veille) : on coupe, sinon il attendrait des nouvelles pour toujours
            _ = &mut write_task => break,
        };
        buf.extend_from_slice(&chunk[..n]);
        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line[..line.len() - 1]).trim_end_matches('\r').to_string();
            if line.trim().is_empty() {
                continue;
            }
            // Seau à jetons : au plus 40 commandes par seconde et par client, le surplus est ignoré
            tokens = (tokens + last.elapsed().as_secs_f64() * MAX_COMMANDS_PER_SECOND).min(MAX_COMMANDS_PER_SECOND);
            last = Instant::now();
            if tokens < 1.0 {
                continue;
            }
            tokens -= 1.0;
            let Some(req) = parse(&line) else { continue };
            let (reply_tx, reply_rx) = oneshot::channel();
            let (tx2, subs2) = (tx.clone(), subs.clone());
            if slint::invoke_from_event_loop(move || {
                let _ = reply_tx.send(execute(req, client, tx2, &subs2));
            })
            .is_err()
            {
                break 'read;
            }
            let Ok(reply) = reply_rx.await else { break 'read };
            if tx.send(reply).await.is_err() {
                break 'read;
            }
        }
        if buf.len() > MAX_LINE_BYTES {
            break; // ligne trop longue : on coupe la connexion
        }
    }
    drop(tx);
    write_task.abort();
}

#[cfg(windows)]
mod transport {
    use super::{MAX_CLIENTS, PIPE_NAME, security};
    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

    #[derive(Default)]
    pub struct Listener {
        opened: bool,
    }

    impl Listener {
        pub async fn accept(&mut self) -> std::io::Result<NamedPipeServer> {
            let server = create(!self.opened)?;
            self.opened = true;
            server.connect().await?;
            Ok(server)
        }
    }

    /// Instance du tube réservée à l'utilisateur courant (comme PipeOptions.CurrentUserOnly en C#).
    fn create(first: bool) -> std::io::Result<NamedPipeServer> {
        let mut opts = ServerOptions::new();
        opts.first_pipe_instance(first).reject_remote_clients(true).max_instances(MAX_CLIENTS);
        match security::current_user_only() {
            Some(mut sa) => unsafe { opts.create_with_security_attributes_raw(PIPE_NAME, &mut sa.attrs as *mut _ as *mut _) },
            None => Err(std::io::Error::other("descripteur de sécurité")),
        }
    }
}

/// Socket de l'utilisateur : dossier de session privé (0700), et l'identité du client est vérifiée.
#[cfg(target_os = "linux")]
pub fn socket_path() -> std::path::PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).filter(|p| p.is_absolute());
    runtime.unwrap_or_else(crate::settings::data_dir).join("ondes.sock")
}

#[cfg(target_os = "linux")]
mod transport {
    use tokio::net::{UnixListener, UnixStream};

    #[derive(Default)]
    pub struct Listener {
        socket: Option<UnixListener>,
    }

    impl Listener {
        pub async fn accept(&mut self) -> std::io::Result<UnixStream> {
            if self.socket.is_none() {
                let path = super::socket_path();
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                let _ = std::fs::remove_file(&path); // reste d'un arrêt brutal : os::prepare a vérifié que personne n'y répond
                self.socket = Some(UnixListener::bind(&path)?);
            }
            loop {
                let (client, _) = self.socket.as_ref().unwrap().accept().await?;
                if client.peer_cred().is_ok_and(|c| c.uid() == unsafe { libc::geteuid() }) {
                    return Ok(client);
                }
            }
        }
    }
}

#[cfg(windows)]
mod security {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::core::{HSTRING, PWSTR};

    pub struct Attributes {
        pub attrs: SECURITY_ATTRIBUTES,
        sd: PSECURITY_DESCRIPTOR,
    }

    impl Drop for Attributes {
        fn drop(&mut self) {
            unsafe { LocalFree(Some(HLOCAL(self.sd.0))) };
        }
    }

    fn user_sid() -> Option<String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
            let mut len = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
            let mut buf = vec![0u8; len as usize];
            let ok = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr() as _), len, &mut len);
            let _ = CloseHandle(token);
            ok.ok()?;
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut s = PWSTR::null();
            ConvertSidToStringSidW(user.User.Sid, &mut s).ok()?;
            let r = s.to_string().ok();
            LocalFree(Some(HLOCAL(s.0 as _)));
            r
        }
    }

    /// Accès complet pour l'utilisateur courant seulement (DACL protégée, sans héritage).
    pub fn current_user_only() -> Option<Attributes> {
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{})", user_sid()?));
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut sd, None) }.ok()?;
        Some(Attributes { attrs: SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() }, sd })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelists_and_clamps() {
        assert!(parse(r#"{"cmd":"format"}"#).is_none());
        assert!(parse("[1]").is_none());
        let r = parse(r#"{"cmd":"volume","delta":500,"action":"rm"}"#).unwrap();
        assert_eq!((r.delta, r.action), (Some(100), None));
        assert_eq!(parse("{}").unwrap().cmd, "status");
        let long = format!(r#"{{"cmd":"toggle","id":"{}"}}"#, "x".repeat(600));
        assert_eq!(parse(&long).unwrap().id, None);
    }
}
