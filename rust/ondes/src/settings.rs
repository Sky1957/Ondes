//! Réglages (%APPDATA%\APBCPlus\settings.json, ~/.config/ondes sous Linux), même format que la version C#.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

/// Application Discord d'Ondes (portail développeurs Discord) : utilisée si aucune autre n'est réglée.
pub const DEFAULT_DISCORD_CLIENT_ID: &str = "1561137505183731814";

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub auto_connect_ids: Vec<String>,
    pub notifications: bool,
    pub retry_seconds: i32,
    pub tray_icon_promoted_exe: Option<String>,
    /// Chercher les pochettes en ligne (envoie artiste + titre à la recherche iTunes d'Apple).
    pub online_artwork: bool,
    /// Statut Discord « Écoute … » avec la musique de l'iPhone.
    pub discord_presence: bool,
    /// ID de l'application Discord qui porte le statut (portail développeurs Discord).
    pub discord_client_id: Option<String>,
    /// Le son du téléphone a été coupé par Ondes (volume à 0) et doit revenir quand on remonte.
    pub phone_auto_muted: bool,
    /// Application Discord propre à une app de musique (nom donné par l'iPhone, ex. « Musique ») → ID.
    pub discord_apps: BTreeMap<String, String>,
    /// Faux tant que le fichier existant n'a pas pu être lu : on n'écrit alors rien par-dessus
    /// (les réglages de l'utilisateur seraient remplacés par les valeurs par défaut).
    #[serde(skip, default = "yes")]
    pub loaded: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_connect_ids: Vec::new(),
            notifications: true,
            retry_seconds: 20,
            tray_icon_promoted_exe: None,
            online_artwork: true,
            discord_presence: true,
            discord_client_id: Some(DEFAULT_DISCORD_CLIENT_ID.into()),
            phone_auto_muted: false,
            discord_apps: BTreeMap::new(),
            loaded: true,
        }
    }
}

/// %APPDATA%\APBCPlus. Au tout début de la session Windows, le dossier peut ne pas encore être
/// résolu : on se rabat sur USERPROFILE plutôt que sur un chemin relatif.
#[cfg(windows)]
pub fn data_dir() -> PathBuf {
    let root = std::env::var_os("APPDATA")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").filter(|s| !s.is_empty()).map(|h| PathBuf::from(h).join("AppData").join("Roaming")))
        .unwrap_or_default();
    root.join("APBCPlus")
}

/// ~/.config/ondes
#[cfg(target_os = "linux")]
pub fn data_dir() -> PathBuf {
    let absolute = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    config_home(absolute("XDG_CONFIG_HOME"), absolute("HOME")).join("ondes")
}

#[cfg(target_os = "linux")]
fn config_home(xdg: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    xdg.or_else(|| home.map(|h| h.join(".config"))).unwrap_or_else(std::env::temp_dir)
}

fn file_path() -> PathBuf {
    data_dir().join("settings.json")
}
fn backup_path() -> PathBuf {
    data_dir().join("settings.json.bak")
}

#[derive(PartialEq, Debug)]
enum ReadState {
    Ok,
    Missing,
    Unavailable,
    Corrupt,
}

fn read(path: &PathBuf) -> (Option<Settings>, ReadState, String) {
    if !path.exists() {
        // Dossier AppData lui-même introuvable : session pas encore prête, ce n'est pas un premier lancement
        let roaming = cfg!(target_os = "linux") || data_dir().parent().map(|p| p.exists()).unwrap_or(false);
        return if roaming { (None, ReadState::Missing, String::new()) } else { (None, ReadState::Unavailable, "dossier AppData introuvable".into()) };
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => return (None, ReadState::Unavailable, e.to_string()),
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return (None, ReadState::Corrupt, "fichier vide".into());
    }
    match serde_json::from_str::<Settings>(text) {
        Ok(mut s) => {
            s.normalize();
            (Some(s), ReadState::Ok, String::new())
        }
        Err(e) => (None, ReadState::Corrupt, e.to_string()),
    }
}

