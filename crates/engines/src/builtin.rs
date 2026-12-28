//! Built-in tools of the chat on the computer (ADR 0051): `artifact_create`,
//! `artifact_edit`, `web_fetch` and `image_create` (ADR 0071), with the same names,
//! descriptions and rules as on the phone (`ui/src/mobile/tools.ts`, ADR 0049/0050). The chat's tool loop runs them
//! itself; they never ask for consent. Arguments and documents never reach the log.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::tools::ToolDef;

pub const ARTIFACT_CREATE: &str = "artifact_create";
pub const ARTIFACT_EDIT: &str = "artifact_edit";
pub const WEB_FETCH: &str = "web_fetch";
pub const IMAGE_CREATE: &str = "image_create";

/// Picture shapes the image mode knows; anything else becomes the first one.
pub const ASPECTS: &[&str] = &["1:1", "3:4", "4:3", "16:9", "9:16"];

/// Name of the "server" the built-in tools show under in the tool cards.
pub const SERVER_NAME: &str = "Lubito";

const MAX_TITLE: usize = 120;
const MAX_CONTENT: usize = 200_000;
/// The most of one document the model reads before an edit.
pub const MAX_FOCUS_CHARS: usize = 12_000;

/// Which built-in tools one answer gets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltinTools {
    /// `artifact_create` and `artifact_edit`.
    #[serde(default)]
    pub artifacts: bool,
    /// `web_fetch`: only while the globe button is on.
    #[serde(default)]
    pub web: bool,
    /// `image_create` (ADR 0071): only while the picture button is on and an
    /// [`crate::images::ImageMaker`] is ready.
    #[serde(default)]
    pub image: bool,
    /// The document the user opened last: the model gets its text for edits.
    #[serde(default)]
    pub focus: Option<i64>,
}

pub fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        ARTIFACT_CREATE | ARTIFACT_EDIT | WEB_FETCH | IMAGE_CREATE
    )
}

/// The tool descriptions the model gets (the phone's `SPECS` in `tools.ts`).
pub fn defs(tools: &BuiltinTools) -> Vec<ToolDef> {
    let def =
        |name: &str, description: &str, parameters: serde_json::Value, remote: bool| ToolDef {
            function_name: name.to_owned(),
            server_id: 0,
            server_name: SERVER_NAME.to_owned(),
            tool: name.to_owned(),
            description: description.to_owned(),
            parameters,
            ask: false,
            remote,
        };
    let mut out = Vec::new();
    if tools.artifacts {
        out.push(def(
            ARTIFACT_CREATE,
            "Create a document the user can open, read and download: an HTML page or a Markdown document. \
             Use it when the user asks for a page, document, report, letter, note, table or code file longer than a few lines. \
             Do not paste the content in the answer. With the title of an existing document it makes a new version of it.",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short title of the document" },
                    "type": { "type": "string", "enum": ["html", "md"], "description": "\"html\" for a complete HTML page, \"md\" for Markdown" },
                    "content": { "type": "string", "description": "The whole document" }
                },
                "required": ["title", "type", "content"]
            }),
            false,
        ));
        out.push(def(
            ARTIFACT_EDIT,
            "Change a document made earlier in this chat: replace one piece of its text with new text. \
             Copy old_text exactly from the current text of the document. Use it for small changes; \
             to rewrite most of the document call artifact_create with the same title.",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "id": { "type": "integer", "description": "Number of the document, e.g. 1 for [MD #1: …]" },
                    "old_text": { "type": "string", "description": "The exact text to replace; long enough to occur once" },
                    "new_text": { "type": "string", "description": "The text to put in its place; empty to delete" }
                },
                "required": ["id", "old_text", "new_text"]
            }),
            false,
        ));
    }
    if tools.web {
        out.push(def(
            WEB_FETCH,
            "Read a web page. Give its full address (https://…). Returns the text of the page as Markdown, \
             cut to fit. Use it when the user gives a link or asks about something on a website.",
            serde_json::json!({
                "type": "object",
                "properties": { "url": { "type": "string", "description": "Full address of the page" } },
                "required": ["url"]
            }),
            true,
        ));
    }
    if tools.image {
        out.push(def(
            IMAGE_CREATE,
            "Make a picture with the image model. Use it when the user asks for a picture, drawing, photo, logo or illustration. \
             Describe the whole picture in the prompt, in English: subject, style, light, colours. One picture per call. \
             To change a picture call it again with the whole new description.",
            serde_json::json!({
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "What the picture shows, in English" },
                    "aspect": { "type": "string", "enum": ASPECTS, "description": "Shape of the picture, width:height; 1:1 when it does not matter" }
                },
                "required": ["prompt"]
            }),
            false,
        ));
    }
    out
}

