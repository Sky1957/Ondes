//! Journal texte (ondes.log, à côté des réglages) : démarrage, réglages, Discord, connexions.
//! Sert au diagnostic quand un problème survient alors que personne ne regarde. Limité à 256 Ko
//! (l'ancien journal devient ondes.old.log).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const MAX_BYTES: u64 = 256 * 1024;
static GATE: Mutex<()> = Mutex::new(());

pub fn file_path() -> PathBuf {
    crate::settings::data_dir().join("ondes.log")
}

/// Heure locale : année, mois, jour, heure, minute, seconde, millisecondes.
#[cfg(windows)]
fn local_time() -> [i32; 7] {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds].map(i32::from)
}

#[cfg(target_os = "linux")]
fn local_time() -> [i32; 7] {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as libc::time_t;
    let mut t: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut t) };
    [t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec, now.subsec_millis() as i32]
}

/// « 2026-12-05 14:03:22.123 » (heure locale).
pub fn timestamp(date: bool) -> String {
    let [y, mo, d, h, mi, s, ms] = local_time();
    if date { format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{ms:03}") } else { format!("{h:02}:{mi:02}:{s:02}") }
}

pub fn write(area: &str, message: &str) {
    let _g = GATE.lock().unwrap_or_else(|e| e.into_inner());
    // Le journal ne doit jamais gêner l'app
    let _ = (|| -> std::io::Result<()> {
        let path = file_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        if fs::metadata(&path).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
            let _ = fs::rename(&path, path.with_extension("old.log"));
        }
        let mut f = OpenOptions::new().create(true).append(true).open(&path)?;
        writeln!(f, "{} [{}] {}", timestamp(true), area, message)
    })();
}

/// Dernières lignes du journal (commande « log » du tube local).
pub fn tail(count: usize) -> Vec<String> {
    let _g = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(text) = fs::read(file_path()) else { return Vec::new() };
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(count)..].iter().map(|s| s.to_string()).collect()
}

/// « 14:03:22.123 » (heure locale, avec les millisecondes).
pub fn clock_ms() -> String {
    let [_, _, _, h, mi, s, ms] = local_time();
    format!("{h:02}:{mi:02}:{s:02}.{ms:03}")
}
