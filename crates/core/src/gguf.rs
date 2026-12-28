//! Minimal GGUF metadata reader: the number of transformer blocks
//! (`<arch>.block_count`) for the GPU offload slider (ADR 0036) and the
//! trained context window (`<arch>.context_length`) for the "Max" context
//! choice (ADR 0042), the vocabulary that a draft model must share
//! (ADR 0044) and the KV cache size per token for the automatic context
//! window (ADR 0063).
//!
//! Reads the header and key/value pairs only, never the tensors; values that
//! are not needed are skipped. Supports GGUF v2 and v3 (64-bit counts).

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Longest key or string value we accept (guards against corrupt files).
const MAX_STRING: u64 = 16 * 1024 * 1024;
/// Most key/value pairs we accept.
const MAX_KV: u64 = 1_000_000;

/// Headers run to several MB (the vocabulary): fewer, larger reads.
const HEADER_BUFFER: usize = 256 * 1024;

const T_U8: u32 = 0;
const T_I8: u32 = 1;
const T_U16: u32 = 2;
const T_I16: u32 = 3;
const T_U32: u32 = 4;
const T_I32: u32 = 5;
const T_F32: u32 = 6;
const T_BOOL: u32 = 7;
const T_STRING: u32 = 8;
const T_ARRAY: u32 = 9;
const T_U64: u32 = 10;
const T_I64: u32 = 11;
const T_F64: u32 = 12;

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_owned())
}

