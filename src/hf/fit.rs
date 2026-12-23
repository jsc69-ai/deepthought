//! Einschätzung, ob und wie gut eine Quantisierung auf diesen Rechner passt.
//!
//! Reine Rechnung ohne Netz und Oberfläche. Alle Ergebnisse sind Schätzungen:
//! Dateigrößen sind exakt, Kontextbedarf und Reserve sind Näherungen.

use super::*;
use crate::telemetry::HostMemory;

const GIB: u64 = 1024 * 1024 * 1024;
/// Gewünschter und kleinster sinnvoller Kontext in Token.
const PREFERRED_CONTEXT: u64 = 64 * 1024;
const MINIMUM_CONTEXT: u64 = 16 * 1024;
const CONTEXT_STEP: u64 = 4 * 1024;
/// Rechenpuffer und der Abstand, den llama.cpp im VRAM frei lässt.
pub const VRAM_RESERVE: u64 = GIB + GIB / 2;
/// Bleibt für System und andere Programme.
const RAM_RESERVE: u64 = 2 * GIB;
/// Pauschale für den Kontext, solange der Dateikopf unbekannt ist (Suche).
const UNKNOWN_CONTEXT_BYTES: u64 = GIB;
/// Sliding-Window-Schichten halten das Fenster plus einen Verarbeitungsblock.
const WINDOW_BATCH: u64 = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Ganz im VRAM.
    Gpu,
    /// Aufgeteilt auf VRAM und RAM.
    Split,
    TooBig,
}

/// Bytes je Wert im KV-Cache, getrennt nach Schlüsseln und Werten.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CacheTypes {
    pub key: f64,
    pub value: f64,
}

impl CacheTypes {
    /// Aus `cache-type-k`/`cache-type-v`; ohne Angabe gilt `f16`.
    pub fn from_names(key: Option<&str>, value: Option<&str>) -> Self {
        let bytes = |name: Option<&str>| match name.map(str::trim) {
            Some("f32") => 4.0,
            Some("q8_0") => 34.0 / 32.0,
            Some("f8_e4m3") => 1.0,
            Some("q5_1") => 24.0 / 32.0,
            Some("q5_0") => 22.0 / 32.0,
            Some("q4_1") => 20.0 / 32.0,
            Some("q4_0" | "iq4_nl") => 18.0 / 32.0,
            _ => 2.0,
        };
        Self {
            key: bytes(key),
            value: bytes(value),
        }
    }
}

/// Was für alle Quantisierungen eines Repositories gleich ist.
#[derive(Debug, Clone, Copy)]
pub struct FitInput<'a> {
    pub header: &'a GgufHeader,
    pub parameters: Option<u64>,
    pub memory: HostMemory,
    pub cache: CacheTypes,
    pub mmproj_bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    pub placement: Placement,
    /// Größter passender Kontext in Token, höchstens 64k.
    pub context: u64,
    pub context_bytes: u64,
    /// Größe einer separaten MTP-Datei.
    pub mtp_bytes: u64,
    pub required_bytes: u64,
    /// 0 bis 100, nach Bits je Parameter.
    pub quality: f64,
    /// Format ohne Vergleichswerte, etwa eigens für 2 Bit gebaute Modelle; die
    /// Bits je Parameter sagen dort wenig über die Qualität.
    pub special_format: bool,
    /// MTP ist eingeschaltet.
    pub mtp: bool,
    /// Höher ist besser; nur innerhalb eines Repositories vergleichbar.
    pub score: f64,
}

impl Fit {
    pub fn quality_label(&self) -> &'static str {
        match self.quality {
            _ if self.special_format => "unbekannt (Sonderformat)",
            q if q >= 95.0 => "nahezu verlustfrei",
            q if q >= 90.0 => "sehr gut",
            q if q >= 75.0 => "gut",
            q if q >= 50.0 => "mäßig",
            _ => "gering",
        }
    }
}

/// Sortiert nach Eignung, beste zuerst. Ohne Einschätzung folgt der Name.
/// `mtp` liefert die MTP-Einstellung je Quantisierung.
pub fn rank_quantizations(
    quantizations: Vec<Quantization>,
    input: Option<&FitInput>,
    mtp: impl Fn(&Quantization) -> MtpChoice,
) -> Vec<(Quantization, Option<Fit>)> {
    let mut ranked: Vec<_> = quantizations
        .into_iter()
        .map(|quant| {
            let fit = input.and_then(|input| assess(&quant, &mtp(&quant), input));
            (quant, fit)
        })
        .collect();
    let order = |fit: &Option<Fit>| match fit {
        Some(fit) if fit.placement != Placement::TooBig => fit.score,
        Some(_) => -1_000.0,
        None => -2_000.0,
    };
    ranked.sort_by(|(left, left_fit), (right, right_fit)| {
        order(right_fit)
            .total_cmp(&order(left_fit))
            .then_with(|| left.name.cmp(&right.name))
    });
    ranked
}

