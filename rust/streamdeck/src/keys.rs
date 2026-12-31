//! Touches : état reçu de l'app, appuis, animations et rendu.

use crate::art::{self, CallLook, Conn};
use crate::{Ev, Plugin, b64, boolean, int, is_art_id, num, s};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::task::AbortHandle;

const TOGGLE: &str = "com.sky.apbcplus.toggle";
const AUTO: &str = "com.sky.apbcplus.auto";
const PANEL: &str = "com.sky.apbcplus.panel";
const VOL_UP: &str = "com.sky.apbcplus.volup";
const VOL_DOWN: &str = "com.sky.apbcplus.voldown";
const MUTE: &str = "com.sky.apbcplus.mute";
const PLAY: &str = "com.sky.apbcplus.play";
const NEXT: &str = "com.sky.apbcplus.next";
const PREV: &str = "com.sky.apbcplus.prev";
const COVER: &str = "com.sky.apbcplus.cover";
const BATTERY: &str = "com.sky.apbcplus.battery";
const SIRI: &str = "com.sky.apbcplus.siri";
const SKIP_FWD: &str = "com.sky.apbcplus.skipfwd";
const SKIP_BACK: &str = "com.sky.apbcplus.skipback";
const SHUFFLE: &str = "com.sky.apbcplus.shuffle";
const REPEAT: &str = "com.sky.apbcplus.repeat";
const LIKE: &str = "com.sky.apbcplus.like";
const CALL: &str = "com.sky.apbcplus.call";
// Page Appel (profil fourni avec l'addon, affiché pendant la sonnerie)
const ANSWER: &str = "com.sky.apbcplus.answer";
const DECLINE: &str = "com.sky.apbcplus.decline";
const CALLER: &str = "com.sky.apbcplus.caller";
const SILENCE: &str = "com.sky.apbcplus.silence";
const CALL_UP: &str = "com.sky.apbcplus.callup";
const CALL_DOWN: &str = "com.sky.apbcplus.calldown";
const CALL_END: &str = "com.sky.apbcplus.callend";
const CALL_PROFILE: &str = "Ondes Appel";

fn media_action(action: &str) -> Option<&'static str> {
    match action {
        PLAY => Some("toggle"),
        NEXT => Some("next"),
        PREV => Some("previous"),
        SKIP_FWD => Some("skipforward"),
        SKIP_BACK => Some("skipbackward"),
        SHUFFLE => Some("shuffle"),
        REPEAT => Some("repeat"),
        LIKE => Some("like"),
        _ => None,
    }
}

/// Rangée Reculer | Lecture | Avancer : la barre de progression s'étend sur les trois touches.
const PROGRESS_ROW: [&str; 3] = [SKIP_BACK, PLAY, SKIP_FWD];
/// Colonne Volume + / Couper le son / Volume − (de haut en bas) : le curseur s'étend sur les trois touches.
const VOLUME_COLUMN: [&str; 3] = [VOL_UP, MUTE, VOL_DOWN];
const LOW_BATTERY: i32 = 20; // comme Ondes : alerte et anneau rouge
const DECLINE_HOLD_MS: u64 = 600; // appel : appui court = décrocher, maintenir = refuser
const VOLUME_STEP: i32 = 5;
const PRESS_IN_MS: f64 = 80.0;
const PRESS_OUT_MS: f64 = 200.0;
const POP_MS: f64 = 260.0;
const SLIDE_MS: f64 = 260.0;
const ACTION_MS: f64 = 550.0;
const MUTE_MS: f64 = 450.0;
const STATES: [&str; 4] = ["connected", "connecting", "disconnected", "error"];

#[derive(Clone, PartialEq)]
pub struct Position {
    device: String,
    column: i32,
    row: i32,
}

#[derive(Clone, PartialEq)]
pub struct Device {
    id: String,
    name: String,
    state: String,
    auto: bool,
}

#[derive(Default)]
pub struct CallInfo {
    available: bool,
    ringing: bool,
    active: bool, // décroché, en cours
    caller: Option<String>,
}

pub struct CoverArt {
    id: String,
    playing: String,
    paused: String,
}

#[derive(Default)]
pub struct MediaInfo {
    available: bool,
    /// Android sous Windows : lecture et pistes seulement.
    basic: bool,
    playing: bool,
    title: Option<String>,
    artwork_id: Option<String>,
    elapsed: f64,
    rate: f64,
    duration: Option<f64>,
    accent: Option<(u8, u8, u8)>,
    shuffle: u8,
    repeat: u8,
}

/// Une touche posée sur le Stream Deck.
pub struct Key {
    action: String,
    settings: Value,
    pos: Option<Position>,
    alert_pending: bool,
    declined: bool,
    repeat: Option<AbortHandle>,
    call_hold: Option<AbortHandle>,
    // Dernier rendu envoyé : on n'envoie au logiciel Stream Deck que ce qui change
    last_image: Option<String>,
    last_title: Option<String>,
    // Animations : appui, « pop » quand Lecture/Pause change, glissement du curseur de volume
    press_down: Option<Instant>,
    press_up: Option<Instant>,
    pop_at: Option<Instant>,
    level_at: Option<Instant>,
    action_at: Option<Instant>,
    last_playing: Option<bool>,
    level_from: f64,
    level_to: f64,
}

impl Key {
    fn stop_timers(&mut self) {
        if let Some(h) = self.repeat.take() {
            h.abort();
        }
        if let Some(h) = self.call_hold.take() {
            h.abort();
        }
    }
}

