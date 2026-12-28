//! Images attached to chat messages (ADR 0054).
//!
//! The UI scales an image down and sends it as a `data:` URI. It is kept once
//! per content in `<home>/chat-images/<sha256>.<ext>`; a message stores only
//! the file name (`messages.images`, JSON list of [`ChatImage`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Largest image accepted after decoding; the UI sends about 1024 px JPEGs.
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// Most images in one message.
pub const MAX_IMAGES: usize = 4;

/// One image of a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatImage {
    /// `<sha256>.<ext>` inside the images folder.
    pub file: String,
    pub mime: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ImageError {
    #[error("not a supported image")]
    Unsupported,
    #[error("image too large")]
    TooLarge,
    #[error("too many images")]
    TooMany,
    #[error("image file error: {0}")]
    Io(#[from] std::io::Error),
}

impl ImageError {
    /// Code for `CmdError` (`errors.*` in the UI).
    pub fn code(&self) -> &'static str {
        match self {
            ImageError::Unsupported => "image_unsupported",
            ImageError::TooLarge | ImageError::TooMany => "image_too_large",
            ImageError::Io(_) => "image_file",
        }
    }
}

/// `(mime, extension, magic bytes check)` of a format the models read.
type Format = (&'static str, &'static str, fn(&[u8]) -> bool);

fn format_of(mime: &str) -> Option<Format> {
    match mime {
        "image/png" => Some(("image/png", "png", |b| b.starts_with(b"\x89PNG\r\n\x1a\n"))),
        "image/jpeg" | "image/jpg" => {
            Some(("image/jpeg", "jpg", |b| b.starts_with(&[0xFF, 0xD8, 0xFF])))
        }
        "image/webp" => Some(("image/webp", "webp", |b| {
            b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP"
        })),
        _ => None,
    }
}

fn mime_of_ext(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// A stored file name is `<64 hex>.<known ext>`: anything else (a path, `..`)
/// is refused, so a damaged database cannot point outside the folder.
pub fn is_valid_file(name: &str) -> bool {
    let Some((hash, ext)) = name.split_once('.') else {
        return false;
    };
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && mime_of_ext(ext).is_some()
}

/// Checks and decodes a `data:image/…;base64,…` URI: `(mime, extension, bytes)`.
/// Used for the desktop chat and for images the phone sends (ADR 0054).
pub fn decode_data_uri(uri: &str) -> Result<(&'static str, &'static str, Vec<u8>), ImageError> {
    let rest = uri.strip_prefix("data:").ok_or(ImageError::Unsupported)?;
    let (mime, data) = rest.split_once(";base64,").ok_or(ImageError::Unsupported)?;
    let (mime, ext, check) =
        format_of(&mime.to_ascii_lowercase()).ok_or(ImageError::Unsupported)?;
    // base64 is 4/3 of the bytes: refuse before decoding a huge string.
    if data.len() / 4 * 3 > MAX_IMAGE_BYTES + 3 {
        return Err(ImageError::TooLarge);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|_| ImageError::Unsupported)?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(ImageError::TooLarge);
    }
    if !check(&bytes) {
        return Err(ImageError::Unsupported);
    }
    Ok((mime, ext, bytes))
}

/// The folder with the chat images.
pub struct ImageStore {
    dir: PathBuf,
}

impl ImageStore {
    pub fn new(home: &Path) -> Self {
        ImageStore {
            dir: home.join("chat-images"),
        }
    }

