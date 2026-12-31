//! Retrouve l'adresse de la pochette d'un morceau à partir de l'artiste, du titre et de l'album.
//! Plusieurs recherches sont tentées (morceau, album, titre seul) sur iTunes puis Deezer, et un
//! résultat n'est retenu que si l'artiste correspond : mieux vaut pas de pochette qu'une fausse.
//! Seuls ces trois textes quittent le PC.

use futures_util::stream::{FuturesUnordered, StreamExt};
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

pub const MAX_DOWNLOAD_BYTES: usize = 4 * 1024 * 1024;

/// Client HTTP : délai de 8 s, 3 redirections au plus.
pub static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::limited(3))
        .user_agent("Ondes/2.0")
        .build()
        .expect("client HTTP")
});

fn host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let h = &rest[..end];
    if h.contains('@') || h.contains(':') {
        return None; // ni identifiants ni port : seules les adresses ordinaires sont acceptées
    }
    Some(h.to_ascii_lowercase())
}

/// Images acceptées uniquement en HTTPS depuis Apple, Deezer et Cover Art Archive (MusicBrainz).
pub fn is_allowed_image_url(url: &str) -> bool {
    host(url).map(|h| h.ends_with(".mzstatic.com") || h.ends_with(".dzcdn.net") || h == "coverartarchive.org").unwrap_or(false)
}

/// Pages qu'Ondes accepte d'ouvrir dans le navigateur.
pub fn is_allowed_page_url(url: &str) -> bool {
    host(url).map(|h| matches!(h.as_str(), "music.apple.com" | "www.deezer.com" | "deezer.com" | "musicbrainz.org")).unwrap_or(false)
}

#[derive(Clone, Debug)]
struct Candidate {
    artist: String,
    title: String,
    album: String,
    image: String,
    page: Option<String>,
}

/// Pochette trouvée, et page du morceau (Apple Music, Deezer ou MusicBrainz) si connue.
pub struct Found {
    pub image: String,
    pub page: Option<String>,
}

type Search = Pin<Box<dyn Future<Output = Result<Vec<Candidate>, reqwest::Error>> + Send>>;

pub async fn find(artist: &str, title: &str, album: Option<&str>) -> Option<Found> {
    let mut artists = split_artists(artist);
    let main = artists.first().cloned().unwrap_or_else(|| normalize(artist));
    artists.insert(0, normalize(artist)); // nom complet d'abord (« Bigflo & Oli »)
    let clean_album = album.filter(|a| !a.trim().is_empty()).map(self::clean_title);
    let clean_title = clean_title(title);
    if main.is_empty() && clean_title.is_empty() {
        return None;
    }

    // Vague 1 : recherches précises, lancées en même temps ; vague 2 (plus larges) seulement si rien de sûr
    let mut precise: Vec<Search> = vec![
        Box::pin(itunes(format!("{main} {clean_title}"), "song")),
        Box::pin(deezer(format!("artist:\"{main}\" track:\"{clean_title}\""), "track")),
    ];
    if let Some(al) = &clean_album {
        precise.push(Box::pin(itunes(format!("{main} {al}"), "album")));
        precise.push(Box::pin(deezer(format!("artist:\"{main}\" album:\"{al}\""), "album")));
    }
    let broad: Vec<Search> = vec![Box::pin(deezer(format!("{main} {clean_title}"), "track")), Box::pin(itunes(clean_title.clone(), "song"))];
    // Vague 3 : discographie de l'artiste chez Apple (le moteur de recherche rate des titres courts ou
    // récents que le catalogue connaît) et MusicBrainz / Cover Art Archive (base ouverte)
    let deep: Vec<Search> = vec![Box::pin(itunes_discography(main.clone())), Box::pin(musicbrainz(main.clone(), clean_title.clone()))];

    let mut best: Option<Candidate> = None;
    let mut best_score = 0;
    for wave in [precise, broad, deep] {
        // Les réponses sont traitées dans leur ordre d'arrivée ; dès qu'un résultat est sûr, on abandonne le reste
        let mut pending: FuturesUnordered<Search> = wave.into_iter().collect();
        while let Some(done) = pending.next().await {
            let Ok(list) = done else { continue }; // service indisponible : on garde les autres
            for c in list {
                let s = score(&c, &artists, &clean_title, clean_album.as_deref());
                if s > best_score {
                    best_score = s;
                    best = Some(c);
                }
            }
            if best_score >= 7 {
                break; // artiste + titre (ou album) exacts
            }
        }
        if best_score >= 5 {
            break; // artiste exact + titre ou album proche : inutile d'élargir
        }
    }
    let best = best?;
    if !is_allowed_image_url(&best.image) {
        return None;
    }
    Some(Found { image: best.image, page: best.page.filter(|p| is_allowed_page_url(p)) })
}

