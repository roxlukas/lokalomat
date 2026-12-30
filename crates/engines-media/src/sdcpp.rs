//! stable-diffusion.cpp adapter: `sd-cli` arguments per model family,
//! progress parsing and PNG text metadata (ADR 0015, PRD §11).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct ImageParams {
    pub prompt: String,
    pub negative_prompt: String,
    pub width: u32,
    pub height: u32,
    pub seed: u64,
    pub count: u32,
    /// `None` = the model's default.
    pub steps: Option<u32>,
    pub cfg_scale: Option<f32>,
    /// Expert engine options from the Inspector (ADR 0052).
    pub sd: SdOptions,
}

/// Expert options of stable-diffusion.cpp (ADR 0052). `None`/`false` = the
/// engine's or the model's own choice, so an empty value changes nothing.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SdOptions {
    // Sampling
    pub sampler: Option<String>,
    pub scheduler: Option<String>,
    /// Distilled guidance (Flux).
    pub guidance: Option<f32>,
    /// Flow models (SD3, Flux, Qwen-Image, Z-Image).
    pub flow_shift: Option<f32>,
    pub eta: Option<f32>,
    // Model-specific
    /// SD 1.x/2.x/XL.
    pub clip_skip: Option<u32>,
    /// Skip layer guidance (SD 3.5).
    pub slg_scale: Option<f32>,
    // Image
    /// Seamless (tileable) image.
    pub circular: bool,
    // Hires fix
    pub hires: bool,
    pub hires_scale: Option<f32>,
    pub hires_steps: Option<u32>,
    pub hires_strength: Option<f32>,
    pub hires_upscaler: Option<String>,
    // Speed
    pub cache_mode: Option<String>,
    pub cache_threshold: Option<f32>,
    /// `on`, `off` or `auto`.
    pub flash_attn: Option<String>,
    pub sage_attn: bool,
    // Memory
    /// `None` = automatic (when the GPU memory is tight).
    pub offload: Option<bool>,
    /// `None` = together with offloading.
    pub vae_tiling: Option<bool>,
    pub vae_tile_size: Option<u32>,
    /// GiB per GPU for weights and buffers.
    pub max_vram_gb: Option<f32>,
    pub text_encoder_on_cpu: bool,
    pub vae_on_cpu: bool,
    pub threads: Option<u32>,
}

/// Values the engine accepts (`sd-cli --help`, build master-1088); anything
/// else is dropped so a field can never become another flag.
pub const SAMPLERS: &[&str] = &[
    "euler",
    "euler_a",
    "heun",
    "dpm2",
    "dpm++2s_a",
    "dpm++2m",
    "dpm++2mv2",
    "ipndm",
    "ipndm_v",
    "lcm",
    "ddim_trailing",
    "tcd",
    "res_multistep",
    "res_2s",
    "er_sde",
    "euler_cfg_pp",
    "euler_a_cfg_pp",
    "euler_ge",
    "dpm++2m_sde",
    "dpm++2m_sde_bt",
    "lms",
];
pub const SCHEDULERS: &[&str] = &[
    "discrete",
    "karras",
    "exponential",
    "ays",
    "gits",
    "sgm_uniform",
    "simple",
    "smoothstep",
    "kl_optimal",
    "lcm",
    "bong_tangent",
    "beta",
    "flux",
    "flux2",
];
pub const CACHE_MODES: &[&str] = &["easycache", "ucache", "dbcache", "taylorseer", "spectrum"];
pub const HIRES_UPSCALERS: &[&str] = &["Latent", "Latent (bicubic)", "Lanczos", "Nearest"];
const FLASH_ATTN: &[&str] = &["on", "off", "auto"];

fn allowed<'a>(value: &'a Option<String>, list: &[&str]) -> Option<&'a str> {
    value.as_deref().filter(|v| list.contains(v))
}

fn finite(value: Option<f32>, min: f32, max: f32) -> Option<f32> {
    value.filter(|v| v.is_finite()).map(|v| v.clamp(min, max))
}

impl SdOptions {
    /// Whether nothing is set (the job then stores no `sd` field).
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Offloading actually used: the Expert choice, else the scheduler's.
    pub fn offload(&self, tight: bool) -> bool {
        self.offload.unwrap_or(tight)
    }

    /// The sampler chosen in Expert, if the engine knows it.
    fn sampler(&self) -> Option<&str> {
        allowed(&self.sampler, SAMPLERS)
    }

