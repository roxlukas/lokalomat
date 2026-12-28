//! Where Ollama and LM Studio keep their models (ADR 0069).

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;

use crate::settings::AppSettings;

/// What decides where the model folders are. Tests fill it by hand.
#[derive(Debug, Clone, Default)]
pub struct Places {
    /// The user's home folder.
    pub home: PathBuf,
    /// `OLLAMA_MODELS` of this process.
    pub ollama_env: Option<PathBuf>,
    /// Settings of the Ollama app (Windows, macOS): the folder chosen in its window.
    pub ollama_app_db: Option<PathBuf>,
    /// systemd files of Ollama's service (Linux), which may set `OLLAMA_MODELS`.
    pub ollama_units: Vec<PathBuf>,
    /// Folder of Ollama's service (Linux).
    pub ollama_service: Option<PathBuf>,
    /// Folders chosen in Lubito; they replace the ones found by themselves.
    pub ollama_chosen: Option<PathBuf>,
    pub lmstudio_chosen: Option<PathBuf>,
}

impl Places {
    /// The places on this computer, `None` when the user turned the feature off.
    pub fn from_settings(settings: &AppSettings) -> Option<Self> {
        if !settings.external_models {
            return None;
        }
        let linux = cfg!(target_os = "linux");
        // `%LOCALAPPDATA%\Ollama` on Windows, `~/Library/Application Support/Ollama` on macOS.
        let app_db = (!linux)
            .then(dirs::data_local_dir)
            .flatten()
            .map(|d| d.join("Ollama").join("db.sqlite"));
        Some(Places {
            home: dirs::home_dir().unwrap_or_default(),
            ollama_env: std::env::var_os("OLLAMA_MODELS").map(PathBuf::from),
            ollama_app_db: app_db,
            ollama_units: if linux { unit_files() } else { Vec::new() },
            ollama_service: linux.then(|| PathBuf::from("/usr/share/ollama/.ollama/models")),
            ollama_chosen: settings.ollama_models_dir.clone(),
            lmstudio_chosen: settings.lmstudio_models_dir.clone(),
        })
    }

    /// Folders that may hold Ollama's models, the most likely first.
    pub(super) fn ollama(&self) -> Vec<PathBuf> {
        if let Some(dir) = &self.ollama_chosen {
            // The user may point at `.ollama` itself.
            let inner = dir.join("models");
            let nested = !is_ollama_store(dir) && is_ollama_store(&inner);
            return vec![if nested { inner } else { dir.clone() }];
        }
        let units = self
            .ollama_units
            .iter()
            .filter_map(|f| std::fs::read_to_string(f).ok())
            .filter_map(|text| models_in_unit(&text));
        distinct(
            self.ollama_app_db
                .as_deref()
                .and_then(models_in_app_db)
                .into_iter()
                .chain(self.ollama_env.clone())
                .chain(units)
                .chain([self.home.join(".ollama").join("models")])
                .chain(self.ollama_service.clone()),
        )
    }

