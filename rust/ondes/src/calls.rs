//! Appels entrants via ANCS (Apple Notification Center Service), sur la même liaison LE qu'AMS :
//! l'iPhone signale l'appel (catégorie 1), on lit le nom de l'appelant et on peut décrocher / refuser.
//! La voix reste sur l'iPhone : Windows réserve le profil mains libres à Lien avec Windows.

use crate::app::app;
use crate::media::Media;
use crate::rt::{buffer, buffer_bytes, changed, on_ui, spawn, topic};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristic, GattClientCharacteristicConfigurationDescriptorValue, GattCommunicationStatus, GattValueChangedEventArgs, GattWriteOption,
};
use windows::Foundation::TypedEventHandler;

const ANCS_SERVICE: &str = "7905F431-B5CE-4E99-A40F-4B1E122D00D0";
const NOTIFICATION_SOURCE: &str = "9FBF120D-6301-42D9-8C58-25E699A21DBD";
const CONTROL_POINT: &str = "69D1D8F3-45E1-49A8-9821-9BBDFDAAD9D9";
const DATA_SOURCE: &str = "22EAC6E9-24D6-4BB5-BE44-B36ACE7C7BFB";
const CATEGORY_INCOMING_CALL: u8 = 1;
const CATEGORY_MISSED_CALL: u8 = 2;
const CATEGORY_VOICEMAIL: u8 = 3;
/// Appel décroché, en cours : catégorie absente de la doc ANCS, observée sur iOS (app Téléphone, action
/// négative = raccrocher). La notification disparaît à la fin de l'appel.
const CATEGORY_ACTIVE_CALL: u8 = 12;
const MAX_CALLER_LENGTH: u8 = 64;
/// Attente maximale du nom de l'appelant avant d'annoncer « Numéro inconnu ».
pub(crate) const CALLER_WAIT: Duration = Duration::from_secs(2);
const FLAG_PRE_EXISTING: u8 = 4;
const FLAG_POSITIVE: u8 = 8;
const FLAG_NEGATIVE: u8 = 16;

/// Apps dont une notification avec « répondre / refuser » est un appel (y compris filtré).
fn is_phone_app(app: Option<&str>) -> bool {
    let Some(a) = app else { return false };
    let l = a.to_lowercase();
    l == "com.apple.mobilephone" || l.contains("incallservice") || l.contains("facetime") || l.contains("telephony")
}

/// La notification annonce un appel qui sonne. Appel manqué et messagerie viennent aussi de l'app Téléphone, avec
/// deux actions (« rappeler / effacer ») : sans les exclure, le téléphone « sonnerait » jusqu'à leur effacement.
fn is_ringing(category: u8, phone: bool, flags: u8) -> bool {
    category == CATEGORY_INCOMING_CALL
        || (phone && !matches!(category, CATEGORY_MISSED_CALL | CATEGORY_VOICEMAIL) && flags & FLAG_POSITIVE != 0 && flags & FLAG_NEGATIVE != 0)
}

fn handler(f: fn(Vec<u8>)) -> TypedEventHandler<GattCharacteristic, GattValueChangedEventArgs> {
    TypedEventHandler::new(move |_, e: windows::core::Ref<GattValueChangedEventArgs>| {
        if let Some(e) = e.as_ref() {
            let v = e.CharacteristicValue().map(|b| buffer_bytes(&b)).unwrap_or_default();
            on_ui(move || f(v));
        }
        Ok(())
    })
}