    fn push_args(&self, args: &mut Vec<String>, tight: bool) {
        let mut flag = |name: &str, value: String| {
            args.push(name.to_owned());
            args.push(value);
        };
        if let Some(s) = allowed(&self.scheduler, SCHEDULERS) {
            flag("--scheduler", s.into());
        }
        if let Some(g) = finite(self.guidance, 0.0, 30.0) {
            flag("--guidance", format!("{g}"));
        }
        if let Some(f) = finite(self.flow_shift, 0.0, 100.0) {
            flag("--flow-shift", format!("{f}"));
        }
        if let Some(e) = finite(self.eta, 0.0, 2.0) {
            flag("--eta", format!("{e}"));
        }
        if let Some(c) = self.clip_skip.filter(|c| (1..=12).contains(c)) {
            flag("--clip-skip", c.to_string());
        }
        if let Some(s) = finite(self.slg_scale, 0.0, 10.0).filter(|s| *s > 0.0) {
            flag("--slg-scale", format!("{s}"));
        }
        if self.hires {
            args.push("--hires".into());
            let mut flag = |name: &str, value: String| {
                args.push(name.to_owned());
                args.push(value);
            };
            if let Some(s) = finite(self.hires_scale, 1.0, 4.0) {
                flag("--hires-scale", format!("{s}"));
            }
            if let Some(s) = self.hires_steps.filter(|s| (1..=150).contains(s)) {
                flag("--hires-steps", s.to_string());
            }
            if let Some(s) = finite(self.hires_strength, 0.0, 1.0) {
                flag("--hires-denoising-strength", format!("{s}"));
            }
            if let Some(u) = allowed(&self.hires_upscaler, HIRES_UPSCALERS) {
                flag("--hires-upscaler", u.into());
            }
        }
        if let Some(mode) = allowed(&self.cache_mode, CACHE_MODES) {
            args.push("--cache-mode".into());
            args.push(mode.into());
            if mode != "spectrum"
                && let Some(t) = finite(self.cache_threshold, 0.0, 5.0)
            {
                args.push("--cache-option".into());
                args.push(format!("threshold={t}"));
            }
        }
        if let Some(fa) = allowed(&self.flash_attn, FLASH_ATTN) {
            args.push("--flash-attn".into());
            args.push(fa.into());
        }
        if self.sage_attn {
            args.push("--sage-attn".into());
        }
        let offload = self.offload(tight);
        if offload {
            args.push("--offload-to-cpu".into());
        }
        if self.vae_tiling.unwrap_or(offload) {
            args.push("--vae-tiling".into());
            if let Some(t) = self.vae_tile_size.filter(|t| (64..=2048).contains(t)) {
                args.push("--vae-tile-size".into());
                args.push(t.to_string());
            }
        }
        if let Some(v) = finite(self.max_vram_gb, 1.0, 256.0) {
            args.push("--max-vram".into());
            args.push(format!("{v}"));
        }
        let cpu: Vec<&str> = [
            (self.text_encoder_on_cpu, "te=cpu"),
            (self.vae_on_cpu, "vae=cpu"),
        ]
        .into_iter()
        .filter_map(|(on, v)| on.then_some(v))
        .collect();
        if !cpu.is_empty() {
            args.push("--backend".into());
            args.push(cpu.join(","));
        }
        if let Some(t) = self.threads.filter(|t| (1..=256).contains(t)) {
            args.push("-t".into());
            args.push(t.to_string());
        }
        if self.circular {
            args.push("--circular".into());
        }
    }
}

/// Generation defaults that make a model look right (from the upstream docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelDefaults {
    pub steps: u32,
    pub cfg_scale: f32,
    pub sampler: Option<&'static str>,
}

