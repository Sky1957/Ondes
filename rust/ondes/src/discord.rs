//! Statut Discord « Écoute … » avec la musique de l'iPhone : titre, artiste, pochette et barre de
//! progression. Passe par le canal local de Discord (tube ou socket discord-ipc-N) : rien ne transite par
//! Ondes en ligne, c'est Discord qui publie le statut. Nécessite l'ID d'une application Discord.
//!
//! Tourne dans sa propre tâche (tokio) : le fil d'interface lui envoie l'état de la musique.

use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
#[cfg(target_os = "linux")]
use tokio::net::UnixStream as Pipe;
#[cfg(windows)]
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient as Pipe};
use tokio::sync::{mpsc, watch};

const BURST_COUNT: usize = 5; // limite de Discord : 5 mises à jour / 20 s
const BURST_WINDOW: Duration = Duration::from_secs(20);
const RETRY_INTERVAL: Duration = Duration::from_secs(10); // après un échec de connexion
const CLOSED_RETRY_INTERVAL: Duration = Duration::from_secs(5); // Discord fermé : on guette son tube

/// Ce que le fil d'interface envoie à la tâche Discord.
#[derive(Clone, Default)]
pub struct Snapshot {
    pub presence: bool,
    pub client_id: Option<String>,
    pub available: bool,
    pub playing: bool,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub app: Option<String>,
    pub elapsed: f64,
    pub rate: f64,
    pub at: Option<Instant>,
    pub duration: Option<f64>,
    pub image_url: Option<String>,
    /// Page Apple Music exacte ; sans elle, le bouton ouvre une recherche Apple Music.
    pub apple_url: Option<String>,
    /// Pochette ou lien Apple Music encore en cours de recherche.
    pub art_pending: bool,
    /// Incrémenté quand un réglage change : on efface ou on republie aussitôt.
    pub refresh: u64,
}

impl Snapshot {
    fn elapsed_now(&self) -> f64 {
        let e = self.elapsed + self.at.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0) * self.rate;
        match self.duration {
            Some(d) => e.min(d).max(0.0),
            None => e.max(0.0),
        }
    }
}

/// État lisible (diagnostic, menu).
#[derive(Default)]
pub struct Status {
    pub connected: bool,
    pub user: Option<String>,
    pub error: Option<String>,
    pub last_sent: Option<String>,
    pub log: VecDeque<String>,
    last_note: Option<String>,
}

pub struct Discord {
    tx: watch::Sender<Snapshot>,
    pub status: Arc<Mutex<Status>>,
}

pub fn is_valid_client_id(id: Option<&str>) -> bool {
    id.map(|s| (15..=22).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).unwrap_or(false)
}

impl Discord {
    pub fn start() -> Discord {
        let (tx, rx) = watch::channel(Snapshot::default());
        let status = Arc::new(Mutex::new(Status::default()));
        tokio::spawn(Task::new(status.clone()).run(rx));
        Discord { tx, status }
    }

    pub fn push(&self, mut s: Snapshot) {
        s.refresh = self.tx.borrow().refresh;
        self.tx.send_replace(s);
    }

    /// Réglage modifié : on efface ou on republie aussitôt.
    pub fn refresh(&self) {
        self.tx.send_modify(|s| s.refresh += 1);
    }

    /// État lisible pour le menu : « connecté », « Discord fermé »…
    pub fn state(&self, presence: bool) -> String {
        let s = self.status.lock().unwrap();
        if !presence {
            "désactivé".into()
        } else if s.connected {
            "connecté".into()
        } else {
            s.error.clone().unwrap_or_else(|| "connexion…".into())
        }
    }

    pub fn status_json(&self, presence: bool) -> Value {
        let s = self.status.lock().unwrap();
        json!({ "enabled": presence, "connected": s.connected, "user": s.user, "error": s.error, "lastSent": s.last_sent, "log": s.log })
    }
}

enum ConnEvent {
    Closed(u64, String),
    Error(u64, String),
}

struct Conn {
    epoch: u64,
    writer: Arc<tokio::sync::Mutex<WriteHalf<Pipe>>>,
    reader: tokio::task::AbortHandle,
}