impl Settings {
    /// Lit les réglages. Un fichier momentanément illisible (ouverture de session, antivirus…) est relu
    /// plusieurs fois ; en dernier recours on prend la copie de secours, puis les valeurs par défaut
    /// sans jamais écraser le fichier (voir `try_reload`).
    pub fn load() -> Settings {
        let mut attempt = 0;
        loop {
            let (s, state, error) = read(&file_path());
            if let Some(s) = s {
                return s;
            }
            match state {
                ReadState::Missing => {
                    // Premier lancement, ou fichier perdu : la copie de secours peut encore servir
                    if let (Some(bak), ..) = read(&backup_path()) {
                        crate::log::write("réglages", "settings.json absent : copie de secours utilisée");
                        return bak;
                    }
                    return Settings::default();
                }
                ReadState::Corrupt => {
                    crate::log::write("réglages", &format!("fichier abîmé, mis de côté ({error})"));
                    let _ = std::fs::rename(file_path(), data_dir().join("settings.json.corrupt"));
                    return read(&backup_path()).0.unwrap_or_default();
                }
                _ => {}
            }
            if attempt >= 5 {
                crate::log::write("réglages", &format!("lecture impossible ({error}) : nouvel essai en arrière-plan"));
                let mut s = read(&backup_path()).0.unwrap_or_default();
                s.loaded = false;
                return s;
            }
            attempt += 1;
            std::thread::sleep(Duration::from_millis(400));
        }
    }

    /// Relit le fichier après un échec au démarrage ; vrai si les réglages ont été retrouvés.
    pub fn try_reload(&mut self) -> bool {
        if self.loaded {
            return true;
        }
        let (s, state, _) = read(&file_path());
        if state == ReadState::Missing {
            self.loaded = true; // plus rien à protéger
            return true;
        }
        let Some(s) = s else { return false };
        *self = s;
        self.loaded = true;
        crate::log::write("réglages", "relus avec succès");
        true
    }

    /// Le JSON peut contenir des valeurs vides ou des doublons.
    fn normalize(&mut self) {
        let mut ids: Vec<String> = Vec::new();
        for id in self.auto_connect_ids.drain(..) {
            if !id.trim().is_empty() && !ids.iter().any(|x| x.eq_ignore_ascii_case(&id)) {
                ids.push(id);
            }
        }
        self.auto_connect_ids = ids;
        if self.discord_client_id.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
            self.discord_client_id = Some(DEFAULT_DISCORD_CLIENT_ID.into());
        }
        self.retry_seconds = self.retry_seconds.clamp(5, 600);
    }

    pub fn is_auto(&self, id: &str) -> bool {
        self.auto_connect_ids.iter().any(|x| x.eq_ignore_ascii_case(id))
    }

    pub fn set_auto(&mut self, id: &str, on: bool) {
        self.auto_connect_ids.retain(|x| !x.eq_ignore_ascii_case(id));
        if on {
            self.auto_connect_ids.push(id.to_string());
        }
    }

    /// Application Discord propre à l'app de musique (comparaison sans casse, comme la version C#).
    pub fn discord_app_for(&self, app: &str) -> Option<&String> {
        self.discord_apps.iter().find(|(k, _)| k.to_lowercase() == app.to_lowercase()).map(|(_, v)| v)
    }

    /// Écriture atomique (fichier temporaire puis remplacement) : une coupure en pleine écriture ne l'abîme pas.
    pub fn save(&self) {
        if !self.loaded {
            return;
        }
        let result = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(data_dir())?;
            let path = file_path();
            let tmp = data_dir().join("settings.json.tmp");
            let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
            std::fs::write(&tmp, json)?;
            if path.exists() {
                replace_file(&path, &tmp, &backup_path())
            } else {
                std::fs::rename(&tmp, &path)
            }
        })();
        if let Err(e) = result {
            crate::log::write("réglages", &format!("enregistrement impossible ({e})"));
        }
    }
}

#[cfg(windows)]
fn replace_file(target: &PathBuf, source: &PathBuf, backup: &PathBuf) -> std::io::Result<()> {
    use windows::Win32::Storage::FileSystem::{REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};
    use windows::core::HSTRING;
    let (t, s, b) = (HSTRING::from(target.as_os_str()), HSTRING::from(source.as_os_str()), HSTRING::from(backup.as_os_str()));
    unsafe { ReplaceFileW(&t, &s, &b, REPLACEFILE_IGNORE_MERGE_ERRORS, None, None) }.map_err(|e| std::io::Error::other(e.message()))
}

#[cfg(target_os = "linux")]
fn replace_file(target: &PathBuf, source: &PathBuf, backup: &PathBuf) -> std::io::Result<()> {
    std::fs::copy(target, backup)?;
    std::fs::rename(source, target)
}