pub fn defaults_for(model_id: &str) -> ModelDefaults {
    match model_id {
        // docs/z_image.md: Turbo uses 8 steps and CFG 1.0.
        "z-image-turbo" => ModelDefaults {
            steps: 8,
            cfg_scale: 1.0,
            sampler: None,
        },
        // docs/flux3.md: the distilled klein uses 16 steps, CFG 1.0, euler.
        "flux3-image-klein" => ModelDefaults {
            steps: 16,
            cfg_scale: 1.0,
            sampler: Some("euler"),
        },
        // docs/flux2.md: klein is distilled to 4 steps, CFG 1.0.
        "flux2-klein-4b" | "flux2-klein-9b" => ModelDefaults {
            steps: 4,
            cfg_scale: 1.0,
            sampler: None,
        },
        // docs/flux2.md: dev uses CFG 1.0 with euler (guidance is distilled).
        "flux2-dev" => ModelDefaults {
            steps: 28,
            cfg_scale: 1.0,
            sampler: Some("euler"),
        },
        // docs/sd3.md: CFG 4.5 with euler.
        "sd3.5-medium" => ModelDefaults {
            steps: 28,
            cfg_scale: 4.5,
            sampler: Some("euler"),
        },
        // SDXL base: 30 steps, CFG 7 (Stability's reference settings).
        "sdxl-base-1.0" => ModelDefaults {
            steps: 30,
            cfg_scale: 7.0,
            sampler: None,
        },
        // docs/qwen_image_2.1.md: CFG 6.0 with euler.
        "qwen-image-2.1" => ModelDefaults {
            steps: 20,
            cfg_scale: 6.0,
            sampler: Some("euler"),
        },
        _ => ModelDefaults {
            steps: 20,
            cfg_scale: 7.0,
            sampler: None,
        },
    }
}

/// Command-line flag for a catalog file `role`.
fn role_flag(role: &str) -> Option<&'static str> {
    Some(match role {
        "model" => "-m",
        "diffusion_model" => "--diffusion-model",
        "vae" => "--vae",
        "llm" => "--llm",
        "llm_vision" => "--llm_vision",
        "clip_l" => "--clip_l",
        "clip_g" => "--clip_g",
        "t5xxl" => "--t5xxl",
        _ => return None,
    })
}

/// Output pattern inside `dir`: `img-<job>-%d.png` (`%d` = image index).
pub fn output_pattern(dir: &Path, job_id: i64) -> PathBuf {
    dir.join(format!("img-{job_id}-%d.png"))
}

/// Model files are `(role, path)`; files with unknown roles are ignored.
pub fn args(
    model_id: &str,
    files: &[(String, PathBuf)],
    params: &ImageParams,
    output: &Path,
    offload: bool,
) -> Vec<String> {
    let d = defaults_for(model_id);
    let mut args = Vec::new();
    for (role, path) in files {
        if let Some(flag) = role_flag(role) {
            args.push(flag.to_owned());
            args.push(path.to_string_lossy().into_owned());
        }
    }
    args.extend([
        "-p".into(),
        params.prompt.clone(),
        "-W".into(),
        params.width.to_string(),
        "-H".into(),
        params.height.to_string(),
        "-s".into(),
        params.seed.to_string(),
        "-b".into(),
        params.count.clamp(1, 8).to_string(),
        "--steps".into(),
        params.steps.unwrap_or(d.steps).clamp(1, 150).to_string(),
        "--cfg-scale".into(),
        format!(
            "{}",
            params.cfg_scale.unwrap_or(d.cfg_scale).clamp(0.0, 30.0)
        ),
        "-o".into(),
        output.to_string_lossy().into_owned(),
    ]);
    if !params.negative_prompt.trim().is_empty() {
        args.push("-n".into());
        args.push(params.negative_prompt.clone());
    }
    if let Some(sampler) = params.sd.sampler().or(d.sampler) {
        args.push("--sampling-method".into());
        args.push(sampler.into());
    }
    // Not enough free GPU memory (`offload`): keep weights in RAM and decode
    // in tiles, unless Expert decided otherwise.
    params.sd.push_args(&mut args, offload);
    args
}

/// Long side the model was trained at: bigger images from SD 1.5/2.1 come
/// out with repeated subjects and broken anatomy.
pub fn native_long_side(model_id: &str) -> u32 {
    match model_id {
        "sd-1.5" => 512,
        "sd-2.1" => 768,
        _ => 1024,
    }
}

/// Width/height for an aspect ratio at a long side of `long_side` px,
/// rounded to multiples of 64 (diffusion models need multiples of 16–64).
pub fn size_for(aspect: &str, long_side: u32) -> (u32, u32) {
    let (w, h) = match aspect {
        "3:4" => (3, 4),
        "4:3" => (4, 3),
        "16:9" => (16, 9),
        "9:16" => (9, 16),
        _ => (1, 1),
    };
    let round = |v: f64| ((v / 64.0).round() as u32).max(4) * 64;
    let long = f64::from(long_side.clamp(256, 2048));
    if w >= h {
        (round(long), round(long * h as f64 / w as f64))
    } else {
        (round(long * w as f64 / h as f64), round(long))
    }
}