/// `None`, wenn Angaben fehlen oder nicht zusammenpassen.
fn assess(quant: &Quantization, mtp: &MtpChoice, input: &FitInput) -> Option<Fit> {
    let vram = input.memory.vram_total?;
    let header = input.header;
    let bits = match input.parameters {
        Some(parameters) => quant.total_size as f64 * 8.0 / parameters as f64,
        None => label_bits(&quantization_label(&quant.name)?)?,
    };
    // Etwa ein anderes Modell oder eine Hilfsdatei im selben Repository.
    if !(1.0..=34.0).contains(&bits) {
        return None;
    }
    let quality = quality(bits);

    let longest = header
        .context_length
        .unwrap_or(PREFERRED_CONTEXT)
        .min(PREFERRED_CONTEXT);
    let shortest = longest.min(MINIMUM_CONTEXT);
    // Eine separate MTP-Datei nutzt den Kontextspeicher des Hauptmodells mit.
    let mtp_bytes = mtp.file().map_or(0, |file| file.size);
    let fixed = quant.total_size + input.mmproj_bytes + mtp_bytes + VRAM_RESERVE;
    let context_bytes =
        |context| context_bytes(header, context, input.cache, *mtp == MtpChoice::BuiltIn);
    let fitting = |budget: u64| {
        let mut context = longest;
        loop {
            let bytes = context_bytes(context)?;
            if fixed + bytes <= budget {
                return Some((context, bytes));
            }
            if context <= shortest {
                return None;
            }
            context = (context - 1) / CONTEXT_STEP * CONTEXT_STEP;
            context = context.max(shortest);
        }
    };

    context_bytes(longest)?;
    let total = vram
        + input
            .memory
            .ram_available
            .unwrap_or(0)
            .saturating_sub(RAM_RESERVE);
    let (placement, (context, kv_bytes)) = if let Some(found) = fitting(vram) {
        (Placement::Gpu, found)
    } else if let Some(found) = fitting(total) {
        (Placement::Split, found)
    } else {
        let bytes = context_bytes(shortest)?;
        (Placement::TooBig, (shortest, bytes))
    };
    let required_bytes = fixed + kv_bytes;
    let placement_penalty = match placement {
        Placement::Split => {
            // Anteil des freien RAM: mehr belegt heißt langsamer und enger.
            let in_ram = (required_bytes.saturating_sub(vram) as f64
                / input.memory.ram_available.unwrap_or(1).max(1) as f64)
                .min(1.0);
            // MoE nutzt je Token nur wenige Experten, der RAM-Anteil bremst wenig.
            if header.is_moe() {
                5.0 + 30.0 * in_ram
            } else {
                40.0 + 70.0 * in_ram
            }
        }
        _ => 0.0,
    };
    let context_penalty = 12.5 * (longest as f64 / context as f64).log2();
    Some(Fit {
        placement,
        context,
        context_bytes: kv_bytes,
        mtp_bytes,
        required_bytes,
        quality,
        special_format: quantization_label(&quant.name)
            .is_some_and(|label| label_bits(&label).is_none()),
        mtp: *mtp != MtpChoice::Off,
        score: quality - context_penalty - placement_penalty
            + if *mtp == MtpChoice::Off { 0.0 } else { 2.0 },
    })
}

