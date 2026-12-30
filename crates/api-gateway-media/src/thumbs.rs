//! Gallery thumbnails for the phone: a small JPEG of an image result, made
//! once and kept in a cache folder. The cache name hashes the source path,
//! its size and modification time, so a changed file gets a new thumbnail.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::ImageReader;
use image::codecs::jpeg::JpegEncoder;

use lokalsi_api_gateway::pairing::sha256;

/// Longest side of a thumbnail in pixels (sharp on a phone in a 2–3 column grid).
pub const THUMB_SIZE: u32 = 384;
const JPEG_QUALITY: u8 = 80;

#[derive(Debug, thiserror::Error)]
pub enum ThumbError {
    #[error("not an image")]
    NotImage,
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Image(#[from] image::ImageError),
}

fn cache_name(src: &Path, size: u32) -> std::io::Result<String> {
    let meta = std::fs::metadata(src)?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let key = format!("{}|{}|{}|{size}", src.display(), meta.len(), modified);
    let digest = sha256(key.as_bytes());
    let hex: String = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{hex}-{size}.jpg"))
}

/// JPEG bytes of a thumbnail of `src` no larger than `size`×`size`, from the
/// cache in `cache_dir` or made now. Blocking: call it off the async runtime.
pub fn thumbnail(src: &Path, cache_dir: &Path, size: u32) -> Result<Vec<u8>, ThumbError> {
    if !src
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png") || e.eq_ignore_ascii_case("jpg"))
    {
        return Err(ThumbError::NotImage);
    }
    let cached: PathBuf = cache_dir.join(cache_name(src, size)?);
    if let Ok(bytes) = std::fs::read(&cached) {
        return Ok(bytes);
    }
    let started = std::time::Instant::now();
    let img = ImageReader::open(src)?.with_guessed_format()?.decode()?;
    let small = img.thumbnail(size, size).to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(Cursor::new(&mut out), JPEG_QUALITY).encode_image(&small)?;
    std::fs::create_dir_all(cache_dir)?;
    // Write next to the target and rename, so a reader never sees half a file.
    let tmp = cached.with_extension("part");
    std::fs::write(&tmp, &out)?;
    std::fs::rename(&tmp, &cached)?;
    tracing::debug!(
        bytes = out.len(),
        width = small.width(),
        height = small.height(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "thumbnail made"
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(path: &Path, w: u32, h: u32) {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        img.save(path).unwrap();
    }

    #[test]
    fn makes_a_small_jpeg_and_reuses_it() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("big.png");
        png(&src, 1024, 768);
        let cache = dir.path().join("cache");

        let first = thumbnail(&src, &cache, 256).unwrap();
        assert_eq!(&first[..2], &[0xFF, 0xD8], "JPEG magic");
        let decoded = image::load_from_memory(&first).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (256, 192));
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1);

        let again = thumbnail(&src, &cache, 256).unwrap();
        assert_eq!(first, again);
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1);
    }

    #[test]
    fn refuses_files_that_are_not_images() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("speech.wav");
        std::fs::write(&wav, b"RIFF").unwrap();
        assert!(matches!(
            thumbnail(&wav, dir.path(), 256),
            Err(ThumbError::NotImage)
        ));
    }
}