/// Découpe une réponse « Get Notification Attributes » complète : (uid, attributs, octets lus),
/// ou None si la suite n'est pas encore arrivée. Err : réponse invalide (on la jette).
pub(crate) fn parse_attributes(b: &[u8]) -> Result<Option<(u32, HashMap<u8, String>, usize)>, ()> {
    if b.len() > 2048 || b.first() != Some(&0) {
        return Err(());
    }
    // 3 attributs attendus : on attend qu'ils soient tous arrivés
    let mut off = 5;
    let mut attrs = HashMap::new();
    for _ in 0..3 {
        if b.len() < off + 3 {
            return Ok(None); // la suite arrive
        }
        let id = b[off];
        let len = b[off + 1] as usize | (b[off + 2] as usize) << 8;
        if len > 512 {
            return Err(());
        }
        if b.len() < off + 3 + len {
            return Ok(None);
        }
        let text: String = String::from_utf8_lossy(&b[off + 3..off + 3 + len]).chars().filter(|c| !c.is_control()).collect();
        attrs.insert(id, text.trim().to_string());
        off += 3 + len;
    }
    Ok(Some((u32::from_le_bytes([b[1], b[2], b[3], b[4]]), attrs, off)))
}

impl Media {
    pub(crate) async fn subscribe_ancs(&self) -> windows::core::Result<()> {
        let Some(chars) = self.characteristics(ANCS_SERVICE).await? else { return Ok(()) };
        let find = |u: &str| chars.iter().find(|c| c.Uuid().ok() == Some(crate::rt::guid(u))).cloned();
        let (Some(source), Some(control), Some(data)) = (find(NOTIFICATION_SOURCE), find(CONTROL_POINT), find(DATA_SOURCE)) else { return Ok(()) };

        // Data Source d'abord : les réponses ne doivent pas arriver avant qu'on écoute
        let data_token = data.ValueChanged(&handler(|v| app().media.on_ancs_data(v)))?;
        let source_token = source.ValueChanged(&handler(|v| app().media.on_ancs_notification(v)))?;
        let notify = GattClientCharacteristicConfigurationDescriptorValue::Notify;
        if data.WriteClientCharacteristicConfigurationDescriptorAsync(notify)?.await? != GattCommunicationStatus::Success {
            let _ = data.RemoveValueChanged(data_token);
            let _ = source.RemoveValueChanged(source_token);
            return Ok(());
        }
        {
            let mut s = self.s.borrow_mut();
            s.ancs_data = Some((data, data_token));
            s.ancs_control = Some(control);
        }
        if source.WriteClientCharacteristicConfigurationDescriptorAsync(notify)?.await? != GattCommunicationStatus::Success {
            let _ = source.RemoveValueChanged(source_token);
            // Sinon le prochain essai (5 s) ajouterait un 2e écouteur Data Source : réponses reçues en double
            self.drop_ancs();
            return Ok(());
        }
        self.s.borrow_mut().ancs_source = Some((source, source_token));
        changed(topic::MEDIA);
        Ok(())
    }

    pub(crate) fn drop_ancs(&self) {
        let mut s = self.s.borrow_mut();
        crate::media::unsubscribe(s.ancs_source.take());
        crate::media::unsubscribe(s.ancs_data.take());
        s.ancs_control = None;
        s.ancs_buffer.clear();
        s.pending.clear();
        s.call_uid = None;
        s.active_uid = None;
        s.caller = None;
    }

    // ---------- Journal de diagnostic (type, app, drapeaux ; le texte seulement pour l'app Téléphone) ----------

    pub fn ancs_log(&self) -> Vec<String> {
        self.s.borrow().ancs_log.iter().cloned().collect()
    }

    fn log(&self, line: String) {
        let mut s = self.s.borrow_mut();
        s.ancs_log.push_back(format!("{} {line}", crate::log::clock_ms()));
        while s.ancs_log.len() > 60 {
            s.ancs_log.pop_front();
        }
    }