    pub fn at(dir: PathBuf) -> Self {
        ImageStore { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Saves a `data:image/…;base64,…` URI; the same image is stored once.
    pub fn save_data_uri(&self, uri: &str) -> Result<ChatImage, ImageError> {
        let (mime, ext, bytes) = decode_data_uri(uri)?;
        self.store(mime, ext, &bytes)
    }

    /// Saves a picture the app made itself (ADR 0071); the format is read from its
    /// first bytes.
    pub fn save_bytes(&self, bytes: &[u8]) -> Result<ChatImage, ImageError> {
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(ImageError::TooLarge);
        }
        let (mime, ext, _) = ["image/png", "image/jpeg", "image/webp"]
            .into_iter()
            .filter_map(format_of)
            .find(|(_, _, check)| check(bytes))
            .ok_or(ImageError::Unsupported)?;
        self.store(mime, ext, bytes)
    }

    fn store(&self, mime: &str, ext: &str, bytes: &[u8]) -> Result<ChatImage, ImageError> {
        let file = format!("{}.{ext}", hex::encode(Sha256::digest(bytes)));
        let path = self.dir.join(&file);
        if !path.is_file() {
            std::fs::create_dir_all(&self.dir)?;
            let tmp = self.dir.join(format!("{file}.part"));
            std::fs::write(&tmp, bytes)?;
            std::fs::rename(&tmp, &path)?;
        }
        tracing::debug!(bytes = bytes.len(), mime, "chat image saved");
        Ok(ChatImage {
            file,
            mime: mime.to_owned(),
        })
    }

    /// Saves every URI; at most [`MAX_IMAGES`].
    pub fn save_all(&self, uris: &[String]) -> Result<Vec<ChatImage>, ImageError> {
        if uris.len() > MAX_IMAGES {
            return Err(ImageError::TooMany);
        }
        uris.iter().map(|u| self.save_data_uri(u)).collect()
    }

    /// The image as a `data:` URI, for the engine and the UI.
    pub fn data_uri(&self, file: &str) -> Result<String, ImageError> {
        if !is_valid_file(file) {
            return Err(ImageError::Unsupported);
        }
        let ext = file.rsplit('.').next().unwrap_or_default();
        let mime = mime_of_ext(ext).ok_or(ImageError::Unsupported)?;
        let bytes = std::fs::read(self.dir.join(file))?;
        Ok(format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    }

    /// Deletes the images no message uses any more (after a chat is deleted).
    pub fn remove_unused(&self, used: &HashSet<String>) -> usize {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return 0;
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_valid_file(&name) && !used.contains(&name) {
                match std::fs::remove_file(entry.path()) {
                    Ok(()) => removed += 1,
                    Err(e) => tracing::warn!(error = %e, "cannot delete an unused chat image"),
                }
            }
        }
        if removed > 0 {
            tracing::info!(removed, "unused chat images deleted");
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0000";

    fn uri(mime: &str, bytes: &[u8]) -> String {
        format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    }

    #[test]
    fn saves_once_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = ImageStore::new(dir.path());
        let a = store.save_data_uri(&uri("image/png", PNG)).unwrap();
        let b = store.save_data_uri(&uri("image/png", PNG)).unwrap();
        assert_eq!(a, b);
        assert!(a.file.ends_with(".png") && is_valid_file(&a.file));
        assert_eq!(a.mime, "image/png");
        assert_eq!(store.data_uri(&a.file).unwrap(), uri("image/png", PNG));
        assert_eq!(std::fs::read_dir(store.dir()).unwrap().count(), 1);
    }

    #[test]
    fn saves_a_picture_the_app_made() {
        let dir = tempfile::tempdir().unwrap();
        let store = ImageStore::new(dir.path());
        let img = store.save_bytes(PNG).unwrap();
        assert_eq!(img, store.save_data_uri(&uri("image/png", PNG)).unwrap());
        assert!(matches!(
            store.save_bytes(b"<svg/>"),
            Err(ImageError::Unsupported)
        ));
    }

    #[test]
    fn refuses_what_is_not_an_image() {
        let dir = tempfile::tempdir().unwrap();
        let store = ImageStore::new(dir.path());
        for bad in [
            uri("image/png", b"not a png"),
            uri("image/svg+xml", b"<svg/>"),
            "data:image/png,plain".to_owned(),
            "https://example.com/a.png".to_owned(),
        ] {
            assert!(
                matches!(store.save_data_uri(&bad), Err(ImageError::Unsupported)),
                "{bad}"
            );
        }
        let five = vec![uri("image/png", PNG); MAX_IMAGES + 1];
        assert!(matches!(store.save_all(&five), Err(ImageError::TooMany)));
    }

    #[test]
    fn stored_names_cannot_leave_the_folder() {
        assert!(!is_valid_file("../app.db"));
        assert!(!is_valid_file(&format!("{}.exe", "a".repeat(64))));
        assert!(!is_valid_file(&format!("{}/x.png", "a".repeat(62))));
        let store = ImageStore::at(PathBuf::from("."));
        assert!(store.data_uri("../app.png").is_err());
    }

    #[test]
    fn removes_only_unused_images() {
        let dir = tempfile::tempdir().unwrap();
        let store = ImageStore::new(dir.path());
        let keep = store.save_data_uri(&uri("image/png", PNG)).unwrap();
        let drop = store
            .save_data_uri(&uri("image/jpeg", &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2]))
            .unwrap();
        let used = HashSet::from([keep.file.clone()]);
        assert_eq!(store.remove_unused(&used), 1);
        assert!(store.dir().join(&keep.file).is_file());
        assert!(!store.dir().join(&drop.file).exists());
    }
}
