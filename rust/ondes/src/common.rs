//! Types partagés par les versions Windows et Linux des services.

use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DevState {
    Disconnected,
    Connecting,
    Connected,
    Error,
}

impl DevState {
    pub fn as_str(self) -> &'static str {
        match self {
            DevState::Disconnected => "disconnected",
            DevState::Connecting => "connecting",
            DevState::Connected => "connected",
            DevState::Error => "error",
        }
    }
}

/// Vue d'un appareil (copie, pour l'affichage et le tube local).
#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub state: DevState,
    pub last_error: Option<String>,
    #[cfg_attr(target_os = "linux", allow(dead_code))] // lu par la surveillance du son de Windows
    pub connected_at: Instant,
}

/// Commandes de musique (les numéros sont ceux d'AMS, le service de l'iPhone).
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
pub enum Command {
    Play = 0,
    Pause = 1,
    TogglePlayPause = 2,
    Next = 3,
    Previous = 4,
    VolumeUp = 5,
    VolumeDown = 6,
    AdvanceRepeatMode = 7,
    AdvanceShuffleMode = 8,
    SkipForward = 9,
    SkipBackward = 10,
    LikeTrack = 11,
}

/// Copie de l'état de la musique (affichage, tube local, Discord).
#[derive(Clone, Default, Debug)]
pub struct MediaInfo {
    pub available: bool,
    /// Simple télécommande (Android sous Windows) : lecture et pistes, mais ni titre ni position.
    pub basic: bool,
    pub playing: bool,
    pub app: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<f64>,
    pub elapsed: f64,
    pub rate: f64,
    pub volume: Option<i32>,
    pub shuffle: Option<u8>,
    pub repeat: Option<u8>,
    pub battery: Option<i32>,
    pub device_name: Option<String>,
    pub calls_available: bool,
    pub ringing: bool,
    pub in_call: bool,
    pub caller: Option<String>,
    /// Appel tout juste arrivé, le nom de l'appelant est demandé à l'iPhone.
    pub caller_pending: bool,
}