    /// « EventID, EventFlags, CategoryID, CategoryCount, NotificationUID (4 octets) ».
    fn on_ancs_notification(&self, v: Vec<u8>) {
        if v.len() < 8 {
            return;
        }
        let (event_id, flags, category) = (v[0], v[1], v[2]);
        let uid = u32::from_le_bytes([v[4], v[5], v[6], v[7]]);
        if flags & FLAG_PRE_EXISTING == 0 || category == CATEGORY_INCOMING_CALL {
            self.log(format!("évt={event_id} cat={category} drapeaux={flags:02X} uid={uid}"));
        }
        if event_id == 2 {
            // supprimée : décroché, refusé, raccroché ou filtrage terminé
            let mut s = self.s.borrow_mut();
            s.pending.remove(&uid);
            if s.active_uid == Some(uid) {
                s.active_uid = None; // appel terminé
            } else if s.call_uid == Some(uid) {
                s.call_uid = None;
            } else {
                return;
            }
            let mut ask = None;
            if s.call_uid.is_none() {
                s.caller = None;
                // Double appel terminé : on redemande le nom du correspondant toujours en ligne
                if let Some(active) = s.active_uid {
                    s.pending.insert(active, (CATEGORY_ACTIVE_CALL, 0, 0));
                    ask = Some(active);
                }
            }
            drop(s);
            if let Some(active) = ask {
                self.request_attributes(active);
            }
            changed(topic::MEDIA);
            return;
        }
        // Sonnerie classique (catégorie 1), ou notification récente avec « répondre / refuser » :
        // on lit son app et son titre pour savoir si c'est un appel (le filtrage d'appels d'iOS
        // peut l'annoncer autrement qu'en catégorie 1).
        let ring = category == CATEGORY_INCOMING_CALL;
        let maybe = flags & FLAG_PRE_EXISTING == 0 && flags & (FLAG_POSITIVE | FLAG_NEGATIVE) != 0;
        if ring && self.s.borrow().call_uid != Some(uid) {
            let mut s = self.s.borrow_mut();
            s.call_uid = Some(uid);
            s.call_at = Some(Instant::now());
            s.caller = None;
            drop(s);
            changed(topic::MEDIA);
            // Nom jamais reçu : l'appel est quand même annoncé (voir caller_pending)
            slint::Timer::single_shot(CALLER_WAIT + Duration::from_millis(100), || changed(topic::MEDIA));
        }
        // Appel en cours : aussi s'il existait déjà (reconnexion pendant un appel)
        if ring || maybe || category == CATEGORY_ACTIVE_CALL {
            let mut s = self.s.borrow_mut();
            // Réponses jamais arrivées : on n'accumule pas indéfiniment
            if s.pending.len() >= 32 {
                s.pending.clear();
            }
            s.pending.insert(uid, (category, flags, event_id));
            drop(s);
            self.request_attributes(uid);
        }
    }

    fn request_attributes(&self, uid: u32) {
        let Some(control) = self.s.borrow().ancs_control.clone() else { return };
        // Get Notification Attributes : app (0), titre (1, 64 octets), sous-titre (2, 64 octets)
        let u = uid.to_le_bytes();
        write(control, vec![0, u[0], u[1], u[2], u[3], 0, 1, MAX_CALLER_LENGTH, 0, 2, MAX_CALLER_LENGTH, 0]);
    }

    /// Réponse « 0, UID, puis (AttributeID, longueur sur 2 octets, valeur) × 3 », éventuellement en plusieurs paquets.
    fn on_ancs_data(&self, chunk: Vec<u8>) {
        let mut done = Vec::new();
        {
            let mut s = self.s.borrow_mut();
            // Réponse incomplète restée en plan (l'iPhone n'a pas tout envoyé) : on ne la recolle pas à la suivante
            if !s.ancs_buffer.is_empty() && s.ancs_chunk_at.map(|t| t.elapsed() > Duration::from_secs(2)).unwrap_or(true) {
                s.ancs_buffer.clear();
            }
            s.ancs_chunk_at = Some(Instant::now());
            s.ancs_buffer.extend_from_slice(&chunk);
            while !s.ancs_buffer.is_empty() {
                match parse_attributes(&s.ancs_buffer) {
                    Err(()) => {
                        s.ancs_buffer.clear();
                        break;
                    }
                    Ok(None) => break,
                    Ok(Some((uid, attrs, used))) => {
                        s.ancs_buffer.drain(..used);
                        done.push((uid, attrs));
                    }
                }
            }
        }
        for (uid, attrs) in done {
            self.on_attributes(uid, attrs);
        }
    }