/// The `prompt` and `aspect` of an `image_create` call, or why it cannot run.
pub fn image_args(args: &serde_json::Value) -> Result<(String, &'static str), String> {
    let prompt = args["prompt"].as_str().unwrap_or("").trim().to_owned();
    if prompt.is_empty() {
        return Err(error("prompt is empty"));
    }
    let wanted = args["aspect"].as_str().unwrap_or("").trim();
    let aspect = ASPECTS
        .iter()
        .find(|a| **a == wanted)
        .copied()
        .unwrap_or(ASPECTS[0]);
    Ok((prompt, aspect))
}

/// What the model reads after its picture was made.
pub fn image_result() -> String {
    serde_json::json!({
        "status": "created",
        "note": "The user sees the picture in your answer. Do not link to it and do not repeat the prompt."
    })
    .to_string()
}

/// `[IMG: a red fox]`: how the model sees the pictures an earlier answer made, from its
/// stored tool calls. The picture itself is not sent back to the model.
pub fn image_labels(tool_calls: &serde_json::Value) -> Vec<String> {
    tool_calls
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["function_name"] == IMAGE_CREATE && c["status"] == "done")
        .filter_map(|c| {
            let args: serde_json::Value = serde_json::from_str(c["arguments"].as_str()?).ok()?;
            image_args(&args).ok().map(|(p, _)| format!("[IMG: {p}]"))
        })
        .collect()
}

/// One version of a document (the phone's `Artifact`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub id: i64,
    pub version: i64,
    pub title: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub content: String,
}

/// The marker put into an answer where its document number `index` goes.
pub fn marker(index: usize) -> String {
    format!("\n\n⟦artifact:{index}⟧\n\n")
}

/// `[MD #1 v2: Plan]`: how the model sees a document in the chat.
pub fn label(a: &Artifact) -> String {
    let version = if a.version > 1 {
        format!(" v{}", a.version)
    } else {
        String::new()
    };
    format!(
        "[{} #{}{}: {}]",
        a.kind.to_uppercase(),
        a.id,
        version,
        a.title
    )
}

/// An answer as the model gets it later: each marker becomes the document's label.
pub fn plain_text(content: &str, artifacts: &[Artifact]) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(at) = rest.find("⟦artifact:") {
        out.push_str(&rest[..at]);
        let after = &rest[at + "⟦artifact:".len()..];
        let Some(end) = after.find('⟧') else {
            out.push_str(&rest[at..]);
            rest = "";
            break;
        };
        if let Some(a) = after[..end]
            .parse::<usize>()
            .ok()
            .and_then(|i| artifacts.get(i))
        {
            out.push_str(&label(a));
        }
        rest = &after[end + '⟧'.len_utf8()..];
    }
    out.push_str(rest);
    let mut text = out.trim().to_owned();
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text
}