/// La lecture garde le tube ouvert : sans l'arrêter, l'ancienne connexion (et son statut) resterait chez Discord.
impl Drop for Conn {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

struct Task {
    status: Arc<Mutex<Status>>,
    conn: Option<Conn>,
    epoch: u64,
    connected_for: Option<String>,
    sent_key: Option<String>,
    sends: VecDeque<Instant>,
    last_attempt: Option<Instant>,
    retry_after: Duration,
    track: Option<String>,
    track_since: Instant,
    paused_since: Option<Instant>,
    seen_refresh: u64,
    events: (mpsc::Sender<ConnEvent>, mpsc::Receiver<ConnEvent>),
}

impl Task {
    fn new(status: Arc<Mutex<Status>>) -> Task {
        Task {
            status,
            conn: None,
            epoch: 0,
            connected_for: None,
            sent_key: None,
            sends: VecDeque::new(),
            last_attempt: None,
            retry_after: Duration::ZERO,
            track: None,
            track_since: Instant::now(),
            paused_since: None,
            seen_refresh: 0,
            events: mpsc::channel(16),
        }
    }

    /// Note un événement (une seule fois de suite : Discord fermé ne remplit pas le journal).
    fn note(&self, s: &str) {
        let mut st = self.status.lock().unwrap();
        if st.last_note.as_deref() == Some(s) {
            return;
        }
        st.last_note = Some(s.to_string());
        st.log.push_back(format!("{} {s}", crate::log::timestamp(false)));
        while st.log.len() > 20 {
            st.log.pop_front();
        }
        crate::log::write("discord", s);
    }

    fn set_error(&self, e: Option<String>) {
        self.status.lock().unwrap().error = e;
    }

    fn connected(&self) -> bool {
        self.conn.is_some()
    }

