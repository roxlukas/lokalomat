//! `catalog/agents.json`: which agents Lokalomat can install and how.

use serde::{Deserialize, Serialize};

pub const AGENTS_JSON: &str = include_str!("../../../catalog/agents.json");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentLicense {
    pub name: String,
    /// False for closed-source agents (shown on the card).
    pub open_source: bool,
}

/// Where an agent comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Install {
    /// A release binary described by `catalog/engines/<engine>.json`
    /// (sha256 from the GitHub API, installed like an engine).
    Binary { engine: String },
    /// An npm package installed with the private Node.js into the agent's
    /// own folder (never globally).
    Npm {
        package: String,
        version: String,
        bin: String,
        /// The package needs its own install scripts (npm 11.16+ asks for
        /// `--allow-scripts=<package>`; OpenClaw).
        #[serde(default)]
        allow_scripts: bool,
    },
    /// A Python program run from its source folder: the release archive
    /// (sha256-checked) is unpacked into the agent's folder and its
    /// dependencies come from the project's own `uv.lock` (`uv sync
    /// --frozen`, hash-checked) with the private uv and a private Python
    /// (Hermes, ADR 0028).
    Uv {
        /// GitHub archive of the release commit.
        source: String,
        sha256: String,
        version: String,
        bin: String,
        /// Python version uv installs for it.
        python: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchKind {
    /// A text interface in a new terminal window.
    Terminal,
}

/// A local web page the agent serves once it runs (OpenClaw's Control UI):
/// Lokalomat waits for the port, asks the agent for the page address with
/// its sign-in token and opens it in the browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebUi {
    pub port: u16,
    /// Command (without the program) printing JSON with the address.
    pub url_args: Vec<String>,
    /// Field of that JSON holding the address.
    pub url_field: String,
}

/// In `args` and `check`: `{prompt}`, `{model}` (the agent's own name for the
/// model), `{cwd}` (work folder) and `{profile}` (profile folder) are replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    pub kind: LaunchKind,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<WebUi>,
    /// Non-interactive run of one task, used by the acceptance example.
    #[serde(default)]
    pub check: Vec<String>,
    /// Arguments that mark the agent's background helpers (e.g. Cline's hub
    /// daemon); Lokalomat stops those when it exits. Windows of agents the
    /// user started keep running.
    #[serde(default)]
    pub background: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Needs {
    /// The model must support tool calls (catalog feature `tools`).
    pub tools: bool,
    /// Smallest context window the agent works with.
    pub min_context: u32,
    /// The agent may ask for an account of its maker.
    #[serde(default)]
    pub account: bool,
    /// Lokalomat adds its model to the agent's own settings file (after a
    /// backup), because the agent's folder cannot be moved (Droid).
    #[serde(default)]
    pub user_settings: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentManifest {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub homepage: String,
    pub license: AgentLicense,
    pub description_pl: String,
    pub description_en: String,
    pub install: Install,
    pub launch: Launch,
    pub needs: Needs,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub version: u32,
    pub agents: Vec<AgentManifest>,
}

impl Catalog {
    pub fn embedded() -> Catalog {
        serde_json::from_str(AGENTS_JSON).expect("catalog/agents.json is valid (tested)")
    }

    pub fn get(&self, id: &str) -> Option<&AgentManifest> {
        self.agents.iter().find(|a| a.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lokalsi_engines::manifest::EngineManifest;

    #[test]
    fn catalog_is_valid_and_binaries_are_known_engines() {
        let c = Catalog::embedded();
        assert!(c.agents.len() >= 4);
        for a in &c.agents {
            assert!(
                !a.description_pl.is_empty() && !a.description_en.is_empty(),
                "{}",
                a.id
            );
            assert!(
                crate::profile::Profile::for_agent(&a.id).is_some(),
                "{}: no profile writer",
                a.id
            );
            match &a.install {
                Install::Binary { engine } => {
                    assert!(
                        EngineManifest::builtin(engine).is_some(),
                        "{}: unknown engine {engine}",
                        a.id
                    );
                }
                Install::Npm { version, .. } => {
                    assert!(
                        version.chars().all(|c| c.is_ascii_digit() || c == '.'),
                        "{}: pin an exact version",
                        a.id
                    );
                }
                Install::Uv {
                    source,
                    sha256,
                    version,
                    ..
                } => {
                    assert!(
                        source.starts_with("https://github.com/") && source.ends_with(".tar.gz"),
                        "{}: pin a release archive",
                        a.id
                    );
                    assert!(lokalsi_core::catalog::is_sha256(sha256), "{}", a.id);
                    assert!(!version.is_empty(), "{}", a.id);
                }
            }
        }
        let ids: std::collections::HashSet<_> = c.agents.iter().map(|a| &a.id).collect();
        assert_eq!(ids.len(), c.agents.len(), "duplicate agent ids");
    }
}