/// The documents an answer stored (`messages.artifacts`); anything else is dropped.
pub fn parse_artifacts(value: &serde_json::Value) -> Vec<Artifact> {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

/// The documents of one chat while an answer is written: the earlier answers' and the
/// ones this answer makes.
#[derive(Debug, Default)]
pub struct ArtifactState {
    earlier: Vec<Artifact>,
    /// Made by this answer, in order; markers point into this list.
    pub made: Vec<Artifact>,
}

impl ArtifactState {
    pub fn new(earlier: Vec<Artifact>) -> Self {
        Self {
            earlier,
            made: Vec::new(),
        }
    }

    /// The newest version of each document, by id.
    pub fn latest(&self) -> BTreeMap<i64, &Artifact> {
        let mut map: BTreeMap<i64, &Artifact> = BTreeMap::new();
        for a in self.earlier.iter().chain(&self.made) {
            if map.get(&a.id).is_none_or(|old| a.version >= old.version) {
                map.insert(a.id, a);
            }
        }
        map
    }

    fn next_id(&self) -> i64 {
        self.earlier
            .iter()
            .chain(&self.made)
            .map(|a| a.id)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// For the system prompt: the text of the document in focus, else the newest.
    pub fn focus_note(&self, focus: Option<i64>) -> String {
        let latest = self.latest();
        let Some(a) = focus
            .and_then(|f| latest.get(&f).copied())
            .or_else(|| latest.values().last().copied())
        else {
            return String::new();
        };
        let mut labels = vec![label(a)];
        labels.extend(latest.values().filter(|x| x.id != a.id).map(|x| label(x)));
        let cut = a.content.chars().count() > MAX_FOCUS_CHARS;
        let text: String = a.content.chars().take(MAX_FOCUS_CHARS).collect();
        format!(
            "Documents in this chat: {}.\nThe current text of document #{} \"{}\" ({}, version {}){}:\n<<<\n{}\n>>>",
            labels.join(", "),
            a.id,
            a.title,
            a.kind,
            a.version,
            if cut { ", cut short" } else { "" },
            text
        )
    }

    /// `artifact_create`: the result for the model and the new snapshot.
    pub fn create(&mut self, args: &serde_json::Value) -> (String, Option<usize>) {
        let title: String = args["title"]
            .as_str()
            .unwrap_or("")
            .trim()
            .chars()
            .take(MAX_TITLE)
            .collect();
        let content = args["content"].as_str().unwrap_or("").to_owned();
        let kind = document_type(&args["type"], &content);
        if title.is_empty() {
            return (error("title is empty"), None);
        }
        if content.trim().is_empty() {
            return (error("content is empty"), None);
        }
        if content.chars().count() > MAX_CONTENT {
            return (
                error(&format!("content is longer than {MAX_CONTENT} characters")),
                None,
            );
        }
        // The same title and type again: a new version of that document.
        let same = self
            .latest()
            .values()
            .find(|a| a.kind == kind && a.title.to_lowercase() == title.to_lowercase())
            .map(|a| (a.id, a.version));
        let (id, version, status) = match same {
            Some((id, v)) => (id, v + 1, "new version"),
            None => (self.next_id(), 1, "created"),
        };
        self.made.push(Artifact {
            id,
            version,
            title,
            kind: kind.to_owned(),
            content,
        });
        let result = serde_json::json!({
            "status": status, "id": id, "version": version,
            "note": "The user sees the document as a card in your answer. Do not repeat its content."
        });
        (result.to_string(), Some(self.made.len() - 1))
    }

    /// `artifact_edit`: replaces one piece of the newest version.
    pub fn edit(&mut self, args: &serde_json::Value) -> (String, Option<usize>) {
        let latest = self.latest();
        let reference = if args["id"].is_null() {
            &args["title"]
        } else {
            &args["id"]
        };
        let Some(target) = find(&latest, reference).cloned() else {
            let list: Vec<String> = latest
                .values()
                .map(|a| format!("#{} {}", a.id, a.title))
                .collect();
            let message = if list.is_empty() {
                "there are no documents in this chat yet".to_owned()
            } else {
                format!("no such document; there are: {}", list.join(", "))
            };
            return (error(&message), None);
        };
        let old = args["old_text"].as_str().unwrap_or("");
        let new = args["new_text"].as_str().unwrap_or("");
        let content = match replace_once(&target.content, old, new) {
            Ok(c) => c,
            Err(e) => return (error(&e), None),
        };
        if content.chars().count() > MAX_CONTENT {
            return (
                error(&format!(
                    "the document would be longer than {MAX_CONTENT} characters"
                )),
                None,
            );
        }
        let version = target.version + 1;
        self.made.push(Artifact {
            content,
            version,
            ..target.clone()
        });
        let result = serde_json::json!({
            "status": "edited", "id": target.id, "version": version,
            "note": "The user sees the new version as a card in your answer."
        });
        (result.to_string(), Some(self.made.len() - 1))
    }
}

fn find<'a>(
    latest: &BTreeMap<i64, &'a Artifact>,
    reference: &serde_json::Value,
) -> Option<&'a Artifact> {
    let text = match reference {
        serde_json::Value::String(s) => s.trim().to_owned(),
        serde_json::Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    if let Ok(n) = text.trim_start_matches('#').parse::<i64>()
        && let Some(a) = latest.get(&n)
    {
        return Some(a);
    }
    let by_title: Vec<&&Artifact> = latest
        .values()
        .filter(|a| a.title.to_lowercase() == text.to_lowercase())
        .collect();
    if by_title.len() == 1 {
        return by_title.first().map(|a| **a);
    }
    if latest.len() == 1 {
        return latest.values().next().copied();
    }
    None
}

pub(crate) fn error(message: &str) -> String {
    serde_json::json!({ "error": message }).to_string()
}

/// "html" or "md": small models write the type in many ways; anything unclear is decided
/// by the content (a page starts with a tag).
pub fn document_type(value: &serde_json::Value, content: &str) -> &'static str {
    let kind = value.as_str().unwrap_or("").to_lowercase();
    if kind.contains("htm") {
        return "html";
    }
    if kind
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == "md")
        || kind.contains("markdown")
    {
        return "md";
    }
    let start = content.trim_start().to_lowercase();
    const PAGE: &[&str] = &[
        "<!doctype",
        "<html",
        "<head",
        "<body",
        "<div",
        "<section",
        "<main",
        "<h1",
        "<h2",
        "<h3",
        "<p>",
        "<p ",
        "<table",
        "<ul",
        "<ol",
    ];
    if PAGE.iter().any(|p| start.starts_with(p)) {
        "html"
    } else {
        "md"
    }
}

