//! Télécommande HID (Siri) : propre à Windows. Sous Linux la musique passe par AVRCP (media.rs) et
//! l'assistant vocal n'est pas proposé.

pub const SIRI: u8 = 1;

pub struct Remote;

impl Remote {
    pub fn new() -> Remote {
        Remote
    }
    pub fn available(&self) -> bool {
        false
    }
    pub fn siri_active(&self) -> bool {
        false
    }
    pub fn siri_down(&self) {}
    pub fn siri_up(&self) {}
    pub fn tap(&self, _key: u8) {}
    pub fn shutdown(&self) {}
}
