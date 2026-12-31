//! Télécommande de la musique de l'iPhone via AMS (Apple Media Service, Bluetooth basse énergie),
//! le protocole qu'utilisent les montres connectées. Windows ne relaie pas AVRCP en mode récepteur,
//! mais un iPhone appairé en LE se reconnecte de lui-même quand le PC émet une annonce connectable,
//! et expose alors AMS : lecture/pause, pistes, volume réel du téléphone, titre en cours.
//! Les appels entrants (ANCS) passent par la même liaison : voir `calls.rs`.
//! Un téléphone Android n'a pas d'équivalent : il se pilote par les touches multimédias de `remote.rs`.

use crate::app::app;
pub use crate::common::{Command, MediaInfo};
use crate::devices::{DevState, Device, is_apple, le_suffix};
use crate::rt::{buffer, buffer_bytes, changed, guid, off_ui, on_ui, spawn, topic, within};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristic, GattClientCharacteristicConfigurationDescriptorValue, GattCommunicationStatus, GattDeviceService,
    GattServiceProvider, GattServiceProviderAdvertisingParameters, GattServiceUuids, GattCharacteristicUuids, GattSession,
    GattValueChangedEventArgs,
};
use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothConnectionStatus, BluetoothError, BluetoothLEDevice};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Foundation::TypedEventHandler;
use windows::core::{HSTRING, IInspectable};

const AMS_SERVICE: &str = "89D3502B-0F36-433A-8EF4-C502AD55F8DC";
const REMOTE_COMMAND: &str = "9B3C81D8-57B1-4A8A-B8DF-0E56F7CA51C2";
const ENTITY_UPDATE: &str = "2F7CABCE-808D-411F-9A0C-BB92BA96C102";
const ENTITY_ATTRIBUTE: &str = "C6B2F38C-23AB-46D8-A6AB-A3A870BBD5D7";
/// Service propre à Ondes (vide), servant uniquement à émettre une annonce connectable.
const BEACON_SERVICE: &str = "C4EB7FE3-DAD5-4284-B167-C664592E1B22";

/// Durée de vie d'une commande demandée sans liaison : au-delà, l'exécuter surprendrait.
const QUEUE_LIFE: Duration = Duration::from_secs(8);

/// Lecture d'un attribut AMS ratée.
#[derive(Clone, Copy, PartialEq, Debug)]
enum ReadError {
    /// L'iPhone a répondu non.
    Refused,
    /// Aucune réponse : la liaison est morte.
    Dead,
}

#[derive(Default)]
pub(crate) struct State {
    pub beacon: Option<GattServiceProvider>,
    pub device: Option<BluetoothLEDevice>,
    /// Dernière réinscription après un refus de l'iPhone.
    pub refused_at: Option<Instant>,
    /// Lus une fois à l'ouverture : ils ne changent pas, et l'état les demande sans arrêt.
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub device_token: Option<i64>,
    pub session: Option<GattSession>,
    pub remote: Option<GattCharacteristic>,
    pub update: Option<(GattCharacteristic, i64)>,
    pub attribute: Option<GattCharacteristic>,
    pub battery: Option<(GattCharacteristic, i64)>,
    pub services: Vec<GattDeviceService>,
    pub last_resync: Option<Instant>,
    pub resync_failures: u32,
    pub busy: bool,
    /// `ensure` demandé pendant qu'un autre tournait.
    pub again: bool,
    /// Fermetures en cours hors du fil d'interface.
    pub closing: u32,
    pub closing_at: Option<Instant>,
    /// Le son passe mais pas les commandes, depuis…
    pub down_since: Option<Instant>,
    pub rebuilt_at: Option<Instant>,
    /// Dernière commande demandée sans liaison, envoyée dès son retour.
    pub queued: Option<(Command, Instant)>,
    /// Dernière lecture / pause demandée.
    pub playback_asked: Option<Instant>,
    pub disposed: bool,
    pub suspended: bool,
    // Pilotage du volume par pas de 1/16 (pas de l'iPhone)
    pub volume_target: Option<i32>,
    pub volume_sent: i32,
    pub pumping: bool,
    // Valeurs publiées
    pub playing: bool,
    pub app: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<f64>,
    pub elapsed: f64,
    pub elapsed_at: Option<Instant>,
    pub rate: f64,
    pub volume: Option<i32>,
    /// File d'attente AMS : 0 = non, 1 = un (morceau / album), 2 = tout
    pub shuffle: Option<u8>,
    pub repeat: Option<u8>,
    pub battery_level: Option<i32>,
    // ANCS (calls.rs)
    pub ancs_source: Option<(GattCharacteristic, i64)>,
    pub ancs_control: Option<GattCharacteristic>,
    pub ancs_data: Option<(GattCharacteristic, i64)>,
    pub ancs_buffer: Vec<u8>,
    pub ancs_chunk_at: Option<Instant>,
    pub call_uid: Option<u32>,
    pub call_at: Option<Instant>,
    /// Appel en cours (décroché) : notification « appel actif » de l'app Téléphone.
    pub active_uid: Option<u32>,
    pub caller: Option<String>,
    pub pending: HashMap<u32, (u8, u8, u8)>,
    pub ancs_log: VecDeque<String>,
}

