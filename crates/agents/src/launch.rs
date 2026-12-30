//! Starting an agent in its own terminal window. The environment (profile,
//! server address, key) goes into a start script in the agent's profile
//! folder, so the window works the same whichever terminal opens it:
//! `cmd /k` on Windows, Terminal on macOS, the first terminal found on Linux.

use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartScript {
    /// Window title.
    pub title: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Folder put in front of `PATH` (the private Node.js for npm agents).
    pub path_prepend: Option<PathBuf>,
    /// Working folder the agent starts in.
    pub cwd: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("a value cannot be used in a start script: {0}")]
    BadValue(String),
    #[error("no terminal program found")]
    NoTerminal,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Characters that cannot be quoted safely in a `.cmd` file.
fn check(value: &str) -> Result<(), LaunchError> {
    if value.contains(['"', '%', '\n', '\r', '\0']) {
        return Err(LaunchError::BadValue(value.chars().take(40).collect()));
    }
    Ok(())
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Writes the start script into `dir` and returns its path.
pub fn write_script(dir: &Path, s: &StartScript) -> Result<PathBuf, LaunchError> {
    std::fs::create_dir_all(dir)?;
    if cfg!(windows) {
        let mut out = String::from("@echo off\r\nchcp 65001 >nul\r\n");
        out.push_str(&format!(
            "title {}\r\n",
            s.title.replace(['&', '|', '<', '>', '^'], " ")
        ));
        for (k, v) in &s.env {
            check(k)?;
            check(v)?;
            out.push_str(&format!("set \"{k}={v}\"\r\n"));
        }
        if let Some(p) = &s.path_prepend {
            let p = p.display().to_string();
            check(&p)?;
            out.push_str(&format!("set \"PATH={p};%PATH%\"\r\n"));
        }
        let cwd = s.cwd.display().to_string();
        check(&cwd)?;
        out.push_str(&format!("cd /d \"{cwd}\"\r\n"));
        // Some agents (Bun-based OpenCode) take their folder from PWD, not
        // from the process' working directory.
        out.push_str(&format!("set \"PWD={cwd}\"\r\n"));
        let program = s.program.display().to_string();
        check(&program)?;
        // `call` so a `.cmd` shim (npm) returns to this script.
        out.push_str(&format!("call \"{program}\""));
        for a in &s.args {
            check(a)?;
            out.push_str(&format!(" \"{a}\""));
        }
        out.push_str("\r\n");
        let path = dir.join("start.cmd");
        std::fs::write(&path, out)?;
        Ok(path)
    } else {
        let mut out = String::from("#!/bin/sh\n");
        out.push_str(&format!(
            "printf '\\033]0;%s\\007' {}\n",
            sh_quote(&s.title)
        ));
        for (k, v) in &s.env {
            if !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(LaunchError::BadValue(k.clone()));
            }
            out.push_str(&format!("export {k}={}\n", sh_quote(v)));
        }
        if let Some(p) = &s.path_prepend {
            out.push_str(&format!(
                "export PATH={}:\"$PATH\"\n",
                sh_quote(&p.display().to_string())
            ));
        }
        out.push_str(&format!(
            "cd {} || exit 1\n",
            sh_quote(&s.cwd.display().to_string())
        ));
        out.push_str(&sh_quote(&s.program.display().to_string()));
        for a in &s.args {
            out.push(' ');
            out.push_str(&sh_quote(a));
        }
        // Keep the window open after the agent ends.
        out.push_str("\nprintf '\\n'\nexec \"${SHELL:-/bin/sh}\"\n");
        let path = dir.join(if cfg!(target_os = "macos") {
            "start.command"
        } else {
            "start.sh"
        });
        std::fs::write(&path, out)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Only the user may read it: it holds the access key.
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(path)
    }
}

/// Opens a new terminal window running `script`.
pub fn open_terminal(script: &Path, title: &str) -> Result<(), LaunchError> {
    let script_s = script.display().to_string();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        check(&script_s)?;
        let title = title.replace(['"', '%', '&', '|', '<', '>', '^'], " ");
        Command::new("cmd")
            .raw_arg(format!("/c start \"{title}\" cmd /k \"{script_s}\""))
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let _ = title;
        Command::new("open")
            .args(["-a", "Terminal", &script_s])
            .spawn()?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = title;
        let candidates: [(&str, &[&str]); 5] = [
            ("x-terminal-emulator", &["-e"]),
            ("gnome-terminal", &["--"]),
            ("konsole", &["-e"]),
            ("xfce4-terminal", &["-x"]),
            ("xterm", &["-e"]),
        ];
        for (prog, pre) in candidates {
            let mut cmd = Command::new(prog);
            cmd.args(pre).arg(&script_s);
            match cmd.spawn() {
                Ok(_) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(LaunchError::NoTerminal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(cwd: &Path) -> StartScript {
        StartScript {
            title: "Lubito – Goose".into(),
            program: PathBuf::from("/opt/agent dir/goose"),
            args: vec!["session".into()],
            env: vec![("OPENAI_API_KEY".into(), "lk-abc.secret".into())],
            path_prepend: Some(PathBuf::from("/opt/node/bin")),
            cwd: cwd.to_path_buf(),
        }
    }

    #[test]
    fn scripts_set_the_environment_and_quote_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_script(dir.path(), &script(dir.path())).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        if cfg!(windows) {
            assert!(
                text.contains("set \"OPENAI_API_KEY=lk-abc.secret\""),
                "{text}"
            );
            assert!(text.contains("call \""), "{text}");
            assert!(text.contains("\"session\""), "{text}");
        } else {
            assert!(
                text.contains("export OPENAI_API_KEY='lk-abc.secret'"),
                "{text}"
            );
            assert!(text.contains("'/opt/agent dir/goose' 'session'"), "{text}");
        }
    }

    #[test]
    fn unsafe_values_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = script(dir.path());
        s.env.push(("X".into(), "a\"b%c".into()));
        if cfg!(windows) {
            assert!(matches!(
                write_script(dir.path(), &s),
                Err(LaunchError::BadValue(_))
            ));
        }
        s.env.push(("BAD NAME".into(), "x".into()));
        assert!(write_script(dir.path(), &s).is_err());
    }
}