fn u32_le(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn u64_le(r: &mut impl Read) -> io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn string(r: &mut impl Read) -> io::Result<String> {
    let len = u64_le(r)?;
    if len > MAX_STRING {
        return Err(bad("string too long"));
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn fixed_size(t: u32) -> Option<i64> {
    match t {
        T_U8 | T_I8 | T_BOOL => Some(1),
        T_U16 | T_I16 => Some(2),
        T_U32 | T_I32 | T_F32 => Some(4),
        T_U64 | T_I64 | T_F64 => Some(8),
        _ => None,
    }
}

fn skip<R: Read + Seek>(r: &mut BufReader<R>, t: u32) -> io::Result<()> {
    if let Some(n) = fixed_size(t) {
        return r.seek_relative(n);
    }
    match t {
        T_STRING => {
            let len = u64_le(r)?;
            if len > MAX_STRING {
                return Err(bad("string too long"));
            }
            r.seek_relative(len as i64)
        }
        T_ARRAY => {
            let inner = u32_le(r)?;
            let count = u64_le(r)?;
            if let Some(n) = fixed_size(inner) {
                let bytes = count
                    .checked_mul(n as u64)
                    .ok_or_else(|| bad("array too long"))?;
                return r.seek_relative(i64::try_from(bytes).map_err(|_| bad("array too long"))?);
            }
            for _ in 0..count {
                skip(r, inner)?;
            }
            Ok(())
        }
        _ => Err(bad("unknown value type")),
    }
}

/// Unsigned integer value of type `t`, other types are skipped (`None`).
fn integer<R: Read + Seek>(r: &mut BufReader<R>, t: u32) -> io::Result<Option<u64>> {
    match t {
        T_U32 | T_I32 => Ok(Some(u64::from(u32_le(r)?))),
        T_U64 | T_I64 => Ok(Some(u64_le(r)?)),
        _ => skip(r, t).map(|()| None),
    }
}

/// Number of transformer blocks of the model in `path`, `None` when the file
/// does not say (or is GGUF v1). Errors only for unreadable or corrupt files.
pub fn block_count(path: &Path) -> io::Result<Option<u32>> {
    arch_value(path, ".block_count")
}

/// Context window the model in `path` was trained for, `None` when the file
/// does not say (or is GGUF v1). Errors only for unreadable or corrupt files.
pub fn context_length(path: &Path) -> io::Result<Option<u32>> {
    arch_value(path, ".context_length")
}

/// Vocabulary of the model in `path`: tokenizer type (`tokenizer.ggml.model`)
/// and number of tokens. A draft model for speculative decoding must have the
/// same one as the main model (ADR 0044). `None` when the file does not say.
pub fn tokenizer_signature(path: &Path) -> io::Result<Option<(String, u64)>> {
    let Some((mut r, kv_count)) = open_kv(path)? else {
        return Ok(None);
    };
    let mut model: Option<String> = None;
    let mut tokens: Option<u64> = None;
    for _ in 0..kv_count {
        let key = string(&mut r)?;
        let t = u32_le(&mut r)?;
        match (key.as_str(), t) {
            ("tokenizer.ggml.model", T_STRING) => model = Some(string(&mut r)?),
            ("tokenizer.ggml.tokens", T_ARRAY) => {
                let inner = u32_le(&mut r)?;
                let count = u64_le(&mut r)?;
                tokens = Some(count);
                if let Some(n) = fixed_size(inner) {
                    let bytes = count
                        .checked_mul(n as u64)
                        .ok_or_else(|| bad("array too long"))?;
                    r.seek_relative(i64::try_from(bytes).map_err(|_| bad("array too long"))?)?;
                } else {
                    for _ in 0..count {
                        skip(&mut r, inner)?;
                    }
                }
            }
            _ => skip(&mut r, t)?,
        }
        if let (Some(m), Some(n)) = (&model, tokens) {
            return Ok(Some((m.clone(), n)));
        }
    }
    Ok(None)
}

/// Architecture keys (`<arch>.<key>`) that size the KV cache.
const KV_KEYS: &[&str] = &[
    "block_count",
    "embedding_length",
    "attention.head_count",
    "attention.head_count_kv",
    "attention.key_length",
    "attention.value_length",
    "attention.recurrent_layers",
    "full_attention_interval",
    "attention.sliding_window",
    "attention.sliding_window_pattern",
    "attention.kv_lora_rank",
];
/// Longest per-layer array we read.
const MAX_LAYERS: u64 = 4096;

/// An integer (or bool) value: one number or one per layer.
#[derive(Debug, Clone, PartialEq)]
enum Num {
    One(u64),
    PerLayer(Vec<u64>),
}

impl Num {
    fn one(&self) -> Option<u64> {
        match self {
            Num::One(n) => Some(*n),
            Num::PerLayer(_) => None,
        }
    }
}

fn scalar<R: Read>(r: &mut R, t: u32) -> io::Result<Option<u64>> {
    Ok(match t {
        T_U8 | T_I8 | T_BOOL => {
            let mut b = [0u8; 1];
            r.read_exact(&mut b)?;
            Some(u64::from(b[0]))
        }
        T_U16 | T_I16 => {
            let mut b = [0u8; 2];
            r.read_exact(&mut b)?;
            Some(u64::from(u16::from_le_bytes(b)))
        }
        T_U32 | T_I32 => Some(u64::from(u32_le(r)?)),
        T_U64 | T_I64 => Some(u64_le(r)?),
        _ => None,
    })
}

fn is_integer(t: u32) -> bool {
    matches!(
        t,
        T_U8 | T_I8 | T_BOOL | T_U16 | T_I16 | T_U32 | T_I32 | T_U64 | T_I64
    )
}

/// An integer value or an array of integers of type `t`; other types are skipped.
fn number<R: Read + Seek>(r: &mut BufReader<R>, t: u32) -> io::Result<Option<Num>> {
    if is_integer(t) {
        return Ok(scalar(r, t)?.map(Num::One));
    }
    if t == T_ARRAY {
        let inner = u32_le(r)?;
        let count = u64_le(r)?;
        if is_integer(inner) && count <= MAX_LAYERS {
            let mut all = Vec::with_capacity(count as usize);
            for _ in 0..count {
                all.push(scalar(r, inner)?.unwrap_or(0));
            }
            return Ok(Some(Num::PerLayer(all)));
        }
        // Not a per-layer array: skip what is left of it.
        if let Some(n) = fixed_size(inner) {
            let bytes = count
                .checked_mul(n as u64)
                .ok_or_else(|| bad("array too long"))?;
            r.seek_relative(i64::try_from(bytes).map_err(|_| bad("array too long"))?)?;
        } else {
            for _ in 0..count {
                skip(r, inner)?;
            }
        }
        return Ok(None);
    }
    skip(r, t).map(|()| None)
}

/// Bytes of f16 KV cache one token of context takes in the model in `path`,
/// read from its attention layout: layers with attention × KV heads × (key +
/// value length) × 2. Hybrid models (Qwen 3.5/4: recurrent layers between
/// attention layers) keep a cache only in their attention layers, so their
/// cache is many times smaller than a guess from the file size.
///
/// `None` when the file does not say enough, or uses a layout this does not
/// model (latent attention, sliding windows without a known pattern): the
/// caller then falls back to its estimate.
pub fn kv_bytes_per_token(path: &Path) -> io::Result<Option<u64>> {
    let Some((mut r, kv_count)) = open_kv(path)? else {
        return Ok(None);
    };
    let mut arch: Option<String> = None;
    let mut values: HashMap<(String, &'static str), Num> = HashMap::new();
    for _ in 0..kv_count {
        let key = string(&mut r)?;
        let t = u32_le(&mut r)?;
        if key == "general.architecture" && t == T_STRING {
            arch = Some(string(&mut r)?);
            continue;
        }
        let known = key
            .split_once('.')
            .and_then(|(prefix, rest)| KV_KEYS.iter().find(|k| **k == rest).map(|k| (prefix, *k)));
        match known {
            Some((prefix, k)) => {
                if let Some(v) = number(&mut r, t)? {
                    values.insert((prefix.to_owned(), k), v);
                }
            }
            None => skip(&mut r, t)?,
        }
    }
    let Some(arch) = arch else {
        return Ok(None);
    };
    let mine: HashMap<&'static str, Num> = values
        .into_iter()
        .filter(|((prefix, _), _)| *prefix == arch)
        .map(|((_, k), v)| (k, v))
        .collect();
    Ok(kv_layout_bytes(&mine))
}

fn kv_layout_bytes(values: &HashMap<&'static str, Num>) -> Option<u64> {
    let get = |k: &str| values.get(k);
    if get("attention.kv_lora_rank").is_some() {
        return None; // latent attention (DeepSeek): another cache layout
    }
    let layers = get("block_count")?.one()?;
    if layers == 0 || layers > MAX_LAYERS {
        return None;
    }
    // KV heads of each layer; 0 = a layer without attention.
    let mut heads: Vec<u64> = match get("attention.head_count_kv") {
        Some(Num::One(n)) => vec![*n; layers as usize],
        Some(Num::PerLayer(v)) if v.len() as u64 == layers => v.clone(),
        Some(Num::PerLayer(_)) => return None,
        // Without the key every head has its own keys and values.
        None => vec![get("attention.head_count")?.one()?; layers as usize],
    };
    if let Some(Num::PerLayer(recurrent)) = get("attention.recurrent_layers") {
        if recurrent.len() != heads.len() {
            return None;
        }
        for (h, rec) in heads.iter_mut().zip(recurrent) {
            if *rec != 0 {
                *h = 0;
            }
        }
    } else if let Some(n) = get("full_attention_interval")
        .and_then(Num::one)
        .filter(|&n| n > 1)
    {
        // Every n-th layer has attention (Qwen 3.5), the others are recurrent.
        for (i, h) in heads.iter_mut().enumerate() {
            if !(i as u64 + 1).is_multiple_of(n) {
                *h = 0;
            }
        }
    }
    if get("attention.sliding_window").is_some() {
        // Layers with a sliding window keep only the window: count the others.
        match get("attention.sliding_window_pattern") {
            Some(Num::PerLayer(swa)) if swa.len() == heads.len() => {
                for (h, s) in heads.iter_mut().zip(swa) {
                    if *s != 0 {
                        *h = 0;
                    }
                }
            }
            Some(Num::One(n)) if *n > 1 => {
                for (i, h) in heads.iter_mut().enumerate() {
                    if !(i as u64 + 1).is_multiple_of(*n) {
                        *h = 0;
                    }
                }
            }
            _ => return None,
        }
    }
    let head_dim = match (get("embedding_length"), get("attention.head_count")) {
        (Some(Num::One(e)), Some(Num::One(h))) if *h > 0 => Some(e / h),
        _ => None,
    };
    let key = get("attention.key_length")
        .and_then(Num::one)
        .or(head_dim)?;
    let value = get("attention.value_length")
        .and_then(Num::one)
        .unwrap_or(key);
    let total_heads: u64 = heads.iter().sum();
    let bytes = total_heads.checked_mul(key + value)?.checked_mul(2)?;
    (bytes > 0).then_some(bytes)
}

/// Reader positioned at the first key/value pair and the number of pairs;
/// `None` for GGUF v1.
fn open_kv(path: &Path) -> io::Result<Option<(BufReader<File>, u64)>> {
    Ok(open_header(path)?.map(|(r, _, kv_count)| (r, kv_count)))
}

/// Like [`open_kv`], with the number of tensors: `(reader, tensors, pairs)`.
fn open_header(path: &Path) -> io::Result<Option<(BufReader<File>, u64, u64)>> {
    let mut r = BufReader::with_capacity(HEADER_BUFFER, File::open(path)?);
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    if &magic != b"GGUF" {
        return Err(bad("not a GGUF file"));
    }
    let version = u32_le(&mut r)?;
    if version < 2 {
        return Ok(None);
    }
    let tensors = u64_le(&mut r)?;
    let kv_count = u64_le(&mut r)?;
    if kv_count > MAX_KV {
        return Err(bad("too many metadata entries"));
    }
    Ok(Some((r, tensors, kv_count)))
}

/// What a GGUF file is and whether llama.cpp can chat with it (ADR 0069).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Summary {
    /// `general.architecture`, e.g. `qwen3`; `clip` is a vision projector.
    pub arch: String,
    /// `general.type`: `model`, `mmproj`, `adapter`, …; empty when not given.
    pub kind: String,
    /// `general.file_type`: the llama.cpp number of the quantisation.
    pub file_type: Option<u32>,
    /// `general.size_label`, e.g. `35B-A3B`.
    pub size_label: Option<String>,
    pub chat_template: bool,
    /// The chat template can offer tools to the model.
    pub tools: bool,
    /// Turns text into vectors (`<arch>.pooling_type`), it does not chat.
    pub pooling: bool,
    /// A mixture of experts (`<arch>.expert_count`).
    pub experts: bool,
    /// Vision, audio or MTP tensors inside the model file. Ollama packs its own
    /// models like this; llama.cpp wants a separate projector and refuses them.
    pub packed: bool,
    /// Holds the n-gram embedding table (`per_layer_token_embd`, ADR 0058).
    pub ngram_table: bool,
    /// A projector for images (`clip.has_vision_encoder`).
    pub sees_images: bool,
}

/// Tensor name prefixes of the parts Ollama packs into a model file.
const PACKED_PREFIXES: &[&str] = &["v.", "mm.", "a.", "s.", "mtp."];
/// Most tensors and dimensions we accept.
const MAX_TENSORS: u64 = 1_000_000;
const MAX_DIMS: u32 = 8;

/// Reads the whole header (metadata and tensor names) of the file in `path`.
/// Errors for files that are not GGUF, are corrupt, or use GGUF v1.
pub fn summary(path: &Path) -> io::Result<Summary> {
    let (mut r, tensors, kv_count) = open_header(path)?.ok_or_else(|| bad("GGUF v1"))?;
    if tensors > MAX_TENSORS {
        return Err(bad("too many tensors"));
    }
    let mut out = Summary::default();
    let (mut vision, mut audio) = (None, false);
    for _ in 0..kv_count {
        let key = string(&mut r)?;
        let t = u32_le(&mut r)?;
        match (key.as_str(), t) {
            ("general.architecture", T_STRING) => out.arch = string(&mut r)?,
            ("general.type", T_STRING) => out.kind = string(&mut r)?,
            ("general.size_label", T_STRING) => out.size_label = Some(string(&mut r)?),
            ("general.file_type", _) if is_integer(t) => {
                out.file_type = scalar(&mut r, t)?.and_then(|n| u32::try_from(n).ok());
            }
            ("tokenizer.chat_template", T_STRING) => {
                let template = string(&mut r)?;
                out.chat_template = !template.trim().is_empty();
                out.tools = template.contains("tools");
            }
            ("clip.has_vision_encoder", T_BOOL) => vision = scalar(&mut r, t)?.map(|n| n != 0),
            ("clip.has_audio_encoder", T_BOOL) => audio = scalar(&mut r, t)? == Some(1),
            (k, _) if is_integer(t) && k.ends_with(".pooling_type") => {
                out.pooling |= scalar(&mut r, t)?.is_some_and(|n| n != 0);
            }
            (k, _) if is_integer(t) && k.ends_with(".expert_count") => {
                out.experts |= scalar(&mut r, t)?.is_some_and(|n| n != 0);
            }
            _ => skip(&mut r, t)?,
        }
    }
    let projector = out.arch == "clip";
    // Older projectors do not say what they are for: they are all for images.
    out.sees_images = projector && vision.unwrap_or(!audio);
    for _ in 0..tensors {
        let name = string(&mut r)?;
        let dims = u32_le(&mut r)?;
        if dims > MAX_DIMS {
            return Err(bad("too many dimensions"));
        }
        // Dimensions (u64 each), type (u32) and offset (u64).
        r.seek_relative(i64::from(dims) * 8 + 12)?;
        out.packed |= !projector && PACKED_PREFIXES.iter().any(|p| name.starts_with(p));
        out.ngram_table |= name == "per_layer_token_embd.weight";
    }
    Ok(out)
}

/// Integer `<general.architecture><suffix>` of the model in `path`.
fn arch_value(path: &Path, suffix: &str) -> io::Result<Option<u32>> {
    let Some((mut r, kv_count)) = open_kv(path)? else {
        return Ok(None);
    };
    let mut arch: Option<String> = None;
    let mut values: HashMap<String, u64> = HashMap::new();
    for _ in 0..kv_count {
        let key = string(&mut r)?;
        let t = u32_le(&mut r)?;
        if key == "general.architecture" && t == T_STRING {
            arch = Some(string(&mut r)?);
        } else if let Some(prefix) = key.strip_suffix(suffix) {
            if let Some(v) = integer(&mut r, t)? {
                values.insert(prefix.to_owned(), v);
            }
        } else {
            skip(&mut r, t)?;
        }
        if let Some(a) = &arch
            && let Some(&n) = values.get(a)
        {
            return Ok(u32::try_from(n).ok());
        }
    }
    Ok(None)
}

/// Small GGUF files for tests of this crate.
#[cfg(test)]
pub(crate) mod fixture {
    use super::*;

    pub enum Value<'a> {
        Text(&'a str),
        U32(u32),
        Bool(bool),
    }

    fn text(out: &mut Vec<u8>, s: &str) {
        out.extend((s.len() as u64).to_le_bytes());
        out.extend(s.as_bytes());
    }

    /// A GGUF v3 header with these metadata pairs and empty tensors.
    pub fn gguf(pairs: &[(&str, Value)], tensors: &[&str]) -> Vec<u8> {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend((tensors.len() as u64).to_le_bytes());
        b.extend((pairs.len() as u64).to_le_bytes());
        for (key, value) in pairs {
            text(&mut b, key);
            match value {
                Value::Text(v) => {
                    b.extend(T_STRING.to_le_bytes());
                    text(&mut b, v);
                }
                Value::U32(v) => {
                    b.extend(T_U32.to_le_bytes());
                    b.extend(v.to_le_bytes());
                }
                Value::Bool(v) => {
                    b.extend(T_BOOL.to_le_bytes());
                    b.push(u8::from(*v));
                }
            }
        }
        for name in tensors {
            text(&mut b, name);
            b.extend(2u32.to_le_bytes());
            b.extend([0u8; 16]);
            b.extend(0u32.to_le_bytes());
            b.extend(0u64.to_le_bytes());
        }
        b
    }

    /// A chat model of `arch` with a chat template that knows tools.
    pub fn chat_model(arch: &str) -> Vec<u8> {
        gguf(
            &[
                ("general.architecture", Value::Text(arch)),
                ("general.type", Value::Text("model")),
                ("general.size_label", Value::Text("4B")),
                ("general.file_type", Value::U32(15)),
                (
                    "tokenizer.chat_template",
                    Value::Text("{% if tools %}{{ tools }}{% endif %}"),
                ),
            ],
            &["token_embd.weight", "blk.0.attn_q.weight"],
        )
    }

    /// A projector for images.
    pub fn projector() -> Vec<u8> {
        gguf(
            &[
                ("general.architecture", Value::Text("clip")),
                ("general.type", Value::Text("mmproj")),
                ("clip.has_vision_encoder", Value::Bool(true)),
            ],
            &["v.patch_embd.weight", "mm.0.weight"],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_tells_what_a_file_is() {
        use super::fixture::{Value, chat_model, gguf, projector};

        let (_d, p) = write(&chat_model("qwen3"));
        let s = summary(&p).unwrap();
        assert_eq!((s.arch.as_str(), s.file_type), ("qwen3", Some(15)));
        assert_eq!(s.size_label.as_deref(), Some("4B"));
        assert!(s.chat_template && s.tools);
        assert!(!s.packed && !s.pooling && !s.experts && !s.sees_images);

        let (_d, p) = write(&projector());
        let s = summary(&p).unwrap();
        assert!(s.sees_images && !s.packed, "{s:?}");

        let (_d, p) = write(&gguf(
            &[
                ("general.architecture", Value::Text("clip")),
                ("clip.has_audio_encoder", Value::Bool(true)),
            ],
            &["a.blk.0.weight"],
        ));
        assert!(!summary(&p).unwrap().sees_images, "audio only");

        let (_d, p) = write(&gguf(
            &[
                ("general.architecture", Value::Text("qwen3")),
                ("qwen3.pooling_type", Value::U32(3)),
                ("qwen3.expert_count", Value::U32(8)),
            ],
            &[
                "blk.0.weight",
                "v.blk.0.weight",
                "per_layer_token_embd.weight",
            ],
        ));
        let s = summary(&p).unwrap();
        assert!(s.pooling && s.experts && s.packed && s.ngram_table);
        assert!(!s.chat_template);
    }

    #[test]
    fn summary_rejects_broken_files() {
        let (_d, p) = write(b"not a model at all, just some text");
        assert!(summary(&p).is_err());
        let mut cut = super::fixture::chat_model("llama");
        cut.truncate(cut.len() - 30);
        let (_d, p) = write(&cut);
        assert!(summary(&p).is_err());
    }

    fn s(out: &mut Vec<u8>, text: &str) {
        out.extend((text.len() as u64).to_le_bytes());
        out.extend(text.as_bytes());
    }

    fn header(kv: u64) -> Vec<u8> {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend(kv.to_le_bytes());
        b
    }

    fn write(bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.gguf");
        std::fs::write(&path, bytes).unwrap();
        (dir, path)
    }

    #[test]
    fn reads_block_count_after_skipping_other_values() {
        let mut b = header(5);
        // general.name: string
        s(&mut b, "general.name");
        b.extend(T_STRING.to_le_bytes());
        s(&mut b, "Test");
        // tokenizer tokens: array of strings
        s(&mut b, "tokenizer.ggml.tokens");
        b.extend(T_ARRAY.to_le_bytes());
        b.extend(T_STRING.to_le_bytes());
        b.extend(2u64.to_le_bytes());
        s(&mut b, "a");
        s(&mut b, "bc");
        // another model's count must not win
        s(&mut b, "other.block_count");
        b.extend(T_U32.to_le_bytes());
        b.extend(99u32.to_le_bytes());
        s(&mut b, "qwen3.block_count");
        b.extend(T_U32.to_le_bytes());
        b.extend(36u32.to_le_bytes());
        s(&mut b, "general.architecture");
        b.extend(T_STRING.to_le_bytes());
        s(&mut b, "qwen3");
        let (_dir, path) = write(&b);
        assert_eq!(block_count(&path).unwrap(), Some(36));
        assert_eq!(context_length(&path).unwrap(), None);
        assert_eq!(
            tokenizer_signature(&path).unwrap(),
            None,
            "no tokenizer model"
        );
    }

    #[test]
    fn reads_tokenizer_signature() {
        let mut b = header(3);
        s(&mut b, "tokenizer.ggml.scores");
        b.extend(T_ARRAY.to_le_bytes());
        b.extend(T_F32.to_le_bytes());
        b.extend(2u64.to_le_bytes());
        b.extend([0u8; 8]);
        s(&mut b, "tokenizer.ggml.tokens");
        b.extend(T_ARRAY.to_le_bytes());
        b.extend(T_STRING.to_le_bytes());
        b.extend(3u64.to_le_bytes());
        s(&mut b, "a");
        s(&mut b, "b");
        s(&mut b, "cd");
        s(&mut b, "tokenizer.ggml.model");
        b.extend(T_STRING.to_le_bytes());
        s(&mut b, "gpt2");
        let (_dir, path) = write(&b);
        assert_eq!(
            tokenizer_signature(&path).unwrap(),
            Some(("gpt2".to_owned(), 3))
        );
    }

    #[test]
    fn reads_context_length() {
        let mut b = header(3);
        s(&mut b, "general.architecture");
        b.extend(T_STRING.to_le_bytes());
        s(&mut b, "llama");
        s(&mut b, "llama.block_count");
        b.extend(T_U32.to_le_bytes());
        b.extend(32u32.to_le_bytes());
        s(&mut b, "llama.context_length");
        b.extend(T_U64.to_le_bytes());
        b.extend(131_072u64.to_le_bytes());
        let (_dir, path) = write(&b);
        assert_eq!(context_length(&path).unwrap(), Some(131_072));
        assert_eq!(block_count(&path).unwrap(), Some(32));
    }

    #[test]
    fn missing_count_is_none_and_garbage_is_an_error() {
        let mut b = header(1);
        s(&mut b, "general.architecture");
        b.extend(T_STRING.to_le_bytes());
        s(&mut b, "llama");
        let (_dir, path) = write(&b);
        assert_eq!(block_count(&path).unwrap(), None);

        let (_dir2, junk) = write(b"NOPE1234");
        assert!(block_count(&junk).is_err());

        let mut truncated = header(1);
        s(&mut truncated, "llama.block_count");
        let (_dir3, cut) = write(&truncated);
        assert!(block_count(&cut).is_err());
    }

    fn kv(b: &mut Vec<u8>, key: &str, value: u32) {
        s(b, key);
        b.extend(T_U32.to_le_bytes());
        b.extend(value.to_le_bytes());
    }

    fn bools(b: &mut Vec<u8>, key: &str, values: &[bool]) {
        s(b, key);
        b.extend(T_ARRAY.to_le_bytes());
        b.extend(T_BOOL.to_le_bytes());
        b.extend((values.len() as u64).to_le_bytes());
        b.extend(values.iter().map(|&v| u8::from(v)));
    }

    fn arch(b: &mut Vec<u8>, name: &str) {
        s(b, "general.architecture");
        b.extend(T_STRING.to_le_bytes());
        s(b, name);
    }

    #[test]
    fn kv_cache_of_a_dense_model() {
        // Qwen3 1.7B: 28 layers × 8 KV heads × (128 + 128) × 2 bytes.
        let mut b = header(6);
        kv(&mut b, "qwen3.block_count", 28);
        kv(&mut b, "qwen3.attention.head_count", 16);
        kv(&mut b, "qwen3.attention.head_count_kv", 8);
        kv(&mut b, "qwen3.attention.key_length", 128);
        kv(&mut b, "qwen3.attention.value_length", 128);
        arch(&mut b, "qwen3");
        let (_dir, path) = write(&b);
        assert_eq!(kv_bytes_per_token(&path).unwrap(), Some(28 * 8 * 256 * 2));
    }

    #[test]
    fn kv_cache_of_hybrid_models_counts_only_attention_layers() {
        // Qwen 3.5: every 4th of 32 layers has attention.
        let mut b = header(7);
        arch(&mut b, "qwen35");
        kv(&mut b, "qwen35.block_count", 32);
        kv(&mut b, "qwen35.attention.head_count", 16);
        kv(&mut b, "qwen35.attention.head_count_kv", 4);
        kv(&mut b, "qwen35.attention.key_length", 256);
        kv(&mut b, "qwen35.attention.value_length", 256);
        kv(&mut b, "qwen35.full_attention_interval", 4);
        let (_dir, path) = write(&b);
        assert_eq!(kv_bytes_per_token(&path).unwrap(), Some(8 * 4 * 512 * 2));

        // Qwen4: a per-layer list of recurrent layers wins over the interval.
        let recurrent: Vec<bool> = (0..41).map(|i| i != 40 && (i + 1) % 4 != 0).collect();
        let mut b = header(8);
        arch(&mut b, "qwen4exp");
        kv(&mut b, "qwen4exp.block_count", 41);
        kv(&mut b, "qwen4exp.attention.head_count", 16);
        kv(&mut b, "qwen4exp.attention.head_count_kv", 2);
        kv(&mut b, "qwen4exp.attention.key_length", 256);
        kv(&mut b, "qwen4exp.attention.value_length", 256);
        bools(&mut b, "qwen4exp.attention.recurrent_layers", &recurrent);
        kv(&mut b, "qwen4exp.full_attention_interval", 4);
        let (_dir, path) = write(&b);
        assert_eq!(kv_bytes_per_token(&path).unwrap(), Some(11 * 2 * 512 * 2));
    }

    #[test]
    fn kv_cache_with_sliding_windows_and_unknown_layouts() {
        // Every 6th layer is global, the others keep only their window.
        let mut b = header(6);
        arch(&mut b, "gemma3");
        kv(&mut b, "gemma3.block_count", 12);
        kv(&mut b, "gemma3.embedding_length", 2048);
        kv(&mut b, "gemma3.attention.head_count", 8);
        kv(&mut b, "gemma3.attention.sliding_window", 1024);
        kv(&mut b, "gemma3.attention.sliding_window_pattern", 6);
        let (_dir, path) = write(&b);
        // 2 global layers × 8 heads (no KV head count) × (256 + 256) × 2.
        assert_eq!(kv_bytes_per_token(&path).unwrap(), Some(2 * 8 * 512 * 2));

        // A sliding window without a pattern, or latent attention: unknown.
        let mut b = header(4);
        arch(&mut b, "gemma3");
        kv(&mut b, "gemma3.block_count", 12);
        kv(&mut b, "gemma3.attention.head_count", 8);
        kv(&mut b, "gemma3.attention.sliding_window", 1024);
        let (_dir, path) = write(&b);
        assert_eq!(kv_bytes_per_token(&path).unwrap(), None);
        let mut b = header(5);
        arch(&mut b, "deepseek2");
        kv(&mut b, "deepseek2.block_count", 27);
        kv(&mut b, "deepseek2.attention.head_count", 16);
        kv(&mut b, "deepseek2.attention.key_length", 192);
        kv(&mut b, "deepseek2.attention.kv_lora_rank", 512);
        let (_dir, path) = write(&b);
        assert_eq!(kv_bytes_per_token(&path).unwrap(), None);
    }

    /// `GGUF_PATH=<model.gguf> cargo test -p lokalsi-core --lib gguf -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a real model file"]
    fn real_file() {
        let path = std::env::var("GGUF_PATH").expect("set GGUF_PATH");
        let n = block_count(Path::new(&path)).unwrap();
        let ctx = context_length(Path::new(&path)).unwrap();
        let kv = kv_bytes_per_token(Path::new(&path)).unwrap();
        println!("block_count = {n:?}, context_length = {ctx:?}, kv bytes/token = {kv:?}");
        assert!(n.is_some_and(|n| n > 0));
    }
}