    async fn run(mut self, mut rx: watch::Receiver<Snapshot>) {
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_millis(500), Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                r = rx.changed() => if r.is_err() { break },
                Some(ev) = self.events.1.recv() => match ev {
                    ConnEvent::Closed(epoch, reason) => if self.conn.as_ref().map(|c| c.epoch) == Some(epoch) {
                        // Reconnexion aussitôt (Discord redémarré, mis à jour…)
                        self.note(&reason);
                        self.drop_conn();
                        self.last_attempt = None;
                    },
                    ConnEvent::Error(epoch, message) => if self.conn.as_ref().map(|c| c.epoch) == Some(epoch) {
                        self.note(&format!("erreur : {message}"));
                        self.set_error(Some(message));
                        self.sent_key = None;
                    },
                },
            }
            let snap = rx.borrow_and_update().clone();
            if snap.refresh != self.seen_refresh {
                self.seen_refresh = snap.refresh;
                if self.connected_for.is_some() && self.connected_for != client_id(&snap) {
                    self.drop_conn();
                }
                self.sends.clear();
                self.last_attempt = None;
            }
            self.update(&snap).await;
        }
        self.drop_conn();
    }

    async fn update(&mut self, snap: &Snapshot) {
        let id = client_id(snap);
        if !(snap.presence && is_valid_client_id(id.as_deref())) {
            if self.connected() {
                self.send_activity(None, "off".into()).await;
                self.drop_conn();
            }
            self.note(if snap.presence { "aucun ID d'application valide" } else { "désactivé dans le menu" });
            return;
        }
        // L'app de musique a changé et porte sa propre application Discord : on se reconnecte avec elle
        if self.connected() && self.connected_for != id {
            self.send_activity(None, "off".into()).await;
            self.drop_conn();
            self.last_attempt = None;
        }
        if !self.connected() {
            if self.last_attempt.map(|t| t.elapsed() > self.retry_after).unwrap_or(true) {
                self.try_connect(id.unwrap()).await;
                if self.connected() {
                    Box::pin(self.update(snap)).await; // publie tout de suite le morceau en cours
                }
            }
            return;
        }

        let (activity, key) = build_activity(snap);
        // Entre deux morceaux, l'iPhone se dit « en pause » une fraction de seconde : on n'affiche la pause
        // qu'après 3 s (chaque envoi recharge toute la carte, et Discord limite les mises à jour).
        if key.starts_with("paused|") && self.sent_key.as_deref().map(|k| k.starts_with("play|")).unwrap_or(false) {
            match self.paused_since {
                None => {
                    self.paused_since = Some(Instant::now());
                    return;
                }
                Some(t) if t.elapsed() < Duration::from_secs(3) => return,
                _ => {}
            }
        } else if !key.starts_with("paused|") {
            self.paused_since = None;
        }
        if Some(&key) == self.sent_key.as_ref() {
            return;
        }
        // Nouveau morceau : on attend sa pochette (2 s max) pour tout publier en un seul envoi,
        // sinon la limite de Discord retarderait l'image de plusieurs secondes.
        let track = format!("{}|{}", snap.artist.clone().unwrap_or_default(), snap.title.clone().unwrap_or_default());
        if self.track.as_ref() != Some(&track) {
            self.track = Some(track);
            self.track_since = Instant::now();
        }
        if activity.is_some() && snap.art_pending && self.track_since.elapsed() < Duration::from_secs(2) {
            return;
        }
        while self.sends.front().map(|t| t.elapsed() > BURST_WINDOW).unwrap_or(false) {
            self.sends.pop_front();
        }
        if self.sends.len() >= BURST_COUNT {
            return; // le prochain tic enverra la dernière version
        }
        self.send_activity(activity, key).await;
    }

    async fn try_connect(&mut self, client_id: String) {
        self.last_attempt = Some(Instant::now());
        let pipes = discord_pipes();
        if pipes.is_empty() {
            self.set_error(Some("Discord fermé".into()));
            self.note("Discord n'est pas lancé : en attente");
            self.retry_after = CLOSED_RETRY_INTERVAL;
            return;
        }
        self.retry_after = RETRY_INTERVAL;
        self.note("connexion à Discord…");
        let mut failure: Option<String> = None;
        for path in pipes {
            let i = path.rsplit('-').next().unwrap_or("?");
            let pipe = match open_pipe(&path).await {
                Ok(p) => p,
                Err(e) => {
                    failure.get_or_insert(format!("tube {i} : {e}"));
                    continue;
                }
            };
            let (mut reader, writer) = tokio::io::split(pipe);
            let writer = Arc::new(tokio::sync::Mutex::new(writer));
            // Discord peut ouvrir son tube sans jamais répondre (démarrage, mise à jour) : 5 s maximum
            let hello = async {
                write_frame(&writer, 0, &json!({ "v": 1, "client_id": client_id })).await?;
                read_frame(&mut reader).await
            };
            let (op, msg) = match tokio::time::timeout(Duration::from_secs(5), hello).await {
                Ok(Ok(r)) => r,
                _ => {
                    failure = Some("Discord ne répond pas".into());
                    continue;
                }
            };
            if op != 1 || msg.get("evt").and_then(|v| v.as_str()) != Some("READY") {
                let e = msg.pointer("/data/message").and_then(|v| v.as_str()).unwrap_or("Connexion refusée par Discord").to_string();
                self.note(&format!("refusé : {e}"));
                self.set_error(Some(e));
                return; // mauvais ID d'application : inutile d'essayer les autres tubes
            }
            let user = msg.pointer("/data/user/username").and_then(|v| v.as_str()).map(|s| s.to_string());
            self.note(&format!("connecté (tube {i}{})", user.as_ref().map(|u| format!(", compte {u}")).unwrap_or_default()));
            self.epoch += 1;
            {
                let mut st = self.status.lock().unwrap();
                st.connected = true;
                st.user = user;
                st.error = None;
            }
            let reader = tokio::spawn(read_loop(self.epoch, reader, writer.clone(), self.events.0.clone())).abort_handle();
            self.conn = Some(Conn { epoch: self.epoch, writer, reader });
            self.connected_for = Some(client_id.clone());
            self.sent_key = None;
            return;
        }
        let e = failure.unwrap_or_else(|| "Aucun tube Discord disponible".into());
        self.note(&format!("échec : {e}"));
        self.set_error(Some(e));
    }

    async fn send_activity(&mut self, activity: Option<Value>, key: String) {
        let Some(writer) = self.conn.as_ref().map(|c| c.writer.clone()) else { return };
        self.sends.push_back(Instant::now());
        self.status.lock().unwrap().last_sent = Some(format!("{} {key}", crate::log::clock_ms()));
        self.sent_key = Some(key);
        let mut args = json!({ "pid": std::process::id() });
        if let Some(a) = activity {
            args["activity"] = a;
        }
        let nonce = format!("{:x}-{}", SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0), self.sends.len());
        if let Err(e) = write_frame(&writer, 1, &json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": nonce })).await {
            self.note(&format!("envoi échoué : {e}"));
            self.drop_conn();
            self.last_attempt = None;
        }
    }

    fn drop_conn(&mut self) {
        self.conn = None;
        self.sent_key = None;
        self.connected_for = None;
        let mut st = self.status.lock().unwrap();
        st.connected = false;
    }
}

/// Discord affiche le nom de l'application qui publie le statut : une application par app de musique
/// si elle est configurée, sinon l'application réglée, sinon celle d'Ondes.
fn client_id(s: &Snapshot) -> Option<String> {
    s.client_id.clone()
}

#[cfg(target_os = "linux")]
async fn open_pipe(path: &str) -> std::io::Result<Pipe> {
    Pipe::connect(path).await
}