/// Progress of one `sd-cli` output line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Loading weights: `step/steps … MB/s`.
    Loading(u32, u32),
    /// Sampling: `step/steps … it/s` or `s/it`.
    Sampling(u32, u32),
}

pub fn parse_step(line: &str) -> Option<Step> {
    // `|=====>     | 3/8 - 1.23s/it` (an ANSI erase code may follow).
    let after_bar = line.rsplit('|').next()?;
    let mut parts = after_bar.split(" - ");
    let counts = parts.next()?.trim();
    let speed = parts.next().unwrap_or("");
    let (a, b) = counts.split_once('/')?;
    let (step, steps): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    if steps == 0 || step > steps {
        return None;
    }
    if speed.contains("B/s") {
        Some(Step::Loading(step, steps))
    } else if speed.contains("it") {
        Some(Step::Sampling(step, steps))
    } else {
        None
    }
}

/// Turns step lines into an overall 0–1 progress for `count` images:
/// loading 0–10%, sampling 10–95% (one round per image), decoding the rest.
#[derive(Debug, Clone)]
pub struct ProgressTracker {
    count: u32,
    image: u32,
    last_step: u32,
}

impl ProgressTracker {
    pub fn new(count: u32) -> Self {
        ProgressTracker {
            count: count.max(1),
            image: 0,
            last_step: 0,
        }
    }

    pub fn update(&mut self, step: Step) -> f64 {
        match step {
            Step::Loading(s, n) => 0.1 * f64::from(s) / f64::from(n),
            Step::Sampling(s, n) => {
                if s < self.last_step {
                    self.image = (self.image + 1).min(self.count - 1);
                }
                self.last_step = s;
                let done = f64::from(self.image) + f64::from(s) / f64::from(n);
                0.1 + 0.85 * done / f64::from(self.count)
            }
        }
    }
}

// --- PNG text metadata ----------------------------------------------------------

fn crc(chunk_type: &[u8], data: &[u8]) -> u32 {
    let mut h = crc32fast::Hasher::new();
    h.update(chunk_type);
    h.update(data);
    h.finalize()
}

