//! Pochette du morceau en cours. AMS ne transmet pas d'image : on la retrouve via la recherche
//! publique d'Apple (iTunes Search) à partir de l'artiste, du titre et de l'album.
//! Seuls ces trois textes quittent le PC. Les pochettes sont mises en cache sur le disque
//! (mêmes fichiers que la version C#).

use crate::app::app;
use crate::rt::{changed, spawn, topic};
use crate::search::{self, MAX_DOWNLOAD_BYTES};
use base64::Engine;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tiny_skia::{Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, Rect, SpreadMode, Stroke, Transform};

const MAX_CACHE_FILES: usize = 600; // morceaux + albums

fn cache_dir() -> PathBuf {
    crate::settings::data_dir().join("artwork")
}

/// Pochette prête à afficher.
pub struct Rendered {
    pub accent: Option<(u8, u8, u8)>,
    pub key_playing: String,
    pub key_paused: String,
    /// Image du panneau (192 px de large, RGBA).
    pub panel: (u32, u32, Vec<u8>),
}

#[derive(Default)]
pub struct ArtState {
    key: Option<String>,
    loaded_key: Option<String>,
    /// Image JPEG/PNG d'origine.
    pub image: Option<Arc<Vec<u8>>>,
    /// Adresse publique de la pochette (CDN Apple, Deezer…), pour le statut Discord.
    pub image_url: Option<String>,
    /// Page du morceau (Apple Music, Deezer ou MusicBrainz), si connue.
    pub page_url: Option<String>,
    /// Page Apple Music exacte, pour le bouton Discord ; cherchée après la pochette pour ne pas la retarder.
    pub apple_url: Option<String>,
    link_key: Option<String>,
    /// Identifiant de la pochette courante (change quand l'image change).
    pub id: Option<String>,
    pub rendered: Option<Arc<Rendered>>,
}

pub struct Artwork {
    pub s: RefCell<ArtState>,
    debounce: slint::Timer,
}

fn limit(s: Option<&str>) -> String {
    s.unwrap_or("").chars().take(200).collect()
}

impl Artwork {
    pub fn new() -> Artwork {
        Artwork { s: RefCell::new(ArtState::default()), debounce: slint::Timer::default() }
    }

    pub fn start(&self) {
        if app().settings.borrow().online_artwork {
            tokio::spawn(search::warm_up());
        }
    }

    /// Une pochette est en cours de recherche pour le morceau actuel.
    pub fn pending(&self) -> bool {
        let s = self.s.borrow();
        s.key != s.loaded_key
    }

    /// Le lien Apple Music du morceau actuel n'est pas encore connu.
    pub fn link_pending(&self) -> bool {
        let s = self.s.borrow();
        s.key != s.link_key
    }

    pub fn accent_hex(&self) -> Option<String> {
        self.s.borrow().rendered.as_ref().and_then(|r| r.accent).map(|(r, g, b)| format!("#{r:02X}{g:02X}{b:02X}"))
    }

    /// À appeler quand le réglage « Pochettes en ligne » change.
    pub fn refresh(&self) {
        {
            let mut s = self.s.borrow_mut();
            // Valeurs qu'aucun morceau n'a : on recharge dans tous les cas, y compris pour effacer (réglage désactivé)
            s.key = Some("\0".into());
            s.loaded_key = Some("\0\0".into());
        }
        self.on_media_changed();
    }

    pub fn on_media_changed(&self) {
        let m = app().media.info();
        // Recherche en ligne désactivable (menu > « Pochettes en ligne »)
        let online = app().settings.borrow().online_artwork;
        let key = (online && m.available && m.title.as_deref().map(|t| !t.trim().is_empty()).unwrap_or(false))
            .then(|| format!("{}|{}", m.artist.clone().unwrap_or_default(), m.title.clone().unwrap_or_default()));
        let mut s = self.s.borrow_mut();
        if key != s.key {
            s.key = key;
            // L'iPhone envoie artiste, album puis titre, à quelques ms d'écart
            self.debounce.start(slint::TimerMode::SingleShot, Duration::from_millis(80), || spawn(async { app().artwork.load().await }));
        }
    }