/// Replaces `old` with `new` once: an exact match, else runs of white space match any
/// white space (small models drop spaces and line breaks). Several matches are an error.
pub fn replace_once(content: &str, old: &str, new: &str) -> Result<String, String> {
    if old.is_empty() {
        return Err("old_text is empty".into());
    }
    let exact = content.matches(old).count();
    if exact == 1 {
        return Ok(content.replacen(old, new, 1));
    }
    if exact > 1 {
        return Err(format!(
            "old_text occurs {exact} times; give a longer, unique part of the text"
        ));
    }
    let words: Vec<&str> = old.split_whitespace().collect();
    if words.is_empty() {
        return Err("old_text is empty".into());
    }
    let found = loose_matches(content, &words);
    match found.as_slice() {
        [(start, end)] => Ok(format!("{}{}{}", &content[..*start], new, &content[*end..])),
        [] => Err("old_text is not in the document; copy it exactly from the document".into()),
        many => Err(format!(
            "old_text occurs {} times; give a longer, unique part of the text",
            many.len()
        )),
    }
}

/// Byte ranges where `words` occur with any white space between them.
fn loose_matches(content: &str, words: &[&str]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let first = words[0];
    let mut from = 0;
    while let Some(rel) = content[from..].find(first) {
        let start = from + rel;
        let mut at = start + first.len();
        let mut ok = true;
        for w in &words[1..] {
            let rest = &content[at..];
            let trimmed = rest.trim_start();
            let gap = rest.len() - trimmed.len();
            if gap == 0 || !trimmed.starts_with(w) {
                ok = false;
                break;
            }
            at += gap + w.len();
        }
        if ok {
            out.push((start, at));
        }
        from = start + first.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Artifact {
        Artifact {
            id: 1,
            version: 1,
            title: "Plan".into(),
            kind: "md".into(),
            content: "# Plan\n\n- kawa\n- praca".into(),
        }
    }

    #[test]
    fn creates_numbered_documents_and_new_versions() {
        let mut s = ArtifactState::new(vec![plan()]);
        let (r, i) =
            s.create(&serde_json::json!({ "title": "Lista", "type": "markdown", "content": "a" }));
        assert!(r.contains("\"id\":2"), "{r}");
        assert_eq!(i, Some(0));
        let (r, _) =
            s.create(&serde_json::json!({ "title": "plan", "type": "md", "content": "nowy" }));
        assert!(
            r.contains("new version") && r.contains("\"version\":2"),
            "{r}"
        );
        let (r, i) = s.create(&serde_json::json!({ "title": "X", "type": "md", "content": " " }));
        assert!(r.contains("error") && i.is_none());
    }

    #[test]
    fn edits_the_newest_version() {
        let mut s = ArtifactState::new(vec![plan()]);
        let (r, _) = s.edit(
            &serde_json::json!({ "id": "#1", "old_text": "- kawa", "new_text": "- herbata" }),
        );
        assert!(r.contains("edited"), "{r}");
        s.edit(&serde_json::json!({ "id": 1, "old_text": "praca", "new_text": "sen" }));
        let last = s.made.last().unwrap();
        assert_eq!(last.version, 3);
        assert_eq!(last.content, "# Plan\n\n- herbata\n- sen");
        let (r, _) = s.edit(&serde_json::json!({ "id": 1, "old_text": "nie ma", "new_text": "x" }));
        assert!(r.contains("not in the document"));
        let (r, _) = ArtifactState::default()
            .edit(&serde_json::json!({ "id": 7, "old_text": "a", "new_text": "b" }));
        assert!(r.contains("no documents"));
    }

    #[test]
    fn replaces_with_loose_white_space() {
        assert_eq!(replace_once("a b c", "b", "x").unwrap(), "a x c");
        assert_eq!(
            replace_once("jeden\n  dwa trzy", "jeden dwa", "X").unwrap(),
            "X trzy"
        );
        assert!(replace_once("a a", "a", "x").is_err());
        assert_eq!(replace_once("cena $5", "$5", "$6").unwrap(), "cena $6");
    }

    #[test]
    fn reads_the_type_the_way_small_models_write_it() {
        let t = |v: &str, c: &str| document_type(&serde_json::json!(v), c);
        assert_eq!(t("markdown", "x"), "md");
        assert_eq!(t("Markdown document", "x"), "md");
        assert_eq!(t("text/html", "x"), "html");
        assert_eq!(t("list", "<!DOCTYPE html><html></html>"), "html");
        assert_eq!(t("list", "# Lista"), "md");
    }

    #[test]
    fn markers_become_labels_for_the_model() {
        let a = Artifact {
            version: 2,
            ..plan()
        };
        assert_eq!(
            plain_text(&format!("Oto.{}Gotowe.", marker(0)), &[a]),
            "Oto.\n\n[MD #1 v2: Plan]\n\nGotowe."
        );
        assert_eq!(plain_text(&format!("x{}", marker(3)), &[]), "x");
    }

    #[test]
    fn the_focus_note_has_the_text_to_edit() {
        let mut s = ArtifactState::new(vec![plan()]);
        s.create(&serde_json::json!({ "title": "Inny", "type": "md", "content": "abc" }));
        assert!(s.focus_note(None).contains("document #2 \"Inny\""));
        assert!(s.focus_note(Some(1)).contains("- kawa"));
        assert_eq!(ArtifactState::default().focus_note(None), "");
    }

    #[test]
    fn web_only_with_the_globe() {
        let names = |b: BuiltinTools| {
            defs(&b)
                .into_iter()
                .map(|d| d.function_name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(BuiltinTools {
                artifacts: true,
                ..Default::default()
            }),
            [ARTIFACT_CREATE, ARTIFACT_EDIT]
        );
        assert_eq!(
            names(BuiltinTools {
                web: true,
                ..Default::default()
            }),
            [WEB_FETCH]
        );
        assert_eq!(
            names(BuiltinTools {
                image: true,
                ..Default::default()
            }),
            [IMAGE_CREATE]
        );
        assert!(is_builtin(IMAGE_CREATE));
    }

    #[test]
    fn image_arguments_are_checked() {
        let ok = image_args(&serde_json::json!({ "prompt": " a fox ", "aspect": "16:9" }));
        assert_eq!(ok.unwrap(), ("a fox".to_owned(), "16:9"));
        let odd = image_args(&serde_json::json!({ "prompt": "a fox", "aspect": "wide" }));
        assert_eq!(odd.unwrap().1, "1:1");
        assert!(image_args(&serde_json::Value::Null).is_err());
    }

    #[test]
    fn earlier_pictures_are_labels_with_their_prompt() {
        let call = |status: &str| serde_json::json!({ "function_name": IMAGE_CREATE, "status": status, "arguments": "{\"prompt\":\"a fox\"}" });
        let calls = serde_json::json!([
            call("done"),
            call("error"),
            { "function_name": WEB_FETCH, "status": "done", "arguments": "{}" }
        ]);
        assert_eq!(image_labels(&calls), ["[IMG: a fox]"]);
        assert!(image_labels(&serde_json::Value::Null).is_empty());
    }
}
