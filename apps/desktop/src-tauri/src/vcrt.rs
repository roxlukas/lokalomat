//! Microsoft Visual C++ runtime for engine binaries on Windows (ADR 0043).
//!
//! The upstream Windows builds of llama.cpp, whisper.cpp and sd.cpp import
//! `vcruntime140*.dll`, `msvcp140*.dll` and `vcomp140.dll`. A fresh Windows
//! without the "Visual C++ Redistributable" does not have them, and Windows
//! then stops the engine with a modal "VCRUNTIME140_1.dll was not found"
//! dialog. `build.rs` embeds the DLLs; at start we unpack them into the app
//! home, put that folder on `PATH` and hand it to `lokalsi_engines::vcrt`,
//! which copies the DLLs next to each engine binary before it starts: the
//! program's folder comes before System32, where an old runtime may sit.

use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/vcrt.rs"));

/// Folder under the app home that holds the runtime DLLs.
pub fn dir(home: &Path) -> PathBuf {
    home.join("runtime").join("vcrt")
}

/// Writes the embedded DLLs into `dir` when missing or of another size.
/// Returns the folder, or `None` when this build embeds none.
pub fn unpack(dir: &Path, files: &[(&str, &[u8])]) -> std::io::Result<Option<PathBuf>> {
    if files.is_empty() {
        return Ok(None);
    }
    std::fs::create_dir_all(dir)?;
    for (name, bytes) in files {
        let target = dir.join(name);
        let current = std::fs::metadata(&target).map(|m| m.len()).ok();
        if current == Some(bytes.len() as u64) {
            continue;
        }
        let tmp = dir.join(format!("{name}.part"));
        std::fs::write(&tmp, bytes)?;
        if let Err(e) = std::fs::rename(&tmp, &target) {
            // A running engine may hold the old copy; it still works.
            let _ = std::fs::remove_file(&tmp);
            if current.is_none() {
                return Err(e);
            }
        }
    }
    Ok(Some(dir.to_path_buf()))
}

/// `PATH` with `dir` in front (unless it is already there).
pub fn path_with(dir: &Path, path: Option<std::ffi::OsString>) -> std::ffi::OsString {
    let mut entries: Vec<PathBuf> = path
        .as_deref()
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    entries.retain(|e| e != dir);
    entries.insert(0, dir.to_path_buf());
    std::env::join_paths(entries).unwrap_or_else(|_| dir.as_os_str().to_owned())
}

/// Result of [`prepare`], logged once logging is up.
pub enum Prepared {
    NotNeeded,
    Ready(PathBuf),
    Failed(String),
}

/// Unpacks the runtime and puts it on `PATH`; also stops Windows from showing
/// modal "missing DLL" dialogs for child processes, so a broken engine fails
/// with an exit code instead of hanging the chat.
///
/// Must run on the main thread before any other thread starts (it changes the
/// process environment).
pub fn prepare(home: &Path) -> Prepared {
    if !cfg!(windows) {
        return Prepared::NotNeeded;
    }
    suppress_error_dialogs();
    match unpack(&dir(home), FILES) {
        Ok(Some(dir)) => {
            let path = path_with(&dir, std::env::var_os("PATH"));
            // SAFETY: called first thing in `run_with`, before logging, Tauri
            // or Tokio start any thread, so nothing reads the environment
            // concurrently.
            unsafe { std::env::set_var("PATH", path) };
            lokalsi_engines::vcrt::set_dir(dir.clone());
            Prepared::Ready(dir)
        }
        Ok(None) => Prepared::Failed("this build has no Visual C++ runtime embedded".into()),
        Err(e) => Prepared::Failed(e.to_string()),
    }
}

