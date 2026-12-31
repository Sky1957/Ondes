//! Addon Stream Deck d'Ondes. Lancé par le logiciel Stream Deck avec
//! « -port X -pluginUUID Y -registerEvent Z -info J » ; parle au logiciel par WebSocket
//! et à l'app par le tube nommé \\.\pipe\APBCPlus (une ligne JSON par message).
//!
//! Tout le traitement passe par une seule boucle : messages Stream Deck, lignes de l'app et minuteries
//! sont exécutés l'un après l'autre, sans verrou.
#![windows_subsystem = "windows"]

mod art;
mod keys;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::ClientOptions;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio_tungstenite::tungstenite::Message;

const PIPE_NAME: &str = r"\\.\pipe\APBCPlus";
const MAX_PIPE_LINE: usize = 4 * 1024 * 1024; // une ligne JSON ne dépasse jamais 4 Mo
const MAX_SOCKET_MESSAGE: usize = 1024 * 1024;
/// L'état est redemandé à ce rythme : l'app répond toujours, même si rien n'a changé.
const PING: Duration = Duration::from_secs(5);
/// Plus aucune ligne depuis ce délai : app figée ou tube mort, même s'il paraît ouvert. On se reconnecte.
const SILENCE_MAX: Duration = Duration::from_secs(12);
const APP_EXE_NAMES: &[&str] = &["ondes.exe", "apbcplus.exe"];

pub enum Ev {
    Sd(String),
    SdClosed,
    PipeUp(u64, UnboundedSender<String>),
    PipeLine(u64, String),
    PipeDown(u64),
    Repeat(String),
    CallHold(String),
}

fn main() {
    let mut a: HashMap<String, String> = HashMap::new();
    let args: Vec<String> = std::env::args().skip(1).collect();
    for pair in args.chunks(2) {
        if let [k, v] = pair {
            a.insert(k.trim_start_matches('-').to_lowercase(), v.clone());
        }
    }
    // Le logiciel Stream Deck écoute en local : port numérique uniquement
    let (Some(port), Some(uuid), Some(register)) = (a.get("port"), a.get("pluginuuid"), a.get("registerevent")) else { std::process::exit(1) };
    if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
        std::process::exit(1);
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio");
    let code = rt.block_on(run(port.clone(), uuid.clone(), register.clone()));
    std::process::exit(code);
}

async fn run(port: String, uuid: String, register: String) -> i32 {
    let Ok((ws, _)) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}")).await else { return 1 };
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = unbounded_channel::<Ev>();
    let (out, mut outbox) = unbounded_channel::<String>();

    // Écriture vers le logiciel Stream Deck
    let tx2 = tx.clone();
    tokio::spawn(async move {
        while let Some(text) = outbox.recv().await {
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
        let _ = tx2.send(Ev::SdClosed);
    });
    // Lecture : le logiciel Stream Deck s'est fermé → l'addon s'arrête
    let tx2 = tx.clone();
    tokio::spawn(async move {
        while let Some(Ok(m)) = stream.next().await {
            match m {
                Message::Text(t) if t.len() <= MAX_SOCKET_MESSAGE => {
                    let _ = tx2.send(Ev::Sd(t.to_string()));
                }
                Message::Close(_) => break,
                _ => {} // message anormal : ignoré
            }
        }
        let _ = tx2.send(Ev::SdClosed);
    });
    tokio::spawn(pipe_loop(tx.clone()));

    let _ = out.send(json!({ "event": register, "uuid": uuid }).to_string());
    let mut p = Plugin::new(tx, out, uuid.clone());
    let mut clock = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(1), Duration::from_secs(1));
    let mut anim = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_millis(40), Duration::from_millis(40));
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    anim.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                None | Some(Ev::SdClosed) => return 0,
                Some(ev) => p.handle(ev),
            },
            _ = clock.tick() => p.on_clock_tick(),
            _ = anim.tick() => p.on_anim_tick(),
        }
    }
}

