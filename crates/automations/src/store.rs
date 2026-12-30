//! Tables for automations and their runs, with their own append-only
//! migration list (ADR 0057 §4). The free schema (`PRAGMA user_version`) is
//! never touched; this part tracks its version in `pro_schema`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use lokalsi_core::db::{Db, DbError, now_secs};
use lokalsi_core::pipelines::{Pipeline, RunInput, RunStatus, StepOutput, StepRun};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::convert::{INPUT_ID, from_pipeline, step_id};
use crate::graph::{Graph, SocketType};

/// A saved automation (or a built-in template, `id` = `None`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Automation {
    #[serde(default)]
    pub id: Option<i64>,
    pub name: String,
    /// Built-in template this automation came from.
    #[serde(default)]
    pub template: Option<String>,
    pub graph: Graph,
}

/// The value given to an input node for one run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InputValue {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub number: Option<f64>,
    /// Image or recording.
    #[serde(default)]
    pub file: Option<PathBuf>,
}

/// Result of one node, passed along its wires.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeOutput {
    #[serde(rename = "type")]
    pub ty: SocketType,
    /// Text, transcript, the chosen answer or the prompt an image was made from.
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub number: Option<f64>,
    /// Audio or image files.
    #[serde(default)]
    pub files: Vec<PathBuf>,
    /// Decide nodes with a gate: whether what follows may run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_passed: Option<bool>,
}

impl From<StepOutput> for NodeOutput {
    fn from(o: StepOutput) -> Self {
        NodeOutput {
            ty: SocketType::from_port(o.port),
            text: o.text,
            number: None,
            files: o.files,
            gate_passed: o.gate_passed,
        }
    }
}

/// Progress and result of one node in a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeRun {
    pub status: RunStatus,
    /// The job (Gallery entry) a media node created.
    #[serde(default)]
    pub job_id: Option<i64>,
    #[serde(default)]
    pub output: Option<NodeOutput>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    /// Not run because a decision gate closed above it (status `cancelled`).
    #[serde(default)]
    pub skipped: bool,
}

impl NodeRun {
    pub fn queued() -> Self {
        NodeRun {
            status: RunStatus::Queued,
            job_id: None,
            output: None,
            error: None,
            duration_ms: None,
            skipped: false,
        }
    }
}

impl From<StepRun> for NodeRun {
    fn from(s: StepRun) -> Self {
        NodeRun {
            status: s.status,
            job_id: s.job_id,
            output: s.output.map(NodeOutput::from),
            error: s.error,
            duration_ms: s.duration_ms,
            skipped: s.skipped,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationRun {
    pub id: i64,
    pub automation_id: Option<i64>,
    pub name: String,
    pub status: RunStatus,
    /// The automation as it was when the run started.
    pub definition: Automation,
    /// Values of the input nodes, by node id.
    pub inputs: BTreeMap<String, InputValue>,
    /// Progress of every node, by node id.
    pub nodes: BTreeMap<String, NodeRun>,
    pub error: Option<String>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
}

// --- migrations ---------------------------------------------------------------------

type Migration = fn(&Connection) -> Result<(), DbError>;

/// Each entry upgrades this schema by one version. Never edit a released entry.
const MIGRATIONS: &[Migration] = &[m1_automations];

/// Brings these tables up to date; call after `Db::open` (the app's own migrations).
pub fn migrate(db: &Db) -> Result<(), DbError> {
    let mut conn = db.conn();
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS pro_schema (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            version INTEGER NOT NULL
        );",
    )?;
    let current: i64 = conn
        .query_row("SELECT version FROM pro_schema WHERE id = 1", [], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or(0);
    let supported = MIGRATIONS.len() as i64;
    if current > supported {
        return Err(DbError::TooNew {
            found: current,
            supported,
        });
    }
    for (i, m) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let version = i as i64 + 1;
        let tx = conn.transaction()?;
        m(&tx)?;
        tx.execute(
            "INSERT INTO pro_schema (id, version) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET version = excluded.version",
            params![version],
        )?;
        tx.commit()?;
        tracing::info!(version, "pro database migrated");
    }
    Ok(())
}

/// 1 (ADR 0057): automations as graphs; saved pipelines and their runs are
/// copied over with their ids. The old tables stay for an older version.
fn m1_automations(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE automations (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            template TEXT,
            graph TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE automation_runs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            automation_id INTEGER,
            name TEXT NOT NULL,
            status TEXT NOT NULL,
            definition TEXT NOT NULL,
            inputs TEXT NOT NULL DEFAULT '{}',
            nodes TEXT NOT NULL DEFAULT '{}',
            error TEXT,
            created_at INTEGER NOT NULL,
            finished_at INTEGER
        );",
    )?;

    let mut stmt = conn.prepare(
        "SELECT id, name, template, steps, created_at, updated_at FROM pipelines ORDER BY id",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, name, template, steps, created, updated) in &rows {
        let pipeline = Pipeline {
            id: Some(*id),
            name: name.clone(),
            template: template.clone(),
            steps: serde_json::from_str(steps).unwrap_or_default(),
        };
        let graph = from_pipeline(&pipeline);
        conn.execute(
            "INSERT INTO automations (id, name, template, graph, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                name,
                template,
                serde_json::to_string(&graph)?,
                created,
                updated
            ],
        )?;
    }