/// Logs what [`prepare`] did.
pub fn log(prepared: &Prepared) {
    match prepared {
        Prepared::NotNeeded => {}
        Prepared::Ready(dir) => {
            tracing::debug!(dir = %dir.display(), files = FILES.len(), "Visual C++ runtime ready for engines");
            // An old runtime in System32 crashes engines that find it first.
            tracing::info!(
                msvcp140 = system_runtime_version().as_deref().unwrap_or("none"),
                "Visual C++ runtime installed in Windows"
            );
        }
        Prepared::Failed(e) => {
            tracing::warn!(error = %e, "cannot prepare the Visual C++ runtime; engines may not start on a fresh Windows")
        }
    }
}

#[cfg(windows)]
fn suppress_error_dialogs() {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetErrorMode,
    };
    // SAFETY: plain Win32 call; the mode is inherited by child processes.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
    }
}

#[cfg(not(windows))]
fn suppress_error_dialogs() {}

/// File version of `msvcp140.dll` in System32, e.g. `14.0.24215.1`.
#[cfg(windows)]
fn system_runtime_version() -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };
    let system = std::env::var_os("SystemRoot")?;
    let path = std::path::Path::new(&system).join(r"System32\msvcp140.dll");
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let root: Vec<u16> = "\\".encode_utf16().chain([0]).collect();
    // SAFETY: plain Win32 calls on a buffer of the size Windows asked for;
    // `info` points into that buffer and is read while it lives.
    unsafe {
        let size = GetFileVersionInfoSizeW(wide.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(wide.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut info: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut info, &mut len) == 0
            || info.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let info = &*(info as *const VS_FIXEDFILEINFO);
        let (ms, ls) = (info.dwFileVersionMS, info.dwFileVersionLS);
        Some(format!(
            "{}.{}.{}.{}",
            ms >> 16,
            ms & 0xffff,
            ls >> 16,
            ls & 0xffff
        ))
    }
}

#[cfg(not(windows))]
fn system_runtime_version() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_and_skips_same_size_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("vcrt");
        let files: &[(&str, &[u8])] = &[("a.dll", b"abc"), ("b.dll", b"de")];
        assert_eq!(unpack(&dir, files).unwrap(), Some(dir.clone()));
        assert_eq!(std::fs::read(dir.join("a.dll")).unwrap(), b"abc");
        // Same size → left alone; other size → rewritten.
        std::fs::write(dir.join("a.dll"), b"xyz").unwrap();
        std::fs::write(dir.join("b.dll"), b"x").unwrap();
        unpack(&dir, files).unwrap();
        assert_eq!(std::fs::read(dir.join("a.dll")).unwrap(), b"xyz");
        assert_eq!(std::fs::read(dir.join("b.dll")).unwrap(), b"de");
        assert!(!dir.join("b.dll.part").exists());
    }

    #[test]
    fn nothing_to_unpack() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(unpack(&tmp.path().join("v"), &[]).unwrap(), None);
        assert!(!tmp.path().join("v").exists());
    }

    #[test]
    fn puts_the_folder_first_once() {
        let dir = PathBuf::from(if cfg!(windows) {
            r"C:\h\vcrt"
        } else {
            "/h/vcrt"
        });
        let other = if cfg!(windows) { r"C:\bin" } else { "/bin" };
        let base = std::env::join_paths([PathBuf::from(other), dir.clone()]).unwrap();
        let joined = path_with(&dir, Some(base));
        let parts: Vec<PathBuf> = std::env::split_paths(&joined).collect();
        assert_eq!(parts, vec![dir.clone(), PathBuf::from(other)]);
        let alone: Vec<PathBuf> = std::env::split_paths(&path_with(&dir, None)).collect();
        assert_eq!(alone, vec![dir]);
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_system_runtime_version() {
        // Not every Windows has one; when it does, it is a 14.x file.
        if let Some(v) = system_runtime_version() {
            assert!(v.starts_with("14."), "{v}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn this_build_embeds_the_runtime() {
        let names: Vec<&str> = FILES.iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"vcruntime140_1.dll"), "{names:?}");
        assert!(names.contains(&"vcomp140.dll"), "{names:?}");
    }
}
