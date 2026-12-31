//! Touches dessinées en direct, en SVG (le logiciel Stream Deck les affiche nativement), dans l'esprit du
//! Centre de contrôle d'iOS : fond sombre en dégradé, boutons ronds aux couleurs système Apple,
//! pictogrammes pleins aux angles arrondis. Grille de 144 px ; tout est vectoriel, aucune image Apple.

use regex::Regex;
use std::sync::LazyLock;

pub const BLUE: &str = "#0A84FF";
pub const ORANGE: &str = "#FF9F0A";
pub const RED: &str = "#FF453A";
pub const GREEN: &str = "#30D158";
pub const WHITE: &str = "#FFFFFF";
pub const DIM: &str = "#787880";
pub const FILL: &str = "#F5F5F7";
pub const MUTED: &str = "#808086";
pub const TRACK: &str = "#3E3E42";
pub const INK: &str = "#28282C";
const BUBBLE: &str = "rgba(255,255,255,0.15)";
const FAINT: &str = "rgba(255,255,255,0.08)";

// ---------- Outils ----------

fn f(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    format!("{}", if r == 0.0 { 0.0 } else { r })
}

/// Document complet (fond dégradé façon iOS) en adresse « data: ».
fn doc(body: &str, defs: &str) -> String {
    format!(
        "data:image/svg+xml;charset=utf8,{}",
        compat(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"144\" height=\"144\" viewBox=\"0 0 144 144\"><defs>\
             <linearGradient id=\"bg\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#2E2E32\"/><stop offset=\"1\" stop-color=\"#161618\"/></linearGradient>\
             {defs}</defs><rect width=\"144\" height=\"144\" fill=\"url(#bg)\"/>{body}</svg>"
        ))
    )
}

static RGBA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(fill|stroke|stop-color)="rgba\((\d+),(\d+),(\d+),([0-9.]+)\)""#).unwrap());

/// Le moteur SVG du logiciel Stream Deck (SVG « Tiny ») ne comprend pas les couleurs « rgba(…) » ni les
/// couleurs hexadécimales courtes : on les réécrit en couleur pleine + opacité séparée.
fn compat(svg: &str) -> String {
    let s = RGBA.replace_all(svg, |c: &regex::Captures| {
        let n = |i: usize| c[i].parse::<u32>().unwrap_or(0);
        let hex = format!("#{:02X}{:02X}{:02X}", n(2), n(3), n(4));
        let (attr, alpha) = (&c[1], &c[5]);
        if attr == "stop-color" { format!("stop-color=\"{hex}\" stop-opacity=\"{alpha}\"") } else { format!("{attr}=\"{hex}\" {attr}-opacity=\"{alpha}\"") }
    });
    s.replace("\"#FFF\"", "\"#FFFFFF\"")
}

/// Bouton rond (éteint en verre dépoli, allumé avec un léger éclat en haut). Renvoie (dessin, defs).
fn circle(color: &str, lit: bool) -> (String, String) {
    let defs = if lit {
        "<linearGradient id=\"hl\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#FFF\" stop-opacity=\"0.22\"/><stop offset=\"0.5\" stop-color=\"#FFF\" stop-opacity=\"0\"/></linearGradient>"
    } else {
        ""
    };
    let body = format!("<circle cx=\"72\" cy=\"60\" r=\"42\" fill=\"{color}\"/>") + if lit { "<circle cx=\"72\" cy=\"60\" r=\"42\" fill=\"url(#hl)\"/>" } else { "" };
    (body, defs.into())
}

fn soft(c: &str, round: f64, pts: &[f64]) -> String {
    let points: Vec<String> = pts.chunks(2).map(|p| format!("{},{}", f(p[0]), f(p[1]))).collect();
    format!("<polygon points=\"{}\" fill=\"{c}\" stroke=\"{c}\" stroke-width=\"{}\" stroke-linejoin=\"round\"/>", points.join(" "), f(round))
}

fn rr(x: f64, y: f64, w: f64, h: f64, r: f64, fill: &str) -> String {
    format!("<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"{fill}\"/>", f(x), f(y), f(w), f(h), f(r))
}

fn line(x1: f64, y1: f64, x2: f64, y2: f64, c: &str, w: f64) -> String {
    format!("<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{c}\" stroke-width=\"{}\" stroke-linecap=\"round\"/>", f(x1), f(y1), f(x2), f(y2), f(w))
}