#[cfg(windows)]
async fn open_pipe(name: &str) -> std::io::Result<Pipe> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match ClientOptions::new().open(name) {
            Ok(p) => return Ok(p),
            Err(e) if e.raw_os_error() == Some(231) && Instant::now() < deadline => tokio::time::sleep(Duration::from_millis(100)).await, // ERROR_PIPE_BUSY
            Err(e) => return Err(e),
        }
    }
}

/// Lit les réponses (sinon le tube se remplit) et retient les erreurs.
async fn read_loop(epoch: u64, mut reader: ReadHalf<Pipe>, writer: Arc<tokio::sync::Mutex<WriteHalf<Pipe>>>, events: mpsc::Sender<ConnEvent>) {
    let reason = loop {
        match read_frame(&mut reader).await {
            Ok((2, msg)) => break format!("Discord a fermé la connexion ({})", msg.get("message").and_then(|v| v.as_str()).unwrap_or("sans raison")),
            Ok((3, msg)) => {
                // ping → pong
                if write_frame(&writer, 4, &msg).await.is_err() {
                    break "connexion fermée par Discord".into();
                }
            }
            Ok((_, msg)) => {
                if msg.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
                    let m = msg.pointer("/data/message").and_then(|v| v.as_str()).unwrap_or("Erreur Discord").to_string();
                    let _ = events.send(ConnEvent::Error(epoch, m)).await;
                }
            }
            Err(e) => break format!("lecture : {e}"),
        }
    };
    let _ = events.send(ConnEvent::Closed(epoch, reason)).await;
}

/// Trame « opcode (int32), longueur (int32), JSON ». Une écriture ne doit jamais bloquer indéfiniment.
async fn write_frame(writer: &tokio::sync::Mutex<WriteHalf<Pipe>>, op: i32, payload: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(payload)?;
    let mut frame = Vec::with_capacity(8 + body.len());
    frame.extend(op.to_le_bytes());
    frame.extend((body.len() as i32).to_le_bytes());
    frame.extend(body);
    let write = async {
        let mut w = writer.lock().await;
        w.write_all(&frame).await?;
        w.flush().await
    };
    tokio::time::timeout(Duration::from_secs(5), write).await.map_err(|_| std::io::Error::other("délai dépassé"))?
}

async fn read_frame(reader: &mut ReadHalf<Pipe>) -> std::io::Result<(i32, Value)> {
    let mut head = [0u8; 8];
    reader.read_exact(&mut head).await?;
    let op = i32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = i32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    if !(0..=64 * 1024).contains(&len) {
        return Err(std::io::Error::other("Trame Discord invalide"));
    }
    let mut body = vec![0u8; len as usize];
    reader.read_exact(&mut body).await?;
    Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// Tubes « discord-ipc-N » ouverts par Discord (lister le dossier des tubes ne s'y connecte pas).
#[cfg(windows)]
fn discord_pipes() -> Vec<String> {
    let path = |n: u32| format!(r"\\.\pipe\discord-ipc-{n}");
    let Ok(dir) = std::fs::read_dir(r"\\.\pipe\") else { return (0..10).map(path).collect() }; // liste impossible : on les essaie tous
    let mut found: Vec<u32> = dir
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            name.strip_prefix("discord-ipc-").and_then(|n| n.parse::<u32>().ok()).filter(|n| *n < 10)
        })
        .collect();
    found.sort();
    found.dedup();
    found.into_iter().map(path).collect()
}

/// Sockets « discord-ipc-N » ouverts par Discord, y compris installé en Flatpak ou en Snap.
#[cfg(target_os = "linux")]
fn discord_pipes() -> Vec<String> {
    let root = std::path::PathBuf::from(["XDG_RUNTIME_DIR", "TMPDIR"].iter().find_map(std::env::var_os).unwrap_or("/tmp".into()));
    let mut found = Vec::new();
    for sub in ["", "app/com.discordapp.Discord", "app/com.discordapp.DiscordCanary", "app/dev.vencord.Vesktop", ".flatpak/com.discordapp.Discord/xdg-run", ".flatpak/dev.vencord.Vesktop/xdg-run", "snap.discord"] {
        found.extend((0..10).map(|n| root.join(sub).join(format!("discord-ipc-{n}"))).filter(|p| p.exists()).map(|p| p.display().to_string()));
    }
    found
}