    fn on_attributes(&self, uid: u32, attrs: HashMap<u8, String>) {
        let Some((category, flags, _)) = self.s.borrow_mut().pending.remove(&uid) else { return };
        let app_id = attrs.get(&0).cloned();
        let title = attrs.get(&1).cloned();
        let subtitle = attrs.get(&2).cloned();
        let phone = is_phone_app(app_id.as_deref());
        let mut line = format!("uid={uid} app={} cat={category} drapeaux={flags:02X}", app_id.clone().unwrap_or_default());
        if phone {
            line += &format!(" titre=« {} » sous-titre=« {} »", title.clone().unwrap_or_default(), subtitle.unwrap_or_default());
        }
        self.log(line);
        if phone && category == CATEGORY_ACTIVE_CALL {
            let mut s = self.s.borrow_mut();
            s.active_uid = Some(uid);
            if s.call_uid.is_none() {
                s.caller = title.filter(|t| !t.trim().is_empty()).or(s.caller.take());
            }
            drop(s);
            changed(topic::MEDIA);
            return;
        }
        if !is_ringing(category, phone, flags) {
            return;
        }
        let mut s = self.s.borrow_mut();
        s.call_uid = Some(uid);
        s.caller = title.filter(|t| !t.trim().is_empty());
        drop(s);
        changed(topic::MEDIA);
    }

    /// Raccroche l'appel en cours (action négative de la notification « appel actif »).
    pub fn hang_up(&self) {
        let s = self.s.borrow();
        let (Some(uid), Some(control)) = (s.active_uid, s.ancs_control.clone()) else { return };
        let u = uid.to_le_bytes();
        write(control, vec![2, u[0], u[1], u[2], u[3], 1]);
    }

    /// Décroche (true) ou refuse (false) l'appel qui sonne.
    pub fn answer_call(&self, accept: bool) {
        let s = self.s.borrow();
        let (Some(uid), Some(control)) = (s.call_uid, s.ancs_control.clone()) else { return };
        let u = uid.to_le_bytes();
        write(control, vec![2, u[0], u[1], u[2], u[3], if accept { 0 } else { 1 }]);
    }
}

fn write(control: GattCharacteristic, bytes: Vec<u8>) {
    spawn(async move {
        if let Ok(b) = buffer(&bytes) {
            if let Ok(op) = control.WriteValueWithResultAndOptionAsync(&b, GattWriteOption::WriteWithResponse) {
                let _ = op.await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{is_ringing, parse_attributes};

    #[test]
    fn missed_call_does_not_ring() {
        assert!(is_ringing(1, false, 0x18));
        assert!(is_ringing(0, true, 0x18)); // filtrage d'appels d'iOS
        assert!(!is_ringing(2, true, 0x18)); // appel manqué
        assert!(!is_ringing(3, true, 0x18)); // messagerie
        assert!(!is_ringing(4, false, 0x18)); // autre app
    }

    #[test]
    fn parses_split_response() {
        let mut b = vec![0, 7, 0, 0, 0];
        b.extend([0, 21, 0]);
        b.extend(b"com.apple.mobilephone");
        b.extend([1, 3, 0]);
        b.extend(b"Bob");
        assert_eq!(parse_attributes(&b), Ok(None)); // il manque le sous-titre
        b.extend([2, 0, 0]);
        let (uid, attrs, used) = parse_attributes(&b).unwrap().unwrap();
        assert_eq!((uid, used), (7, b.len()));
        assert_eq!(attrs[&1], "Bob");
        assert!(parse_attributes(&[1, 2, 3]).is_err());
    }
}