    /// Folder of LM Studio's models: the one set in LM Studio, else the default.
    pub(super) fn lm_studio(&self) -> Vec<PathBuf> {
        if let Some(dir) = &self.lmstudio_chosen {
            return vec![dir.clone()];
        }
        let home = self.lm_studio_home();
        let set = std::fs::read_to_string(home.join("settings.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<LmSettings>(&text).ok())
            .and_then(|s| s.downloads_folder)
            .map(PathBuf::from);
        distinct([set.unwrap_or_else(|| home.join("models"))])
    }

    /// Like `findLMStudioHome` in LM Studio's own library, without writing the
    /// pointer file it creates.
    fn lm_studio_home(&self) -> PathBuf {
        let pointer = std::fs::read_to_string(self.home.join(".lmstudio-home-pointer"))
            .map(|s| PathBuf::from(s.trim()))
            .ok()
            .filter(|p| p.is_absolute());
        let old = self.home.join(".cache").join("lm-studio");
        match pointer {
            Some(p) => p,
            None if old.is_dir() => old,
            None => self.home.join(".lmstudio"),
        }
    }
}

#[derive(Deserialize)]
struct LmSettings {
    #[serde(rename = "downloadsFolder")]
    downloads_folder: Option<String>,
}

pub(super) fn is_ollama_store(dir: &Path) -> bool {
    ["manifests", "manifests-v2"]
        .iter()
        .any(|m| dir.join(m).is_dir())
}

/// Absolute folders without repeats (the same folder may be named twice).
fn distinct(dirs: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for dir in dirs.into_iter().filter(|d| d.is_absolute()) {
        let real = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !seen.contains(&real) {
            seen.push(real);
            out.push(dir);
        }
    }
    out
}

/// The models folder chosen in the Ollama app. Its database is only read; when
/// the app is closed it is opened as immutable, so SQLite leaves no files next to it.
fn models_in_app_db(db: &Path) -> Option<PathBuf> {
    if !db.is_file() {
        return None;
    }
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    let mode = if Path::new(&wal).exists() {
        "mode=ro"
    } else {
        "immutable=1"
    };
    let path = db.to_string_lossy().replace('\\', "/");
    let path = path
        .replace('%', "%25")
        .replace('?', "%3f")
        .replace('#', "%23");
    let uri = format!(
        "file:{}{path}?{mode}",
        if path.starts_with('/') { "" } else { "/" }
    );
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    let read = || -> rusqlite::Result<String> {
        let conn = Connection::open_with_flags(&uri, flags)?;
        conn.busy_timeout(Duration::from_millis(500))?;
        conn.query_row("SELECT models FROM settings LIMIT 1", [], |r| r.get(0))
    };
    read()
        .inspect_err(|e| tracing::debug!(error = %e, "cannot read the settings of the Ollama app"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| PathBuf::from(s.trim()))
}

/// Ollama's service and its drop-ins, the user's last (they win, so they go first).
fn unit_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for dir in ["/etc/systemd/system", "/usr/lib/systemd/system"] {
        let dir = Path::new(dir);
        let mut drop_ins: Vec<PathBuf> = std::fs::read_dir(dir.join("ollama.service.d"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        drop_ins.sort();
        files.extend(drop_ins.into_iter().rev());
        files.push(dir.join("ollama.service"));
    }
    files
}

/// `Environment="OLLAMA_MODELS=/data/ollama"` in a systemd file.
fn models_in_unit(text: &str) -> Option<PathBuf> {
    text.lines()
        .map(str::trim)
        .filter_map(|l| l.strip_prefix("Environment="))
        .filter_map(|l| {
            let (before, value) = l.split_once("OLLAMA_MODELS=")?;
            let end = match before.chars().last() {
                Some(quote @ ('"' | '\'')) => value.find(quote),
                _ => value.find(|c: char| c.is_whitespace() || c == '"' || c == '\''),
            };
            let value = &value[..end.unwrap_or(value.len())];
            (!value.is_empty()).then(|| PathBuf::from(value))
        })
        .next_back()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_folder_from_a_systemd_unit() {
        let unit = "[Service]\n# Environment=\"OLLAMA_MODELS=/old\"\nEnvironment=\"OLLAMA_HOST=0.0.0.0\"\n";
        assert_eq!(models_in_unit(unit), None);
        for line in [
            "Environment=\"OLLAMA_MODELS=/data/my models\"",
            "Environment='OLLAMA_MODELS=/data/my models' FOO=1",
        ] {
            assert_eq!(
                models_in_unit(&format!("{unit}{line}\n")),
                Some("/data/my models".into())
            );
        }
        assert_eq!(
            models_in_unit("Environment=A=1 OLLAMA_MODELS=/srv/o B=2"),
            Some("/srv/o".into())
        );
    }

    #[test]
    fn reads_the_folder_chosen_in_the_ollama_app_without_leaving_files() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("db.sqlite");
        let app = Connection::open(&db).unwrap();
        app.pragma_update(None, "journal_mode", "WAL").unwrap();
        app.execute_batch(
            "CREATE TABLE settings (id INTEGER PRIMARY KEY, models TEXT NOT NULL DEFAULT '');
             INSERT INTO settings (models) VALUES ('/data/ollama');",
        )
        .unwrap();
        // The app is running: the value is still in the write-ahead log.
        assert_eq!(models_in_app_db(&db), Some("/data/ollama".into()));
        drop(app);
        assert_eq!(models_in_app_db(&db), Some("/data/ollama".into()));
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["db.sqlite"]);
        assert_eq!(models_in_app_db(&dir.path().join("none.sqlite")), None);
    }

    #[test]
    fn finds_the_folder_of_lm_studio() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let places = Places {
            home: home.clone(),
            ..Places::default()
        };
        assert_eq!(places.lm_studio(), [home.join(".lmstudio").join("models")]);
        // Older versions used the cache folder.
        let old = home.join(".cache").join("lm-studio");
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(places.lm_studio(), [old.join("models")]);
        // The pointer file wins, and LM Studio's settings name the folder.
        let moved = home.join("elsewhere");
        let models = home.join("big disk");
        std::fs::create_dir_all(&moved).unwrap();
        std::fs::write(
            home.join(".lmstudio-home-pointer"),
            format!("{}\n", moved.display()),
        )
        .unwrap();
        let json = serde_json::json!({ "downloadsFolder": models, "language": "en" });
        std::fs::write(moved.join("settings.json"), json.to_string()).unwrap();
        assert_eq!(places.lm_studio(), [models]);
    }

    #[test]
    fn a_chosen_folder_replaces_the_found_ones() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let default = home.join(".ollama").join("models");
        std::fs::create_dir_all(default.join("manifests")).unwrap();
        let mut places = Places {
            home: home.clone(),
            ollama_env: Some(default.clone()),
            ..Places::default()
        };
        assert_eq!(
            places.ollama(),
            std::slice::from_ref(&default),
            "named twice, listed once"
        );
        places.ollama_chosen = Some(home.join(".ollama"));
        assert_eq!(places.ollama(), [default], "points at the parent folder");
        places.ollama_chosen = Some(home.join("nas"));
        assert_eq!(places.ollama(), [home.join("nas")]);
    }
}
