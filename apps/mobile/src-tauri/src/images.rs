//! Images in the phone's chats (ADR 0054): kept as files in the app's data
//! folder, `chat-images/<sha256>.<ext>`; the chat list in `localStorage` holds
//! only the names (base64 would fill it).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use sha2::{Digest, Sha256};

/// Largest image; the page scales images to about 1024 px first.
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// `(mime, extension)` of an image the models read, by its first bytes.
fn sniff(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("image/png", "png"))
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("image/jpeg", "jpg"))
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("image/webp", "webp"))
    } else {
        None
    }
}

fn mime_of(name: &str) -> Option<&'static str> {
    let (hash, ext) = name.split_once('.')?;
    let hex = hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !hex {
        return None;
    }
    match ext {
        "png" => Some("image/png"),
        "jpg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

pub struct ImageStore {
    dir: PathBuf,
}

impl ImageStore {
    pub fn new(data_dir: &Path) -> Self {
        ImageStore {
            dir: data_dir.join("chat-images"),
        }
    }

    /// Saves a `data:image/…;base64,…` URI and returns its file name.
    pub fn save(&self, uri: &str) -> Result<String, String> {
        let data = uri
            .strip_prefix("data:")
            .and_then(|r| r.split_once(";base64,"))
            .map(|(_, d)| d)
            .ok_or("image_unsupported")?;
        if data.len() / 4 * 3 > MAX_IMAGE_BYTES + 3 {
            return Err("image_too_large".into());
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .map_err(|_| "image_unsupported")?;
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err("image_too_large".into());
        }
        let (_, ext) = sniff(&bytes).ok_or("image_unsupported")?;
        let name = format!("{}.{ext}", hex::encode(Sha256::digest(&bytes)));
        let path = self.dir.join(&name);
        if !path.is_file() {
            std::fs::create_dir_all(&self.dir).map_err(|_| "image_file")?;
            let tmp = self.dir.join(format!("{name}.part"));
            std::fs::write(&tmp, &bytes).map_err(|_| "image_file")?;
            std::fs::rename(&tmp, &path).map_err(|_| "image_file")?;
        }
        tracing::debug!(bytes = bytes.len(), "phone chat image saved");
        Ok(name)
    }

    /// A stored image as a `data:` URI.
    pub fn read(&self, name: &str) -> Result<String, String> {
        let mime = mime_of(name).ok_or("image_unsupported")?;
        let bytes = std::fs::read(self.dir.join(name)).map_err(|_| "image_missing")?;
        Ok(format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    }

    /// Deletes the images no kept chat uses.
    pub fn prune(&self, used: &HashSet<String>) -> usize {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return 0;
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if mime_of(&name).is_some()
                && !used.contains(&name)
                && std::fs::remove_file(entry.path()).is_ok()
            {
                removed += 1;
            }
        }
        if removed > 0 {
            tracing::info!(removed, "unused phone chat images deleted");
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri(bytes: &[u8]) -> String {
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    }

    #[test]
    fn saves_reads_and_prunes() {
        let dir = tempfile::tempdir().unwrap();
        let store = ImageStore::new(dir.path());
        let png = b"\x89PNG\r\n\x1a\nabc";
        let name = store.save(&uri(png)).unwrap();
        assert!(name.ends_with(".png"));
        assert_eq!(store.save(&uri(png)).unwrap(), name, "stored once");
        assert_eq!(store.read(&name).unwrap(), uri(png));
        assert_eq!(store.prune(&HashSet::from([name.clone()])), 0);
        assert_eq!(store.prune(&HashSet::new()), 1);
        assert!(store.read(&name).is_err());
    }

    #[test]
    fn refuses_other_files_and_paths() {
        let dir = tempfile::tempdir().unwrap();
        let store = ImageStore::new(dir.path());
        assert_eq!(
            store.save(&uri(b"<svg/>")).unwrap_err(),
            "image_unsupported"
        );
        assert_eq!(
            store.save("https://x.pl/a.png").unwrap_err(),
            "image_unsupported"
        );
        assert!(store.read("../store.json").is_err());
        assert!(store.read(&format!("{}.exe", "a".repeat(64))).is_err());
    }
}
