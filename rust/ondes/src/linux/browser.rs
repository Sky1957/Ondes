//! Ouvre une page dans le navigateur par défaut.

pub fn open(url: &str) {
    if url.starts_with("https://") && !url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        crate::os::open_uri(url);
    }
}