#[cfg(windows)]
pub use startup_windows::{START_LABEL, set_start_with_windows, start_with_windows};
#[cfg(target_os = "linux")]
pub use startup_linux::{START_LABEL, set_start_with_windows, start_with_windows};

/// Ouverture avec la session Windows (clé Run du registre).
#[cfg(windows)]
mod startup_windows {
    pub const START_LABEL: &str = "Lancer avec Windows";
    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_NAME: &str = "APBCPlus";

    pub fn start_with_windows() -> bool {
        winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey(RUN_KEY)
            .and_then(|k| k.get_value::<String, _>(RUN_NAME))
            .is_ok()
    }

    pub fn set_start_with_windows(on: bool) {
        let Ok((key, _)) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).create_subkey(RUN_KEY) else { return };
        if on {
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            let _ = key.set_value(RUN_NAME, &format!("\"{exe}\" --tray"));
        } else {
            let _ = key.delete_value(RUN_NAME);
        }
    }
}

/// Ouverture avec la session de bureau (~/.config/autostart, reconnu par tous les bureaux).
#[cfg(target_os = "linux")]
mod startup_linux {
    use std::path::PathBuf;

    pub const START_LABEL: &str = "Lancer au démarrage de la session";

    fn file() -> PathBuf {
        super::data_dir().with_file_name("autostart").join("ondes.desktop")
    }

    pub fn start_with_windows() -> bool {
        file().exists()
    }

    pub fn set_start_with_windows(on: bool) {
        let file = file();
        let result = if on {
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            let entry = format!("[Desktop Entry]\nType=Application\nName=Ondes\nIcon=ondes\nExec={} --tray\n", quote(&exe));
            std::fs::create_dir_all(file.with_file_name("")).and_then(|_| std::fs::write(&file, entry))
        } else {
            std::fs::remove_file(&file)
        };
        if let Err(e) = result {
            crate::log::write("réglages", &format!("lancement au démarrage non modifié ({e})"));
        }
    }

    /// Chemin entre guillemets, selon la norme des fichiers .desktop.
    pub(super) fn quote(path: &str) -> String {
        let mut out = String::from("\"");
        for c in path.chars() {
            match c {
                '\\' => out.push_str("\\\\\\\\"), // échappé deux fois : chaîne .desktop, puis argument
                '"' | '`' | '$' => {
                    out.push_str("\\\\");
                    out.push(c);
                }
                '%' => out.push_str("%%"),
                c => out.push(c),
            }
        }
        out + "\""
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_csharp_format() {
        let json = r#"{ "AutoConnectIds": ["A", "a", ""], "Notifications": false, "RetrySeconds": 1,
            "TrayIconPromotedExe": null, "OnlineArtwork": true, "DiscordPresence": true, "DiscordClientId": "",
            "PhoneAutoMuted": false, "DiscordApps": {"Musique": "123"}, "Inconnu": 3 }"#;
        let mut s: Settings = serde_json::from_str(json).unwrap();
        s.normalize();
        assert_eq!(s.auto_connect_ids, vec!["A".to_string()]);
        assert!(!s.notifications && s.loaded);
        assert_eq!(s.retry_seconds, 5);
        assert_eq!(s.discord_client_id.as_deref(), Some(DEFAULT_DISCORD_CLIENT_ID));
        assert_eq!(s.discord_app_for("musique").map(|s| s.as_str()), Some("123"));
        let out = serde_json::to_string(&s).unwrap();
        assert!(out.contains("\"AutoConnectIds\"") && !out.contains("loaded") && !out.contains("Loaded"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_paths() {
        assert_eq!(config_home(None, Some("/home/a".into())), PathBuf::from("/home/a/.config"));
        assert_eq!(config_home(Some("/x".into()), Some("/home/a".into())), PathBuf::from("/x"));
        // Lancement au démarrage : le fichier apparaît puis disparaît (dossier temporaire, seul test à lire cette variable)
        let dir = std::env::temp_dir().join(format!("ondes-test-{}", std::process::id()));
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &dir) };
        set_start_with_windows(true);
        assert!(start_with_windows() && std::fs::read_to_string(dir.join("autostart/ondes.desktop")).unwrap().contains(" --tray\n"));
        set_start_with_windows(false);
        assert!(!start_with_windows());
        let _ = std::fs::remove_dir_all(dir);
        assert_eq!(startup_linux::quote("/home/a b/100%/ondes"), "\"/home/a b/100%%/ondes\"");
        assert_eq!(startup_linux::quote("/a$b"), r#""/a\\$b""#);
    }
}