/// Arc de cercle (angles en degrés, sens horaire comme GDI : 0 = droite).
fn arc(cx: f64, cy: f64, r: f64, start: f64, sweep: f64, c: &str, w: f64) -> String {
    let sweep = sweep.clamp(-359.9, 359.9);
    let (a0, a1) = (start.to_radians(), (start + sweep).to_radians());
    let large = if sweep.abs() > 180.0 { 1 } else { 0 };
    let dir = if sweep >= 0.0 { 1 } else { 0 };
    format!(
        "<path d=\"M {} {} A {} {} 0 {large} {dir} {} {}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"{}\" stroke-linecap=\"round\"/>",
        f(cx + r * a0.cos()),
        f(cy + r * a0.sin()),
        f(r),
        f(r),
        f(cx + r * a1.cos()),
        f(cy + r * a1.sin()),
        f(w)
    )
}

// ---------- Pictogrammes (centrés sur cx, cy ; taille de référence ≈ 40 px) ----------

fn phone(cx: f64, cy: f64, c: &str) -> String {
    format!("<rect x=\"{}\" y=\"{}\" width=\"24\" height=\"42\" rx=\"6\" fill=\"none\" stroke=\"{c}\" stroke-width=\"5\"/>", f(cx - 12.0), f(cy - 21.0))
        + &rr(cx - 5.0, cy - 15.5, 10.0, 3.6, 1.8, c) // Dynamic Island
}

fn play_glyph(cx: f64, cy: f64, c: &str, s: f64) -> String {
    soft(c, 6.0 * s, &[cx - 11.0 * s, cy - 17.0 * s, cx - 11.0 * s, cy + 17.0 * s, cx + 17.0 * s, cy])
}

fn pause_glyph(cx: f64, cy: f64, c: &str, s: f64) -> String {
    rr(cx - 15.0 * s, cy - 18.0 * s, 10.0 * s, 36.0 * s, 3.5 * s, c) + &rr(cx + 5.0 * s, cy - 18.0 * s, 10.0 * s, 36.0 * s, 3.5 * s, c)
}

fn forward(cx: f64, cy: f64, c: &str, dir: f64) -> String {
    [-13.0, 9.0]
        .iter()
        .map(|o| {
            let (x0, x1) = (cx + dir * o, cx + dir * (o + 19.0));
            soft(c, 5.0, &[x0, cy - 13.0, x0, cy + 13.0, x1, cy])
        })
        .collect()
}

fn speaker(cx: f64, cy: f64, c: &str) -> String {
    rr(cx - 20.0, cy - 7.0, 10.0, 14.0, 2.5, c) + &soft(c, 4.0, &[cx - 12.0, cy - 7.0, cx + 1.0, cy - 17.0, cx + 1.0, cy + 17.0, cx - 12.0, cy + 7.0])
}

fn sign(cx: f64, cy: f64, c: &str, plus: bool) -> String {
    line(cx - 7.0, cy, cx + 7.0, cy, c, 4.5) + &if plus { line(cx, cy - 7.0, cx, cy + 7.0, c, 4.5) } else { String::new() }
}

fn slash(cx: f64, cy: f64, c: &str, bg: &str) -> String {
    line(cx - 17.0, cy - 17.0, cx + 17.0, cy + 17.0, bg, 9.0) + &line(cx - 17.0, cy - 17.0, cx + 17.0, cy + 17.0, c, 4.5)
}

fn repeat(cx: f64, cy: f64, c: &str) -> String {
    arc(cx, cy, 16.0, 200.0, 130.0, c, 4.6)
        + &arc(cx, cy, 16.0, 20.0, 130.0, c, 4.6)
        + &soft(c, 2.5, &[cx + 9.0, cy - 19.0, cx + 18.0, cy - 12.0, cx + 8.0, cy - 7.0])
        + &soft(c, 2.5, &[cx - 9.0, cy + 19.0, cx - 18.0, cy + 12.0, cx - 8.0, cy + 7.0])
}

fn note(cx: f64, cy: f64, c: &str, s: f64) -> String {
    format!("<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" fill=\"{c}\"/>", f(cx - 12.5 * s), f(cy + 12.0 * s), f(7.5 * s), f(6.0 * s))
        + &format!("<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" fill=\"{c}\"/>", f(cx + 12.5 * s), f(cy + 7.0 * s), f(7.5 * s), f(6.0 * s))
        + &rr(cx - 8.0 * s, cy - 20.0 * s, 4.0 * s, 32.0 * s, 0.0, c)
        + &rr(cx + 17.0 * s, cy - 25.0 * s, 4.0 * s, 32.0 * s, 0.0, c)
        + &soft(c, 2.0 * s, &[cx - 8.0 * s, cy - 20.0 * s, cx + 21.0 * s, cy - 25.0 * s, cx + 21.0 * s, cy - 17.0 * s, cx - 8.0 * s, cy - 12.0 * s])
}

