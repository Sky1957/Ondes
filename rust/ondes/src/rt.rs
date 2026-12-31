//! Fil d'interface : tout l'état de l'app y vit (comme le Dispatcher WPF de la version C#).
//! Les événements Bluetooth et audio arrivent sur d'autres fils et y sont ramenés par `on_ui`.

use std::cell::Cell;
use std::future::Future;
use std::time::Duration;

/// Exécute `f` sur le fil d'interface (depuis n'importe quel fil).
pub fn on_ui(f: impl FnOnce() + Send + 'static) {
    let _ = slint::invoke_from_event_loop(f);
}

/// Exécute `f` sur le fil d'interface au prochain tour de boucle (évite la réentrance).
pub fn later(f: impl FnOnce() + 'static) {
    slint::Timer::single_shot(Duration::ZERO, f);
}

/// Exécute `f` hors du fil d'interface : fermer ou libérer un objet Bluetooth attend une réponse de Windows,
/// qui n'arrive parfois jamais (interface figée).
#[cfg(windows)]
pub fn off_ui(f: impl FnOnce() + Send + 'static) {
    tokio::task::spawn_blocking(f);
}

/// Attend `f` au plus `secs` secondes : un appel Bluetooth peut ne jamais rendre la main.
pub async fn within<T>(secs: u64, f: impl Future<Output = T>) -> Option<T> {
    tokio::time::timeout(Duration::from_secs(secs), f).await.ok()
}

/// Tâche asynchrone sur le fil d'interface.
pub fn spawn(fut: impl Future<Output = ()> + 'static) {
    let _ = slint::spawn_local(fut);
}

pub async fn sleep(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// Ce qui a changé ; les abonnés sont prévenus une seule fois par tour de boucle.
pub mod topic {
    pub const DEVICES: u32 = 1;
    pub const VOLUME: u32 = 2;
    pub const MEDIA: u32 = 4;
    pub const ARTWORK: u32 = 8;
    #[cfg(windows)]
    pub const REMOTE: u32 = 16;
    pub const SETTINGS: u32 = 32;
}

thread_local! {
    static DIRTY: Cell<u32> = const { Cell::new(0) };
}

pub fn changed(t: u32) {
    let first = DIRTY.with(|d| {
        let was = d.get();
        d.set(was | t);
        was == 0
    });
    if first {
        later(|| {
            let t = DIRTY.with(|d| d.replace(0));
            if t != 0 {
                crate::app::on_changed(t);
            }
        });
    }
}

/// Chaîne UTF-16 d'un tampon WinRT (IBuffer) → octets.
#[cfg(windows)]
pub fn buffer_bytes(b: &windows::Storage::Streams::IBuffer) -> Vec<u8> {
    let Ok(len) = b.Length() else { return Vec::new() };
    let mut v = vec![0u8; len as usize];
    if let Ok(r) = windows::Storage::Streams::DataReader::FromBuffer(b) {
        if r.ReadBytes(&mut v).is_err() {
            v.clear();
        }
    }
    v
}

/// Octets → tampon WinRT.
#[cfg(windows)]
pub fn buffer(bytes: &[u8]) -> windows::core::Result<windows::Storage::Streams::IBuffer> {
    let w = windows::Storage::Streams::DataWriter::new()?;
    w.WriteBytes(bytes)?;
    w.DetachBuffer()
}

/// GUID écrit en texte (« 89D3502B-… »).
#[cfg(windows)]
pub fn guid(s: &str) -> windows::core::GUID {
    windows::core::GUID::try_from(s).expect("GUID")
}