pub struct Media {
    pub(crate) s: RefCell<State>,
    attribute_lock: tokio::sync::Mutex<()>,
    retry: slint::Timer,
    /// Abandonne l'inscription en cours : ses objets viennent de la liaison qu'on ferme.
    cancel: tokio::sync::Notify,
}

/// Le son passe sans les commandes depuis `down` : faut-il rouvrir la liaison ? Vite la première fois, puis plus rarement.
fn should_rebuild(down: Duration, last_rebuild: Option<Duration>) -> bool {
    let recent = last_rebuild.is_some_and(|t| t < Duration::from_secs(180));
    down >= Duration::from_secs(if recent { 40 } else { 12 })
}

fn steps(percent: i32) -> i32 {
    (percent as f64 / 6.25).round() as i32
}

fn parse(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

impl Media {
    pub fn new() -> Media {
        Media { s: RefCell::new(State::default()), attribute_lock: tokio::sync::Mutex::new(()), retry: slint::Timer::default(), cancel: tokio::sync::Notify::new() }
    }

    pub fn start(&self) {
        self.retry.start(slint::TimerMode::Repeated, Duration::from_secs(5), || app().media.ensure());
        self.ensure();
    }

    /// Le téléphone Android qui envoie son son au PC (un iPhone relié en même temps garde la main).
    fn android(&self) -> Option<Device> {
        let connected: Vec<Device> = app().devices.list().into_iter().filter(|d| d.state == DevState::Connected).collect();
        if connected.iter().any(|d| is_apple(&d.id)) { None } else { connected.into_iter().next() }
    }

    /// Le seul téléphone autorisé à recevoir nos touches (fin de son identifiant Bluetooth).
    pub fn remote_target(&self) -> Option<String> {
        match self.android() {
            Some(d) => le_suffix(&d.id),
            None => self.s.borrow().device_id.clone(),
        }
    }

    /// Conseil affiché tant qu'un téléphone Android n'écoute pas nos touches.
    pub fn hint(&self) -> Option<&'static str> {
        (self.android().is_some() && !app().remote.available())
            .then_some("Pour piloter la musique d'ici : sur le téléphone, ouvrez les réglages Bluetooth et touchez le nom de ce PC.")
    }

    pub fn info(&self) -> MediaInfo {
        if let Some(d) = self.android() {
            let a = app();
            return MediaInfo { available: a.remote.available(), basic: true, playing: a.watch.sound_heard(), device_name: Some(d.name), ..Default::default() };
        }
        let s = self.s.borrow();
        MediaInfo {
            available: s.remote.is_some(),
            basic: false,
            playing: s.playing,
            app: s.app.clone(),
            title: s.title.clone(),
            artist: s.artist.clone(),
            album: s.album.clone(),
            duration: s.duration,
            elapsed: Self::elapsed_of(&s),
            rate: s.rate,
            volume: s.volume,
            shuffle: s.shuffle,
            repeat: s.repeat,
            battery: s.battery_level,
            device_name: s.device_name.clone(),
            calls_available: s.ancs_control.is_some(),
            ringing: s.call_uid.is_some(),
            in_call: s.active_uid.is_some(),
            caller: s.caller.clone(),
            caller_pending: s.call_uid.map(|u| s.pending.contains_key(&u)).unwrap_or(false)
                && s.call_at.map(|t| t.elapsed() < crate::calls::CALLER_WAIT).unwrap_or(false),
        }
    }

    /// La musique de l'iPhone est pilotable (AMS).
    pub fn available(&self) -> bool {
        self.s.borrow().remote.is_some()
    }

    /// Position actuelle : l'iPhone ne la donne qu'aux changements, on l'extrapole avec la vitesse de lecture.
    fn elapsed_of(s: &State) -> f64 {
        let since = s.elapsed_at.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
        let e = s.elapsed + since * s.rate;
        match s.duration {
            Some(d) => e.min(d).max(0.0),
            None => e.max(0.0),
        }
    }

    // ---------- Connexion ----------

    pub fn ensure(&self) {
        spawn(async { app().media.ensure_async().await });
    }

    async fn ensure_async(&self) {
        {
            let mut s = self.s.borrow_mut();
            if s.disposed || s.suspended {
                return;
            }
            if s.busy {
                s.again = true;
                return;
            }
            // Windows partage la liaison entre objets : rouvrir un service pendant la fermeture de l'ancien le couperait
            // aussitôt. `close_off_ui` rappelle ici à la fin ; une fermeture bloquée n'est pas attendue plus de 10 s
            if s.closing > 0 && s.closing_at.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
                return;
            }
            s.busy = true;
            s.again = false;
        }
        tokio::select! {
            biased;
            _ = self.cancel.notified() => {}
            _ = self.ensure_steps() => {}
        }
        let again = {
            let mut s = self.s.borrow_mut();
            s.busy = false;
            std::mem::take(&mut s.again)
        };
        if again {
            self.ensure();
        }
    }

    /// Chaque étape a son délai : une seule qui ne répond pas ne doit pas priver des suivantes.
    /// Radio occupée, appareil hors de portée… on réessaiera au prochain passage (5 s).
    async fn ensure_steps(&self) {
        let has = |f: fn(&State) -> bool| f(&self.s.borrow());
        // Android : pas de liaison à ouvrir, c'est lui qui vient se relier à notre télécommande
        if self.android().is_some() {
            app().remote.ensure_started();
        }
        if !has(|s| s.device.is_some()) {
            let _ = within(15, self.open_device()).await;
            if !has(|s| s.device.is_some()) {
                return;
            }
        }
        // Annonce connectable seulement si un iPhone est appairé (rien n'est émis sinon)
        if !has(|s| s.beacon.is_some()) {
            let _ = within(10, self.open_beacon()).await;
        }
        app().remote.ensure_started();
        let beacon = self.s.borrow().beacon.clone();
        if let Some(b) = beacon {
            keep_advertising(&b);
        }

        let linked = self.linked().await;
        if linked {
            if !has(|s| s.remote.is_some()) {
                let _ = within(15, self.subscribe()).await;
            }
            if !has(|s| s.battery.is_some()) {
                let _ = within(8, self.subscribe_battery()).await;
            }
            if !has(|s| s.ancs_source.is_some()) && within(8, self.subscribe_ancs()).await.is_none() {
                self.drop_ancs(); // à moitié inscrit : le prochain essai ajouterait un 2e écouteur
            }
        }
        let resync = has(|s| s.remote.is_some() && s.last_resync.map(|t| t.elapsed() >= Duration::from_secs(5)).unwrap_or(true));
        if resync && within(10, self.resync()).await.is_none() {
            self.resync_failed(ReadError::Dead);
        }
        self.watch_link(linked);
    }

    async fn open_device(&self) -> windows::core::Result<()> {
        let Some(id) = find_paired_phone().await else { return Ok(()) };
        let device = BluetoothLEDevice::FromIdAsync(&id)?.await?;
        let token = device.ConnectionStatusChanged(&TypedEventHandler::<BluetoothLEDevice, IInspectable>::new(|d, _| {
            let connected = d.as_ref().and_then(|d| d.ConnectionStatus().ok()) == Some(BluetoothConnectionStatus::Connected);
            on_ui(move || app().media.on_connection_changed(connected));
            Ok(())
        }))?;
        let bluetooth_id = device.BluetoothDeviceId()?;
        let session = GattSession::FromDeviceIdAsync(&bluetooth_id)?.await?;
        session.SetMaintainConnection(true)?;
        let mut s = self.s.borrow_mut();
        s.device_id = bluetooth_id.Id().ok().map(|i| i.to_string_lossy());
        s.device_name = device.Name().ok().map(|n| n.to_string_lossy().trim().to_string());
        s.device = Some(device);
        s.device_token = Some(token);
        s.session = Some(session);
        Ok(())
    }

    async fn open_beacon(&self) -> windows::core::Result<()> {
        let r = GattServiceProvider::CreateAsync(guid(BEACON_SERVICE))?.await?;
        if r.Error()? == BluetoothError::Success {
            let provider = r.ServiceProvider()?;
            let _ = provider.StartAdvertisingWithParameters(&advertising()?);
            self.s.borrow_mut().beacon = Some(provider);
        }
        Ok(())
    }

    /// L'iPhone est relié en basse énergie.
    async fn linked(&self) -> bool {
        let Some(d) = self.s.borrow().device.clone() else { return false };
        let status = within(5, tokio::task::spawn_blocking(move || d.ConnectionStatus())).await;
        matches!(status, Some(Ok(Ok(BluetoothConnectionStatus::Connected))))
    }

    /// Le son arrive mais aucune commande ne passe : Windows ou l'iPhone est resté sur une liaison morte. On fait
    /// ce que ferait un redémarrage d'Ondes, sans toucher au son.
    fn watch_link(&self, linked: bool) {
        let audio = app().devices.list().iter().any(|d| d.state == DevState::Connected && is_apple(&d.id));
        let (down, stuck) = {
            let mut s = self.s.borrow_mut();
            if s.remote.is_some() || !audio {
                s.down_since = None;
                return;
            }
            let down = s.down_since.get_or_insert_with(Instant::now).elapsed();
            (down, should_rebuild(down, s.rebuilt_at.map(|t| t.elapsed())))
        };
        if stuck {
            self.rebuild("le son passe mais pas les commandes");
        } else if linked && down < Duration::from_secs(12) {
            // L'iPhone est là mais pas encore prêt : on n'attend pas les 5 s de la minuterie
            slint::Timer::single_shot(Duration::from_secs(1), || app().media.ensure());
        }
    }

    /// Ferme et rouvre toute la liaison basse énergie (musique, batterie, appels, Siri).
    fn rebuild(&self, why: &str) {
        if self.s.borrow().suspended || self.s.borrow().disposed {
            return;
        }
        crate::log::write("media", &format!("liaison de commande rouverte ({why})"));
        self.s.borrow_mut().rebuilt_at = Some(Instant::now());
        self.suspend();
        app().remote.pause();
        self.resume();
        app().remote.resume();
    }

    /// Ferme des objets Bluetooth hors du fil d'interface, puis relance l'inscription (voir `ensure_async`).
    fn close_off_ui(&self, f: impl FnOnce() + Send + 'static) {
        {
            let mut s = self.s.borrow_mut();
            s.closing += 1;
            s.closing_at = Some(Instant::now());
        }
        off_ui(move || {
            f();
            on_ui(|| {
                let a = app();
                a.media.s.borrow_mut().closing -= 1;
                a.media.ensure();
            });
        });
    }

    pub(crate) async fn characteristics(&self, service: &str) -> windows::core::Result<Option<Vec<GattCharacteristic>>> {
        let Some(device) = self.s.borrow().device.clone() else { return Ok(None) };
        let services = device.GetGattServicesForUuidWithCacheModeAsync(guid(service), BluetoothCacheMode::Uncached)?.await?;
        if services.Status()? != GattCommunicationStatus::Success {
            return Ok(None);
        }
        let list = services.Services()?;
        if list.Size()? == 0 {
            return Ok(None);
        }
        for i in 0..list.Size()? {
            self.keep_service(list.GetAt(i)?);
        }
        let chars = list.GetAt(0)?.GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Uncached)?.await?;
        if chars.Status()? != GattCommunicationStatus::Success {
            return Ok(None);
        }
        let c = chars.Characteristics()?;
        Ok(Some((0..c.Size()?).filter_map(|i| c.GetAt(i).ok()).collect()))
    }

    /// Garde un service ouvert (fermé à la déconnexion), une seule fois : sinon la liste grossit toutes
    /// les 5 s tant qu'une inscription échoue. Le doublon n'est surtout pas fermé : Windows partage la
    /// liaison entre les deux objets, et Close() couperait aussi celui qu'on vient d'ouvrir.
    fn keep_service(&self, svc: GattDeviceService) {
        let key = (svc.Uuid().ok(), svc.AttributeHandle().ok());
        let mut s = self.s.borrow_mut();
        if !s.services.iter().any(|old| (old.Uuid().ok(), old.AttributeHandle().ok()) == key) {
            s.services.push(svc);
        }
    }

    async fn subscribe(&self) -> windows::core::Result<()> {
        let Some(chars) = self.characteristics(AMS_SERVICE).await? else { return Ok(()) };
        let find = |u: &str| chars.iter().find(|c| c.Uuid().ok() == Some(guid(u))).cloned();
        let (Some(remote), Some(update)) = (find(REMOTE_COMMAND), find(ENTITY_UPDATE)) else { return Ok(()) };
        let attribute = find(ENTITY_ATTRIBUTE);

        let token = update.ValueChanged(&TypedEventHandler::<GattCharacteristic, GattValueChangedEventArgs>::new(|_, e| {
            if let Some(e) = e.as_ref() {
                let v = e.CharacteristicValue().map(|b| buffer_bytes(&b)).unwrap_or_default();
                on_ui(move || app().media.on_entity_update(v));
            }
            Ok(())
        }))?;
        let notify = GattClientCharacteristicConfigurationDescriptorValue::Notify;
        let ok = remote.WriteClientCharacteristicConfigurationDescriptorAsync(notify)?.await? == GattCommunicationStatus::Success
            && update.WriteClientCharacteristicConfigurationDescriptorAsync(notify)?.await? == GattCommunicationStatus::Success;
        if !ok {
            let _ = update.RemoveValueChanged(token);
            return Ok(());
        }
        // Lecteur : nom de l'app, état de lecture, volume ; Morceau : artiste, album, titre, durée
        update.WriteValueAsync(&buffer(&[0, 0, 1, 2])?)?.await?;
        update.WriteValueAsync(&buffer(&[2, 0, 1, 2, 3])?)?.await?;
        // File d'attente : aléatoire, répétition (facultatif, certaines apps ne la gèrent pas)
        if let Ok(op) = update.WriteValueAsync(&buffer(&[1, 2, 3])?) {
            let _ = op.await;
        }
        {
            let mut s = self.s.borrow_mut();
            s.remote = Some(remote);
            s.update = Some((update, token));
            s.attribute = attribute.clone();
            s.resync_failures = 0;
            s.down_since = None;
        }
        crate::log::write("media", "commandes de musique prêtes");
        let queued = self.s.borrow_mut().queued.take();
        if let Some((cmd, _)) = queued.filter(|(_, at)| at.elapsed() < QUEUE_LIFE) {
            self.send(cmd);
        }
        changed(topic::MEDIA);

        // L'iPhone garde les inscriptions d'une session à l'autre et ne renvoie que ce qui change :
        // on lit donc explicitement les valeurs actuelles (valeurs complètes, non tronquées).
        if let Some(attribute) = attribute {
            for (entity, attr) in [(0u8, 0u8), (0, 1), (0, 2), (1, 2), (1, 3), (2, 0), (2, 1), (2, 2), (2, 3)] {
                if let Some(v) = self.read_attribute(&attribute, entity, attr).await {
                    self.apply(entity, attr, &v);
                    changed(topic::MEDIA);
                }
            }
        }
        Ok(())
    }

    /// Valeur complète d'un attribut AMS : on écrit lequel on veut, puis on le lit. Une seule paire à la fois,
    /// sinon deux lectures simultanées (resynchronisation, titre long) échangeraient leurs valeurs.
    async fn read_attribute(&self, attribute: &GattCharacteristic, entity: u8, attr: u8) -> Option<String> {
        self.try_read(attribute, entity, attr).await.ok()
    }

    async fn try_read(&self, attribute: &GattCharacteristic, entity: u8, attr: u8) -> Result<String, ReadError> {
        let check = |s: GattCommunicationStatus| match s {
            GattCommunicationStatus::Success => Ok(()),
            GattCommunicationStatus::Unreachable => Err(ReadError::Dead),
            _ => Err(ReadError::Refused),
        };
        let _guard = within(10, self.attribute_lock.lock()).await.ok_or(ReadError::Dead)?;
        let r: Option<windows::core::Result<Result<String, ReadError>>> = within(5, async {
            if let Err(e) = check(attribute.WriteValueAsync(&buffer(&[entity, attr])?)?.await?) {
                return Ok(Err(e));
            }
            let read = attribute.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)?.await?;
            if let Err(e) = check(read.Status()?) {
                return Ok(Err(e));
            }
            Ok(Ok(String::from_utf8_lossy(&buffer_bytes(&read.Value()?)).into_owned()))
        })
        .await;
        // Pas de réponse, ou objet déjà fermé par Windows
        r.and_then(|r| r.ok()).unwrap_or(Err(ReadError::Dead))
    }

    /// L'iPhone peut cesser d'envoyer ses notifications AMS sans couper la liaison (titre et lecture figés).
    /// Toutes les 5 s on relit l'état et le titre : s'ils ont changé, on relit tout et on renouvelle
    /// l'inscription aux mises à jour ; si la lecture échoue deux fois, on se réinscrit entièrement.
    async fn resync(&self) {
        let (attribute, update) = {
            let mut s = self.s.borrow_mut();
            s.last_resync = Some(Instant::now());
            match (s.attribute.clone(), s.update.as_ref().map(|u| u.0.clone())) {
                (Some(a), Some(u)) => (a, u),
                _ => return,
            }
        };
        let playback = self.try_read(&attribute, 0, 1).await;
        let title = self.try_read(&attribute, 2, 2).await;
        let (playback, title) = match (playback, title) {
            (Ok(p), Ok(t)) => (p, t),
            (Err(e), _) | (_, Err(e)) => return self.resync_failed(e),
        };
        self.s.borrow_mut().resync_failures = 0;
        // Aléatoire / Répéter changés sur l'iPhone : il ne le notifie pas toujours
        for attr in [2u8, 3] {
            if let Some(v) = self.read_attribute(&attribute, 1, attr).await {
                let before = (self.s.borrow().shuffle, self.s.borrow().repeat);
                self.apply(1, attr, &v);
                if before != (self.s.borrow().shuffle, self.s.borrow().repeat) {
                    changed(topic::MEDIA);
                }
            }
        }
        let playing_now = matches!(playback.split(',').next(), Some("1") | Some("3"));
        let stale = {
            let s = self.s.borrow();
            title != s.title.clone().unwrap_or_default() || playing_now != s.playing
        };
        if !stale {
            self.apply(0, 1, &playback); // recale la position, sans notifier pour rien
            return;
        }
        // Décalage : l'iPhone a cessé de notifier. On relit tout et on se réinscrit aux mises à jour.
        let r: windows::core::Result<()> = async {
            update.WriteValueAsync(&buffer(&[0, 0, 1, 2])?)?.await?;
            update.WriteValueAsync(&buffer(&[2, 0, 1, 2, 3])?)?.await?;
            Ok(())
        }
        .await;
        if r.is_err() {
            self.resync_failed(ReadError::Dead);
            return;
        }
        let mut values = vec![(0u8, 1u8, playback), (2, 2, title)];
        for (entity, attr) in [(0u8, 0u8), (0, 2), (2, 0), (2, 1), (2, 3)] {
            if let Some(v) = self.read_attribute(&attribute, entity, attr).await {
                values.push((entity, attr, v));
            }
        }
        for (e, a, v) in values {
            self.apply(e, a, &v);
        }
        changed(topic::MEDIA);
    }

    fn resync_failed(&self, e: ReadError) {
        let again = {
            let mut s = self.s.borrow_mut();
            s.resync_failures += 1;
            s.resync_failures >= 2
        };
        // Refus : le plus souvent rien ne joue, et la liaison va bien. Se réinscrire à chaque fois
        // couperait les commandes toutes les 10 s.
        let recent = self.s.borrow().refused_at.is_some_and(|t| t.elapsed() < Duration::from_secs(60));
        if again && e == ReadError::Dead {
            self.rebuild("l'iPhone ne répond plus");
        } else if again && !recent {
            self.s.borrow_mut().refused_at = Some(Instant::now());
            self.drop_ams();
            self.ensure();
        }
    }

    /// Téléphone déconnecté depuis Ondes : on coupe aussi les liaisons basse énergie (musique, batterie,
    /// appels) et l'annonce, sinon l'iPhone resterait connecté au PC.
    pub fn suspend(&self) {
        if self.s.borrow().suspended {
            return;
        }
        self.s.borrow_mut().suspended = true;
        if let Some(b) = &self.s.borrow().beacon {
            let _ = b.StopAdvertising();
        }
        self.release();
        let (session, device, token) = {
            let mut s = self.s.borrow_mut();
            s.device_id = None;
            s.device_name = None;
            s.down_since = None;
            (s.session.take(), s.device.take(), s.device_token.take())
        };
        self.close_off_ui(move || {
            if let Some(session) = session {
                let _ = session.SetMaintainConnection(false);
                let _ = session.Close();
            }
            if let Some(d) = device {
                if let Some(t) = token {
                    let _ = d.RemoveConnectionStatusChanged(t);
                }
                let _ = d.Close(); // retrouvé à la reprise
            }
        });
        changed(topic::MEDIA);
    }

    /// Reconnexion demandée : on relance l'annonce et les services.
    pub fn resume(&self) {
        {
            let mut s = self.s.borrow_mut();
            if !s.suspended {
                return;
            }
            s.suspended = false;
            if let (Some(b), Ok(p)) = (&s.beacon, advertising()) {
                let _ = b.StartAdvertisingWithParameters(&p);
            }
        }
        self.ensure();
    }

    /// Oublie musique, appels et batterie, et ferme les services : ouverts, ils maintiennent la liaison.
    fn release(&self) {
        self.drop_ams();
        self.drop_ancs();
        self.drop_battery();
        let services = {
            let mut s = self.s.borrow_mut();
            s.battery_level = None;
            s.playing = false;
            s.again = s.busy; // l'inscription abandonnée repart de zéro
            std::mem::take(&mut s.services)
        };
        self.cancel.notify_waiters();
        if !services.is_empty() {
            self.close_off_ui(move || {
                for svc in services {
                    let _ = svc.Close();
                }
            });
        }
    }

    fn drop_ams(&self) {
        let mut s = self.s.borrow_mut();
        unsubscribe(s.update.take());
        let gone = (s.remote.take(), s.attribute.take());
        off_ui(move || drop(gone));
        s.shuffle = None;
        s.repeat = None;
        s.resync_failures = 0;
    }

    fn drop_battery(&self) {
        unsubscribe(self.s.borrow_mut().battery.take());
    }

    async fn subscribe_battery(&self) -> windows::core::Result<()> {
        let Some(device) = self.s.borrow().device.clone() else { return Ok(()) };
        let services = device.GetGattServicesForUuidWithCacheModeAsync(GattServiceUuids::Battery()?, BluetoothCacheMode::Uncached)?.await?;
        if services.Status()? != GattCommunicationStatus::Success || services.Services()?.Size()? == 0 {
            return Ok(());
        }
        let list = services.Services()?;
        for i in 0..list.Size()? {
            self.keep_service(list.GetAt(i)?);
        }
        let chars = list.GetAt(0)?.GetCharacteristicsForUuidWithCacheModeAsync(GattCharacteristicUuids::BatteryLevel()?, BluetoothCacheMode::Uncached)?.await?;
        if chars.Status()? != GattCommunicationStatus::Success || chars.Characteristics()?.Size()? == 0 {
            return Ok(());
        }
        let level = chars.Characteristics()?.GetAt(0)?;
        let token = level.ValueChanged(&TypedEventHandler::<GattCharacteristic, GattValueChangedEventArgs>::new(|_, e| {
            if let Some(e) = e.as_ref() {
                let v = e.CharacteristicValue().map(|b| buffer_bytes(&b)).unwrap_or_default();
                on_ui(move || app().media.set_battery(&v));
            }
            Ok(())
        }))?;
        let _ = level.WriteClientCharacteristicConfigurationDescriptorAsync(GattClientCharacteristicConfigurationDescriptorValue::Notify)?.await;
        let read = level.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)?.await?;
        if read.Status()? == GattCommunicationStatus::Success {
            self.set_battery(&buffer_bytes(&read.Value()?));
        }
        self.s.borrow_mut().battery = Some((level, token));
        Ok(())
    }

    fn set_battery(&self, v: &[u8]) {
        let Some(&pct) = v.first() else { return };
        let mut s = self.s.borrow_mut();
        if s.battery_level != Some(pct as i32) {
            s.battery_level = Some(pct as i32);
            drop(s);
            changed(topic::MEDIA);
        }
    }

    fn on_connection_changed(&self, connected: bool) {
        if connected {
            self.ensure();
            return;
        }
        if self.available() {
            crate::log::write("media", "liaison de commande coupée");
        }
        self.release(); // tout sera rouvert à la reconnexion
        changed(topic::MEDIA);
    }

    fn on_entity_update(&self, v: Vec<u8>) {
        if v.len() < 3 {
            return;
        }
        // Valeur tronquée (titre long, au-delà d'un paquet Bluetooth) : on lit la valeur complète,
        // sinon Discord, le panneau et la recherche de pochette partiraient d'un titre coupé
        if v[2] & 1 != 0 {
            if let Some(attribute) = self.s.borrow().attribute.clone() {
                spawn(async move {
                    let a = app();
                    let full = a.media.read_attribute(&attribute, v[0], v[1]).await;
                    // Lecture impossible : la valeur tronquée vaut mieux que rien (sans couper un caractère en deux)
                    let value = full.unwrap_or_else(|| String::from_utf8_lossy(&v[3..]).trim_end_matches('\u{FFFD}').to_string());
                    a.media.apply(v[0], v[1], &value);
                    changed(topic::MEDIA);
                });
                return;
            }
        }
        self.apply(v[0], v[1], &String::from_utf8_lossy(&v[3..]));
        changed(topic::MEDIA);
    }

    /// Applique une valeur AMS.
    fn apply(&self, entity: u8, attr: u8, value: &str) {
        let mut s = self.s.borrow_mut();
        match (entity, attr) {
            (0, 0) => s.app = Some(value.to_string()),
            (0, 1) => {
                // « état,vitesse,temps écoulé » ; 1 = lecture, 3 = avance rapide
                let parts: Vec<&str> = value.split(',').collect();
                s.playing = matches!(parts[0], "1" | "3");
                s.rate = parts.get(1).and_then(|p| parse(p)).map(|r| r.clamp(-8.0, 8.0)).unwrap_or(0.0);
                if let Some(el) = parts.get(2).and_then(|p| parse(p)) {
                    s.elapsed = el.max(0.0);
                    s.elapsed_at = Some(Instant::now());
                }
            }
            (0, 2) => {
                if let Some(vol) = parse(value) {
                    let v = (vol.clamp(0.0, 1.0) * 100.0).round() as i32;
                    s.volume = Some(v);
                    if !s.pumping {
                        s.volume_sent = steps(v);
                    }
                }
            }
            (1, 2) => s.shuffle = value.trim().parse().ok(),
            (1, 3) => s.repeat = value.trim().parse().ok(),
            (2, 0) => s.artist = Some(value.to_string()),
            (2, 1) => s.album = Some(value.to_string()),
            (2, 2) => s.title = Some(value.to_string()),
            (2, 3) => s.duration = parse(value).filter(|d| *d > 0.0),
            _ => {}
        }
    }

    // ---------- Commandes ----------

    pub fn send(&self, cmd: Command) {
        if self.android().is_some() {
            return send_key(cmd);
        }
        if matches!(cmd, Command::Play | Command::Pause | Command::TogglePlayPause) {
            self.s.borrow_mut().playback_asked = Some(Instant::now());
        }
        let Some(remote) = self.s.borrow().remote.clone() else { return self.queue(cmd) };
        spawn(async move {
            let Ok(b) = buffer(&[cmd as u8]) else { return };
            let asked = Instant::now();
            let sent = within(5, async { remote.WriteValueWithResultAsync(&b)?.await }).await;
            let status = sent.as_ref().and_then(|r| r.as_ref().ok()).and_then(|r| r.Status().ok());
            if status == Some(GattCommunicationStatus::ProtocolError) {
                // Refus de l'iPhone (commande non gérée par l'app en cours, ex. 0xA2) : noté au journal
                let code = sent.and_then(|r| r.ok()).and_then(|r| r.ProtocolError().ok()).and_then(|e| e.Value().ok());
                crate::log::write("media", &format!("commande AMS {} refusée : {code:?}", cmd as u8));
                return;
            }
            if status != Some(GattCommunicationStatus::Success) {
                let a = app();
                // Une autre commande ratée a pu déjà tout rouvrir
                if a.media.s.borrow().remote.as_ref() == Some(&remote) {
                    a.media.rebuild(&format!("commande {cmd:?} sans réponse"));
                }
                // Sans réponse du tout, elle est peut-être passée : la renvoyer annulerait une bascule
                if sent.is_some() {
                    a.media.queue(cmd);
                }
                return;
            }
            if asked.elapsed() > Duration::from_secs(1) {
                crate::log::write("media", &format!("commande {cmd:?} lente : {} ms", asked.elapsed().as_millis()));
            }
            // Aléatoire / Répéter : l'iPhone ne notifie le nouveau mode qu'au changement suivant (morceau, pause…), on le relit
            let attr = match cmd {
                Command::AdvanceShuffleMode => 2,
                Command::AdvanceRepeatMode => 3,
                _ => return,
            };
            crate::rt::sleep(300).await;
            let a = app();
            let Some(attribute) = a.media.s.borrow().attribute.clone() else { return };
            if let Some(v) = a.media.read_attribute(&attribute, 1, attr).await {
                a.media.apply(1, attr, &v);
                changed(topic::MEDIA);
            }
        });
    }

    /// Pas de liaison : la commande partira dès son retour, qu'on provoque si elle tarde.
    fn queue(&self, cmd: Command) {
        if matches!(cmd, Command::VolumeUp | Command::VolumeDown) {
            return; // une rafale de pas : rejouer le dernier n'aurait aucun sens
        }
        let stuck = {
            let mut s = self.s.borrow_mut();
            s.queued = Some((cmd, Instant::now()));
            let old = |t: Option<Instant>, secs| t.is_some_and(|t| t.elapsed() > Duration::from_secs(secs));
            old(s.down_since, 5) && (s.rebuilt_at.is_none() || old(s.rebuilt_at, 15))
        };
        if stuck { self.rebuild("commande demandée") } else { self.ensure() }
    }

    /// Monte / baisse le volume de l'iPhone (pas de 6,25 %).
    pub fn step_volume(&self, delta_percent: i32) {
        let base = {
            let s = self.s.borrow();
            let Some(v) = s.volume else { return };
            if s.pumping { s.volume_target.unwrap_or(steps(v)) } else { steps(v) }
        };
        let n = ((delta_percent.abs() as f64 / 6.25).round() as i32).max(1) * delta_percent.signum();
        self.set_volume(((base + n) as f64 * 6.25).round() as i32);
    }

    /// Règle le volume de l'iPhone : AMS ne connaît que +/−, on envoie le bon nombre de pas.
    pub fn set_volume(&self, percent: i32) {
        let start = {
            let mut s = self.s.borrow_mut();
            let Some(v) = s.volume else { return };
            s.volume_target = Some(steps(percent).clamp(0, 16));
            if s.pumping {
                false
            } else {
                s.volume_sent = steps(v);
                s.pumping = true;
                true
            }
        };
        if start {
            spawn(async {
                let a = app();
                loop {
                    let up = {
                        let s = a.media.s.borrow();
                        match s.volume_target {
                            Some(t) if t != s.volume_sent && s.remote.is_some() => t > s.volume_sent,
                            _ => break,
                        }
                    };
                    a.media.send(if up { Command::VolumeUp } else { Command::VolumeDown });
                    a.media.s.borrow_mut().volume_sent += if up { 1 } else { -1 };
                    crate::rt::sleep(45).await;
                }
                let mut s = a.media.s.borrow_mut();
                s.pumping = false;
                s.volume_target = None;
            });
        }
    }

    pub fn shutdown(&self) {
        self.retry.stop();
        let mut s = self.s.borrow_mut();
        s.disposed = true;
        if let Some(b) = &s.beacon {
            let _ = b.StopAdvertising();
        }
        for svc in s.services.drain(..) {
            let _ = svc.Close();
        }
        if let Some(session) = s.session.take() {
            let _ = session.Close();
        }
        if let Some(d) = s.device.take() {
            let _ = d.Close();
        }
    }
}