/// Flèche circulaire (gobackward / goforward) avec un chevron au centre.
fn skip(cx: f64, cy: f64, c: &str, dir: f64, s: f64) -> String {
    let body = (if dir > 0.0 { arc(0.0, 0.0, 26.0, -60.0, 300.0, c, 6.0) } else { arc(0.0, 0.0, 26.0, -120.0, -300.0, c, 6.0) })
        + &soft(c, 3.0, &[dir * 4.0, -37.0, dir * 4.0, -15.0, dir * 18.0, -26.0])
        + &line(-dir * 5.0, -9.0, dir * 5.0, 0.0, c, 6.0)
        + &line(dir * 5.0, 0.0, -dir * 5.0, 9.0, c, 6.0);
    format!("<g transform=\"translate({} {}) scale({})\">{body}</g>", f(cx), f(cy), f(s))
}

/// Combiné (phone.fill) : dos courbé, écouteur et micro, pivoté.
fn handset(cx: f64, cy: f64, c: &str, angle: f64, s: f64) -> String {
    format!("<g transform=\"translate({} {}) rotate({}) scale({}) translate(-8 0)\">", f(cx), f(cy), f(angle), f(s))
        + &arc(22.0, 0.0, 26.0, 128.0, 104.0, c, 12.0)
        + &rr(0.0, -31.0, 24.0, 15.0, 7.0, c)
        + &rr(0.0, 16.0, 24.0, 15.0, 7.0, c)
        + "</g>"
}

fn waves(cx: f64, cy: f64, c: &str, n: u32) -> String {
    arc(cx + 3.0, cy, 9.0, -50.0, 100.0, c, 4.2) + &if n > 1 { arc(cx + 9.0, cy, 18.0, -50.0, 100.0, c, 4.2) } else { String::new() }
}

fn siri_wave(cx: f64, cy: f64, c: &str, phase: f64) -> String {
    let hs = [6.0, 14.0, 22.0, 30.0, 22.0, 14.0, 6.0];
    hs.iter()
        .enumerate()
        .map(|(i, &base)| {
            // pendant l'écoute, chaque barre oscille avec un décalage : l'onde « parle »
            let h = if phase < 0.0 { base } else { (base * (0.55 + 0.45 * ((phase * 2.0 + i as f64 / 7.0) * std::f64::consts::PI * 2.0).sin())).max(5.0) };
            let x = cx + (i as f64 - 3.0) * 8.0;
            line(x, cy - h / 2.0, x, cy + h / 2.0, c, 5.0)
        })
        .collect()
}

// ---------- Animations ----------

const BG_END: &str = "fill=\"url(#bg)\"/>";

/// Effet sur une touche déjà dessinée : contenu mis à l'échelle autour du centre (appui, apparition) et
/// voile clair. Sans effet sur les images qui ne sont pas des SVG (pochette, logo).
pub fn effects(uri: &str, scale: f64, glow: f64, motion: Option<&str>) -> String {
    if ((scale - 1.0).abs() < 0.005 && glow < 0.005 && motion.is_none()) || !uri.starts_with("data:image/svg+xml") {
        return uri.to_string();
    }
    let (Some(start), Some(end)) = (uri.find(BG_END), uri.rfind("</svg>")) else { return uri.to_string() };
    if end < start {
        return uri.to_string();
    }
    let start = start + BG_END.len();
    let overlay = if glow > 0.0 { format!("<rect width=\"144\" height=\"144\" fill=\"#FFFFFF\" fill-opacity=\"{}\"/>", f(glow)) } else { String::new() };
    let inner = match motion {
        Some(m) => format!("<g transform=\"{m}\">{}</g>", &uri[start..end]),
        None => uri[start..end].to_string(),
    };
    format!("{}<g transform=\"translate(72 72) scale({}) translate(-72 -72)\">{inner}</g>{overlay}</svg>", &uri[..start], f(scale))
}

/// Déplacements pour `effects` (t de 0 à 1 sur la durée de l'animation).
pub fn slide(dx: f64, dy: f64) -> String {
    format!("translate({} {})", f(dx), f(dy))
}

pub fn turn(degrees: f64, cx: f64, cy: f64) -> String {
    format!("rotate({} {} {})", f(degrees), f(cx), f(cy))
}

/// Anneau qui s'élargit en s'effaçant (pulsation), phase de 0 à 1.
fn pulse(color: &str, phase: f64) -> String {
    format!(
        "<circle cx=\"72\" cy=\"60\" r=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-opacity=\"{}\" stroke-width=\"{}\"/>",
        f(42.0 + 12.0 * phase),
        f(0.75 * (1.0 - phase)),
        f(5.0 - 3.0 * phase)
    )
}