    async fn load(&self) {
        let key = self.s.borrow().key.clone();
        if key == self.s.borrow().loaded_key {
            return;
        }
        let mut found: (Option<Vec<u8>>, Option<String>, Option<String>) = (None, None, None);
        if key.is_some() {
            let m = app().media.info();
            let (artist, title, album) = (limit(m.artist.as_deref()), limit(m.title.as_deref()), m.album.as_deref().map(|a| limit(Some(a))));
            // Hors ligne, rien trouvé… : pas de pochette
            found = tokio::spawn(async move { fetch(&artist, &title, album.as_deref()).await }).await.unwrap_or_default();
            if key != self.s.borrow().key {
                return; // le morceau a encore changé entre-temps
            }
        }
        // Décodage, couleur dominante et touches : une seule lecture de l'image, hors du fil d'interface
        let mut rendered = None;
        if let Some(image) = found.0.clone() {
            rendered = tokio::task::spawn_blocking(move || render(&image)).await.ok().flatten();
            if key != self.s.borrow().key {
                return;
            }
            if rendered.is_none() {
                found = (None, None, None);
            }
        }
        {
            let mut s = self.s.borrow_mut();
            s.loaded_key = key.clone();
            let image = found.0.map(Arc::new);
            // « v2 » : change l'identifiant quand le rendu des touches change (le Stream Deck redemande alors les images)
            s.id = image.as_ref().map(|img| {
                let mut h = sha1_smol::Sha1::new();
                h.update(b"v2");
                h.update(img);
                h.digest().to_string().to_uppercase()[..12].to_string()
            });
            s.image_url = image.as_ref().and(found.1);
            s.page_url = image.as_ref().and(found.2);
            s.image = image;
            s.rendered = rendered.map(Arc::new);
        }
        changed(topic::ARTWORK);
        self.load_link(key).await;
    }

    async fn load_link(&self, key: Option<String>) {
        let mut link = None;
        if key.is_some() {
            let m = app().media.info();
            if key != self.s.borrow().key {
                return;
            }
            let (artist, title, album) = (limit(m.artist.as_deref()), limit(m.title.as_deref()), m.album.as_deref().map(|a| limit(Some(a))));
            let page = self.s.borrow().page_url.clone();
            link = tokio::spawn(async move { fetch_link(&artist, &title, album.as_deref(), page).await }).await.ok().flatten();
        }
        {
            let mut s = self.s.borrow_mut();
            if key != s.loaded_key {
                return; // un autre morceau a été chargé entre-temps
            }
            s.apple_url = link;
            s.link_key = key;
        }
        changed(topic::ARTWORK);
    }

    /// Page à ouvrir pour le morceau en cours : celle de la recherche, sinon une nouvelle recherche
    /// (morceau trouvé via le cache de l'album), sinon la recherche Apple Music.
    pub async fn resolve_page(&self) -> Option<String> {
        let m = app().media.info();
        if !m.available || m.title.as_deref().map(|t| t.trim().is_empty()).unwrap_or(true) {
            return None;
        }
        // Recherche en cours : la page connue est encore celle du morceau précédent
        if let Some(p) = self.s.borrow().page_url.clone().filter(|_| !self.pending()) {
            return Some(p);
        }
        let key = self.s.borrow().key.clone();
        let (artist, title, album) = (limit(m.artist.as_deref()), limit(m.title.as_deref()), m.album.as_deref().map(|a| limit(Some(a))));
        if app().settings.borrow().online_artwork {
            let (a, t, al) = (artist.clone(), title.clone(), album.clone());
            let found = tokio::spawn(async move { search::find(&a, &t, al.as_deref()).await.and_then(|f| f.page) }).await.ok().flatten();
            if let Some(p) = found {
                if !self.pending() && self.s.borrow().key == key {
                    self.s.borrow_mut().page_url = Some(p.clone());
                }
                return Some(p);
            }
        }
        Some(search::apple_search_url(&artist, &title))
    }

    pub fn shutdown(&self) {
        self.debounce.stop();
    }
}

// ---------- Cache et téléchargement ----------

fn cache_file(k: &str) -> PathBuf {
    cache_dir().join(format!("{}.jpg", sha1_smol::Sha1::from(k.to_lowercase().as_bytes()).digest().to_string().to_uppercase()))
}

fn sibling(file: &Path, ext: &str) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(ext);
    PathBuf::from(s)
}