/// Page Apple Music exacte du morceau (la pochette, elle, vient souvent de Deezer).
pub async fn apple_page(artist: &str, title: &str, album: Option<&str>) -> Option<String> {
    let mut artists = split_artists(artist);
    let main = artists.first().cloned().unwrap_or_else(|| normalize(artist));
    artists.insert(0, normalize(artist));
    let (title, album) = (clean_title(title), album.map(clean_title));
    let list = itunes(format!("{main} {title}"), "song").await.ok()?;
    best_page(list, &artists, &title, album.as_deref())
}

/// Le titre doit correspondre : le bon album ne suffit pas, le lien ouvrirait un autre morceau.
fn best_page(list: Vec<Candidate>, artists: &[String], title: &str, album: Option<&str>) -> Option<String> {
    list.into_iter()
        .filter(|c| score(c, artists, title, None) >= 5)
        .rev() // à égalité, max_by_key garde le dernier : on veut le premier résultat d'Apple
        .max_by_key(|c| score(c, artists, title, album))
        .and_then(|c| c.page)
        .filter(|p| is_apple_page(p))
}

pub fn is_apple_page(url: &str) -> bool {
    host(url).as_deref() == Some("music.apple.com")
}

/// Recherche Apple Music, quand la page exacte est inconnue. 512 octets au plus (limite des boutons Discord).
pub fn apple_search_url(artist: &str, title: &str) -> String {
    let mut term = format!("{artist} {title}").trim().to_string();
    loop {
        let url = format!("https://music.apple.com/fr/search?term={}", urlencoding::encode(&term));
        if url.len() <= 512 {
            return url;
        }
        term.pop();
    }
}

static INSTRUMENTAL: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?i)instrumental|karaok").unwrap());

/// 0 = refusé. L'artiste doit correspondre, et le titre ou l'album aussi.
fn score(c: &Candidate, artists: &[String], title: &str, album: Option<&str>) -> i32 {
    let (a, t, al) = (normalize(&c.artist), clean_title(&c.title), clean_title(&c.album));
    let words: HashSet<&str> = a.split(' ').filter(|w| !w.is_empty()).collect();
    let mut artist = 0;
    for x in artists {
        if x.is_empty() {
            continue;
        }
        if a == *x {
            artist = 4;
            break;
        }
        if words.contains(x.as_str()) || (x.chars().count() >= 4 && a.contains(x.as_str())) || (a.chars().count() >= 4 && x.contains(a.as_str())) {
            artist = artist.max(2);
        }
    }
    if artist == 0 {
        return 0;
    }
    let title_score = if !t.is_empty() && t == title {
        3
    } else if title.chars().count() >= 3 && (t.contains(title) || (title.contains(t.as_str()) && t.chars().count() >= 3)) {
        1
    } else {
        0
    };
    let album_score = match album {
        Some(album) if !al.is_empty() => {
            if al == album {
                3
            } else if al.contains(album) || album.contains(al.as_str()) {
                1
            } else {
                0
            }
        }
        _ => 0,
    };
    if title_score == 0 && album_score == 0 {
        return 0;
    }
    let penalty = if INSTRUMENTAL.is_match(&c.title) { 2 } else { 0 };
    (artist + title_score + album_score - penalty).max(1)
}

// ---------- Services ----------

/// Ouvre à l'avance les connexions HTTPS (DNS + TLS) : la première pochette arrive plus vite.
pub async fn warm_up() {
    for host in ["https://itunes.apple.com/", "https://api.deezer.com/"] {
        let _ = HTTP.head(host).send().await;
    }
}