/// État reçu de l'app et touches posées.
pub struct State {
    contexts: HashMap<String, Key>,
    pub online: bool,
    devices: Vec<Device>,
    volume: Option<i32>, // 0-100, None si aucun son de téléphone sur le PC
    muted: bool,
    battery: Option<i32>,
    siri: (bool, bool),
    call: CallInfo,
    /// Début de l'appel en cours (chrono de la page Appel).
    in_call: Option<Instant>,
    /// Page Appel fermée à la main pendant cette sonnerie : on ne la rouvre pas.
    page_dismissed: bool,
    media: MediaInfo,
    clock_at: Instant, // moment de réception de la position (extrapolée ensuite)
    art: Option<CoverArt>,
    art_requested: Option<String>,
    art_requested_at: Option<Instant>,
    logo: Option<String>,
    // Animation de coupure : la couleur du curseur glisse vers le gris (ou en revient) et le remplissage « respire »
    mute_at: Option<Instant>,
    last_muted: Option<bool>,
}

impl Default for State {
    fn default() -> State {
        State {
            contexts: HashMap::new(),
            online: false,
            devices: Vec::new(),
            volume: None,
            muted: false,
            battery: None,
            siri: (false, false),
            call: CallInfo::default(),
            in_call: None,
            page_dismissed: false,
            media: MediaInfo::default(),
            clock_at: Instant::now(),
            art: None,
            art_requested: None,
            art_requested_at: None,
            logo: None,
            mute_at: None,
            last_muted: None,
        }
    }
}

fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Phase d'une boucle de `seconds` secondes (0 à 1).
fn phase(seconds: f64) -> f64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    t % seconds / seconds
}

fn ease_out(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Léger dépassement puis retour (apparition qui « rebondit »).
fn ease_out_back(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    let c = 1.7;
    1.0 + (c + 1.0) * (t - 1.0).powi(3) + c * (t - 1.0).powi(2)
}

/// Heure locale « HH:mm:ss ».
fn now_clock() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

fn clock(seconds: f64) -> String {
    let s = seconds.floor().max(0.0) as i64;
    let (h, m) = (s / 3600, s % 3600 / 60);
    if h > 0 { format!("{h}:{m:02}:{:02}", s % 60) } else { format!("{m}:{:02}", s % 60) }
}

/// Titre sur 2 lignes courtes (les touches font 72 px de large).
fn wrap_title(text: &str) -> String {
    let t: Vec<char> = text.trim().chars().collect();
    if t.len() <= 11 {
        return t.iter().collect();
    }
    let cut = t[..12].iter().rposition(|c| *c == ' ');
    let first: String = match cut {
        Some(c) if c > 3 => t[..c].iter().collect(),
        _ => t[..11].iter().collect(),
    };
    let first = first.trim().to_string();
    let rest: Vec<char> = t[first.chars().count()..].iter().collect::<String>().trim().chars().collect();
    let rest: String = if rest.len() > 11 { rest[..10].iter().collect::<String>() + "…" } else { rest.iter().collect() };
    format!("{first}\n{rest}")
}

/// « Marie Dupont » → « MD » ; None pour un numéro (pas d'initiales à montrer).
fn initials(name: &str) -> Option<String> {
    let words: Vec<&str> = name.split_whitespace().filter(|w| w.chars().next().map(|c| c.is_alphabetic()).unwrap_or(false)).collect();
    if words.is_empty() {
        return None;
    }
    Some(words.iter().take(2).filter_map(|w| w.chars().next()).flat_map(|c| c.to_uppercase()).collect())
}

fn short_name(name: &str) -> String {
    if name.chars().count() > 10 { name.chars().take(9).collect::<String>() + "…" } else { name.to_string() }
}

/// Progression arrondie au demi-pourcent : la barre bouge à chaque pixel, sans renvoyer l'image pour rien.
fn snap(pct: f64) -> f64 {
    (pct * 2.0).round() / 2.0
}

/// Avancement de l'animation propre à la touche (0 à 1), ou None si elle est finie.
fn action_progress(k: &mut Key) -> Option<f64> {
    let at = k.action_at?;
    let t = ms_since(at) / ACTION_MS;
    if t < 1.0 {
        return Some(t);
    }
    k.action_at = None;
    None
}

/// Enfoncement de la touche (0 à 1) : vite à l'appui, en douceur au relâchement.
fn press_amount(k: &mut Key) -> f64 {
    let Some(down) = k.press_down else { return 0.0 };
    let held_ms = k.press_up.unwrap_or_else(Instant::now).saturating_duration_since(down).as_secs_f64() * 1000.0;
    let reached = (held_ms / PRESS_IN_MS).min(1.0);
    let Some(up) = k.press_up else { return ease_out(reached) };
    let t = ms_since(up) / PRESS_OUT_MS;
    if t >= 1.0 {
        k.press_down = None;
        k.press_up = None;
        return 0.0;
    }
    ease_out(reached) * (1.0 - ease_out(t))
}

/// Niveau affiché du curseur : glisse vers le nouveau niveau au lieu de sauter.
fn slide_level(k: &mut Key, target: f64) -> f64 {
    let shown = match k.level_at {
        Some(at) => k.level_from + (k.level_to - k.level_from) * ease_out(ms_since(at) / SLIDE_MS),
        None => target,
    };
    if k.level_to < 0.0 {
        k.level_to = target; // premier affichage : pas d'animation
        return target;
    }
    if (target - k.level_to).abs() > 0.01 {
        k.level_from = shown;
        k.level_to = target;
        k.level_at = Some(Instant::now());
        return shown;
    }
    if k.level_at.map(|a| ms_since(a) >= SLIDE_MS).unwrap_or(false) {
        k.level_at = None;
    }
    shown
}

impl State {
    fn device_for(&self, k: &Key) -> Option<&Device> {
        if let Some(id) = s(&k.settings["deviceId"], 512).filter(|i| !i.is_empty()) {
            if let Some(d) = self.devices.iter().find(|d| d.id == id) {
                return Some(d);
            }
        }
        self.devices.iter().find(|d| d.state == "connected").or_else(|| self.devices.iter().find(|d| d.auto)).or(self.devices.first())
    }

    /// Couleur de la pochette (thème dynamique), sinon `fallback`.
    fn accent_or(&self, fallback: &str) -> String {
        match self.media.accent {
            Some((r, g, b)) if self.online && self.media.available => format!("#{r:02X}{g:02X}{b:02X}"),
            _ => fallback.to_string(),
        }
    }

    /// Partie d'une rangée/colonne complète (« left/mid/right », « top/mid/bot ») si la touche en fait partie.
    fn part(&self, k: &Key, group: &[&str; 3], horizontal: bool, names: [&'static str; 3]) -> Option<&'static str> {
        let i = group.iter().position(|a| *a == k.action)?;
        let p = k.pos.as_ref()?;
        let start = if horizontal { p.column } else { p.row } - i as i32;
        for (j, action) in group.iter().enumerate() {
            if j == i {
                continue;
            }
            let found = self.contexts.values().any(|o| {
                o.action == *action
                    && o.pos.as_ref().map(|q| q.device == p.device && if horizontal { q.row == p.row && q.column == start + j as i32 } else { q.column == p.column && q.row == start + j as i32 }).unwrap_or(false)
            });
            if !found {
                return None;
            }
        }
        Some(names[i])
    }

    fn volume_part(&self, k: &Key) -> Option<&'static str> {
        self.part(k, &VOLUME_COLUMN, false, ["top", "mid", "bot"])
    }

    fn progress_part(&self, k: &Key) -> Option<&'static str> {
        self.part(k, &PROGRESS_ROW, true, ["left", "mid", "right"])
    }

    fn track_position(&self) -> Option<(f64, f64, f64)> {
        let dur = self.media.duration?;
        if !self.online || !self.media.available {
            return None;
        }
        let el = (self.media.elapsed + self.clock_at.elapsed().as_secs_f64() * self.media.rate).clamp(0.0, dur);
        Some((el, dur, el / dur * 100.0))
    }

    fn animating(&self, k: &Key) -> bool {
        if k.press_down.is_some() || k.action_at.is_some() {
            return true;
        }
        if k.pop_at.map(|p| ms_since(p) < POP_MS).unwrap_or(false) || k.level_at.map(|l| ms_since(l) < SLIDE_MS).unwrap_or(false) {
            return true;
        }
        if self.mute_at.map(|m| ms_since(m) < MUTE_MS).unwrap_or(false) && VOLUME_COLUMN.contains(&k.action.as_str()) {
            return true;
        }
        match k.action.as_str() {
            SIRI => self.online && self.siri.1,
            CALL => self.online && self.call.ringing && !k.declined,
            ANSWER | CALLER => self.online && self.call.ringing,
            BATTERY => self.online && self.battery.is_some_and(|b| b <= LOW_BATTERY),
            TOGGLE => self.online && self.device_for(k).map(|d| d.state == "connecting").unwrap_or(false),
            _ => false,
        }
    }

    /// Logo Ondes (seule image fixe : il vient de l'icône de l'app).
    fn logo(&mut self) -> String {
        if let Some(l) = &self.logo {
            return l.clone();
        }
        use base64::Engine;
        let path = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("..").join("imgs").join("key-panel@2x.png")));
        let l = path
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b)))
            .unwrap_or_else(|| art::connection(Conn::Off, 0.0, art::BLUE));
        self.logo = Some(l.clone());
        l
    }
}