// ---------- Touches ----------

#[derive(Clone, Copy, PartialEq)]
pub enum Conn {
    Off,
    On,
    Busy,
    Offline,
}

/// `phase` : pulsation pendant la connexion (0 à 1).
pub fn connection(state: Conn, phase: f64, lit: &str) -> String {
    let color = match state {
        Conn::On => lit,
        Conn::Busy => ORANGE,
        Conn::Offline => FAINT,
        Conn::Off => BUBBLE,
    };
    let (c, defs) = circle(color, matches!(state, Conn::On | Conn::Busy));
    let body = (if state == Conn::Busy { pulse(ORANGE, phase) } else { String::new() }) + &c + &phone(72.0, 60.0, if state == Conn::Offline { DIM } else { WHITE });
    doc(&body, &defs)
}

pub fn auto_reconnect(on: bool, lit: &str) -> String {
    let (c, defs) = circle(if on { lit } else { BUBBLE }, on);
    doc(&(c + &repeat(72.0, 60.0, WHITE)), &defs)
}

pub fn media(what: &str, enabled: bool, color: &str) -> String {
    let c = if enabled { color } else { DIM };
    doc(
        &match what {
            "pause" => pause_glyph(72.0, 60.0, c, 1.15),
            "next" => forward(72.0, 60.0, c, 1.0),
            "prev" => forward(72.0, 60.0, c, -1.0),
            "skipfwd" => skip(72.0, 60.0, c, 1.0, 1.0),
            "skipback" => skip(72.0, 60.0, c, -1.0, 1.0),
            _ => play_glyph(75.0, 60.0, c, 1.25),
        },
        "",
    )
}