/// Inserts UTF-8 `iTXt` chunks before `IEND`.
pub fn add_png_text(png: &[u8], entries: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if !png.starts_with(SIG) {
        return Err("not a PNG file".into());
    }
    let iend = find_chunk(png, b"IEND").ok_or("PNG without IEND")?;
    let mut out = Vec::with_capacity(png.len() + 256);
    out.extend_from_slice(&png[..iend]);
    for (key, value) in entries {
        let key: String = key
            .chars()
            .filter(|c| c.is_ascii_graphic() || *c == ' ')
            .take(79)
            .collect();
        let mut data = Vec::new();
        data.extend_from_slice(key.as_bytes());
        data.extend_from_slice(&[0, 0, 0, 0, 0]); // NUL, no compression, method, no language, no translation
        data.extend_from_slice(value.as_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(b"iTXt");
        out.extend_from_slice(&data);
        out.extend_from_slice(&crc(b"iTXt", &data).to_be_bytes());
    }
    out.extend_from_slice(&png[iend..]);
    Ok(out)
}

/// Offset of the first chunk of `kind`.
fn find_chunk(png: &[u8], kind: &[u8; 4]) -> Option<usize> {
    let mut pos = 8;
    while pos + 8 <= png.len() {
        let len = u32::from_be_bytes(png[pos..pos + 4].try_into().ok()?) as usize;
        if &png[pos + 4..pos + 8] == kind {
            return Some(pos);
        }
        pos = pos.checked_add(12 + len)?;
    }
    None
}

/// All `tEXt` / `iTXt` entries (uncompressed) of a PNG.
pub fn read_png_text(png: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut pos = 8;
    while pos + 8 <= png.len() {
        let Ok(len_bytes) = png[pos..pos + 4].try_into() else {
            break;
        };
        let len = u32::from_be_bytes(len_bytes) as usize;
        let Some(end) = pos.checked_add(8 + len).filter(|e| *e <= png.len()) else {
            break;
        };
        let kind = &png[pos + 4..pos + 8];
        let data = &png[pos + 8..end];
        match kind {
            b"tEXt" => {
                if let Some(nul) = data.iter().position(|b| *b == 0) {
                    // Latin-1 by the spec, but sd-cli writes UTF-8: prefer UTF-8 when valid.
                    let latin = |b: &[u8]| match std::str::from_utf8(b) {
                        Ok(text) => text.to_owned(),
                        Err(_) => b.iter().map(|&c| c as char).collect::<String>(),
                    };
                    out.push((latin(&data[..nul]), latin(&data[nul + 1..])));
                }
            }
            b"iTXt" => {
                if let Some(nul) = data.iter().position(|b| *b == 0) {
                    let key = String::from_utf8_lossy(&data[..nul]).into_owned();
                    let rest = &data[nul + 1..];
                    // compression flag, method, language\0, translated keyword\0, text
                    if rest.len() >= 2 && rest[0] == 0 {
                        let rest = &rest[2..];
                        let mut it = rest.splitn(3, |b| *b == 0);
                        let (_, _, text) = (it.next(), it.next(), it.next());
                        if let Some(text) = text {
                            out.push((key, String::from_utf8_lossy(text).into_owned()));
                        }
                    }
                }
            }
            b"IEND" => break,
            _ => {}
        }
        pos = end + 4;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_png() -> Vec<u8> {
        // 1×1 transparent PNG.
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let ihdr = [0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0];
        for (kind, data) in [
            (b"IHDR", &ihdr[..]),
            (b"IDAT", &[0x78, 0x9c, 0x63, 0, 1, 0, 0, 5, 0, 1][..]),
            (b"IEND", &[][..]),
        ] {
            png.extend_from_slice(&(data.len() as u32).to_be_bytes());
            png.extend_from_slice(kind);
            png.extend_from_slice(data);
            png.extend_from_slice(&crc(kind, data).to_be_bytes());
        }
        png
    }

    #[test]
    fn png_text_roundtrip() {
        let png = add_png_text(
            &tiny_png(),
            &[
                ("Software", "Lubito AI Studio"),
                ("Model", "Z-Image Turbo · żółw"),
            ],
        )
        .unwrap();
        let text = read_png_text(&png);
        assert_eq!(text[0], ("Software".into(), "Lubito AI Studio".into()));
        assert_eq!(text[1].1, "Z-Image Turbo · żółw");
        assert!(png.ends_with(&[0xAE, 0x42, 0x60, 0x82]), "IEND stays last");
        assert!(add_png_text(b"GIF89a", &[]).is_err());
        // tEXt written with UTF-8 bytes (sd-cli) and real Latin-1.
        let mut png = tiny_png();
        let iend = find_chunk(&png, b"IEND").unwrap();
        for data in [
            &b"parameters\0o \xc5\x9bwicie"[..],
            &b"Author\0Fran\xe7ois"[..],
        ] {
            let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
            chunk.extend_from_slice(b"tEXt");
            chunk.extend_from_slice(data);
            chunk.extend_from_slice(&crc(b"tEXt", data).to_be_bytes());
            let at = find_chunk(&png, b"IEND").unwrap_or(iend);
            png.splice(at..at, chunk);
        }
        let text = read_png_text(&png);
        assert_eq!(text[0].1, "o świcie");
        assert_eq!(text[1].1, "François");
    }

    #[test]
    fn arguments_follow_model_defaults() {
        let files = vec![
            ("diffusion_model".to_owned(), PathBuf::from("/m/z.gguf")),
            ("vae".to_owned(), PathBuf::from("/m/ae.safetensors")),
            ("llm".to_owned(), PathBuf::from("/m/qwen3.gguf")),
            ("readme".to_owned(), PathBuf::from("/m/README.md")),
        ];
        let p = ImageParams {
            prompt: "żółw w kapeluszu".into(),
            negative_prompt: String::new(),
            width: 1024,
            height: 1024,
            seed: 42,
            count: 2,
            steps: None,
            cfg_scale: None,
            sd: SdOptions::default(),
        };
        let a = args(
            "z-image-turbo",
            &files,
            &p,
            Path::new("out/img-1-%d.png"),
            false,
        );
        assert!(
            a.windows(2)
                .any(|w| w == ["--diffusion-model", "/m/z.gguf"])
        );
        assert!(a.windows(2).any(|w| w == ["--llm", "/m/qwen3.gguf"]));
        assert!(a.windows(2).any(|w| w == ["--steps", "8"]));
        assert!(a.windows(2).any(|w| w == ["--cfg-scale", "1"]));
        assert!(!a.iter().any(|x| x.contains("README")));
        assert!(!a.contains(&"--offload-to-cpu".to_owned()));
        let tight = args("qwen-image-2.1", &files, &p, Path::new("o.png"), true);
        assert!(tight.contains(&"--offload-to-cpu".to_owned()));
        assert!(
            tight
                .windows(2)
                .any(|w| w == ["--sampling-method", "euler"])
        );
    }

    #[test]
    fn expert_options_become_flags() {
        let mut p = ImageParams {
            prompt: "x".into(),
            negative_prompt: String::new(),
            width: 1024,
            height: 1024,
            seed: 1,
            count: 1,
            steps: None,
            cfg_scale: None,
            sd: SdOptions {
                sampler: Some("dpm++2m".into()),
                scheduler: Some("karras".into()),
                clip_skip: Some(2),
                hires: true,
                hires_scale: Some(1.5),
                hires_upscaler: Some("Lanczos".into()),
                cache_mode: Some("easycache".into()),
                cache_threshold: Some(0.2),
                flash_attn: Some("on".into()),
                offload: Some(false),
                text_encoder_on_cpu: true,
                vae_on_cpu: true,
                threads: Some(8),
                circular: true,
                ..SdOptions::default()
            },
        };
        let has = |a: &[String], pair: [&str; 2]| a.windows(2).any(|w| w == pair);
        // The chosen sampler wins over the model's default (euler for Qwen-Image).
        let a = args("qwen-image-2.1", &[], &p, Path::new("o.png"), true);
        assert!(has(&a, ["--sampling-method", "dpm++2m"]));
        assert!(has(&a, ["--scheduler", "karras"]));
        assert!(has(&a, ["--clip-skip", "2"]));
        assert!(has(&a, ["--hires-scale", "1.5"]));
        assert!(has(&a, ["--hires-upscaler", "Lanczos"]));
        assert!(has(&a, ["--cache-option", "threshold=0.2"]));
        assert!(has(&a, ["--flash-attn", "on"]));
        assert!(has(&a, ["--backend", "te=cpu,vae=cpu"]));
        assert!(has(&a, ["-t", "8"]));
        assert!(a.contains(&"--hires".to_owned()) && a.contains(&"--circular".to_owned()));
        // Expert turned offloading off although memory is tight.
        assert!(!a.contains(&"--offload-to-cpu".to_owned()));
        assert!(!a.contains(&"--vae-tiling".to_owned()));

        // Unknown values never reach the command line.
        p.sd = SdOptions {
            sampler: Some("--evil".into()),
            scheduler: Some("x".into()),
            flash_attn: Some("maybe".into()),
            cache_mode: Some("spectrum".into()),
            cache_threshold: Some(0.3),
            guidance: Some(f32::NAN),
            ..SdOptions::default()
        };
        let a = args("sdxl-base-1.0", &[], &p, Path::new("o.png"), false);
        assert!(
            !a.iter()
                .any(|x| x == "--evil" || x == "--scheduler" || x == "--flash-attn")
        );
        assert!(!a.iter().any(|x| x == "--guidance" || x == "--cache-option"));
        assert!(has(&a, ["--cache-mode", "spectrum"]));
        assert!(!a.iter().any(|x| x == "--sampling-method"));
        assert!(SdOptions::default().is_empty());
    }

    #[test]
    fn sizes_and_progress() {
        assert_eq!(size_for("1:1", 1024), (1024, 1024));
        assert_eq!(size_for("16:9", 1024), (1024, 576));
        assert_eq!(size_for("3:4", 1024), (768, 1024));
        assert_eq!(size_for("16:9", 512), (512, 320));
    }

    #[test]
    fn old_models_keep_their_native_size() {
        assert_eq!(native_long_side("sd-1.5"), 512);
        assert_eq!(native_long_side("sd-2.1"), 768);
        assert_eq!(native_long_side("sdxl-base-1.0"), 1024);
        assert_eq!(
            parse_step("|====>     | 3/8 - 1.23s/it\u{1b}[K"),
            Some(Step::Sampling(3, 8))
        );
        assert_eq!(
            parse_step("|#####     | 50/100 - 812.10MB/s"),
            Some(Step::Loading(50, 100))
        );
        assert_eq!(parse_step("[INFO ] loading model"), None);
        let mut t = ProgressTracker::new(2);
        assert!((t.update(Step::Loading(100, 100)) - 0.1).abs() < 1e-9);
        let mid = t.update(Step::Sampling(8, 8));
        assert!((mid - 0.525).abs() < 1e-9);
        let second = t.update(Step::Sampling(4, 8));
        assert!(second > mid);
    }
}