impl Plugin {
    pub fn reset_app_state(&mut self) {
        let k = &mut self.k;
        k.devices.clear();
        k.volume = None;
        k.muted = false;
        k.last_muted = None; // pas d'animation de coupure au retour de l'app
        k.battery = None;
        k.siri = (false, false);
        k.call = CallInfo::default();
        k.in_call = None;
        k.page_dismissed = false;
        k.media = MediaInfo::default();
        k.art = None;
        k.art_requested = None;
        k.art_requested_at = None;
        self.leave_call_page();
    }

    // ---------- Messages du logiciel Stream Deck ----------

    pub fn on_stream_deck_message(&mut self, text: &str) {
        let Ok(o) = serde_json::from_str::<Value>(text) else { return };
        if !o.is_object() {
            return;
        }
        let evt = s(&o["event"], 200).unwrap_or_default();
        let context = s(&o["context"], 200).unwrap_or_default();
        let action = s(&o["action"], 200).unwrap_or_default();
        let payload = &o["payload"];
        let settings = if payload["settings"].is_object() { payload["settings"].clone() } else { json!({}) };
        match evt.as_str() {
            "willAppear" => {
                // Position de la touche (absente dans une multi-action) : sert à repérer la rangée Reculer | Lecture | Avancer
                let co = &payload["coordinates"];
                let pos = match (int(&co["column"]), int(&co["row"]), s(&o["device"], 64)) {
                    (Some(column), Some(row), Some(device)) => Some(Position { device, column, row }),
                    _ => None,
                };
                let grouped = PROGRESS_ROW.contains(&action.as_str()) || VOLUME_COLUMN.contains(&action.as_str());
                let is_battery = action == BATTERY;
                if let Some(mut old) = self.k.contexts.remove(&context) {
                    old.stop_timers();
                }
                self.k.contexts.insert(
                    context.clone(),
                    Key {
                        action,
                        settings,
                        pos,
                        alert_pending: false,
                        declined: false,
                        repeat: None,
                        call_hold: None,
                        last_image: None,
                        last_title: None,
                        press_down: None,
                        press_up: None,
                        pop_at: None,
                        level_at: None,
                        action_at: is_battery.then(Instant::now), // l'anneau se remplit à l'apparition
                        last_playing: None,
                        level_from: 0.0,
                        level_to: -1.0,
                    },
                );
                if grouped { self.render_all() } else { self.render(&context) } // les voisines changent de mode
                self.send_devices_to_pi(&context);
            }
            "willDisappear" => {
                if let Some(mut gone) = self.k.contexts.remove(&context) {
                    gone.stop_timers();
                    // Touche Siri encore enfoncée quand la page change (fin d'appel…) : le relâchement n'arrivera pas
                    if gone.action == SIRI && gone.press_down.is_some() && gone.press_up.is_none() && self.k.online {
                        self.app_command("siri", None, Some(("action", json!("up"))));
                    }
                    if PROGRESS_ROW.contains(&gone.action.as_str()) || VOLUME_COLUMN.contains(&gone.action.as_str()) {
                        self.render_all(); // les voisines repassent en mode simple
                    }
                }
            }
            "didReceiveSettings" => {
                if let Some(k) = self.k.contexts.get_mut(&context) {
                    k.settings = settings;
                    self.render(&context);
                }
            }
            "deviceDidConnect" => {
                // Page Appel prévue pour les Stream Deck 15 touches (5 × 3)
                let size = &o["deviceInfo"]["size"];
                let device = s(&o["device"], 200).unwrap_or_default();
                if int(&size["columns"]) == Some(5) && int(&size["rows"]) == Some(3) && !device.is_empty() && !self.sd_devices.contains(&device) {
                    self.sd_devices.push(device);
                }
            }
            "deviceDidDisconnect" => {
                let device = s(&o["device"], 200).unwrap_or_default();
                self.sd_devices.retain(|d| *d != device);
                self.call_page.retain(|d| *d != device);
            }
            "keyDown" => self.on_key_down(&context),
            "keyUp" => self.on_key_up(&context),
            "propertyInspectorDidAppear" | "sendToPlugin" => self.send_devices_to_pi(&context),
            _ => {}
        }
    }

