//! Lien avec BlueZ (le Bluetooth de Linux) par D-Bus. BlueZ expose tout ce qu'il faut pour un iPhone comme pour un
//! Android : connexion, musique et volume (AVRCP), batterie. Le son, lui, est joué par PipeWire ou PulseAudio.
//! À chaque signal on relit tous les objets : quelques Ko, et aucun état à tenir à jour en double.

use crate::app::app;
use crate::rt::on_ui;
use futures_util::{FutureExt, StreamExt};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream};

pub const DEVICE: &str = "org.bluez.Device1";
pub const PLAYER: &str = "org.bluez.MediaPlayer1";
pub const CONTROL: &str = "org.bluez.MediaControl1";
pub const TRANSPORT: &str = "org.bluez.MediaTransport1";
/// Profil « source audio » du téléphone (A2DP).
pub const AUDIO_SOURCE: &str = "0000110a-0000-1000-8000-00805f9b34fb";
/// Le PC côté récepteur : c'est le profil d'un transport qui apporte du son au PC.
const AUDIO_SINK: &str = "0000110b-0000-1000-8000-00805f9b34fb";

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

/// Morceau et lecteur du téléphone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    pub path: String,
    pub app: Option<String>,
    pub playing: bool,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<f64>,
    pub elapsed: f64,
    pub shuffle: Option<u8>,
    pub repeat: Option<u8>,
}

/// Téléphone appairé capable d'envoyer du son.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Phone {
    pub path: String,
    pub name: String,
    /// Relié en Bluetooth (pas forcément pour le son).
    pub linked: bool,
    /// Le son peut arriver sur ce PC.
    pub audio: bool,
    /// Télécommande AVRCP reliée.
    pub control: bool,
    pub battery: Option<i32>,
    pub player: Option<Player>,
    /// Transport audio et volume du téléphone (0–127), s'il le partage.
    pub transport: Option<String>,
    pub volume: Option<u16>,
}

static CONNECTION: Mutex<Option<Connection>> = Mutex::new(None);

fn connection() -> zbus::Result<Connection> {
    CONNECTION.lock().unwrap().clone().ok_or(zbus::Error::InterfaceNotFound)
}

/// Appelle une méthode sans argument (Connect, Play, Next…).
pub async fn call(path: &str, interface: &str, method: &str) -> zbus::Result<()> {
    connection()?.call_method(Some("org.bluez"), path, Some(interface), method, &()).await.map(|_| ())
}

pub async fn connect_profile(path: &str, uuid: &str) -> zbus::Result<()> {
    connection()?.call_method(Some("org.bluez"), path, Some(DEVICE), "ConnectProfile", &(uuid,)).await.map(|_| ())
}

pub async fn set(path: &str, interface: &str, property: &str, value: Value<'_>) -> zbus::Result<()> {
    connection()?.call_method(Some("org.bluez"), path, Some("org.freedesktop.DBus.Properties"), "Set", &(interface, property, value)).await.map(|_| ())
}