    let mut stmt = conn.prepare(
        "SELECT id, pipeline_id, name, status, definition, input, steps, error, created_at, finished_at
         FROM pipeline_runs ORDER BY id",
    )?;
    type OldRun = (
        i64,
        Option<i64>,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        i64,
        Option<i64>,
    );
    let runs = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
            ))
        })?
        .collect::<Result<Vec<OldRun>, _>>()?;
    for (id, pipeline_id, name, status, definition, input, steps, error, created, finished) in &runs
    {
        let pipeline: Pipeline = serde_json::from_str(definition).unwrap_or(Pipeline {
            id: *pipeline_id,
            name: name.clone(),
            template: None,
            steps: Vec::new(),
        });
        let definition = Automation {
            id: pipeline.id,
            name: pipeline.name.clone(),
            template: pipeline.template.clone(),
            graph: from_pipeline(&pipeline),
        };
        let input: RunInput = serde_json::from_str(input).unwrap_or_default();
        let mut inputs = BTreeMap::new();
        if definition.graph.node(INPUT_ID).is_some() {
            inputs.insert(
                INPUT_ID.to_owned(),
                InputValue {
                    text: input.text,
                    number: None,
                    file: input.file,
                },
            );
        }
        let steps: Vec<StepRun> = serde_json::from_str(steps).unwrap_or_default();
        let nodes: BTreeMap<String, NodeRun> = steps
            .into_iter()
            .enumerate()
            .map(|(i, s)| (step_id(i + 1), NodeRun::from(s)))
            .collect();
        conn.execute(
            "INSERT INTO automation_runs
                (id, automation_id, name, status, definition, inputs, nodes, error, created_at, finished_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                id,
                pipeline_id,
                name,
                status,
                serde_json::to_string(&definition)?,
                serde_json::to_string(&inputs)?,
                serde_json::to_string(&nodes)?,
                error,
                created,
                finished
            ],
        )?;
    }
    tracing::info!(
        automations = rows.len(),
        runs = runs.len(),
        "saved pipelines converted to automations"
    );
    Ok(())
}

// --- automations --------------------------------------------------------------------

fn row_to_automation(r: &rusqlite::Row<'_>) -> rusqlite::Result<Automation> {
    let graph: String = r.get(3)?;
    Ok(Automation {
        id: Some(r.get(0)?),
        name: r.get(1)?,
        template: r.get(2)?,
        graph: serde_json::from_str(&graph).unwrap_or_default(),
    })
}

/// Automations saved by the user.
pub struct Automations<'a> {
    db: &'a Db,
}

impl<'a> Automations<'a> {
    pub fn new(db: &'a Db) -> Self {
        Automations { db }
    }

    pub fn list(&self) -> Result<Vec<Automation>, DbError> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, template, graph FROM automations ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = stmt
            .query_map([], row_to_automation)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get(&self, id: i64) -> Result<Option<Automation>, DbError> {
        Ok(self
            .db
            .conn()
            .query_row(
                "SELECT id, name, template, graph FROM automations WHERE id = ?1",
                params![id],
                row_to_automation,
            )
            .optional()?)
    }

    /// Inserts a new automation (`id` = `None`) or updates an existing one.
    pub fn save(&self, a: &Automation) -> Result<Automation, DbError> {
        let graph = serde_json::to_string(&a.graph)?;
        let now = now_secs();
        let name = a.name.trim();
        let id = {
            let conn = self.db.conn();
            match a.id {
                Some(id) => {
                    let n = conn.execute(
                        "UPDATE automations SET name = ?2, template = ?3, graph = ?4, updated_at = ?5 WHERE id = ?1",
                        params![id, name, a.template, graph, now],
                    )?;
                    if n == 0 {
                        return Err(DbError::Sql(rusqlite::Error::QueryReturnedNoRows));
                    }
                    id
                }
                None => {
                    conn.execute(
                        "INSERT INTO automations (name, template, graph, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
                        params![name, a.template, graph, now],
                    )?;
                    conn.last_insert_rowid()
                }
            }
        };
        tracing::info!(
            automation_id = id,
            nodes = a.graph.nodes.len(),
            wires = a.graph.wires.len(),
            "automation saved"
        );
        self.get(id)?
            .ok_or(DbError::Sql(rusqlite::Error::QueryReturnedNoRows))
    }

