//! Coupure du son du téléphone. Sous Linux le seul volume réglé est celui du téléphone (voir media.rs) :
//! couper le son le met à 0, le remettre rend la valeur d'avant.

use crate::app::app;
use crate::rt::{changed, topic};
use std::cell::Cell;

#[derive(Default)]
pub struct Volume {
    /// Toujours None : pas de réglage séparé pour le flux reçu.
    pub level: Cell<Option<i32>>,
    pub muted: Cell<bool>,
    before: Cell<i32>,
}

impl Volume {
    pub fn new() -> Volume {
        Volume::default()
    }

    pub fn start(&self) {}
    pub fn set(&self, _level: i32) {}
    pub fn step(&self, _delta: i32) {}
    pub fn silence(&self, _on: bool) {}
    pub fn shutdown(&self) {}

    pub fn toggle_mute(&self) {
        let media = &app().media;
        let Some(now) = media.info().volume else { return };
        if self.muted.get() {
            media.set_volume(self.before.get());
        } else if now > 0 {
            self.before.set(now);
            media.set_volume(0);
            self.muted.set(true);
        }
        changed(topic::VOLUME);
    }

    /// Le volume a bougé (ici ou sur le téléphone) : au-dessus de 0, le son n'est plus coupé.
    pub fn on_phone_volume(&self, level: Option<i32>) {
        if level != Some(0) && self.muted.replace(false) {
            changed(topic::VOLUME);
        }
    }
}