/// JPEG ou PNG uniquement (signature vérifiée avant tout décodage).
pub fn is_image(b: &[u8]) -> bool {
    b.len() > 8 && ((b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF) || (b[0] == 0x89 && b[1] == 0x50 && b[2] == 0x4E && b[3] == 0x47))
}

/// Adresse relue du cache, vérifiée comme à la recherche (le fichier pourrait avoir été modifié).
fn read_url(path: &Path, page: bool) -> Option<String> {
    let s = std::fs::read_to_string(path).ok()?.trim().to_string();
    let ok = s.len() < 600 && if page { search::is_allowed_page_url(&s) } else { search::is_allowed_image_url(&s) };
    ok.then_some(s)
}

/// Image, adresse d'origine (fichier .url à côté du cache) et page du morceau (.page, cache par morceau seulement).
async fn fetch(artist: &str, title: &str, album: Option<&str>) -> (Option<Vec<u8>>, Option<String>, Option<String>) {
    // « v2| » : nouvelle recherche, les anciennes pochettes (parfois fausses) ne sont plus utilisées.
    // Cache par morceau, et par album : le morceau suivant du même album s'affiche sans attendre.
    let track_file = cache_file(&format!("v2|{artist}|{title}"));
    let album_file = album.filter(|a| !a.trim().is_empty()).map(|a| cache_file(&format!("v2|album|{artist}|{a}")));
    for file in [Some(track_file.clone()), album_file.clone()].into_iter().flatten() {
        let Ok(cached) = std::fs::read(&file) else { continue };
        if is_image(&cached) {
            // Pochette mise en cache avant le statut Discord : on retrouve seulement son adresse
            let mut known = read_url(&sibling(&file, ".url"), false);
            let page = if file == track_file { read_url(&sibling(&file, ".page"), true) } else { None };
            if known.is_none() {
                // Hors ligne : la pochette reste affichée, sans image sur Discord
                if let Some(found) = search::find(artist, title, album).await {
                    let _ = std::fs::write(sibling(&file, ".url"), &found.image);
                    known = Some(found.image);
                }
            }
            return (Some(cached), known, page);
        }
        let _ = std::fs::remove_file(&file); // fichier abîmé ou remplacé : on le jette
    }

    let Some(found) = search::find(artist, title, album).await else { return (None, None, None) };
    let Ok(resp) = search::HTTP.get(&found.image).send().await.and_then(|r| r.error_for_status()) else { return (None, None, None) };
    if resp.content_length().map(|l| l as usize > MAX_DOWNLOAD_BYTES).unwrap_or(false) {
        return (None, None, None);
    }
    let Ok(bytes) = resp.bytes().await else { return (None, None, None) };
    if bytes.len() > MAX_DOWNLOAD_BYTES || !is_image(&bytes) {
        return (None, None, None);
    }
    let bytes = bytes.to_vec();
    let _ = std::fs::create_dir_all(cache_dir());
    let _ = std::fs::write(&track_file, &bytes);
    let _ = std::fs::write(sibling(&track_file, ".url"), &found.image);
    if let Some(p) = &found.page {
        let _ = std::fs::write(sibling(&track_file, ".page"), p);
    }
    if let Some(af) = &album_file {
        let _ = std::fs::write(af, &bytes);
        let _ = std::fs::write(sibling(af, ".url"), &found.image);
    }
    prune_cache();
    (Some(bytes), Some(found.image), found.page)
}

/// Lien Apple Music : page déjà trouvée, sinon fichier .apple à côté de la pochette, sinon recherche.
async fn fetch_link(artist: &str, title: &str, album: Option<&str>, page: Option<String>) -> Option<String> {
    let apple = |p: &String| search::is_apple_page(p);
    let track_file = cache_file(&format!("v2|{artist}|{title}"));
    let file = sibling(&track_file, ".apple");
    if let Some(p) = page.filter(apple).or_else(|| read_url(&file, true).filter(apple)) {
        return Some(p);
    }
    let found = search::apple_page(artist, title, album).await?;
    if track_file.exists() {
        let _ = std::fs::write(&file, &found); // sans pochette à côté, prune_cache ne l'effacerait jamais
    }
    Some(found)
}