/// Activité « Écoute » pour le morceau en cours, y compris en pause (position figée, sans barre de temps
/// qui continuerait d'avancer), ou None (aucun morceau : statut effacé).
fn build_activity(m: &Snapshot) -> (Option<Value>, String) {
    let title = m.title.clone().unwrap_or_default();
    if !m.available || title.trim().is_empty() {
        return (None, "none".into());
    }
    let paused = !m.playing;
    let title = fit(&title);
    let artist = fit(m.artist.as_deref().filter(|a| !a.trim().is_empty()).or(m.app.as_deref()).unwrap_or("iPhone"));
    let mut activity = json!({
        "type": 2,                // « Écoute »
        "status_display_type": 2, // liste des membres : « Écoute <titre> » (la ligne de l'artiste porte le temps)
        "details": title,
        "state": artist,
    });
    let link = m.apple_url.clone().unwrap_or_else(|| crate::search::apple_search_url(m.artist.as_deref().unwrap_or(""), m.title.as_deref().unwrap_or("")));
    activity["buttons"] = json!([{ "label": "Écouter sur Apple Music", "url": link }]);
    let mut start: Option<i64> = None;
    let mut tick = 0i64;
    let el = m.elapsed_now();
    let dur = m.duration.filter(|d| d.is_finite() && *d > 0.0);
    if paused {
        activity["state"] = json!(fit(&match dur {
            Some(d) => format!("{artist} · En pause · {} / {}", clock(el.min(d)), clock(d)),
            None => format!("{artist} · En pause"),
        }));
        tick = el as i64;
    } else if let Some(d) = dur {
        // La petite carte des salons vocaux n'affiche pas la barre de temps : on écrit la position dans
        // la ligne de l'artiste, renvoyée toutes les 10 s (Discord limite à 5 mises à jour / 20 s)
        let el = el.clamp(0.0, d);
        activity["state"] = json!(fit(&format!("{artist} · {} / {}", clock(el), clock(d))));
        tick = (el / 10.0) as i64;
        // En secondes : le tube local de Discord attend des secondes
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let s = now - el.round() as i64;
        start = Some(s);
        activity["timestamps"] = json!({ "start": s, "end": s + d.round() as i64 });
    }
    let mut assets = serde_json::Map::new();
    if let Some(url) = &m.image_url {
        assets.insert("large_image".into(), json!(small_image(url)));
    }
    if let Some(album) = m.album.as_deref().filter(|a| !a.trim().is_empty()) {
        assets.insert("large_text".into(), json!(fit(album)));
    }
    if !assets.is_empty() {
        activity["assets"] = Value::Object(assets);
    }
    // Clé de comparaison : un décalage de moins de 3 s de la position ne justifie pas un envoi
    let key = format!(
        "{}|{title}|{artist}|{}|{}|{link}|{}|{tick}",
        if paused { "paused" } else { "play" },
        m.image_url.clone().unwrap_or_default(),
        m.album.clone().unwrap_or_default(),
        start.unwrap_or(0) / 3
    );
    (Some(activity), key)
}

/// Version 300 px de la pochette : Discord l'affiche petit et la récupère plus vite.
fn small_image(url: &str) -> String {
    url.replace("/600x600bb.", "/300x300bb.").replace("/600x600-", "/300x300-").replace("/front-500", "/front-250")
}

pub fn clock(seconds: f64) -> String {
    let t = seconds.floor().clamp(0.0, 359_999.0) as i64;
    let (h, m, s) = (t / 3600, t % 3600 / 60, t % 60);
    if h >= 1 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Discord exige 2 à 128 caractères.
fn fit(s: &str) -> String {
    let s = s.trim();
    let mut out: String = s.to_string();
    if s.chars().count() > 128 {
        out = s.chars().take(127).collect::<String>() + "…";
    }
    if out.chars().count() < 2 {
        out.push(' ');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(fit("a"), "a ");
        assert_eq!(fit(&"x".repeat(200)).chars().count(), 128);
        assert!(is_valid_client_id(Some("1561137505183731814")));
        assert!(!is_valid_client_id(Some("abc")));
    }

    #[test]
    fn paused_activity_keeps_position() {
        let s = Snapshot { available: true, playing: false, title: Some("Titre".into()), artist: Some("Artiste".into()), elapsed: 61.0, duration: Some(180.0), ..Default::default() };
        let (a, key) = build_activity(&s);
        let a = a.unwrap();
        assert_eq!(a["state"], "Artiste · En pause · 1:01 / 3:00");
        assert!(a.get("timestamps").is_none() && key.starts_with("paused|"));
        assert_eq!(a["buttons"][0]["url"], "https://music.apple.com/fr/search?term=Artiste%20Titre");
        let (a, key2) = build_activity(&Snapshot { apple_url: Some("https://music.apple.com/x".into()), ..s });
        assert!(a.unwrap()["buttons"][0]["url"] == "https://music.apple.com/x" && key2 != key); // lien trouvé après coup : renvoyé
        let none = build_activity(&Snapshot::default());
        assert!(none.0.is_none() && none.1 == "none");
    }
}