/// KV-Cache für `context` Token. Schichten ohne vollen Kontext zählen weniger;
/// unbekannte Sonderformen werden eher zu hoch als zu niedrig geschätzt.
/// Eingebaute MTP-Schichten zählen nur mit `mtp`. llama.cpp gibt ihnen einen
/// eigenen Kontext, der den Cache-Typ des Hauptmodells nicht übernimmt (`f16`).
pub(super) fn context_bytes(
    header: &GgufHeader,
    context: u64,
    cache: CacheTypes,
    mtp: bool,
) -> Option<u64> {
    let layers = usize::try_from(header.block_count?)
        .ok()
        .filter(|n| *n <= 4096)?;
    let heads = *header.head_count.iter().max()?;
    let head_size = || {
        header
            .embedding_length
            .and_then(|size| size.checked_div(heads))
    };
    let key_length = header.key_length.or_else(head_size)?;
    let value_length = header.value_length.or_else(head_size)?;
    let row = |cache: CacheTypes| key_length as f64 * cache.key + value_length as f64 * cache.value;
    let mtp_cache = CacheTypes::from_names(None, None);
    let is_mtp_layer = |layer: usize| layer as u64 + header.mtp_layers >= layers as u64;

    let built_in_window = header
        .architecture
        .as_deref()
        .and_then(built_in_window_interval);
    let tokens = |layer: usize| {
        if is_mtp_layer(layer) {
            return if mtp { context } else { 0 };
        }
        let every = |interval: u64| (layer as u64 + 1).is_multiple_of(interval);
        let recurrent = match (&header.recurrent_layers[..], header.full_attention_interval) {
            ([], Some(interval)) if interval > 1 => !every(interval),
            ([], _) => false,
            (layers, _) => layers.get(layer).is_some_and(|flag| *flag > 0),
        };
        if recurrent {
            return 0;
        }
        let windowed = match &header.sliding_window_pattern[..] {
            [] => built_in_window.is_some_and(|interval| !every(interval)),
            [interval] => *interval > 1 && !every(*interval),
            pattern => pattern.get(layer).is_some_and(|flag| *flag > 0),
        };
        match header.sliding_window {
            Some(window) if windowed => context.min(window.saturating_add(WINDOW_BATCH)),
            _ => context,
        }
    };
    let kv_heads = |layer: usize| match &header.head_count_kv[..] {
        [] => heads,
        [all] => *all,
        each => each.get(layer).copied().unwrap_or(heads),
    };
    let bytes: f64 = (0..layers)
        .map(|layer| {
            let row = row(if is_mtp_layer(layer) {
                mtp_cache
            } else {
                cache
            });
            tokens(layer) as f64 * kv_heads(layer) as f64 * row
        })
        .sum();
    Some(bytes as u64)
}

/// Fest in llama.cpp (Stand `1579b0254`, `load_swa_pattern`) hinterlegte Muster:
/// Nur jede n-te Schicht hat vollen Kontext, falls der Kopf nichts anderes sagt.
fn built_in_window_interval(architecture: &str) -> Option<u64> {
    match architecture {
        "gemma2" | "gpt-oss" => Some(2),
        "cohere2" | "olmo2" | "exaone4" | "exaone-moe" | "afmoe" => Some(4),
        "gemma3n" => Some(5),
        "gemma3" => Some(6),
        "plamo3" => Some(8),
        _ => None,
    }
}

/// Qualität nach Bits je Parameter: unter 4 fällt sie schnell, ab etwa 6 bringt
/// mehr kaum noch etwas.
fn quality(bits: f64) -> f64 {
    const CURVE: [(f64, f64); 11] = [
        (1.0, 0.0),
        (2.4, 20.0),
        (3.0, 38.0),
        (3.5, 52.0),
        (4.0, 66.0),
        (4.5, 78.0),
        (5.0, 86.0),
        (5.8, 92.0),
        (6.6, 96.0),
        (8.5, 98.0),
        (16.0, 99.0),
    ];
    CURVE
        .windows(2)
        .find(|pair| bits <= pair[1].0)
        .map_or(99.0, |pair| {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            y0 + (y1 - y0) * ((bits - x0) / (x1 - x0)).max(0.0)
        })
}

/// Übliche Bits je Parameter, an echten Repositories gemessen (23.12.2026).
/// Sonderformate wie `PQ2_0` fehlen bewusst.
pub(super) fn label_bits(label: &str) -> Option<f64> {
    Some(match label {
        "F32" => 32.0,
        "F16" | "BF16" => 16.0,
        "Q3_K_S" => 3.7,
        "Q3_K_L" => 4.5,
        "Q4_K_S" | "Q4_0" | "IQ4_NL" => 4.7,
        "Q4_1" => 5.1,
        "Q5_0" => 5.5,
        "Q6_K_XL" => 7.2,
        "Q8_K_XL" => 10.2,
        label => {
            let known = |prefix: &str| label.starts_with(prefix);
            match () {
                () if known("IQ1") => 2.4,
                () if known("IQ2") => 2.9,
                () if known("IQ3") => 3.5,
                () if known("IQ4") => 4.5,
                () if known("Q2_K") => 3.3,
                () if known("Q3_K") => 4.0,
                () if known("Q4_K") => 5.0,
                () if known("Q5") => 5.8,
                () if known("Q6") => 6.6,
                () if known("Q8") => 8.5,
                () => return None,
            }
        }
    })
}

