//! Visual C++ runtime next to engine binaries on Windows (ADR 0043).
//!
//! The app unpacks the runtime DLLs into one folder at start and tells this
//! module where it is ([`set_dir`]). Before an engine starts, [`place_beside`]
//! copies the DLLs that are missing into the folder of the engine binary.
//! Windows looks in the folder of the program before System32, so an old
//! runtime there (e.g. Visual C++ 2015, `msvcp140.dll` 14.00) cannot be loaded
//! instead of ours: mixing it with a newer `vcruntime140_1.dll` crashes the
//! engine with `0xC0000005` before its first log line.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Sets the folder with the unpacked runtime DLLs (once, at app start).
pub fn set_dir(dir: PathBuf) {
    let _ = DIR.set(dir);
}

/// Copies the runtime DLLs the engine folder lacks. Files already there stay
/// (an engine may ship its own copy, and a running engine locks them).
/// Does nothing when no runtime folder was set (other systems, tests).
pub fn place_beside(binary: &Path) {
    let (Some(src), Some(dest)) = (DIR.get(), binary.parent()) else {
        return;
    };
    match copy_missing(src, dest) {
        Ok(0) => {}
        Ok(copied) => {
            tracing::info!(dir = %dest.display(), copied, "Visual C++ runtime placed next to the engine")
        }
        Err(e) => {
            tracing::warn!(dir = %dest.display(), error = %e, "cannot place the Visual C++ runtime next to the engine")
        }
    }
}

/// Copies every `*.dll` of `src` that `dest` does not have; returns how many.
pub fn copy_missing(src: &Path, dest: &Path) -> std::io::Result<usize> {
    let mut copied = 0;
    for entry in std::fs::read_dir(src)? {
        let path = entry?.path();
        let is_dll = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dll"));
        let Some(name) = path.file_name() else {
            continue;
        };
        let target = dest.join(name);
        if !is_dll || target.exists() {
            continue;
        }
        let tmp = dest.join(format!("{}.part", name.to_string_lossy()));
        std::fs::copy(&path, &tmp)?;
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::remove_file(&tmp);
            // Another engine start placed it meanwhile.
            if !target.exists() {
                return Err(e);
            }
            continue;
        }
        copied += 1;
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_only_missing_dlls() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dest) = (tmp.path().join("vcrt"), tmp.path().join("engine"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("msvcp140.dll"), b"new").unwrap();
        std::fs::write(src.join("VCOMP140.DLL"), b"omp").unwrap();
        std::fs::write(src.join("notes.txt"), b"x").unwrap();
        std::fs::write(dest.join("msvcp140.dll"), b"engine's own").unwrap();

        assert_eq!(copy_missing(&src, &dest).unwrap(), 1);
        assert_eq!(std::fs::read(dest.join("VCOMP140.DLL")).unwrap(), b"omp");
        assert_eq!(
            std::fs::read(dest.join("msvcp140.dll")).unwrap(),
            b"engine's own"
        );
        assert!(!dest.join("notes.txt").exists());
        assert_eq!(copy_missing(&src, &dest).unwrap(), 0);
    }
}
