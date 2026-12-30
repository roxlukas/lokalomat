//! whisper.cpp adapter: `whisper-cli` arguments, progress and JSON result
//! parsing (ADR 0015). The process runs in a job folder with ASCII file names
//! because `whisper-cli` reads arguments in the system code page on Windows.

use std::path::Path;

use lokalsi_core::transcript::Segment;

/// Input and output names inside the job folder.
pub const INPUT_WAV: &str = "input.wav";
pub const OUTPUT_BASE: &str = "result";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhisperParams {
    /// ISO 639-1 code or `auto`.
    pub language: String,
    pub threads: usize,
    pub translate: bool,
}

pub fn args(model: &Path, params: &WhisperParams) -> Vec<String> {
    let mut args = vec![
        "-m".into(),
        model.to_string_lossy().into_owned(),
        "-f".into(),
        INPUT_WAV.into(),
        "-of".into(),
        OUTPUT_BASE.into(),
        "-oj".into(),
        "-pp".into(),
        "-l".into(),
        sanitize_language(&params.language),
        "-t".into(),
        params.threads.clamp(1, 32).to_string(),
    ];
    if params.translate {
        args.push("-tr".into());
    }
    args
}

/// Only short alphabetic codes reach the command line.
fn sanitize_language(lang: &str) -> String {
    let l = lang.trim().to_ascii_lowercase();
    if l == "auto" || (2..=3).contains(&l.len()) && l.chars().all(|c| c.is_ascii_lowercase()) {
        l
    } else {
        "auto".into()
    }
}

/// `whisper_print_progress_callback: progress =  45%` → 0.45.
pub fn parse_progress(line: &str) -> Option<f64> {
    let rest = line.split("progress =").nth(1)?;
    let pct: f64 = rest.trim().trim_end_matches('%').trim().parse().ok()?;
    Some((pct / 100.0).clamp(0.0, 1.0))
}

/// Lines with transcript text (`[00:00:00.000 --> 00:00:02.000]  text`) are
/// kept out of the engine log.
pub fn is_content_line(line: &str) -> bool {
    line.trim_start().starts_with('[') && line.contains("-->")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhisperResult {
    pub language: Option<String>,
    pub segments: Vec<Segment>,
}

/// Parses `result.json` written by `-oj`.
pub fn parse_json(bytes: &[u8]) -> Result<WhisperResult, String> {
    let text = String::from_utf8_lossy(bytes);
    let doc: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let language = doc
        .pointer("/result/language")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let segments = doc
        .get("transcription")
        .and_then(|t| t.as_array())
        .ok_or("no transcription in the result")?
        .iter()
        .filter_map(|s| {
            Some(Segment {
                start_ms: s.pointer("/offsets/from")?.as_u64()?,
                end_ms: s.pointer("/offsets/to")?.as_u64()?,
                text: s.get("text")?.as_str()?.trim().to_owned(),
            })
        })
        .collect();
    Ok(WhisperResult { language, segments })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_arguments() {
        let p = WhisperParams {
            language: "PL".into(),
            threads: 8,
            translate: false,
        };
        let a = args(Path::new("/m/ggml-large-v3-turbo-q5_0.bin"), &p);
        assert!(a.windows(2).any(|w| w == ["-l", "pl"]));
        assert!(a.windows(2).any(|w| w == ["-f", INPUT_WAV]));
        assert!(a.contains(&"-oj".to_owned()) && !a.contains(&"-tr".to_owned()));
        let bad = WhisperParams {
            language: "pl; rm -rf".into(),
            ..p
        };
        assert!(
            args(Path::new("m"), &bad)
                .windows(2)
                .any(|w| w == ["-l", "auto"])
        );
    }

    #[test]
    fn progress_and_content_lines() {
        assert_eq!(
            parse_progress("whisper_print_progress_callback: progress =  45%"),
            Some(0.45)
        );
        assert_eq!(parse_progress("loading model"), None);
        assert!(is_content_line(
            "[00:00:00.000 --> 00:00:02.000]   Dzień dobry"
        ));
        assert!(!is_content_line("whisper_init_from_file: loading model"));
    }

    #[test]
    fn parses_cli_json() {
        let json = r#"{
          "result": {"language": "pl"},
          "transcription": [
            {"timestamps": {"from": "00:00:00,000", "to": "00:00:02,500"}, "offsets": {"from": 0, "to": 2500}, "text": " Dzień dobry."},
            {"timestamps": {"from": "00:00:02,500", "to": "00:00:04,000"}, "offsets": {"from": 2500, "to": 4000}, "text": " Witamy."}
          ]
        }"#;
        let r = parse_json(json.as_bytes()).unwrap();
        assert_eq!(r.language.as_deref(), Some("pl"));
        assert_eq!(r.segments.len(), 2);
        assert_eq!(r.segments[0].text, "Dzień dobry.");
        assert_eq!(r.segments[1].start_ms, 2500);
        assert!(parse_json(b"{}").is_err());
    }
}