/// Geschätzte Einordnung eines Suchtreffers, noch ohne exakte Dateigrößen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoughFit {
    /// Größte Quantisierung, die ganz in den VRAM passt, mit geschätzter Größe.
    pub gpu: Option<(String, u64)>,
    /// Größte Quantisierung, die nur mit RAM passt.
    pub split: Option<(String, u64)>,
    pub smallest: (String, u64),
}

pub fn rough_fit(summary: &RepoSummary, memory: HostMemory) -> Option<RoughFit> {
    let vram = memory.vram_total?;
    let parameters = summary.parameters?;
    let mut sizes: Vec<(String, u64)> = summary
        .quantizations
        .iter()
        .filter_map(|label| {
            let bytes = parameters as f64 * label_bits(label)? / 8.0;
            Some((label.clone(), bytes as u64))
        })
        .collect();
    sizes.sort_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(&right.0)));
    let overhead = VRAM_RESERVE + UNKNOWN_CONTEXT_BYTES;
    let total = vram
        + memory
            .ram_available
            .unwrap_or(0)
            .saturating_sub(RAM_RESERVE);
    let largest = |limit: u64| {
        sizes
            .iter()
            .rfind(|(_, size)| size + overhead <= limit)
            .cloned()
    };
    let gpu = largest(vram);
    Some(RoughFit {
        split: largest(total).filter(|found| Some(found) != gpu.as_ref()),
        gpu,
        smallest: sizes.first()?.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q8: CacheTypes = CacheTypes {
        key: 34.0 / 32.0,
        value: 34.0 / 32.0,
    };

    fn gib(value: f64) -> u64 {
        (value * GIB as f64) as u64
    }

    fn memory(vram: f64, ram: f64) -> HostMemory {
        HostMemory {
            vram_total: Some(gib(vram)),
            ram_available: Some(gib(ram)),
        }
    }

    /// Kopfdaten von Qwen3-8B.
    fn qwen3_8b() -> GgufHeader {
        GgufHeader {
            architecture: Some("qwen3".to_owned()),
            context_length: Some(40960),
            block_count: Some(36),
            embedding_length: Some(4096),
            head_count: vec![32],
            head_count_kv: vec![8],
            key_length: Some(128),
            value_length: Some(128),
            ..GgufHeader::default()
        }
    }

    fn quant(name: &str, size: f64) -> Quantization {
        Quantization {
            name: name.to_owned(),
            files: Vec::new(),
            total_size: gib(size),
            shards: 1,
            built_in_mtp: name.ends_with("mtp"),
        }
    }

    fn off(_: &Quantization) -> MtpChoice {
        MtpChoice::Off
    }

    fn input(header: &GgufHeader, parameters: u64) -> FitInput<'_> {
        FitInput {
            header,
            parameters: Some(parameters),
            memory: memory(11.0, 28.0),
            cache: Q8,
            mmproj_bytes: 0,
        }
    }

    #[test]
    fn context_bytes_respect_layer_kinds_and_cache_type() {
        let header = qwen3_8b();
        let f16 = CacheTypes::from_names(None, Some("unbekannt"));
        // 36 Schichten x 8 Köpfe x (128 + 128) x 2 Byte je Token.
        assert_eq!(context_bytes(&header, 1000, f16, true), Some(147_456_000));
        assert_eq!(CacheTypes::from_names(Some("q8_0"), Some("q8_0")), Q8);

        let without_lengths = GgufHeader {
            key_length: None,
            value_length: None,
            ..header.clone()
        };
        assert_eq!(
            context_bytes(&without_lengths, 1000, f16, true),
            Some(147_456_000)
        );

        // Jede vierte Schicht hat vollen Kontext, dazu die MTP-Schicht.
        let hybrid = GgufHeader {
            block_count: Some(9),
            full_attention_interval: Some(4),
            mtp_layers: 1,
            ..header.clone()
        };
        assert_eq!(context_bytes(&hybrid, 1000, f16, true), Some(3 * 4_096_000));
        assert_eq!(
            context_bytes(&hybrid, 1000, f16, false),
            Some(2 * 4_096_000)
        );
        // Der MTP-Kontext bleibt `f16`, auch wenn das Modell `q8_0` nutzt.
        assert_eq!(
            context_bytes(&hybrid, 1000, Q8, true),
            Some(2 * 2_176_000 + 4_096_000)
        );
        let listed = GgufHeader {
            block_count: Some(4),
            recurrent_layers: vec![1, 1, 1, 0],
            ..header.clone()
        };
        assert_eq!(context_bytes(&listed, 1000, f16, true), Some(4_096_000));

        let windowed = GgufHeader {
            block_count: Some(2),
            sliding_window: Some(488),
            sliding_window_pattern: vec![1, 0],
            ..header.clone()
        };
        assert_eq!(
            context_bytes(&windowed, 10_000, f16, true),
            Some(11_000 * 4096)
        );
        // Gemma 3 nennt nur das Fenster; das Muster kennt llama.cpp selbst.
        let gemma = GgufHeader {
            architecture: Some("gemma3".to_owned()),
            block_count: Some(6),
            sliding_window: Some(488),
            ..header
        };
        assert_eq!(
            context_bytes(&gemma, 10_000, f16, true),
            Some(15_000 * 4096)
        );
        assert_eq!(context_bytes(&GgufHeader::default(), 1000, f16, true), None);
    }

    #[test]
    fn ranking_prefers_quality_that_still_fits_the_gpu() {
        let header = qwen3_8b();
        let quants = vec![
            quant("m-BF16", 15.3),
            quant("m-Q2_K", 3.1),
            quant("m-Q4_K_M", 4.7),
            quant("m-Q5_K_M", 5.45),
            quant("m-Q8_0", 8.1),
        ];
        let ranked = rank_quantizations(quants.clone(), Some(&input(&header, 8_190_735_360)), off);
        let names: Vec<&str> = ranked
            .iter()
            .map(|(quant, _)| quant.name.as_str())
            .collect();
        assert_eq!(names[..2], ["m-Q5_K_M", "m-Q4_K_M"]);

        let best = ranked[0].1.as_ref().unwrap();
        assert_eq!((best.placement, best.context), (Placement::Gpu, 40960));
        assert_eq!(best.quality_label(), "sehr gut");
        assert_eq!(
            best.required_bytes,
            gib(5.45) + best.context_bytes + VRAM_RESERVE
        );
        let fit = |name: &str| {
            let (_, fit) = ranked.iter().find(|(quant, _)| quant.name == name).unwrap();
            fit.clone().unwrap()
        };
        // Passt nur mit weniger Kontext, aber nicht unter 16k.
        assert_eq!(fit("m-Q8_0").placement, Placement::Gpu);
        assert!((MINIMUM_CONTEXT..40960).contains(&fit("m-Q8_0").context));
        assert_eq!(fit("m-BF16").placement, Placement::Split);
        assert_eq!(fit("m-BF16").context, 40960);

        // Eine große mmproj verschiebt die Grenze.
        let with_mmproj = FitInput {
            mmproj_bytes: gib(1.4),
            ..input(&header, 8_190_735_360)
        };
        let ranked = rank_quantizations(quants, Some(&with_mmproj), off);
        let (_, q8) = ranked.iter().find(|(q, _)| q.name == "m-Q8_0").unwrap();
        assert_eq!(q8.as_ref().unwrap().placement, Placement::Split);
    }

    #[test]
    fn moe_may_use_ram_while_dense_models_should_stay_on_the_gpu() {
        let dense = GgufHeader {
            context_length: Some(262_144),
            block_count: Some(48),
            head_count_kv: vec![2],
            ..qwen3_8b()
        };
        let moe = GgufHeader {
            expert_count: Some(128),
            ..dense.clone()
        };
        let quants = vec![quant("m-Q4_K_M", 8.4), quant("m-Q8_0", 14.7)];
        let best = |header: &GgufHeader| {
            let (quant, fit) =
                rank_quantizations(quants.clone(), Some(&input(header, 14_770_000_000)), off)
                    .swap_remove(0);
            (quant.name, fit.unwrap().placement)
        };
        assert_eq!(best(&dense), ("m-Q4_K_M".to_owned(), Placement::Gpu));
        assert_eq!(best(&moe), ("m-Q8_0".to_owned(), Placement::Split));

        // Auch MoE soll den RAM nicht unnötig bis zum Rand füllen.
        let large = vec![
            quant("m-Q4_K_M", 20.5),
            quant("m-Q5_K_M", 24.4),
            quant("m-Q8_0", 34.0),
        ];
        let ranked = rank_quantizations(large, Some(&input(&moe, 35_500_000_000)), off);
        assert_eq!(ranked[2].0.name, "m-Q8_0");
    }

    #[test]
    fn too_big_missing_or_implausible_values_are_not_ranked() {
        let header = qwen3_8b();
        let base = input(&header, 70_000_000_000);
        let one = |name: &str, size: f64, input: &FitInput| {
            rank_quantizations(vec![quant(name, size)], Some(input), off)
                .swap_remove(0)
                .1
        };
        let too_big = one("m-Q8_0", 70.0, &base).unwrap();
        assert_eq!(too_big.placement, Placement::TooBig);
        assert!(one("imatrix", 0.01, &base).is_none());
        let no_gpu = FitInput {
            memory: HostMemory::default(),
            ..base
        };
        assert!(one("m-Q4_K_M", 40.0, &no_gpu).is_none());
        let no_parameters = FitInput {
            parameters: None,
            ..base
        };
        assert!(one("m-Q4_K_M", 4.7, &no_parameters).is_some());
        assert!(one("ohne-bezeichnung", 4.7, &no_parameters).is_none());

        let ternary = one("m-Q2_0-mtp", 7.4, &input(&header, 27_000_000_000)).unwrap();
        assert!(ternary.quality_label().contains("Sonderformat"));

        let ranked = rank_quantizations(vec![quant("b", 1.0), quant("a", 2.0)], None, off);
        assert_eq!(ranked[0].0.name, "a", "ohne Angaben wie bisher nach Namen");
    }

    #[test]
    fn mtp_counts_only_when_enabled_and_short_contexts_are_accepted() {
        let header = GgufHeader {
            context_length: Some(8192),
            block_count: Some(37),
            mtp_layers: 1,
            ..qwen3_8b()
        };
        let input = input(&header, 8_190_735_360);
        let quants = || vec![quant("m-Q4_K_M", 4.7), quant("m-Q4_K_M-mtp", 4.75)];
        let addon = RemoteFile {
            path: "mtp-m.gguf".to_owned(),
            file_name: "mtp-m.gguf".to_owned(),
            size: gib(0.5),
            sha256: None,
        };
        let of = |ranked: &[(Quantization, Option<Fit>)], name: &str| {
            let (_, fit) = ranked.iter().find(|(quant, _)| quant.name == name).unwrap();
            fit.clone().unwrap()
        };

        let built_in = |quant: &Quantization| match quant.built_in_mtp {
            true => MtpChoice::BuiltIn,
            false => MtpChoice::Off,
        };
        let on = rank_quantizations(quants(), Some(&input), built_in);
        assert_eq!(
            on[0].0.name, "m-Q4_K_M-mtp",
            "MTP entscheidet bei Gleichstand"
        );
        let (with, without) = (of(&on, "m-Q4_K_M-mtp"), of(&on, "m-Q4_K_M"));
        assert_eq!((with.mtp, without.mtp), (true, false));
        assert!(with.context_bytes > without.context_bytes);
        assert_eq!((with.context, with.mtp_bytes), (8192, 0));

        let file = |_: &Quantization| MtpChoice::File(addon.clone());
        let separate = of(
            &rank_quantizations(quants(), Some(&input), file),
            "m-Q4_K_M",
        );
        assert_eq!(separate.mtp_bytes, gib(0.5));
        assert_eq!(separate.context_bytes, without.context_bytes);
        assert_eq!(separate.required_bytes, without.required_bytes + gib(0.5));
    }

    #[test]
    fn search_estimate_names_the_largest_fitting_labels() {
        let summary = RepoSummary {
            parameters: Some(8_190_735_360),
            quantizations: ["BF16", "PQ2_0", "Q4_K_M", "Q8_0"]
                .map(str::to_owned)
                .to_vec(),
            ..RepoSummary::default()
        };
        let rough = rough_fit(&summary, memory(11.0, 28.0)).unwrap();
        assert_eq!(rough.gpu.unwrap().0, "Q8_0");
        assert_eq!(rough.split.unwrap().0, "BF16");
        assert_eq!(rough.smallest.0, "Q4_K_M");
        let tiny = rough_fit(&summary, memory(4.0, 3.0)).unwrap();
        assert_eq!((tiny.gpu, tiny.split), (None, None));
        assert!(rough_fit(&summary, HostMemory::default()).is_none());
        assert!(rough_fit(&RepoSummary::default(), memory(11.0, 28.0)).is_none());
    }
}