/// Connexion au tube de l'app, relancée toutes les 500 ms tant qu'elle est fermée.
async fn pipe_loop(tx: UnboundedSender<Ev>) {
    let mut id = 0u64;
    loop {
        if let Ok(pipe) = ClientOptions::new().open(PIPE_NAME) {
            id += 1;
            let (mut reader, mut writer) = tokio::io::split(pipe);
            let (wtx, mut wrx) = unbounded_channel::<String>();
            let write_task = tokio::spawn(async move {
                loop {
                    let line = match tokio::time::timeout(PING, wrx.recv()).await {
                        Ok(Some(line)) => line,
                        Ok(None) => break,
                        Err(_) => json!({ "cmd": "status" }).to_string(),
                    };
                    if writer.write_all((line + "\n").as_bytes()).await.is_err() {
                        break; // la lecture détecte la coupure
                    }
                }
            });
            if tx.send(Ev::PipeUp(id, wtx)).is_err() {
                return;
            }
            let mut buf = vec![0u8; 64 * 1024];
            let mut line: Vec<u8> = Vec::new();
            'read: loop {
                let n = match tokio::time::timeout(SILENCE_MAX, reader.read(&mut buf)).await {
                    Err(_) | Ok(Ok(0) | Err(_)) => break,
                    Ok(Ok(n)) => n,
                };
                for &b in &buf[..n] {
                    if b != b'\n' {
                        line.push(b);
                        continue;
                    }
                    let text = String::from_utf8_lossy(&line).trim().to_string();
                    line.clear();
                    if !text.is_empty() && tx.send(Ev::PipeLine(id, text)).is_err() {
                        return;
                    }
                }
                if line.len() > MAX_PIPE_LINE {
                    break 'read; // flux anormal : on coupe
                }
            }
            write_task.abort(); // un envoi bloqué garderait le tube mort ouvert
            if tx.send(Ev::PipeDown(id)).is_err() {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

pub struct Plugin {
    pub tx: UnboundedSender<Ev>,
    uuid: String,
    /// Stream Deck 15 touches branchés : la page Appel leur est destinée.
    sd_devices: Vec<String>,
    /// Ceux qu'on a basculés sur la page Appel (on les ramène au profil d'avant).
    call_page: Vec<String>,
    out: UnboundedSender<String>,
    pipe: Option<(u64, UnboundedSender<String>)>,
    pending: Vec<String>, // commande à envoyer dès la connexion
    launched_at: Option<Instant>,
    pub k: keys::State,
}

impl Plugin {
    fn new(tx: UnboundedSender<Ev>, out: UnboundedSender<String>, uuid: String) -> Plugin {
        Plugin { tx, out, uuid, sd_devices: Vec::new(), call_page: Vec::new(), pipe: None, pending: Vec::new(), launched_at: None, k: keys::State::default() }
    }

    fn handle(&mut self, ev: Ev) {
        match ev {
            Ev::Sd(text) => self.on_stream_deck_message(&text),
            Ev::PipeUp(id, w) => {
                self.pipe = Some((id, w));
                self.write_pipe(json!({ "cmd": "subscribe" }).to_string());
                for cmd in std::mem::take(&mut self.pending) {
                    self.write_pipe(cmd);
                }
            }
            Ev::PipeLine(id, text) => {
                if self.pipe.as_ref().map(|p| p.0) == Some(id) {
                    self.k.online = true; // à la première réponse : un tube ouvert ne prouve pas que l'app est vivante
                    self.on_app_line(&text);
                }
            }
            Ev::PipeDown(id) => {
                if self.pipe.as_ref().map(|p| p.0) != Some(id) {
                    return;
                }
                self.pipe = None;
                if !self.k.online {
                    return;
                }
                self.k.online = false;
                self.reset_app_state();
                self.render_all();
            }
            Ev::Repeat(ctx) => self.on_repeat(&ctx),
            Ev::CallHold(ctx) => self.on_call_hold(&ctx),
            Ev::SdClosed => {}
        }
    }

    // ---------- Stream Deck (WebSocket) ----------

    pub fn send(&self, message: Value) {
        let _ = self.out.send(message.to_string());
    }

    pub fn sd_send(&self, event: &str, context: &str, payload: Option<Value>) {
        let mut m = json!({ "event": event, "context": context });
        if let Some(p) = payload {
            m["payload"] = p;
        }
        self.send(m);
    }

    // ---------- App (tube nommé) ----------

    fn write_pipe(&self, line: String) {
        if let Some((_, w)) = &self.pipe {
            let _ = w.send(line);
        }
    }

    pub fn app_command(&mut self, cmd: &str, id: Option<&str>, extra: Option<(&str, Value)>) {
        let mut o = json!({ "cmd": cmd });
        if let Some(id) = id {
            o["id"] = json!(id);
        }
        if let Some((k, v)) = extra {
            o[k] = v;
        }
        let line = o.to_string();
        if self.pipe.is_some() {
            return self.write_pipe(line);
        }
        // App fermée : on la lance (une fois toutes les 15 s max) et on garde la commande en attente
        self.pending = vec![line];
        self.launch_app();
    }

    fn launch_app(&mut self) {
        if self.launched_at.map(|t| t.elapsed() < Duration::from_secs(15)).unwrap_or(false) {
            return;
        }
        self.launched_at = Some(Instant::now());
        let Ok(appdata) = std::env::var("APPDATA") else { return };
        let Ok(exe) = std::fs::read_to_string(std::path::Path::new(&appdata).join("APBCPlus").join("app-path.txt")) else { return }; // l'app n'a jamais été lancée
        let exe = exe.trim();
        // Ce fichier pourrait être modifié : on ne lance que Ondes.exe, sur un disque local (pas de partage réseau)
        let b = exe.as_bytes();
        let local = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
        let path = std::path::Path::new(exe);
        let name_ok = path.file_name().map(|n| APP_EXE_NAMES.contains(&n.to_string_lossy().to_lowercase().as_str())).unwrap_or(false);
        if !local || !name_ok || !path.is_file() {
            return;
        }
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new(path).arg("--tray").creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */).spawn();
    }
}

// ---------- Lecture prudente du JSON ----------

pub fn s(v: &Value, max: usize) -> Option<String> {
    v.as_str().map(|s| s.chars().take(max).collect())
}

pub fn boolean(v: &Value) -> bool {
    v.as_bool().unwrap_or(false)
}

pub fn num(v: &Value, min: f64, max: f64) -> Option<f64> {
    v.as_f64().filter(|d| d.is_finite()).map(|d| d.clamp(min, max))
}

pub fn int(v: &Value) -> Option<i32> {
    v.as_i64().and_then(|i| i32::try_from(i).ok())
}

const MAX_ART_BASE64: usize = 2 * 1024 * 1024; // image de touche (PNG 144 px) : bien moins en pratique

pub fn b64(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    let body = s.trim_end_matches('=');
    let ok = !s.is_empty()
        && s.len() <= MAX_ART_BASE64
        && s.len() - body.len() <= 2
        && !body.is_empty()
        && body.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/');
    ok.then(|| s.to_string())
}

/// « 0123456789AB » (identifiant de pochette).
pub fn is_art_id(s: &str) -> bool {
    s.len() == 12 && s.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_app_values() {
        assert!(is_art_id("0123456789AB") && !is_art_id("0123456789ab") && !is_art_id("12"));
        assert!(b64(&json!("iVBORw0KGgo=")).is_some());
        assert!(b64(&json!("abc$")).is_none() && b64(&json!("===")).is_none());
        assert_eq!(num(&json!(150), 0.0, 100.0), Some(100.0));
        assert_eq!(s(&json!("abcdef"), 3).as_deref(), Some("abc"));
    }
}