/// Commande pour un téléphone Android : la touche multimédia qui correspond.
// shortcut: lecture et pause séparées deviennent la bascule, les ajouter au descripteur HID si un client en a besoin
fn send_key(cmd: Command) {
    use crate::remote::key;
    let a = app();
    let playing = a.watch.sound_heard();
    let key = match cmd {
        Command::Play if playing => return,
        Command::Pause if !playing => return,
        Command::Play | Command::Pause | Command::TogglePlayPause => key::PLAY_PAUSE,
        Command::Next => key::NEXT,
        Command::Previous => key::PREVIOUS,
        Command::VolumeUp => key::VOLUME_UP,
        Command::VolumeDown => key::VOLUME_DOWN,
        _ => return, // aléatoire, répéter, j'aime, sauts : aucune touche standard
    };
    if !a.remote.available() {
        crate::log::write("media", &format!("commande {cmd:?} perdue : le téléphone n'est pas relié à la télécommande"));
        return;
    }
    a.remote.tap(key);
}

/// Retire un écouteur de notifications, hors du fil d'interface.
pub(crate) fn unsubscribe(c: Option<(GattCharacteristic, i64)>) {
    if let Some((c, t)) = c {
        off_ui(move || {
            let _ = c.RemoveValueChanged(t);
        });
    }
}

