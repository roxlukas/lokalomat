//! Verdict per mode (ADR 0056 §3): a typical catalog model per mode,
//! the app's own fit and speed code, the ADR 0016 tiers mapped to three words.

use lokalsi_core::catalog::{Catalog, Modality, Model, Variant};
use lokalsi_hwprobe::{
    Fit, FitReport, GpuVendor, HardwareProfile, MemoryBudget, Speed, SpeedDevice, SpeedReason,
    SpeedReport, fit, llm_fit, music_fit,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Chat,
    Agents,
    Images,
    Transcription,
    Speech,
    Music,
}

/// Reference models per mode: `(model id, variant id)`; `None` = every
/// variant. The best verdict decides; on a tie the earlier candidate.
/// A catalog model id and an optional variant id.
pub type Candidate = (&'static str, Option<&'static str>);

pub const REFERENCES: &[(Mode, &[Candidate])] = &[
    (Mode::Chat, &[("qwen3.5-4b", Some("q4_k_m"))]),
    (Mode::Agents, &[("qwen3.5-9b", Some("q4_k_m"))]),
    (Mode::Images, &[("z-image-turbo", Some("q4_k"))]),
    (
        Mode::Transcription,
        &[
            ("whisper-large-v3-turbo", Some("q5_0")),
            ("whisper-small", Some("q8_0")),
        ],
    ),
    (
        Mode::Speech,
        &[
            ("chatterbox-multilingual", Some("v3")),
            ("piper-pl-darkman", Some("medium")),
        ],
    ),
    (Mode::Music, &[("ace-step-1.5", None)]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// "nie pójdzie"
    WontRun,
    /// "pójdzie wolno"
    Slow,
    /// "pójdzie"
    Runs,
}

impl Verdict {
    pub fn from_speed(speed: Speed) -> Self {
        match speed {
            Speed::Fast | Speed::Usable => Verdict::Runs,
            Speed::Slow => Verdict::Slow,
            Speed::TooSlow => Verdict::WontRun,
        }
    }
}

/// One short reason; the UI turns it into a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    OnGpu,
    PartlyOnGpu,
    OnCpu,
    NotEnoughMemory,
    GpuMemoryTooSmall,
    NeedsGpu,
    WeakGpu,
    NoAvx2,
    SlowCpu,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModeResult {
    pub mode: Mode,
    pub verdict: Verdict,
    pub reason: Reason,
    /// Catalog model and variant the verdict comes from (shown in the details).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<SpeedReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<FitReport>,
}

/// Budgets the verdicts use: the normal one and the one for songs (ACE-Step's
/// PyTorch install has a GPU path only on NVIDIA and Apple, ADR 0022).
pub struct Budgets<'a> {
    pub main: &'a MemoryBudget,
    pub music: &'a MemoryBudget,
}

/// Music runs on the GPU only with CUDA or Metal.
pub fn music_uses_gpu(profile: &HardwareProfile) -> bool {
    profile
        .primary_gpu()
        .is_some_and(|g| matches!(g.vendor, GpuVendor::Nvidia | GpuVendor::Apple))
}

pub fn evaluate(
    catalog: &Catalog,
    profile: &HardwareProfile,
    budgets: &Budgets,
    platform: &str,
    platform_supported: bool,
) -> Vec<ModeResult> {
    REFERENCES
        .iter()
        .map(|(mode, refs)| {
            if !platform_supported {
                return unsupported(*mode);
            }
            let budget = if *mode == Mode::Music {
                budgets.music
            } else {
                budgets.main
            };
            refs.iter()
                .flat_map(|(model_id, variant_id)| {
                    let model = catalog.model(model_id);
                    model.into_iter().flat_map(move |m| {
                        m.variants
                            .iter()
                            .filter(move |v| variant_id.is_none_or(|id| v.id == id))
                            .map(move |v| (m, v))
                    })
                })
                .filter(|(_, v)| {
                    v.platforms.is_empty() || v.platforms.iter().any(|p| p == platform)
                })
                .map(|(m, v)| judge(*mode, m, v, budget, profile))
                // The best verdict wins; on a tie the earlier (more capable)
                // reference, e.g. the natural voice before Piper.
                .fold(None::<ModeResult>, |best, r| match best {
                    Some(b) if b.verdict >= r.verdict => Some(b),
                    _ => Some(r),
                })
                .unwrap_or_else(|| unsupported(*mode))
        })
        .collect()
}

