//! Ouvre une page dans le navigateur par défaut, même quand une application s'est réservé le site
//! (l'app Apple Music intercepte les liens music.apple.com) : on lance directement le navigateur
//! enregistré pour HTTPS au lieu de passer par l'association de liens de Windows.

use std::os::windows::process::CommandExt;
use winreg::RegKey;
use winreg::enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER};

pub fn open(url: &str) {
    // HTTPS uniquement, et rien qui puisse sortir des guillemets de la ligne de commande
    if !url.starts_with("https://") || url.chars().any(|c| c == '"' || c.is_whitespace() || c.is_control()) {
        return;
    }
    if let Some((exe, args)) = default_browser_command().map(|c| split(&c)) {
        if std::path::Path::new(&exe).is_file() {
            let args = if args.contains("%1") { args.replace("%1", url) } else { format!("{args} \"{url}\"") };
            if std::process::Command::new(&exe).raw_arg(args).spawn().is_ok() {
                return;
            }
        }
    }
    crate::os::open_uri(url); // navigateur introuvable : on laisse Windows choisir
}

/// Commande « open » du navigateur choisi par l'utilisateur pour les liens HTTPS.
fn default_browser_command() -> Option<String> {
    let choice = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice").ok()?;
    let prog_id: String = choice.get_value("ProgId").ok()?;
    if prog_id.is_empty() || prog_id.len() > 200 {
        return None;
    }
    RegKey::predef(HKEY_CLASSES_ROOT).open_subkey(format!(r"{prog_id}\shell\open\command")).ok()?.get_value("").ok()
}

/// « "C:\…\firefox.exe" -osint -url "%1" » → (exécutable, arguments).
fn split(cmd: &str) -> (String, String) {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        if let Some(end) = rest.find('"').filter(|e| *e > 0) {
            return (rest[..end].to_string(), rest[end + 1..].trim().to_string());
        }
    }
    match cmd.to_ascii_lowercase().find(".exe") {
        Some(i) if i > 0 => (cmd[..i + 4].to_string(), cmd[i + 4..].trim().to_string()),
        _ => (cmd.to_string(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn splits_commands() {
        assert_eq!(super::split(r#""C:\a b\ff.exe" -osint -url "%1""#), (r"C:\a b\ff.exe".into(), r#"-osint -url "%1""#.into()));
        assert_eq!(super::split(r"C:\x\chrome.exe --single %1"), (r"C:\x\chrome.exe".into(), "--single %1".into()));
    }
}
