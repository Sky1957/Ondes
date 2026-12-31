//! Icône d'Ondes dans la barre du système : état affiché, infobulle et dessin (Windows et Linux).

use crate::app::app;
use crate::devices::DevState;
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Clone, Copy, PartialEq)]
pub enum State {
    Idle,
    Connecting,
    Connected,
}

/// État et infobulle d'après les appareils.
pub fn look() -> (State, String) {
    let a = app();
    let devices = a.devices.list();
    let m = a.media.info();
    let connected: Vec<String> = devices
        .iter()
        .filter(|d| d.state == DevState::Connected)
        .map(|d| {
            let name = d.name.trim();
            match m.battery {
                Some(b) if m.device_name.as_deref().map(|n| n.eq_ignore_ascii_case(name)).unwrap_or(false) => format!("{name} ({b} %)"),
                _ => name.to_string(),
            }
        })
        .collect();
    let connecting = devices.iter().any(|d| d.state == DevState::Connecting);
    let state = if !connected.is_empty() { State::Connected } else if connecting { State::Connecting } else { State::Idle };
    let tip = if !connected.is_empty() {
        format!("Ondes — {}", connected.join(", "))
    } else if connecting {
        "Ondes — connexion…".into()
    } else {
        "Ondes — aucun appareil connecté".into()
    };
    (state, tip)
}

/// Pixels RGBA (non prémultipliés) de l'icône.
pub fn draw(size: u32, state: State, taskbar_dark: bool) -> Option<Vec<u8>> {
    let mut pm = Pixmap::new(size, size)?;
    let fg = if taskbar_dark { Color::WHITE } else { Color::BLACK };
    let mut paint = Paint::default();
    paint.set_color(fg);
    paint.anti_alias = true;

    // Silhouette du logo « Ondes » (téléphone + ondes), tracée sur une grille de 256
    let s = size as f32;
    let t = Transform::from_scale(s / 256.0, s / 256.0);
    let stroke = Stroke { width: (256.0 / s * 1.6).max(22.0), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    if let Some(phone) = crate::artwork::rounded_rect(30.0, 30.0, 92.0, 196.0, 26.0) {
        pm.stroke_path(&phone, &paint, &stroke, t, None);
    }
    if let Some(dot) = PathBuilder::from_circle(76.0, 190.0, 10.0) {
        pm.fill_path(&dot, &paint, FillRule::Winding, t, None);
    }
    for r in [52.0f32, 96.0] {
        if let Some(arc) = arc(122.0, 128.0, r, -45.0, 90.0) {
            pm.stroke_path(&arc, &paint, &stroke, t, None);
        }
    }

    if state != State::Idle {
        let d = s * 0.46;
        let ring = (s / 16.0).max(1.0);
        let (cx, cy) = (s - d / 2.0, s - d / 2.0);
        // Découpe transparente autour de la pastille, comme les badges système
        let mut clear = Paint::default();
        clear.blend_mode = tiny_skia::BlendMode::Clear;
        clear.anti_alias = true;
        if let Some(c) = PathBuilder::from_circle(cx, cy, d / 2.0 + ring) {
            pm.fill_path(&c, &clear, FillRule::Winding, Transform::identity(), None);
        }
        let (r, g, b) = match state {
            State::Connected if taskbar_dark => (76, 194, 255),
            State::Connected => (0, 103, 192),
            _ => (252, 185, 0),
        };
        let mut badge = Paint::default();
        badge.set_color_rgba8(r, g, b, 255);
        badge.anti_alias = true;
        if let Some(c) = PathBuilder::from_circle(cx, cy, d / 2.0) {
            pm.fill_path(&c, &badge, FillRule::Winding, Transform::identity(), None);
        }
    }
    Some(pm.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    }).collect())
}

/// Arc de cercle (angles en degrés, sens horaire à l'écran comme GDI+).
fn arc(cx: f32, cy: f32, r: f32, start: f32, sweep: f32) -> Option<tiny_skia::Path> {
    let mut p = PathBuilder::new();
    let n = 24;
    for i in 0..=n {
        let a = (start + sweep * i as f32 / n as f32).to_radians();
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 { p.move_to(x, y) } else { p.line_to(x, y) }
    }
    p.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_is_drawn_in_corner() {
        let px = draw(32, State::Connected, true).unwrap();
        let at = |x: usize, y: usize| &px[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
        assert_eq!(at(28, 28), &[76, 194, 255, 255]);
        assert_eq!(at(0, 0)[3], 0);
        assert!(draw(32, State::Idle, false).unwrap().chunks(4).any(|p| p == [0, 0, 0, 255]));
    }
}