fn unsupported(mode: Mode) -> ModeResult {
    ModeResult {
        mode,
        verdict: Verdict::WontRun,
        reason: Reason::Unsupported,
        model: None,
        variant: None,
        speed: None,
        fit: None,
    }
}

fn judge(
    mode: Mode,
    model: &Model,
    variant: &Variant,
    budget: &MemoryBudget,
    profile: &HardwareProfile,
) -> ModeResult {
    let report = match model.modality {
        Modality::Llm | Modality::Decision => llm_fit(variant.memory_estimate_mb, budget),
        Modality::Music => music_fit(variant.memory_estimate_mb, budget),
        _ => fit(variant.memory_estimate_mb, budget),
    };
    let speed = lokalsi_core::speed::speed_of(model, variant, budget, &report);
    let verdict = match (&speed, report.fit) {
        (_, Fit::WontRun) => Verdict::WontRun,
        (Some(s), _) => Verdict::from_speed(s.speed),
        (None, _) => Verdict::Runs,
    };
    let reason = reason_for(mode, verdict, speed.as_ref(), profile);
    ModeResult {
        mode,
        verdict,
        reason,
        model: Some(model.name.clone()),
        variant: Some(variant.label.clone()),
        speed,
        fit: Some(report),
    }
}

fn reason_for(
    mode: Mode,
    verdict: Verdict,
    speed: Option<&SpeedReport>,
    profile: &HardwareProfile,
) -> Reason {
    let device = speed.map(|s| s.device).unwrap_or(SpeedDevice::Cpu);
    match speed.and_then(|s| s.reason) {
        Some(SpeedReason::NeedsGpu) => return Reason::NeedsGpu,
        Some(SpeedReason::NotEnoughMemory) => return Reason::NotEnoughMemory,
        None => {}
    }
    if verdict == Verdict::Runs {
        return match device {
            SpeedDevice::Gpu => Reason::OnGpu,
            SpeedDevice::Mixed => Reason::PartlyOnGpu,
            SpeedDevice::Cpu => Reason::OnCpu,
        };
    }
    match device {
        SpeedDevice::Mixed => Reason::GpuMemoryTooSmall,
        SpeedDevice::Gpu => Reason::WeakGpu,
        SpeedDevice::Cpu => {
            let simd = ["avx2", "neon", "avx512f"]
                .iter()
                .any(|f| profile.cpu.has(f));
            if matches!(mode, Mode::Images | Mode::Music) {
                Reason::NeedsGpu
            } else if !simd {
                Reason::NoAvx2
            } else {
                Reason::SlowCpu
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reference_is_in_the_catalog() {
        let catalog = Catalog::embedded().unwrap();
        for (mode, refs) in REFERENCES {
            for (model_id, variant_id) in *refs {
                let model = catalog
                    .model(model_id)
                    .unwrap_or_else(|| panic!("{mode:?}: model {model_id} left the catalog"));
                if let Some(v) = variant_id {
                    assert!(
                        model.variant(v).is_some(),
                        "{mode:?}: variant {model_id}/{v} left the catalog"
                    );
                }
            }
        }
    }

    #[test]
    fn reference_modalities_match_the_mode() {
        let catalog = Catalog::embedded().unwrap();
        for (mode, refs) in REFERENCES {
            let want = match mode {
                Mode::Chat | Mode::Agents => Modality::Llm,
                Mode::Images => Modality::Image,
                Mode::Transcription => Modality::Stt,
                Mode::Speech => Modality::Tts,
                Mode::Music => Modality::Music,
            };
            for (model_id, _) in *refs {
                assert_eq!(
                    catalog.model(model_id).unwrap().modality,
                    want,
                    "{model_id}"
                );
            }
        }
    }

    #[test]
    fn tiers_map_to_three_words() {
        assert_eq!(Verdict::from_speed(Speed::Fast), Verdict::Runs);
        assert_eq!(Verdict::from_speed(Speed::Usable), Verdict::Runs);
        assert_eq!(Verdict::from_speed(Speed::Slow), Verdict::Slow);
        assert_eq!(Verdict::from_speed(Speed::TooSlow), Verdict::WontRun);
    }
}