pub(crate) fn advertising() -> windows::core::Result<GattServiceProviderAdvertisingParameters> {
    let p = GattServiceProviderAdvertisingParameters::new()?;
    p.SetIsConnectable(true)?;
    p.SetIsDiscoverable(true)?;
    Ok(p)
}

/// Relance une annonce que Windows a arrêtée (Bluetooth coupé puis remis, mise en veille) : sans elle,
/// l'iPhone ne se reconnecte plus à Ondes.
pub(crate) fn keep_advertising(p: &GattServiceProvider) {
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattServiceProviderAdvertisementStatus as Status;
    if matches!(p.AdvertisementStatus(), Ok(Status::Aborted | Status::Stopped)) {
        if let Ok(params) = advertising() {
            let _ = p.StartAdvertisingWithParameters(&params);
        }
    }
}

/// L'iPhone appairé en LE qui porte le même nom qu'un iPhone connu pour son audio.
async fn find_paired_phone() -> Option<HSTRING> {
    let names: Vec<String> = app().devices.list().iter().filter(|d| is_apple(&d.id)).map(|d| d.name.trim().to_lowercase()).filter(|n| !n.is_empty()).collect();
    if names.is_empty() {
        return None;
    }
    let selector = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true).ok()?;
    let paired = DeviceInformation::FindAllAsyncAqsFilter(&selector).ok()?.await.ok()?;
    for i in 0..paired.Size().ok()? {
        let Ok(p) = paired.GetAt(i) else { continue };
        let name = p.Name().map(|n| n.to_string_lossy().trim().to_lowercase()).unwrap_or_default();
        if names.contains(&name) {
            return p.Id().ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuilds_fast_then_backs_off() {
        let s = Duration::from_secs;
        assert!(!should_rebuild(s(5), None)); // l'iPhone se reconnecte d'habitude en quelques secondes
        assert!(should_rebuild(s(12), None));
        assert!(!should_rebuild(s(12), Some(s(30)))); // vient d'être tenté : on n'insiste pas en boucle
        assert!(should_rebuild(s(40), Some(s(52))));
        assert!(should_rebuild(s(12), Some(s(3600)))); // ancienne panne sans rapport
    }
}