/// Lecture / pause seule : barre de progression (écran verrouillé d'iOS) et, dessous, l'heure du PC.
pub fn play_progress(playing: bool, pct: Option<f64>, accent: &str, clock: &str, glyph_color: &str) -> String {
    let glyph = if playing { pause_glyph(72.0, 44.0, glyph_color, 0.95) } else { play_glyph(75.0, 44.0, glyph_color, 1.0) };
    let mut bar = String::new();
    if let Some(p) = pct {
        let w = (96.0 * p.clamp(0.0, 100.0) / 100.0).max(6.0);
        bar = rr(24.0, 80.0, 96.0, 6.0, 3.0, "rgba(255,255,255,0.27)") + &if p > 0.0 { rr(24.0, 80.0, w, 6.0, 3.0, accent) } else { String::new() };
    }
    doc(&(glyph + &bar + &text(72.0, 122.0, clock, 22.0, "rgba(255,255,255,0.85)")), "")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

fn text(x: f64, y: f64, t: &str, size: f64, color: &str) -> String {
    format!(
        "<text x=\"{}\" y=\"{}\" font-family=\"Segoe UI\" font-size=\"{}\" font-weight=\"600\" fill=\"{color}\" text-anchor=\"middle\">{}</text>",
        f(x),
        f(y),
        f(size),
        escape(t)
    )
}

/// Barre de progression sur 3 touches côte à côte (Reculer | Lecture | Avancer) ; chaque touche dessine son
/// morceau de la barre, remplie à la couleur de la pochette.
pub fn progress_segment(part: &str, pct: f64, playing: bool, accent: &str, clock: Option<&str>, glyph_color: &str) -> String {
    let (by, bh, total) = (92.0, 8.0, 392.0);
    let (x0, x1, off) = match part {
        "left" => (20.0, 144.0, 0.0),
        "mid" => (0.0, 144.0, 124.0),
        _ => (0.0, 124.0, 268.0),
    };
    let shape = match part {
        "left" => format!(
            "M {} {} L {} {} L {} {} L {} {} A 4 4 0 0 1 {} {} Z",
            f(x0 + bh / 2.0), f(by), f(x1), f(by), f(x1), f(by + bh), f(x0 + bh / 2.0), f(by + bh), f(x0 + bh / 2.0), f(by)
        ),
        "right" => format!(
            "M {} {} L {} {} A 4 4 0 0 1 {} {} L {} {} Z",
            f(x0), f(by), f(x1 - bh / 2.0), f(by), f(x1 - bh / 2.0), f(by + bh), f(x0), f(by + bh)
        ),
        _ => format!("M 0 {} L 144 {} L 144 {} L 0 {} Z", f(by), f(by), f(by + bh), f(by + bh)),
    };
    let fill = (total * pct.clamp(0.0, 100.0) / 100.0 - off).clamp(0.0, x1 - x0);
    // Remplissage calculé (pas de découpe : le moteur de Stream Deck les ignore), avec l'arrondi des extrémités
    let fx = x0 + fill;
    let filled = match part {
        "left" => {
            let e = fx.max(x0 + bh / 2.0);
            format!("M {} {} L {} {} L {} {} L {} {} A 4 4 0 0 1 {} {} Z", f(x0 + bh / 2.0), f(by), f(e), f(by), f(e), f(by + bh), f(x0 + bh / 2.0), f(by + bh), f(x0 + bh / 2.0), f(by))
        }
        "right" if fx > x1 - bh / 2.0 => shape.clone(),
        _ => format!("M {} {} L {} {} L {} {} L {} {} Z", f(x0), f(by), f(fx), f(by), f(fx), f(by + bh), f(x0), f(by + bh)),
    };
    let mut body = format!("<path d=\"{shape}\" fill=\"rgba(255,255,255,0.27)\"/>") + &if fill > 0.0 { format!("<path d=\"{filled}\" fill=\"{accent}\"/>") } else { String::new() };
    body += &match part {
        "left" => skip(72.0, 50.0, glyph_color, -1.0, 0.85),
        "right" => skip(72.0, 50.0, glyph_color, 1.0, 0.85),
        _ if playing => pause_glyph(72.0, 50.0, glyph_color, 0.95),
        _ => play_glyph(75.0, 50.0, glyph_color, 1.0),
    };
    // Touche du milieu : l'heure du PC sous la barre (à la place du titre, comme les temps des voisines)
    if let Some(c) = clock {
        body += &text(72.0, 128.0, c, 20.0, "rgba(255,255,255,0.85)");
    }
    doc(&body, "")
}

pub fn cover_none() -> String {
    doc(
        &("<rect x=\"30\" y=\"18\" width=\"84\" height=\"84\" rx=\"12\" fill=\"url(#tile)\"/>".to_string() + &note(72.0, 60.0, "rgba(255,255,255,0.78)", 1.05)),
        "<linearGradient id=\"tile\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#5C5C62\"/><stop offset=\"1\" stop-color=\"#3A3A3E\"/></linearGradient>",
    )
}

/// Batterie : anneau de charge façon widget « Batteries » d'iOS (vert, rouge sous 20 %).
/// `sweep` : part de l'anneau dessinée (0 à 1) ; il se remplit pendant l'animation.
/// `blink` : batterie faible, l'anneau rouge s'estompe puis revient (0 à 1).
pub fn battery(level: Option<i32>, sweep: f64, color: &str, blink: Option<f64>) -> String {
    let mut ring = "<circle cx=\"72\" cy=\"60\" r=\"38\" fill=\"none\" stroke=\"rgba(255,255,255,0.18)\" stroke-width=\"9\"/>".to_string();
    if let Some(l) = level.filter(|l| *l > 0) {
        if sweep > 0.0 {
            let a = arc(72.0, 60.0, 38.0, -90.0, (360.0 * l as f64 / 100.0 * sweep.clamp(0.0, 1.0)).max(4.0), if l <= 20 { RED } else { color }, 9.0);
            ring += &match blink {
                Some(p) => format!("<g opacity=\"{}\">{a}</g>", f(0.6 + 0.4 * (2.0 * std::f64::consts::PI * p).cos())),
                None => a,
            };
        }
    }
    doc(&(ring + &phone(72.0, 60.0, if level.is_none() { DIM } else { WHITE })), "")
}

/// Siri : sphère dégradée multicolore et onde sonore (inspiration, pas le logo Apple).
/// `phase` : écoute en cours, rotation des couleurs et onde animée (0 à 1).
pub fn siri(active: bool, available: bool, phase: f64) -> String {
    let r = if active { 46.0 } else { 42.0 };
    if !available {
        return doc(&(format!("<circle cx=\"72\" cy=\"60\" r=\"{}\" fill=\"#3A3A3E\"/>", f(r)) + &siri_wave(72.0, 60.0, DIM, -1.0)), "");
    }
    let mut defs = String::from("<linearGradient id=\"bgu\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"144\"><stop offset=\"0\" stop-color=\"#2E2E32\"/><stop offset=\"1\" stop-color=\"#161618\"/></linearGradient>");
    let mut blobs = String::new();
    let spots = [(-14.0, -12.0, 35.0, "#286EFF"), (16.0, -14.0, 31.0, "#AA50FF"), (12.0, 16.0, 32.0, "#FF3C96"), (-16.0, 14.0, 29.0, "#28D2FF")];
    for (i, (dx, dy, br, col)) in spots.iter().enumerate() {
        defs += &format!("<radialGradient id=\"b{i}\"><stop offset=\"0\" stop-color=\"{col}\"/><stop offset=\"1\" stop-color=\"{col}\" stop-opacity=\"0\"/></radialGradient>");
        blobs += &format!("<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"url(#b{i})\"/>", f(72.0 + dx), f(60.0 + dy), f(*br));
    }
    defs += "<linearGradient id=\"shine\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#FFF\" stop-opacity=\"0.27\"/><stop offset=\"1\" stop-color=\"#FFF\" stop-opacity=\"0\"/></linearGradient>";
    let body = format!("<circle cx=\"72\" cy=\"60\" r=\"{}\" fill=\"#12163C\"/><g transform=\"rotate({} 72 60)\">{blobs}</g>", f(r), f(if active { phase * 360.0 } else { 0.0 }))
        + &format!("<circle cx=\"72\" cy=\"60\" r=\"{}\" fill=\"none\" stroke=\"url(#bgu)\" stroke-width=\"40\"/>", f(r + 20.0)) // masque ce qui dépasse de la sphère
        + &format!("<ellipse cx=\"72\" cy=\"{}\" rx=\"{}\" ry=\"{}\" fill=\"url(#shine)\"/>", f(60.0 - r / 2.0 + 2.0), f(r - 6.0), f(r / 2.0))
        + if active { "<circle cx=\"72\" cy=\"60\" r=\"48\" fill=\"none\" stroke=\"rgba(255,255,255,0.78)\" stroke-width=\"4\"/>" } else { "" }
        + &siri_wave(72.0, 60.0, WHITE, if active { phase } else { -1.0 });
    doc(&body, &defs)
}

/// Touche de volume posée seule (hors colonne) : simple icône, comme dans le Centre de contrôle.
pub fn volume_icon(kind: &str, muted: bool, available: bool) -> String {
    let c = if available { WHITE } else { DIM };
    let bubble = if available { BUBBLE } else { FAINT };
    let (body, defs) = match kind {
        "up" | "down" => {
            let (b, d) = circle(bubble, false);
            (b + &speaker(68.0, 60.0, c) + &sign(88.0, 60.0, c, kind == "up"), d)
        }
        _ if muted && available => {
            let (b, d) = circle(RED, true);
            (b + &speaker(76.0, 60.0, WHITE) + &slash(72.0, 60.0, WHITE, RED), d)
        }
        _ => {
            let (b, d) = circle(bubble, false);
            (b + &speaker(66.0, 60.0, c) + &waves(74.0, 60.0, c, 2), d)
        }
    };
    doc(&body, &defs)
}

/// Couleur intermédiaire entre deux couleurs #RRGGBB (t de 0 à 1).
pub fn mix(a: &str, b: &str, t: f64) -> String {
    let t = t.clamp(0.0, 1.0);
    let c = |h: &str, i: usize| i32::from_str_radix(h.get(1 + 2 * i..3 + 2 * i).unwrap_or("00"), 16).unwrap_or(0) as f64;
    "#".to_string() + &(0..3).map(|i| format!("{:02X}", (c(a, i) + (c(b, i) - c(a, i)) * t).round() as i32)).collect::<String>()
}

#[derive(Clone, Copy, PartialEq)]
pub enum CallLook {
    Idle,
    Ringing,
    Declined,
    Off,
}

/// `phase` : sonnerie, pulsation et ondes animées (0 à 1).
pub fn call(look: CallLook, phase: f64) -> String {
    let (body, defs) = match look {
        CallLook::Ringing => {
            let (c, d) = circle(GREEN, true);
            let op = if phase < 0.5 { 0.45 + phase } else { 1.45 - phase };
            (
                pulse(GREEN, phase)
                    + &c
                    + &handset(65.0, 66.0, WHITE, -45.0, 0.75)
                    + &format!("<g transform=\"translate(74 56) rotate(-45)\" stroke-opacity=\"{}\">{}</g>", f(op), waves(0.0, 0.0, WHITE, if phase < 0.33 { 1 } else { 2 })),
                d,
            )
        }
        CallLook::Declined => {
            let (c, d) = circle(RED, true);
            (c + &handset(72.0, 54.0, WHITE, 90.0, 0.85), d)
        }
        CallLook::Off => {
            let (c, d) = circle(FAINT, false);
            (c + &handset(69.0, 63.0, DIM, -45.0, 0.85), d)
        }
        CallLook::Idle => {
            let (c, d) = circle(BUBBLE, false);
            (c + &handset(69.0, 63.0, WHITE, -45.0, 0.85), d)
        }
    };
    doc(&body, &defs)
}

/// Appelant (page Appel) : pastille avec ses initiales, ou un combiné pour un numéro inconnu ;
/// elle pulse pendant la sonnerie.
/// Aléatoire / Répéter / J'aime : pastille ronde, allumée (couleur d'accent) quand le mode est actif.
/// `mode` : 0 = non, 1 = un morceau (un « 1 » dans la boucle de Répéter), 2 = tout.
pub fn queue_toggle(what: &str, mode: u8, available: bool, accent: &str) -> String {
    let on = available && mode > 0;
    let c = if available { WHITE } else { DIM };
    let (bubble, defs) = circle(if on { accent } else if available { BUBBLE } else { FAINT }, on);
    let stroke = |d: &str| format!("<path d=\"{d}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"5.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>");
    let glyph = match what {
        "shuffle" => ["M48 48 H56 C70 48 74 72 88 72 H94", "M48 72 H56 C70 72 74 48 88 48 H94", "M88 41 L95 48 L88 55", "M88 65 L95 72 L88 79"].map(stroke).concat(),
        "repeat" => {
            ["M50 66 V60 Q50 49 61 49 H92", "M86 42 L93 49 L86 56", "M94 54 V60 Q94 71 83 71 H52", "M58 64 L51 71 L58 78"].map(stroke).concat()
                + &if mode == 1 { format!("<text x=\"72\" y=\"66\" font-family=\"Segoe UI\" font-size=\"16\" font-weight=\"700\" fill=\"{c}\" text-anchor=\"middle\">1</text>") } else { String::new() }
        }
        _ => format!("<path d=\"M72 82 C44 64 42 44 56 40 C64 38 69 43 72 49 C75 43 80 38 88 40 C102 44 100 64 72 82 Z\" fill=\"{}\"/>", if available { "#FF375F" } else { DIM }),
    };
    doc(&(bubble + &glyph), &defs)
}

pub fn caller(initials: Option<&str>, ringing: bool, phase: f64) -> String {
    let (c, d) = circle(if ringing { BLUE } else { FAINT }, ringing);
    let face = match initials {
        Some(i) => text(72.0, 73.0, i, 36.0, if ringing { WHITE } else { DIM }),
        None => handset(69.0, 63.0, if ringing { WHITE } else { DIM }, -45.0, 0.85),
    };
    let ring = if ringing { pulse(BLUE, phase) } else { String::new() };
    doc(&(ring + &c + &face), &d)
}

/// Fermer la page Appel : chevron « retour ».
pub fn back(enabled: bool) -> String {
    let c = if enabled { WHITE } else { DIM };
    let (b, d) = circle(if enabled { BUBBLE } else { FAINT }, false);
    doc(&(b + &line(78.0, 44.0, 62.0, 60.0, c, 7.0) + &line(62.0, 60.0, 78.0, 76.0, c, 7.0)), &d)
}

/// Partie de la gélule située sous `fill_top`, calculée avec ses arrondis : le moteur SVG du
/// logiciel Stream Deck ignore les découpes (clip-path), qui laissaient tout le morceau rempli.
fn slider_fill(part: &str, left: f64, w: f64, r: f64, y0: f64, y1: f64, fill_top: f64) -> String {
    let cx = left + w / 2.0;
    let rect = |top: f64, bottom: f64| format!("M {} {} L {} {} L {} {} L {} {} Z", f(left), f(top), f(left + w), f(top), f(left + w), f(bottom), f(left), f(bottom));
    match part {
        "top" => {
            let cy = y0 + r; // centre de l'arrondi du haut
            if fill_top >= cy {
                return rect(fill_top, 144.0);
            }
            let dx = (r * r - (cy - fill_top) * (cy - fill_top)).max(0.0).sqrt();
            format!(
                "M {} {} L {} {} A {} {} 0 0 1 {} {} L {} 144 L {} 144 L {} {} A {} {} 0 0 1 {} {} Z",
                f(cx - dx), f(fill_top), f(cx + dx), f(fill_top), f(r), f(r), f(left + w), f(cy), f(left + w), f(left), f(left), f(cy), f(r), f(r), f(cx - dx), f(fill_top)
            )
        }
        "bot" => {
            let cy = y1 - r; // centre de l'arrondi du bas
            if fill_top <= cy {
                return format!(
                    "M {} {} L {} {} L {} {} A {} {} 0 0 1 {} {} Z",
                    f(left), f(fill_top), f(left + w), f(fill_top), f(left + w), f(cy), f(r), f(r), f(left), f(cy)
                );
            }
            let dx = (r * r - (fill_top - cy) * (fill_top - cy)).max(0.0).sqrt();
            format!("M {} {} L {} {} A {} {} 0 0 1 {} {} Z", f(cx - dx), f(fill_top), f(cx + dx), f(fill_top), f(r), f(r), f(cx - dx), f(fill_top))
        }
        _ => rect(fill_top, 144.0),
    }
}

/// Curseur de volume vertical sur 3 touches empilées (haut = Volume +, milieu = Couper le son, bas = Volume −) :
/// chaque touche dessine son tiers de la gélule, remplie depuis le bas (couleur de la pochette, gris si muet).
/// Pictogrammes en deux tons : clair sur la piste, foncé sur le remplissage, comme iOS.
pub fn slider_segment(part: &str, level: f64, muted: bool, off: bool, accent: &str, fill_override: Option<&str>) -> String {
    let (w, left, r) = (64.0, 72.0 - 32.0, 32.0);
    let (y0, y1, lo, hi) = match part {
        "top" => (14.0, 144.0, 66.7, 100.0),
        "mid" => (0.0, 144.0, 33.3, 66.7),
        _ => (0.0, 130.0, 0.0, 33.3),
    };
    let shape = match part {
        "top" => format!("M {} 144 L {} {} A {} {} 0 0 1 {} {} L {} 144 Z", f(left), f(left), f(y0 + r), f(r), f(r), f(left + w), f(y0 + r), f(left + w)),
        "bot" => format!("M {} 0 L {} 0 L {} {} A {} {} 0 0 1 {} {} Z", f(left), f(left + w), f(left + w), f(y1 - r), f(r), f(r), f(left), f(y1 - r)),
        _ => format!("M {} 0 L {} 0 L {} 144 L {} 144 Z", f(left), f(left + w), f(left + w), f(left)),
    };
    let frac = if off { 0.0 } else { ((level - lo) / (hi - lo)).clamp(0.0, 1.0) };
    let fill_top = y1 - (y1 - y0) * frac;
    let fill_color = fill_override.unwrap_or(if muted { MUTED } else { accent });
    let cut = f((if frac > 0.0 { fill_top } else { 144.0 } / 144.0).clamp(0.0, 1.0)); // position de l'arrêt net, de 0 à 1
    // Dégradés à arrêt net : la couleur du pictogramme change pile au niveau du remplissage
    let defs = format!(
        "<linearGradient id=\"gl\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"144\"><stop offset=\"{cut}\" stop-color=\"{}\"/><stop offset=\"{cut}\" stop-color=\"{INK}\"/></linearGradient>\
         <linearGradient id=\"gb\" gradientUnits=\"userSpaceOnUse\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"144\"><stop offset=\"{cut}\" stop-color=\"{TRACK}\"/><stop offset=\"{cut}\" stop-color=\"{fill_color}\"/></linearGradient>",
        if off { DIM } else { WHITE }
    );
    let mut body = format!("<path d=\"{shape}\" fill=\"{TRACK}\"/>")
        + &if frac > 0.0 { format!("<path d=\"{}\" fill=\"{fill_color}\"/>", slider_fill(part, left, w, r, y0, y1, fill_top)) } else { String::new() };
    let gy = match part {
        "top" => 50.0,
        "mid" => 72.0,
        _ => 94.0,
    };
    // Pas de remplissage dans cette touche : couleur pleine, sans dégradé (évite un arrêt net posé pile au bord)
    let gl = if frac > 0.0 { "url(#gl)" } else if off { DIM } else { WHITE };
    let gb = if frac > 0.0 { "url(#gb)" } else { TRACK };
    body += &match part {
        "top" => sign(72.0, gy, gl, true),
        "bot" => sign(72.0, gy, gl, false),
        _ if muted => speaker(76.0, gy, gl) + &slash(72.0, gy, gl, gb),
        _ => speaker(72.0, gy, gl),
    };
    doc(&body, &defs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_colors_like_csharp() {
        assert_eq!(f(72.0), "72");
        assert_eq!(f(1.234), "1.23");
        assert_eq!(f(-0.001), "0");
        assert_eq!(mix("#000000", "#FFFFFF", 0.5), "#808080");
        let svg = connection(Conn::Off, 0.0, BLUE);
        assert!(svg.contains("fill=\"#FFFFFF\" fill-opacity=\"0.15\"") && !svg.contains("rgba"));
        let e = effects(&svg, 0.9, 0.1, Some(&slide(3.0, 0.0)));
        assert!(e.contains("scale(0.9)") && e.contains("translate(3 0)") && e.ends_with("</svg>"));
    }
}