    pub fn delete(&self, id: i64) -> Result<bool, DbError> {
        let n = self
            .db
            .conn()
            .execute("DELETE FROM automations WHERE id = ?1", params![id])?;
        tracing::info!(automation_id = id, deleted = n > 0, "automation deleted");
        Ok(n > 0)
    }
}

// --- runs ---------------------------------------------------------------------------

const RUN_COLUMNS: &str =
    "id, automation_id, name, status, definition, inputs, nodes, error, created_at, finished_at";

fn row_to_run(r: &rusqlite::Row<'_>) -> rusqlite::Result<AutomationRun> {
    let name: String = r.get(2)?;
    let definition: String = r.get(4)?;
    let inputs: String = r.get(5)?;
    let nodes: String = r.get(6)?;
    Ok(AutomationRun {
        id: r.get(0)?,
        automation_id: r.get(1)?,
        status: RunStatus::parse(&r.get::<_, String>(3)?),
        definition: serde_json::from_str(&definition).unwrap_or(Automation {
            id: None,
            name: name.clone(),
            template: None,
            graph: Graph::default(),
        }),
        name,
        inputs: serde_json::from_str(&inputs).unwrap_or_default(),
        nodes: serde_json::from_str(&nodes).unwrap_or_default(),
        error: r.get(7)?,
        created_at: r.get(8)?,
        finished_at: r.get(9)?,
    })
}

/// Automation runs ("Uruchom" in the editor, MCP `run_pipeline`).
pub struct AutomationRuns<'a> {
    db: &'a Db,
}

impl<'a> AutomationRuns<'a> {
    pub fn new(db: &'a Db) -> Self {
        AutomationRuns { db }
    }

    /// Stores a queued run with every node queued.
    pub fn create(
        &self,
        automation: &Automation,
        inputs: &BTreeMap<String, InputValue>,
    ) -> Result<AutomationRun, DbError> {
        let nodes: BTreeMap<String, NodeRun> = automation
            .graph
            .nodes
            .iter()
            .map(|n| (n.id.clone(), NodeRun::queued()))
            .collect();
        let id = {
            let conn = self.db.conn();
            conn.execute(
                "INSERT INTO automation_runs (automation_id, name, status, definition, inputs, nodes, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    automation.id,
                    automation.name.trim(),
                    RunStatus::Queued.as_str(),
                    serde_json::to_string(automation)?,
                    serde_json::to_string(inputs)?,
                    serde_json::to_string(&nodes)?,
                    now_secs()
                ],
            )?;
            conn.last_insert_rowid()
        };
        self.get(id)?
            .ok_or(DbError::Sql(rusqlite::Error::QueryReturnedNoRows))
    }

    pub fn get(&self, id: i64) -> Result<Option<AutomationRun>, DbError> {
        Ok(self
            .db
            .conn()
            .query_row(
                &format!("SELECT {RUN_COLUMNS} FROM automation_runs WHERE id = ?1"),
                params![id],
                row_to_run,
            )
            .optional()?)
    }

    pub fn list(&self, limit: u32) -> Result<Vec<AutomationRun>, DbError> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM automation_runs ORDER BY id DESC LIMIT ?1"
        ))?;
        let rows = stmt
            .query_map(params![limit.min(500)], row_to_run)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn save_nodes(&self, id: i64, nodes: &BTreeMap<String, NodeRun>) -> Result<(), DbError> {
        self.db.conn().execute(
            "UPDATE automation_runs SET nodes = ?2 WHERE id = ?1",
            params![id, serde_json::to_string(nodes)?],
        )?;
        Ok(())
    }

    pub fn set_status(
        &self,
        id: i64,
        status: RunStatus,
        error: Option<&str>,
    ) -> Result<(), DbError> {
        self.db.conn().execute(
            "UPDATE automation_runs SET status = ?2, error = ?3,
                finished_at = CASE WHEN ?4 THEN ?5 ELSE finished_at END
             WHERE id = ?1",
            params![id, status.as_str(), error, status.is_finished(), now_secs()],
        )?;
        Ok(())
    }

    pub fn delete(&self, id: i64) -> Result<bool, DbError> {
        Ok(self
            .db
            .conn()
            .execute("DELETE FROM automation_runs WHERE id = ?1", params![id])?
            > 0)
    }

    /// Marks runs left unfinished by a previous app run as failed.
    pub fn fail_unfinished(&self, code: &str) -> Result<usize, DbError> {
        Ok(self.db.conn().execute(
            "UPDATE automation_runs SET status = 'failed', error = ?1, finished_at = ?2
             WHERE status NOT IN ('done', 'failed', 'cancelled')",
            params![code, now_secs()],
        )?)
    }
}

#[cfg(test)]
mod tests {
    use lokalsi_core::pipelines::{Pipelines, Port, Runs, templates};