async fn get_json(url: String) -> Result<Value, reqwest::Error> {
    let bytes = HTTP.get(url).send().await?.error_for_status()?.bytes().await?;
    Ok(serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn s(v: &Value, name: &str) -> Option<String> {
    v.get(name).and_then(|x| x.as_str()).map(|x| x.to_string())
}

fn enc(s: &str) -> String {
    urlencoding::encode(s.trim()).into_owned()
}

async fn itunes(term: String, entity: &'static str) -> Result<Vec<Candidate>, reqwest::Error> {
    let doc = get_json(format!("https://itunes.apple.com/search?term={}&media=music&entity={entity}&limit=15&country=FR", enc(&term))).await?;
    let mut list = Vec::new();
    for r in doc.get("results").and_then(|x| x.as_array()).into_iter().flatten() {
        let Some(art) = s(r, "artworkUrl100") else { continue };
        list.push(Candidate {
            artist: s(r, "artistName").unwrap_or_default(),
            title: s(r, "trackName").or_else(|| s(r, "collectionName")).unwrap_or_default(),
            album: s(r, "collectionName").unwrap_or_default(),
            image: art.replace("100x100bb", "600x600bb"),
            page: clean_apple(s(r, "trackViewUrl").or_else(|| s(r, "collectionViewUrl"))),
        });
    }
    Ok(list)
}

/// Tous les morceaux de l'artiste dans le catalogue Apple (recherche de l'artiste, puis « lookup »).
async fn itunes_discography(artist: String) -> Result<Vec<Candidate>, reqwest::Error> {
    let mut list = Vec::new();
    if artist.is_empty() {
        return Ok(list);
    }
    let found = get_json(format!("https://itunes.apple.com/search?term={}&media=music&entity=musicArtist&limit=5&country=FR", enc(&artist))).await?;
    let id = found
        .get("results")
        .and_then(|x| x.as_array())
        .into_iter()
        .flatten()
        .find(|r| normalize(&s(r, "artistName").unwrap_or_default()) == artist)
        .and_then(|r| r.get("artistId").and_then(|v| v.as_i64()));
    let Some(id) = id else { return Ok(list) }; // homonyme incertain : on s'abstient
    let doc = get_json(format!("https://itunes.apple.com/lookup?id={id}&entity=song&limit=200&country=FR")).await?;
    for r in doc.get("results").and_then(|x| x.as_array()).into_iter().flatten() {
        if s(r, "wrapperType").as_deref() != Some("track") {
            continue;
        }
        let Some(art) = s(r, "artworkUrl100") else { continue };
        list.push(Candidate {
            artist: s(r, "artistName").unwrap_or_default(),
            title: s(r, "trackName").unwrap_or_default(),
            album: s(r, "collectionName").unwrap_or_default(),
            image: art.replace("100x100bb", "600x600bb"),
            page: clean_apple(s(r, "trackViewUrl").or_else(|| s(r, "collectionViewUrl"))),
        });
    }
    Ok(list)
}

fn is_guid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36 && b.iter().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { *c == b'-' } else { c.is_ascii_hexdigit() })
}

/// MusicBrainz (enregistrements) → pochette du groupe de sorties sur Cover Art Archive.
async fn musicbrainz(artist: String, title: String) -> Result<Vec<Candidate>, reqwest::Error> {
    let mut list = Vec::new();
    if artist.is_empty() || title.is_empty() {
        return Ok(list);
    }
    let q = |s: &str| s.replace(['\\', '"'], " ");
    let query = enc(&format!("recording:\"{}\" AND artist:\"{}\"", q(&title), q(&artist)));
    let resp = HTTP
        .get(format!("https://musicbrainz.org/ws/2/recording?query={query}&fmt=json&limit=10"))
        .header("User-Agent", "Ondes/2.0 (lecteur de bureau Windows)") // exigé par MusicBrainz
        .send()
        .await?
        .error_for_status()?;
    let doc: Value = serde_json::from_slice(&resp.bytes().await?).unwrap_or(Value::Null);
    for rec in doc.get("recordings").and_then(|x| x.as_array()).into_iter().flatten() {
        let credit = rec
            .get("artist-credit")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().map(|x| s(x, "name").unwrap_or_default()).collect::<Vec<_>>().join(" & "))
            .unwrap_or_default();
        for rel in rec.get("releases").and_then(|x| x.as_array()).into_iter().flatten().take(3) {
            let Some(rgid) = rel.get("release-group").and_then(|g| s(g, "id")).filter(|g| is_guid(g)) else { continue };
            let g = rgid.to_ascii_lowercase();
            list.push(Candidate {
                artist: credit.clone(),
                title: s(rec, "title").unwrap_or_default(),
                album: s(rel, "title").unwrap_or_default(),
                image: format!("https://coverartarchive.org/release-group/{g}/front-500"),
                page: Some(format!("https://musicbrainz.org/release-group/{g}")),
            });
        }
    }
    Ok(list)
}

async fn deezer(query: String, kind: &'static str) -> Result<Vec<Candidate>, reqwest::Error> {
    let path = if kind == "album" { "/album" } else { "" };
    let doc = get_json(format!("https://api.deezer.com/search{path}?q={}&limit=15", urlencoding::encode(&query))).await?;
    let mut list = Vec::new();
    for r in doc.get("data").and_then(|x| x.as_array()).into_iter().flatten() {
        let album = if kind == "album" { Some(r) } else { r.get("album") };
        let Some(album) = album.filter(|a| a.is_object()) else { continue };
        let Some(art) = s(album, "cover_xl").or_else(|| s(album, "cover_big")).map(|a| a.replace("/1000x1000-", "/600x600-")) else { continue };
        let artist = r.get("artist").filter(|a| a.is_object()).and_then(|a| s(a, "name")).unwrap_or_default();
        let album_title = s(album, "title").unwrap_or_default();
        list.push(Candidate {
            artist,
            title: if kind == "album" { album_title.clone() } else { s(r, "title").unwrap_or_default() },
            album: album_title,
            image: art,
            page: s(r, "link").or_else(|| s(album, "link")),
        });
    }
    Ok(list)
}