/// Garde le cache sous MAX_CACHE_FILES pochettes (les plus anciennes partent).
fn prune_cache() {
    let Ok(dir) = std::fs::read_dir(cache_dir()) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = dir
        .flatten()
        .filter(|e| e.path().extension().map(|x| x.eq_ignore_ascii_case("jpg")).unwrap_or(false))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old) in files.into_iter().skip(MAX_CACHE_FILES) {
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::remove_file(sibling(&old, ".url"));
        let _ = std::fs::remove_file(sibling(&old, ".page"));
        let _ = std::fs::remove_file(sibling(&old, ".apple"));
    }
}

// ---------- Rendu ----------

fn render(bytes: &[u8]) -> Option<Rendered> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let img = reader.decode().ok()?.to_rgba8();
    if img.width() < 16 || img.height() < 16 {
        return None; // dimensions inattendues
    }
    let accent = dominant_color(&img);
    let side = img.width().min(img.height());
    let square = image::imageops::crop_imm(&img, (img.width() - side) / 2, (img.height() - side) / 2, side, side).to_image();
    let key = image::imageops::resize(&square, 144, 144, image::imageops::FilterType::CatmullRom);
    let pw = 192u32;
    let ph = ((img.height() as f64 * pw as f64 / img.width() as f64).round() as u32).max(1);
    let panel = image::imageops::resize(&img, pw, ph, image::imageops::FilterType::CatmullRom);
    Some(Rendered {
        accent,
        key_playing: compose_key(&key, true, accent)?,
        key_paused: compose_key(&key, false, accent)?,
        panel: (pw, ph, panel.into_raw()),
    })
}

pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    const K: f32 = 0.552_284_8; // arc de cercle en courbe de Bézier
    let (rr, b) = (r.min(w / 2.0).min(h / 2.0), r.min(w / 2.0).min(h / 2.0) * K);
    let mut p = PathBuilder::new();
    p.move_to(x + rr, y);
    p.line_to(x + w - rr, y);
    p.cubic_to(x + w - rr + b, y, x + w, y + rr - b, x + w, y + rr);
    p.line_to(x + w, y + h - rr);
    p.cubic_to(x + w, y + h - rr + b, x + w - rr + b, y + h, x + w - rr, y + h);
    p.line_to(x + rr, y + h);
    p.cubic_to(x + rr - b, y + h, x, y + h - rr + b, x, y + h - rr);
    p.line_to(x, y + rr);
    p.cubic_to(x, y + rr - b, x + rr - b, y, x + rr, y);
    p.close();
    p.finish()
}

/// Touche « Pochette » du Stream Deck : la pochette plein cadre (titre posé dessus par Stream Deck) ;
/// légèrement assombrie quand la musique est en pause.
fn compose_key(key: &image::RgbaImage, playing: bool, accent: Option<(u8, u8, u8)>) -> Option<String> {
    const S: f32 = 144.0;
    let mut data = Vec::with_capacity(key.as_raw().len());
    for p in key.pixels() {
        let [r, g, b, a] = p.0;
        let m = |c: u8| ((c as u16 * a as u16 + 127) / 255) as u8;
        data.extend([m(r), m(g), m(b), a]);
    }
    let mut pm = Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(144, 144)?)?;
    if !playing {
        let mut paint = Paint::default();
        paint.set_color_rgba8(0, 0, 0, 120);
        pm.fill_rect(Rect::from_xywh(0.0, 0.0, S, S)?, &paint, Transform::identity(), None);
    }
    // dégradé sombre en bas : le titre affiché par Stream Deck reste lisible
    let mut fade = Paint::default();
    fade.shader = LinearGradient::new(
        Point::from_xy(0.0, 76.0),
        Point::from_xy(0.0, S),
        vec![GradientStop::new(0.0, Color::from_rgba8(0, 0, 0, 0)), GradientStop::new(1.0, Color::from_rgba8(0, 0, 0, 210))],
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    pm.fill_rect(Rect::from_xywh(0.0, 77.0, S, S - 77.0)?, &fade, Transform::identity(), None);
    // bordure à la couleur dominante (thème dynamique), plus discrète en pause
    if let Some((r, g, b)) = accent {
        let mut paint = Paint::default();
        paint.anti_alias = true;
        paint.set_color_rgba8(r, g, b, if playing { 255 } else { 150 });
        let path = rounded_rect(3.5, 3.5, S - 7.0, S - 7.0, 20.0)?;
        pm.stroke_path(&path, &paint, &Stroke { width: 7.0, ..Stroke::default() }, Transform::identity(), None);
    }
    let _ = FillRule::Winding;
    Some(base64::engine::general_purpose::STANDARD.encode(pm.encode_png().ok()?))
}