pub fn start() {
    tokio::spawn(async {
        loop {
            let e = match watch().await {
                Ok(()) => "connexion D-Bus fermée".to_string(),
                Err(e) => e.to_string(),
            };
            *CONNECTION.lock().unwrap() = None;
            crate::log::write("bluetooth", &format!("D-Bus système indisponible ({e})"));
            publish(Err("Le bus système (D-Bus) ne répond pas.".into()));
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}

fn publish(phones: Result<Vec<Phone>, String>) {
    on_ui(move || app().devices.sync(phones));
}

async fn watch() -> zbus::Result<()> {
    let c = Connection::system().await?;
    let signals = MatchRule::builder().msg_type(zbus::message::Type::Signal).sender("org.bluez")?.build();
    let owner = MatchRule::builder().msg_type(zbus::message::Type::Signal).sender("org.freedesktop.DBus")?.member("NameOwnerChanged")?.arg(0, "org.bluez")?.build();
    let mut signals = MessageStream::for_match_rule(signals, &c, None).await?;
    let mut owner = MessageStream::for_match_rule(owner, &c, None).await?;
    *CONNECTION.lock().unwrap() = Some(c.clone());
    loop {
        publish(match objects(&c).await {
            Ok(o) => parse(&o),
            Err(_) => Err("Le service Bluetooth de Linux (BlueZ) n'est pas lancé ou pas installé.".into()),
        });
        // 5 s au plus : recale la position du morceau, et rattrape un signal manqué
        let ended = tokio::select! {
            m = signals.next() => m.is_none(),
            m = owner.next() => m.is_none(),
            _ = tokio::time::sleep(Duration::from_secs(5)) => false,
        };
        if ended {
            return Ok(());
        }
        // Les signaux arrivent en rafale (titre, artiste, état…) : une seule relecture
        tokio::time::sleep(Duration::from_millis(40)).await;
        while let Some(Some(_)) = signals.next().now_or_never() {}
    }
}

async fn objects(c: &Connection) -> zbus::Result<Objects> {
    c.call_method(Some("org.bluez"), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &()).await?.body().deserialize()
}

fn text(p: &Props, key: &str) -> Option<String> {
    p.get(key).and_then(|v| v.downcast_ref::<&str>().ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn flag(p: &Props, key: &str) -> bool {
    p.get(key).and_then(|v| v.downcast_ref::<bool>().ok()).unwrap_or(false)
}

fn path(p: &Props, key: &str) -> Option<String> {
    p.get(key).and_then(|v| v.downcast_ref::<zbus::zvariant::ObjectPath>().ok()).map(|o| o.to_string())
}

/// Téléphones appairés, triés par nom ; Err : ce qui empêche le Bluetooth de marcher.
fn parse(objects: &Objects) -> Result<Vec<Phone>, String> {
    let all = |interface: &'static str| objects.iter().filter_map(move |(p, i)| i.get(interface).map(|props| (p.as_str(), props)));
    let mut adapters = all("org.bluez.Adapter1").peekable();
    if adapters.peek().is_none() {
        return Err("Aucun adaptateur Bluetooth trouvé sur ce PC.".into());
    }
    if !adapters.any(|(_, p)| flag(p, "Powered")) {
        return Err("Le Bluetooth est éteint : activez-le dans les paramètres.".into());
    }
    let mut phones: Vec<Phone> = objects
        .iter()
        .filter_map(|(at, own)| Some((at.as_str(), own, own.get(DEVICE)?)))
        .filter(|(_, _, p)| {
            let source = p.get("UUIDs").and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok()).is_some_and(|u| u.iter().any(|x| x.eq_ignore_ascii_case(AUDIO_SOURCE)));
            source && flag(p, "Paired")
        })
        .map(|(dev, own, p)| {
            let transport = all(TRANSPORT).find(|(_, t)| path(t, "Device").as_deref() == Some(dev) && text(t, "UUID").is_some_and(|u| u.eq_ignore_ascii_case(AUDIO_SINK)));
            let control = own.get(CONTROL);
            // Plusieurs lecteurs possibles (une app chacun) : celui que BlueZ désigne, sinon le premier
            let chosen = control.and_then(|c| path(c, "Player"));
            let mut players: Vec<(&str, &Props)> = all(PLAYER).filter(|(_, m)| path(m, "Device").as_deref() == Some(dev)).collect();
            players.sort_by_key(|(at, _)| (chosen.as_deref() != Some(*at), at.to_string()));
            Phone {
                path: dev.to_string(),
                name: text(p, "Alias").or_else(|| text(p, "Name")).or_else(|| text(p, "Address")).unwrap_or_else(|| dev.to_string()),
                linked: flag(p, "Connected"),
                audio: transport.is_some(),
                control: control.is_some_and(|c| flag(c, "Connected")) || !players.is_empty(),
                battery: own.get("org.bluez.Battery1").and_then(|b| b.get("Percentage")?.downcast_ref::<u8>().ok()).map(|b| i32::from(b.min(100))),
                player: players.first().map(|(at, m)| player(at, m)),
                volume: transport.and_then(|(_, t)| t.get("Volume")?.downcast_ref::<u16>().ok()).map(|v| v.min(127)),
                transport: transport.map(|(at, _)| at.to_string()),
            }
        })
        .collect();
    phones.sort_by(|a, b| (&a.name, &a.path).cmp(&(&b.name, &b.path)));
    Ok(phones)
}

fn player(at: &str, p: &Props) -> Player {
    let track = p.get("Track").and_then(|v| Props::try_from(v.try_clone().ok()?).ok()).unwrap_or_default();
    // u32::MAX : position ou durée inconnue
    let ms = |p: &Props, key: &str| p.get(key).and_then(|v| v.downcast_ref::<u32>().ok()).filter(|v| *v != u32::MAX).map(|v| f64::from(v) / 1000.0);
    let mode = |key: &str| match text(p, key).as_deref() {
        Some("off") => Some(0),
        Some("singletrack") => Some(1),
        Some("alltracks" | "group") => Some(2),
        _ => None,
    };
    Player {
        path: at.to_string(),
        app: text(p, "Name"),
        playing: matches!(text(p, "Status").as_deref(), Some("playing" | "forward-seek" | "reverse-seek")),
        title: text(&track, "Title"),
        artist: text(&track, "Artist"),
        album: text(&track, "Album"),
        duration: ms(&track, "Duration").filter(|d| *d > 0.0),
        elapsed: ms(p, "Position").unwrap_or(0.0),
        shuffle: mode("Shuffle"),
        repeat: mode("Repeat"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(list: Vec<(&str, Value<'static>)>) -> Props {
        list.into_iter().map(|(k, v)| (k.to_string(), v.try_into().unwrap())).collect()
    }

    fn object(o: &mut Objects, at: &str, interface: &str, list: Vec<(&str, Value<'static>)>) {
        o.entry(OwnedObjectPath::try_from(at).unwrap()).or_default().insert(interface.into(), props(list));
    }

    fn at(s: &'static str) -> Value<'static> {
        zbus::zvariant::ObjectPath::try_from(s).unwrap().into()
    }

    #[test]
    fn explains_missing_bluetooth() {
        let mut o = Objects::new();
        assert!(parse(&o).unwrap_err().contains("adaptateur"));
        object(&mut o, "/org/bluez/hci0", "org.bluez.Adapter1", vec![("Powered", false.into())]);
        assert!(parse(&o).unwrap_err().contains("éteint"));
    }

    #[test]
    fn reads_an_android_phone() {
        let mut o = Objects::new();
        let phone = "/org/bluez/hci0/dev_AA";
        object(&mut o, "/org/bluez/hci0", "org.bluez.Adapter1", vec![("Powered", true.into())]);
        object(&mut o, phone, DEVICE, vec![("Alias", "Pixel".into()), ("Paired", true.into()), ("Connected", true.into()), ("UUIDs", vec![AUDIO_SOURCE.to_uppercase()].into())]);
        // Casque : reçoit du son, n'en envoie pas
        object(&mut o, "/org/bluez/hci0/dev_BB", DEVICE, vec![("Alias", "Casque".into()), ("Paired", true.into()), ("UUIDs", vec![AUDIO_SINK.to_string()].into())]);
        // Téléphone vu à proximité mais pas appairé
        object(&mut o, "/org/bluez/hci0/dev_CC", DEVICE, vec![("Alias", "Voisin".into()), ("Paired", false.into()), ("UUIDs", vec![AUDIO_SOURCE.to_string()].into())]);
        let p = parse(&o).unwrap();
        assert_eq!(p.len(), 1);
        assert!(p[0].linked && !p[0].audio && !p[0].control && p[0].volume.is_none());

        object(&mut o, "/org/bluez/hci0/dev_AA/fd0", TRANSPORT, vec![("Device", at(phone)), ("UUID", AUDIO_SINK.into()), ("Volume", 64u16.into())]);
        object(&mut o, phone, CONTROL, vec![("Connected", true.into()), ("Player", at("/org/bluez/hci0/dev_AA/player1"))]);
        object(&mut o, phone, "org.bluez.Battery1", vec![("Percentage", 81u8.into())]);
        object(&mut o, "/org/bluez/hci0/dev_AA/player0", PLAYER, vec![("Device", at(phone)), ("Name", "Vieux".into())]);
        let track = HashMap::from([("Title", Value::from("Titre")), ("Artist", "Artiste".into()), ("Duration", 180_000u32.into())]);
        object(&mut o, "/org/bluez/hci0/dev_AA/player1", PLAYER, vec![
            ("Device", at(phone)), ("Name", "Spotify".into()), ("Status", "playing".into()), ("Position", 61_500u32.into()), ("Shuffle", "alltracks".into()), ("Repeat", "off".into()), ("Track", track.into()),
        ]);
        let p = parse(&o).unwrap().remove(0);
        assert!(p.audio && p.control);
        assert_eq!((p.volume, p.battery, p.transport.as_deref()), (Some(64), Some(81), Some("/org/bluez/hci0/dev_AA/fd0")));
        let m = p.player.unwrap();
        assert_eq!((m.app.as_deref(), m.title.as_deref(), m.artist.as_deref(), m.album), (Some("Spotify"), Some("Titre"), Some("Artiste"), None));
        assert_eq!((m.playing, m.elapsed, m.duration, m.shuffle, m.repeat), (true, 61.5, Some(180.0), Some(2), Some(0)));
    }
}