static UO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([?&])uo=\d+&?").unwrap());

/// Lien Apple Music sans le suivi « ?uo=4 » ajouté par l'API.
fn clean_apple(url: Option<String>) -> Option<String> {
    url.map(|u| UO.replace_all(&u, "$1").trim_end_matches(['?', '&']).to_string())
}

// ---------- Normalisation ----------

static SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*(?:,|&|;|/|\+|\bfeat\.?|\bft\.?|\bfeaturing\b|\bavec\b|\bwith\b|\s[x×]\s|\bet\b|\band\b)\s*").unwrap());
static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[\(\[].*?[\)\]]").unwrap());
static FEAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s+(?:feat\.?|ft\.?|featuring)\s.*$").unwrap());
static SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s+-\s+(?:single|ep|remaster(?:ed)?.*|radio edit|version.*|réédition.*)$").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// « Scridge & Sasso », « A feat. B », « A x B » → [« scridge », « sasso »].
pub fn split_artists(artist: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in SPLIT.split(artist) {
        let n = normalize(part);
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// Titre sans « (feat. …) », « [Remastered] », « - Single »…, normalisé.
pub fn clean_title(s: &str) -> String {
    let s = BRACKETS.replace_all(s, " ");
    let s = FEAT.replace(&s, "");
    let s = SUFFIX.replace(&s, "");
    normalize(&s)
}

/// Minuscules, sans accents ni ponctuation, espaces simples.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.nfd() {
        if is_combining_mark(ch) {
            continue;
        }
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
        } else {
            out.push(' ');
        }
    }
    SPACES.replace_all(&out, " ").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_like_csharp() {
        assert_eq!(normalize("  Éléonore  Déjà-vu! "), "eleonore deja vu");
        assert_eq!(split_artists("Bigflo & Oli feat. Gims"), vec!["bigflo", "oli", "gims"]);
        assert_eq!(split_artists("A x B"), vec!["a", "b"]);
        assert_eq!(clean_title("Titre (feat. X) - Remastered 2011"), "titre");
        assert_eq!(clean_title("Song [Live] - Single"), "song");
    }

    #[test]
    fn scores() {
        let c = Candidate { artist: "Bigflo & Oli".into(), title: "Dommage".into(), album: "La vraie vie".into(), image: String::new(), page: None };
        let artists = vec![normalize("Bigflo & Oli"), "bigflo".into(), "oli".into()];
        assert_eq!(score(&c, &artists, "dommage", Some("la vraie vie")), 10);
        assert_eq!(score(&c, &artists, "autre chose", None), 0);
    }

    #[test]
    fn apple_link_is_the_right_track() {
        let c = |title: &str, page: &str| Candidate { artist: "Sniper".into(), title: title.into(), album: "Gravé dans la roche".into(), image: String::new(), page: Some(page.into()) };
        let artists = vec!["sniper".to_string()];
        let list = || vec![c("Autre", "https://music.apple.com/1"), c("Gravé dans la roche", "https://music.apple.com/2"), c("Gravé dans la roche", "https://music.apple.com/3")];
        assert_eq!(best_page(list(), &artists, "grave dans la roche", Some("grave dans la roche")).unwrap(), "https://music.apple.com/2");
        assert_eq!(best_page(list(), &artists, "absent", Some("grave dans la roche")), None); // même album, autre morceau
        assert!(apple_search_url(&"é".repeat(200), &"漢".repeat(200)).len() <= 512);
    }

    #[test]
    fn urls() {
        assert!(is_allowed_image_url("https://is1-ssl.mzstatic.com/a/600x600bb.jpg"));
        assert!(!is_allowed_image_url("http://is1-ssl.mzstatic.com/a.jpg"));
        assert!(!is_allowed_image_url("https://evil.com/?x=.mzstatic.com"));
        assert!(is_allowed_page_url("https://music.apple.com/fr/album/x"));
        assert_eq!(clean_apple(Some("https://music.apple.com/a?i=1&uo=4".into())).unwrap(), "https://music.apple.com/a?i=1");
        assert_eq!(clean_apple(Some("https://music.apple.com/a?uo=4".into())).unwrap(), "https://music.apple.com/a");
    }
}