/// Teinte, saturation et luminosité, comme System.Drawing.Color (teinte en degrés, le reste de 0 à 1).
pub fn hsl(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if max + min > 1.0 { d / (2.0 - max - min) } else { d / (max + min) };
    let mut h = if r == max {
        (g - b) / d
    } else if g == max {
        2.0 + (b - r) / d
    } else {
        4.0 + (r - g) / d
    } * 60.0;
    if h < 0.0 {
        h += 360.0;
    }
    (h, s, l)
}

/// Couleur dominante : pochette réduite à 40×40, pixels regroupés par teinte (18 secteurs de 20°),
/// pondérés par leur saturation (les gris, noirs et blancs comptent à peine). Le secteur le plus lourd
/// donne la couleur moyenne, ravivée pour ressortir sur le fond sombre du Stream Deck et du panneau.
pub fn dominant_color(src: &image::RgbaImage) -> Option<(u8, u8, u8)> {
    const N: u32 = 40;
    let small = image::imageops::resize(src, N, N, image::imageops::FilterType::Triangle);
    let (mut weight, mut rs, mut gs, mut bs) = ([0f64; 18], [0f64; 18], [0f64; 18], [0f64; 18]);
    let mut colorful = 0.0;
    for p in small.pixels() {
        let [r, g, b, _] = p.0;
        let (h, s, l) = hsl(r, g, b);
        if !(0.1..=0.95).contains(&l) || s < 0.15 {
            continue;
        }
        let w = s * s * (1.0 - (l - 0.5).abs() * 1.4);
        if w <= 0.0 {
            continue;
        }
        let k = ((h / 20.0) as usize).min(17);
        weight[k] += w;
        rs[k] += r as f64 * w;
        gs[k] += g as f64 * w;
        bs[k] += b as f64 * w;
        colorful += w;
    }
    if colorful < (N * N) as f64 * 0.01 {
        return None; // pochette en noir et blanc : pas de teinte
    }
    let best = (0..18).max_by(|a, b| weight[*a].total_cmp(&weight[*b]).then(b.cmp(a)))?;
    let avg = ((rs[best] / weight[best]) as u8, (gs[best] / weight[best]) as u8, (bs[best] / weight[best]) as u8);
    // ravive : assez saturée et claire pour se détacher du fond sombre, sans devenir fluo
    let (h, s, l) = hsl(avg.0, avg.1, avg.2);
    Some(from_hsl(h, s.clamp(0.5, 0.85), l.clamp(0.55, 0.68)))
}

fn from_hsl(h: f64, s: f64, l: f64) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match hp {
        v if v < 1.0 => (c, x, 0.0),
        v if v < 2.0 => (x, c, 0.0),
        v if v < 3.0 => (0.0, c, x),
        v if v < 4.0 => (0.0, x, c),
        v if v < 5.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let f = |v: f64| ((v + m) * 255.0).round() as u8;
    (f(r), f(g), f(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(hsl(255, 0, 0), (0.0, 1.0, 0.5));
        assert_eq!(from_hsl(0.0, 1.0, 0.5), (255, 0, 0));
        let red = image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 30, 30, 255]));
        let (r, g, b) = dominant_color(&red).unwrap();
        assert!(r > 200 && g < 120 && b < 120);
        let gray = image::RgbaImage::from_pixel(64, 64, image::Rgba([90, 90, 90, 255]));
        assert_eq!(dominant_color(&gray), None);
    }

    #[test]
    fn cache_name_matches_csharp() {
        // SHA1 hexadécimal en majuscules de la clé en minuscules, comme Convert.ToHexString
        let f = cache_file("v2|A|B");
        assert_eq!(f.file_name().unwrap().to_str().unwrap(), format!("{}.jpg", sha1_smol::Sha1::from("v2|a|b").digest().to_string().to_uppercase()));
    }

    #[test]
    fn renders_png_key() {
        let img = image::RgbaImage::from_pixel(300, 200, image::Rgba([20, 120, 220, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let r = render(&png).unwrap();
        assert!(r.accent.is_some() && r.key_playing.starts_with("iVBOR") && r.panel.0 == 192 && r.panel.1 == 128);
    }
}