    // ---------- Lignes reçues de l'app (tout est validé et borné) ----------

    pub fn on_app_line(&mut self, text: &str) {
        let Ok(o) = serde_json::from_str::<Value>(text) else { return };
        match o["type"].as_str() {
            Some("status") => self.apply_status(&o),
            Some("artwork") => {
                let id = s(&o["id"], 200).filter(|i| is_art_id(i));
                self.k.art = match (id, b64(&o["playing"]), b64(&o["paused"])) {
                    (Some(id), Some(playing), Some(paused)) => Some(CoverArt { id, playing, paused }),
                    _ => None,
                };
                self.k.art_requested = None;
                self.render_all();
            }
            _ => {}
        }
    }

    fn apply_status(&mut self, o: &Value) {
        let mut devices = Vec::new();
        if let Some(list) = o["devices"].as_array() {
            for d in list.iter().take(32) {
                let Some(id) = s(&d["id"], 512).filter(|i| !i.is_empty()) else { continue };
                let state = s(&d["state"], 200).filter(|st| STATES.contains(&st.as_str())).unwrap_or_else(|| "disconnected".into());
                devices.push(Device { id, name: s(&d["name"], 100).unwrap_or_default(), state, auto: boolean(&d["auto"]) });
            }
        }
        let k = &mut self.k;
        let devices_changed = devices != k.devices;
        k.devices = devices;
        k.volume = num(&o["volume"], 0.0, 100.0).map(|v| v.round() as i32);
        k.muted = boolean(&o["muted"]);
        k.battery = num(&o["battery"], 0.0, 100.0).map(|v| v.round() as i32);
        k.siri = (boolean(&o["siri"]["available"]), boolean(&o["siri"]["active"]));
        k.call = CallInfo {
            available: boolean(&o["call"]["available"]),
            ringing: boolean(&o["call"]["ringing"]),
            active: boolean(&o["call"]["active"]),
            caller: s(&o["call"]["caller"], 64),
        };
        k.in_call = if k.call.active { k.in_call.or_else(|| Some(Instant::now())) } else { None };

        let m = &o["media"];
        k.media = if !m.is_object() {
            MediaInfo::default()
        } else {
            MediaInfo {
                available: boolean(&m["available"]),
                basic: boolean(&m["basic"]),
                playing: boolean(&m["playing"]),
                title: s(&m["title"], 200),
                artwork_id: s(&m["artworkId"], 200).filter(|i| is_art_id(i)),
                elapsed: num(&m["elapsed"], 0.0, 86400.0).unwrap_or(0.0),
                rate: num(&m["rate"], 0.0, 4.0).unwrap_or(0.0),
                duration: num(&m["duration"], 1.0, 86400.0),
                accent: s(&m["accent"], 200).filter(|a| a.len() == 7 && a.starts_with('#') && a[1..].bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))).map(|a| {
                    let h = |i: usize| u8::from_str_radix(&a[i..i + 2], 16).unwrap_or(0);
                    (h(1), h(3), h(5))
                }),
                shuffle: num(&m["shuffle"], 0.0, 2.0).map(|v| v as u8).unwrap_or(0),
                repeat: num(&m["repeat"], 0.0, 3.0).map(|v| v as u8).unwrap_or(0),
            }
        };
        k.clock_at = Instant::now();

        // Nouvelle pochette : on demande les images (envoyées à part, elles sont lourdes) ; sans réponse
        // au bout de 5 s (réponse perdue), on redemande
        if let Some(art_id) = k.media.artwork_id.clone() {
            let have = k.art.as_ref().map(|a| a.id == art_id).unwrap_or(false);
            let stale = k.art_requested.as_ref() != Some(&art_id) || k.art_requested_at.map(|t| t.elapsed() > Duration::from_secs(5)).unwrap_or(true);
            if !have && stale {
                k.art_requested = Some(art_id);
                k.art_requested_at = Some(Instant::now());
                self.app_command("artwork", None, None);
            }
        }
        self.update_call_page();
        self.render_all();
        if devices_changed {
            let ctxs: Vec<String> = self.k.contexts.keys().cloned().collect();
            for c in ctxs {
                self.send_devices_to_pi(&c);
            }
        }
    }

    /// Page Appel pendant la sonnerie et pendant l'appel (décroché ici ou sur l'iPhone) ; elle se ferme
    /// à la fin de l'appel, ou avant avec la touche Fermer.
    fn update_call_page(&mut self) {
        let k = &mut self.k;
        if k.call.ringing || k.call.active {
            if !k.page_dismissed {
                self.enter_call_page();
            }
            return;
        }
        k.page_dismissed = false;
        self.leave_call_page();
    }

    fn accept_call(&mut self) {
        self.app_command("call", None, Some(("action", json!("accept"))));
    }

    /// Le téléphone sonne : les Stream Deck passent sur la page Appel (appelant, décrocher, refuser).
    fn enter_call_page(&mut self) {
        let todo: Vec<String> = self.sd_devices.iter().filter(|d| !self.call_page.contains(d)).cloned().collect();
        for device in todo {
            self.send(json!({ "event": "switchToProfile", "context": self.uuid, "device": device, "payload": { "profile": CALL_PROFILE } }));
            self.call_page.push(device);
        }
    }

    /// Fin de la sonnerie (décroché, refusé, raccroché) : retour au profil d'avant.
    fn leave_call_page(&mut self) {
        for device in std::mem::take(&mut self.call_page) {
            // Sans « profile », le logiciel Stream Deck revient au profil précédent
            self.send(json!({ "event": "switchToProfile", "context": self.uuid, "device": device }));
        }
    }

    fn send_devices_to_pi(&self, context: &str) {
        let Some(k) = self.k.contexts.get(context) else { return };
        let list: Vec<Value> = self.k.devices.iter().map(|d| json!({ "id": d.id, "name": d.name, "state": d.state })).collect();
        self.send(json!({
            "event": "sendToPropertyInspector",
            "action": k.action,
            "context": context,
            "payload": { "online": self.k.online, "devices": list },
        }));
    }

    // ---------- Touches ----------

    fn on_key_down(&mut self, context: &str) {
        let Some(k) = self.k.contexts.get_mut(context) else { return };
        let now = Instant::now();
        k.press_down = Some(now);
        k.action_at = Some(now);
        k.press_up = None;
        if k.action == TOGGLE {
            k.pop_at = Some(now);
        }
        let is_volume = [VOL_UP, VOL_DOWN, CALL_UP, CALL_DOWN].contains(&k.action.as_str());
        self.on_key(context);
        // Maintenir Volume + / Volume − : répète l'action, comme une touche de clavier
        if is_volume {
            let (tx, ctx) = (self.tx.clone(), context.to_string());
            let h = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(400)).await;
                loop {
                    if tx.send(Ev::Repeat(ctx.clone())).is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(120)).await;
                }
            })
            .abort_handle();
            if let Some(k) = self.k.contexts.get_mut(context) {
                if let Some(old) = k.repeat.replace(h) {
                    old.abort();
                }
            }
        }
    }

    pub fn on_repeat(&mut self, context: &str) {
        if self.k.contexts.get(context).map(|k| k.repeat.is_some()).unwrap_or(false) {
            self.on_key(context);
        }
    }

    fn on_key_up(&mut self, context: &str) {
        let online = self.k.online;
        let Some(k) = self.k.contexts.get_mut(context) else { return };
        if k.press_down.is_some() {
            k.press_up = Some(Instant::now());
        }
        if let Some(h) = k.repeat.take() {
            h.abort();
        }
        let action = k.action.clone();
        let hold = k.call_hold.take();
        // Relâchement de Siri : seulement si l'app est là (sinon app_command la lancerait pour rien)
        if action == SIRI && online {
            self.app_command("siri", None, Some(("action", json!("up"))));
        }
        if action == CALL {
            if let Some(h) = hold {
                // Relâché avant 0,6 s : on décroche
                h.abort();
                self.accept_call();
            }
        }
    }

    pub fn on_call_hold(&mut self, context: &str) {
        // Maintenu 0,6 s : on refuse (la touche passe au rouge)
        let Some(k) = self.k.contexts.get_mut(context) else { return };
        if k.call_hold.take().is_none() {
            return;
        }
        k.declined = true;
        self.app_command("call", None, Some(("action", json!("decline"))));
        self.render(context);
    }

    fn on_key(&mut self, context: &str) {
        let Some(k) = self.k.contexts.get(context) else { return };
        let action = k.action.clone();
        let d = self.k.device_for(k).cloned();
        let id = s(&k.settings["deviceId"], 512).filter(|i| !i.is_empty()).or_else(|| d.as_ref().map(|d| d.id.clone()));
        let online = self.k.online;
        let alert = |p: &Plugin| p.sd_send("showAlert", context, None);

        match action.as_str() {
            SIRI => {
                // maintenir pour parler (relâchement géré au keyUp)
                if !online || !self.k.siri.0 {
                    return alert(self);
                }
                return self.app_command("siri", None, Some(("action", json!("down"))));
            }
            CALL => {
                if !online || !self.k.call.ringing {
                    return alert(self);
                }
                let (tx, ctx) = (self.tx.clone(), context.to_string());
                let h = tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(DECLINE_HOLD_MS)).await;
                    let _ = tx.send(Ev::CallHold(ctx));
                })
                .abort_handle();
                if let Some(k) = self.k.contexts.get_mut(context) {
                    k.declined = false;
                    if let Some(old) = k.call_hold.replace(h) {
                        old.abort();
                    }
                }
                return;
            }
            DECLINE if online && self.k.call.active && !self.k.call.ringing => {
                return self.app_command("call", None, Some(("action", json!("hangup"))));
            }
            ANSWER | DECLINE | SILENCE => {
                if !online || !self.k.call.ringing {
                    return alert(self);
                }
                if action == ANSWER {
                    return self.accept_call();
                }
                let what = if action == DECLINE { "decline" } else { "silence" };
                return self.app_command("call", None, Some(("action", json!(what))));
            }
            CALL_UP | CALL_DOWN => {
                if !online || !(self.k.call.ringing || self.k.call.active) {
                    return alert(self);
                }
                return self.app_command("call", None, Some(("action", json!(if action == CALL_UP { "up" } else { "down" }))));
            }
            CALL_END => {
                self.k.page_dismissed = self.k.call.ringing || self.k.call.active;
                self.leave_call_page();
                return self.render_all();
            }
            CALLER => return,
            COVER => {
                // ouvre la page du morceau (Apple Music, Deezer…) dans le navigateur
                if !online || !self.k.media.available {
                    return alert(self);
                }
                return self.app_command("open", None, None);
            }
            PANEL | BATTERY => return self.app_command("panel", None, None),
            VOL_UP | VOL_DOWN => {
                if !online || self.k.volume.is_none() {
                    return alert(self);
                }
                let delta = if action == VOL_UP { VOLUME_STEP } else { -VOLUME_STEP };
                return self.app_command("volume", None, Some(("delta", json!(delta))));
            }
            MUTE => {
                if !online || self.k.volume.is_none() {
                    return alert(self);
                }
                return self.app_command("mute", None, None);
            }
            _ => {}
        }
        if let Some(m) = media_action(&action) {
            if !online || !self.k.media.available {
                alert(self);
                // L'app garde la commande et rouvre la liaison avec l'iPhone (ou se lance si elle est fermée)
                return self.app_command("media", None, Some(("action", json!(m))));
            }
            if self.k.media.basic && ![PLAY, NEXT, PREV].contains(&action.as_str()) {
                return alert(self); // aucune touche standard pour ça sur Android
            }
            if action == LIKE {
                self.sd_send("showOk", context, None); // l'iPhone ne dit pas si le morceau est aimé : on confirme l'envoi
            }
            return self.app_command("media", None, Some(("action", json!(m))));
        }

        if !online {
            // « connect » et pas « toggle » : l'app lancée se connecte seule, une bascule la déconnecterait aussitôt
            return self.app_command(if action == AUTO { "auto" } else { "connect" }, id.as_deref(), None);
        }
        let Some(d) = d else {
            alert(self);
            return self.app_command("panel", None, None);
        };
        if action == TOGGLE {
            if let Some(k) = self.k.contexts.get_mut(context) {
                k.alert_pending = d.state != "connected";
            }
            self.app_command("toggle", id.as_deref(), None);
        } else if action == AUTO {
            self.app_command("auto", id.as_deref(), None);
        }
    }

    // ---------- Animations (25 images/s, seulement pour les touches qui bougent) ----------

    pub fn on_anim_tick(&mut self) {
        let moving: Vec<String> = self.k.contexts.iter().filter(|(_, k)| self.k.animating(k)).map(|(c, _)| c.clone()).collect();
        for c in moving {
            self.render(&c);
        }
    }

    pub fn on_clock_tick(&mut self) {
        // Chaque seconde : l'heure de la touche Lecture, et la progression pendant la lecture
        let playing = self.k.media.playing && self.k.media.duration.is_some();
        let due: Vec<String> = self
            .k
            .contexts
            .iter()
            .filter(|(_, k)| k.action == PLAY || (playing && PROGRESS_ROW.contains(&k.action.as_str())) || (k.action == CALLER && self.k.in_call.is_some()))
            .map(|(c, _)| c.clone())
            .collect();
        for c in due {
            self.render(&c);
        }
    }

    pub fn render_all(&mut self) {
        let all: Vec<String> = self.k.contexts.keys().cloned().collect();
        for c in all {
            self.render(&c);
        }
    }

    /// Mouvement propre à chaque touche pendant son animation.
    fn motion(&self, k: &mut Key) -> Option<String> {
        let t = action_progress(k)?;
        let bump = (std::f64::consts::PI * t).sin();
        let fade = 1.0 - t;
        let cy = if self.k.progress_part(k).is_some() { 50.0 } else { 60.0 }; // dans la rangée de progression, les pictogrammes sont plus haut
        match k.action.as_str() {
            NEXT => Some(art::slide(14.0 * bump, 0.0)), // les flèches filent vers l'avant
            PREV => Some(art::slide(-14.0 * bump, 0.0)),
            SKIP_FWD => Some(art::turn(70.0 * bump, 72.0, cy)), // la flèche circulaire tourne
            SKIP_BACK => Some(art::turn(-70.0 * bump, 72.0, cy)),
            AUTO => Some(art::turn(360.0 * ease_out(t), 72.0, 60.0)), // un tour complet
            CALL => Some(art::turn(16.0 * (6.0 * std::f64::consts::PI * t).sin() * fade, 69.0, 63.0)), // le combiné vibre
            _ => None,
        }
    }

    fn show(&self, context: &str, k: &mut Key, image: String, title: String) {
        // Curseur de volume et rangée de progression : chaque touche est un morceau d'un même dessin,
        // on ne la déforme pas (sinon les morceaux ne se raccordent plus le temps de l'animation)
        let piece = self.k.volume_part(k).is_some() || self.k.progress_part(k).is_some();
        let press = if piece { 0.0 } else { press_amount(k) };
        if piece {
            k.press_down = None;
            k.press_up = None;
        }
        let pop = k.pop_at.map(|p| ms_since(p) / POP_MS).unwrap_or(1.0);
        let scale = (1.0 - 0.08 * press) * if pop < 1.0 { 0.78 + 0.22 * ease_out_back(pop) } else { 1.0 };
        let motion = if piece { None } else { self.motion(k) };
        let image = art::effects(&image, scale, 0.10 * press, motion.as_deref());
        if k.last_image.as_ref() != Some(&image) {
            self.sd_send("setImage", context, Some(json!({ "image": image, "target": 0 })));
            k.last_image = Some(image);
        }
        if k.last_title.as_ref() != Some(&title) {
            self.sd_send("setTitle", context, Some(json!({ "title": title, "target": 0 })));
            k.last_title = Some(title);
        }
    }

    pub fn render(&mut self, context: &str) {
        // La touche est sortie le temps du rendu (les voisines restent visibles pour les rangées et colonnes)
        let Some(mut k) = self.k.contexts.remove(context) else { return };
        self.render_key(context, &mut k);
        self.k.contexts.insert(context.to_string(), k);
    }

    fn render_key(&mut self, context: &str, k: &mut Key) {
        let online = self.k.online;
        let app_closed = || "App fermée".to_string();
        match k.action.as_str() {
            PANEL => {
                let logo = self.k.logo();
                return self.show(context, k, logo, String::new());
            }
            SIRI => {
                let ok = online && self.k.siri.0;
                let active = self.k.siri.1;
                let title = if !online { app_closed() } else if !ok { "Tél. ?".into() } else if active { "Écoute…".into() } else { "Siri".into() };
                return self.show(context, k, art::siri(ok && active, ok, phase(3.0)), title);
            }
            CALL => {
                let c = &self.k.call;
                let (img, title) = if !online {
                    (art::call(CallLook::Off, 0.0), app_closed())
                } else if !c.available {
                    (art::call(CallLook::Off, 0.0), "Tél. ?".into())
                } else if c.ringing && k.declined {
                    (art::call(CallLook::Declined, 0.0), "Refusé".into())
                } else if c.ringing {
                    (art::call(CallLook::Ringing, phase(1.2)), wrap_title(c.caller.as_deref().unwrap_or("Appel")))
                } else {
                    k.declined = false;
                    (art::call(CallLook::Idle, 0.0), String::new())
                };
                return self.show(context, k, img, title);
            }
            ANSWER | DECLINE | CALLER | SILENCE | CALL_UP | CALL_DOWN | CALL_END => {
                let c = &self.k.call;
                let ringing = online && c.ringing;
                let in_call = online && !ringing && c.active;
                let who = c.caller.clone().unwrap_or_else(|| "Appel".into());
                let (img, title) = match k.action.as_str() {
                    ANSWER if in_call => (art::call(CallLook::Ringing, 0.999), "En appel".to_string()), // vert fixe, sans pulsation
                    ANSWER => (art::call(if ringing { CallLook::Ringing } else { CallLook::Off }, phase(1.2)), "Décrocher".to_string()),
                    DECLINE if in_call => (art::call(CallLook::Declined, 0.0), "Raccrocher".to_string()),
                    DECLINE => (art::call(if ringing { CallLook::Declined } else { CallLook::Off }, 0.0), "Refuser".to_string()),
                    SILENCE => (art::volume_icon("mute", ringing, ringing), "Silence".to_string()),
                    CALL_UP | CALL_DOWN => {
                        let up = k.action == CALL_UP;
                        (art::volume_icon(if up { "up" } else { "down" }, false, ringing || in_call), if up { "Vol. +" } else { "Vol. −" }.to_string())
                    }
                    CALL_END => (art::back(true), "Fermer".to_string()),
                    _ if in_call => {
                        // pendant l'appel : nom et chrono (les appels pris sur l'iPhone ne sont pas connus d'ici)
                        let t = self.k.in_call.map(|s| s.elapsed().as_secs_f64()).unwrap_or(0.0);
                        (art::caller(initials(&who).as_deref(), true, 0.999), format!("{}\n{}", short_name(&who), clock(t)))
                    }
                    _ => {
                        let title = if !online { app_closed() } else if ringing { wrap_title(&who) } else { String::new() };
                        (art::caller(if ringing { initials(&who) } else { None }.as_deref(), ringing, phase(1.2)), title)
                    }
                };
                return self.show(context, k, img, title);
            }
            BATTERY => {
                // anneau de charge, pourcentage en titre
                let level = if online { self.k.battery } else { None };
                let sweep = action_progress(k).map(ease_out).unwrap_or(1.0);
                let title = if !online { app_closed() } else { level.map(|l| format!("{l} %")).unwrap_or_else(|| "Tél. ?".into()) };
                let blink = level.filter(|l| *l <= LOW_BATTERY).map(|_| (phase(1.6) * 8.0).floor() / 8.0); // 5 images/s : ça peut durer des heures
                let img = art::battery(level, sweep, &self.k.accent_or(art::GREEN), blink);
                return self.show(context, k, img, title);
            }
            COVER => {
                // pochette plein cadre (composée par l'app) ; à défaut une note de musique
                let m = &self.k.media;
                let art_img = self.k.art.as_ref().filter(|a| online && m.available && Some(&a.id) == m.artwork_id.as_ref());
                let img = match art_img {
                    Some(a) => format!("data:image/png;base64,{}", if m.playing { &a.playing } else { &a.paused }),
                    None => art::cover_none(),
                };
                let title = if !online { app_closed() } else if m.available { m.title.as_deref().map(wrap_title).unwrap_or_default() } else { String::new() };
                return self.show(context, k, img, title);
            }
            SHUFFLE | REPEAT | LIKE => {
                let m = &self.k.media;
                let ok = online && m.available;
                let (what, mode) = match k.action.as_str() {
                    SHUFFLE => ("shuffle", m.shuffle),
                    REPEAT => ("repeat", m.repeat),
                    _ => ("like", 0),
                };
                let title = if !online { app_closed() } else { String::new() };
                let img = art::queue_toggle(what, mode, ok, &self.k.accent_or(art::BLUE));
                return self.show(context, k, img, title);
            }
            VOL_UP | VOL_DOWN | MUTE => return self.render_volume(context, k),
            _ => {}
        }

        if media_action(&k.action).is_some() {
            return self.render_media(context, k);
        }

        if !online {
            let img = if k.action == AUTO { art::auto_reconnect(false, art::BLUE) } else { art::connection(Conn::Offline, 0.0, art::BLUE) };
            return self.show(context, k, img, app_closed());
        }
        let lit = self.k.accent_or(art::BLUE);
        let Some(d) = self.k.device_for(k).cloned() else {
            return self.show(context, k, art::connection(Conn::Offline, 0.0, art::BLUE), "Aucun\nappareil".into());
        };
        if k.action == AUTO {
            return self.show(context, k, art::auto_reconnect(d.auto, &lit), if d.auto { "Auto : oui".into() } else { "Auto : non".into() });
        }
        let (look, label) = match d.state.as_str() {
            "connected" => (Conn::On, "Connecté".to_string()),
            "connecting" => (Conn::Busy, "Connexion…".to_string()),
            "error" => (Conn::Off, "Échec".to_string()),
            _ => (Conn::Off, short_name(&d.name)),
        };
        self.show(context, k, art::connection(look, phase(1.2), &lit), label);

        // Retour visuel du Stream Deck après un appui : ✓ si connecté, ⚠ si échec
        if k.alert_pending && d.state == "connected" {
            k.alert_pending = false;
            self.sd_send("showOk", context, None);
        }
        if k.alert_pending && d.state == "error" {
            k.alert_pending = false;
            self.sd_send("showAlert", context, None);
        }
    }

    fn track_mute(&mut self) {
        if self.k.last_muted.map(|was| was != self.k.muted).unwrap_or(false) {
            self.k.mute_at = Some(Instant::now());
        }
        self.k.last_muted = Some(self.k.muted);
    }

    fn render_volume(&mut self, context: &str, k: &mut Key) {
        // Curseur vertical sur 3 touches empilées : haut = Volume +, milieu = Couper le son, bas = Volume −
        let online = self.k.online;
        let available = online && self.k.volume.is_some();
        self.track_mute();
        let muted = self.k.muted;
        let Some(part) = self.k.volume_part(k) else {
            // Touche seule : son icône, sans curseur (comme Lecture hors de la rangée)
            let kind = match k.action.as_str() {
                VOL_UP => "up",
                VOL_DOWN => "down",
                _ => "mute",
            };
            let title = if !online {
                "App fermée".into()
            } else {
                match self.k.volume {
                    None => "Pas de son".into(),
                    Some(_) if kind == "mute" => if muted { "Muet".into() } else { String::new() },
                    Some(v) => format!("{v} %"),
                }
            };
            return self.show(context, k, art::volume_icon(kind, muted, available), title);
        };
        // Le remplissage montre le niveau : pas de texte, sauf pour expliquer un curseur vide
        let title = if part != "mid" { String::new() } else if !online { "App fermée".into() } else if self.k.volume.is_none() { "Pas de son".into() } else { String::new() };
        let mut level = slide_level(k, self.k.volume.unwrap_or(0) as f64);
        let accent = self.k.accent_or(art::FILL);
        let mut fill = None;
        if let Some(m) = self.k.mute_at.filter(|m| ms_since(*m) < MUTE_MS) {
            let t = ms_since(m) / MUTE_MS;
            level *= 1.0 - 0.22 * (std::f64::consts::PI * t).sin(); // le remplissage « respire »
            fill = Some(if muted { art::mix(&accent, art::MUTED, ease_out(t)) } else { art::mix(art::MUTED, &accent, ease_out(t)) });
        }
        let img = art::slider_segment(part, level, muted, !available, &accent, fill.as_deref());
        self.show(context, k, img, title);
    }

    fn render_media(&mut self, context: &str, k: &mut Key) {
        let playing = self.k.media.playing;
        if k.action == PLAY {
            // « Pop » du pictogramme quand on passe de lecture à pause (ou l'inverse)
            if k.last_playing.map(|was| was != playing).unwrap_or(false) {
                k.pop_at = Some(Instant::now());
            }
            k.last_playing = Some(playing);
        }
        let what = match k.action.as_str() {
            SKIP_FWD => "skipfwd",
            SKIP_BACK => "skipback",
            NEXT => "next",
            PREV => "prev",
            _ if playing => "pause",
            _ => "play",
        };
        let online = self.k.online;
        if !online || !self.k.media.available {
            let title = if !online { "App fermée" } else if k.action == PLAY { "Tél. ?" } else { "" };
            return self.show(context, k, art::media(if k.action == PLAY { "play" } else { what }, false, art::WHITE), title.into());
        }
        let accent = self.k.accent_or(art::FILL);
        let glyph = self.k.accent_or(art::WHITE);
        let pos = self.k.track_position();
        match (self.k.progress_part(k), pos) {
            (Some(part), Some((el, dur, pct))) => {
                // Rangée complète : barre continue sur les 3 touches, temps écoulé à gauche et restant à droite (comme iOS)
                let clock_text = (part == "mid").then(now_clock);
                let img = art::progress_segment(part, snap(pct), playing, &accent, clock_text.as_deref(), &glyph);
                let title = match part {
                    "left" => clock(el),
                    "right" => format!("-{}", clock((dur - el).max(0.0))),
                    _ => String::new(),
                };
                self.show(context, k, img, title);
            }
            _ if k.action == PLAY => {
                let img = art::play_progress(playing, pos.map(|p| snap(p.2)), &accent, &now_clock(), &glyph);
                self.show(context, k, img, String::new());
            }
            _ => self.show(context, k, art::media(what, true, &glyph), String::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_like_csharp() {
        assert_eq!(wrap_title("Court"), "Court");
        assert_eq!(wrap_title("Bohemian Rhapsody"), "Bohemian\nRhapsody");
        assert_eq!(wrap_title("Supercalifragilistic expialidocious"), "Supercalifr\nagilistic …");
        assert_eq!(short_name("iPhone de Sky"), "iPhone de…");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(snap(33.26), 33.5);
    }

    #[test]
    fn caller_initials() {
        assert_eq!(initials("marie dupont martin").as_deref(), Some("MD"));
        assert_eq!(initials("Maman ❤️").as_deref(), Some("M"));
        assert_eq!(initials("+33 6 12 34 56 78"), None);
        assert_eq!(initials(""), None);
    }
}