    use super::*;
    use crate::graph::{NodeKind, validate};

    #[test]
    fn migration_converts_saved_pipelines_and_runs_and_runs_once() {
        let db = Db::open_in_memory().unwrap();
        let saved = Pipelines::new(&db).save(&templates("pl")[1]).unwrap();
        let mut other = templates("en")[2].clone();
        other.name = "Mine".into();
        let other = Pipelines::new(&db).save(&other).unwrap();
        let runs = Runs::new(&db);
        let run = runs
            .create(
                &saved,
                &RunInput {
                    file: Some("a.wav".into()),
                    text: None,
                },
            )
            .unwrap();
        let mut steps = run.steps.clone();
        steps[0] = StepRun {
            status: RunStatus::Done,
            job_id: Some(7),
            output: Some(StepOutput {
                port: Port::Subtitles,
                text: "dzień dobry".into(),
                files: vec![],
                gate_passed: None,
            }),
            error: None,
            duration_ms: Some(10),
            skipped: false,
        };
        runs.save_steps(run.id, &steps).unwrap();
        runs.set_status(run.id, RunStatus::Failed, Some("x"))
            .unwrap();

        migrate(&db).unwrap();
        migrate(&db).unwrap(); // a second start changes nothing

        let all = Automations::new(&db).list().unwrap();
        assert_eq!(all.len(), 2);
        let a = Automations::new(&db)
            .get(saved.id.unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(a.name, saved.name);
        assert_eq!(a.template.as_deref(), Some("voiceover"));
        assert!(validate(&a.name, &a.graph).is_empty());
        assert_eq!(a.graph.nodes[0].kind, NodeKind::InputAudio);
        assert_eq!(a.graph.nodes.len(), 4);
        let b = Automations::new(&db)
            .get(other.id.unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(b.name, "Mine");

        let r = AutomationRuns::new(&db).get(run.id).unwrap().unwrap();
        assert_eq!(r.automation_id, saved.id);
        assert_eq!(r.status, RunStatus::Failed);
        assert_eq!(r.error.as_deref(), Some("x"));
        assert_eq!(r.inputs["in"].file, Some(PathBuf::from("a.wav")));
        assert_eq!(r.nodes["s1"].job_id, Some(7));
        assert_eq!(
            r.nodes["s1"].output.as_ref().unwrap().ty,
            SocketType::Subtitles
        );
        assert_eq!(r.nodes["s3"].status, RunStatus::Queued);
        assert_eq!(r.definition.graph.nodes.len(), 4);

        // New rows continue after the copied ids.
        let fresh = Automations::new(&db)
            .save(&Automation {
                id: None,
                ..a.clone()
            })
            .unwrap();
        assert!(fresh.id.unwrap() > other.id.unwrap());
    }

    #[test]
    fn newer_pro_schema_is_refused() {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        db.conn()
            .execute("UPDATE pro_schema SET version = 99", [])
            .unwrap();
        assert!(matches!(
            migrate(&db),
            Err(DbError::TooNew { found: 99, .. })
        ));
    }

    #[test]
    fn storage_and_runs_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        let store = Automations::new(&db);
        let mut a = crate::convert::templates("pl").remove(2);
        let saved = store.save(&a).unwrap();
        assert_eq!(saved.graph, a.graph);
        a = saved.clone();
        a.name = "Mój".into();
        let updated = store.save(&a).unwrap();
        assert_eq!(updated.id, saved.id);
        assert_eq!(store.list().unwrap().len(), 1);

        let runs = AutomationRuns::new(&db);
        let mut inputs = BTreeMap::new();
        inputs.insert(
            "in".to_owned(),
            InputValue {
                text: Some("Las nocą".into()),
                ..InputValue::default()
            },
        );
        let run = runs.create(&updated, &inputs).unwrap();
        assert_eq!(run.nodes.len(), 5);
        assert_eq!(run.status, RunStatus::Queued);
        let mut nodes = run.nodes.clone();
        nodes.get_mut("s1").unwrap().status = RunStatus::Running;
        runs.save_nodes(run.id, &nodes).unwrap();
        runs.set_status(run.id, RunStatus::Running, None).unwrap();
        assert_eq!(runs.fail_unfinished("interrupted").unwrap(), 1);
        let back = runs.get(run.id).unwrap().unwrap();
        assert_eq!(back.status, RunStatus::Failed);
        assert!(back.finished_at.is_some());
        assert_eq!(back.nodes["s1"].status, RunStatus::Running);
        assert_eq!(back.inputs["in"].text.as_deref(), Some("Las nocą"));
        assert_eq!(runs.list(10).unwrap().len(), 1);
        assert!(runs.delete(run.id).unwrap());
        assert!(store.delete(updated.id.unwrap()).unwrap());
        assert!(store.list().unwrap().is_empty());
    }
}
