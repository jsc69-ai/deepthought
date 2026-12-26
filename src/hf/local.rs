//! Speicherbedarf bereits vorhandener Modelle, aus Dateigröße und GGUF-Kopf.

use super::*;

/// Angaben aus `models.ini` zu einem lokalen Modell.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalModel {
    pub model: PathBuf,
    /// Weitere Dateien, die mit in den VRAM kommen (`mmproj`, `model-draft`).
    pub extra: Vec<PathBuf>,
    /// `ctx-size`; `None`, wenn llama.cpp den Kontext selbst wählt.
    pub context: Option<u64>,
    pub cache: CacheTypes,
    /// Eingebautes MTP ist eingeschaltet.
    pub built_in_mtp: bool,
}

impl LocalModel {
    /// `value` liefert zu mehreren Schreibweisen einer Option ihren Wert.
    pub fn from_options<'a>(value: impl Fn(&[&str]) -> Option<&'a str>) -> Option<Self> {
        let model = value(&["model", "m"])?;
        let draft = value(&["model-draft", "md", "spec-draft-model"]);
        let extra = [value(&["mmproj", "mm"]), draft];
        Some(Self {
            model: PathBuf::from(model),
            extra: extra.into_iter().flatten().map(PathBuf::from).collect(),
            context: value(&["ctx-size", "c"])
                .and_then(|size| size.trim().parse().ok())
                .filter(|size| *size > 0),
            cache: CacheTypes::from_names(
                value(&["cache-type-k", "ctk"]),
                value(&["cache-type-v", "ctv"]),
            ),
            built_in_mtp: draft.is_none()
                && value(&["spec-type"]).is_some_and(|kind| kind.contains("mtp")),
        })
    }

    /// Dateien mit absolutem Pfad, die es nicht gibt oder die nicht lesbar sind.
    pub fn missing_files(&self) -> Vec<PathBuf> {
        let mut files = shard_paths(&self.model);
        files.extend(self.extra.iter().cloned());
        files.retain(|path| path.is_absolute() && File::open(path).is_err());
        files
    }
}

/// Geschätzter Bedarf, wenn das Modell ganz im VRAM liegt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VramNeed {
    pub file_bytes: u64,
    pub required_bytes: u64,
    /// `false`, wenn der Kontext nicht eingerechnet werden konnte; der
    /// Bedarf ist dann eine Untergrenze.
    pub with_context: bool,
}

/// `None`, wenn eine Datei fehlt oder ihr Pfad nicht absolut ist: Relative
/// Pfade gelten ab dem unbekannten Arbeitsverzeichnis des Routers.
pub fn local_vram_need(local: &LocalModel) -> Option<VramNeed> {
    let mut file_bytes = 0;
    for path in shard_paths(&local.model).iter().chain(&local.extra) {
        if !path.is_absolute() {
            return None;
        }
        file_bytes += fs::metadata(path).ok().filter(|meta| meta.is_file())?.len();
    }
    let context = local.context.and_then(|context| {
        let header = read_local_header(&local.model)?;
        context_bytes(&header, context, local.cache, local.built_in_mtp)
    });
    Some(VramNeed {
        file_bytes,
        required_bytes: file_bytes + context.unwrap_or(0) + VRAM_RESERVE,
        with_context: context.is_some(),
    })
}

/// Alle Teile eines Modells; `models.ini` nennt nur `...-00001-of-0000N.gguf`.
fn shard_paths(first: &Path) -> Vec<PathBuf> {
    let parts = || {
        let name = first.file_name()?.to_str()?;
        let (prefix, count) = name.strip_suffix(".gguf")?.rsplit_once("-00001-of-")?;
        let total: u32 = count.parse().ok().filter(|_| count.len() == 5)?;
        Some(
            (1..=total)
                .map(|part| first.with_file_name(format!("{prefix}-{part:05}-of-{count}.gguf")))
                .collect(),
        )
    };
    parts().unwrap_or_else(|| vec![first.to_owned()])
}

pub fn read_local_header(path: &Path) -> Option<GgufHeader> {
    let mut file = File::open(path).ok()?;
    let mut data = Vec::new();
    let mut limit = METADATA_CHUNK;
    loop {
        let missing = limit - data.len() as u64;
        let read = Read::by_ref(&mut file)
            .take(missing)
            .read_to_end(&mut data)
            .ok()?;
        match parse_gguf_header(&data) {
            GgufParse::Found(header) => return Some(*header),
            GgufParse::NeedMore if read as u64 == missing && limit < METADATA_LIMIT => {
                limit = (limit * 4).min(METADATA_LIMIT);
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gguf(numbers: &[(&str, u32)]) -> Vec<u8> {
        let string = |text: &str| {
            let mut out = (text.len() as u64).to_le_bytes().to_vec();
            out.extend(text.as_bytes());
            out
        };
        let mut data = b"GGUF".to_vec();
        data.extend(3u32.to_le_bytes());
        data.extend(0u64.to_le_bytes());
        data.extend((numbers.len() as u64 + 1).to_le_bytes());
        data.extend(string("general.architecture"));
        data.extend(8u32.to_le_bytes());
        data.extend(string("qwen3"));
        for (key, value) in numbers {
            data.extend(string(&format!("qwen3.{key}")));
            data.extend(4u32.to_le_bytes());
            data.extend(value.to_le_bytes());
        }
        data
    }

    fn local(model: PathBuf, context: Option<u64>) -> LocalModel {
        LocalModel {
            model,
            extra: Vec::new(),
            context,
            cache: CacheTypes::from_names(None, None),
            built_in_mtp: false,
        }
    }

    #[test]
    fn need_adds_shards_extras_and_context() {
        let directory = tempfile::TempDir::new().unwrap();
        let first = directory.path().join("m-00001-of-00002.gguf");
        let header = gguf(&[
            ("context_length", 40960),
            ("block_count", 36),
            ("attention.head_count", 32),
            ("attention.head_count_kv", 8),
            ("attention.key_length", 128),
            ("attention.value_length", 128),
        ]);
        fs::write(&first, &header).unwrap();
        let second = directory.path().join("m-00002-of-00002.gguf");
        assert_eq!(local_vram_need(&local(first.clone(), None)), None);
        fs::write(&second, [0; 100]).unwrap();
        let mmproj = directory.path().join("mmproj.gguf");
        fs::write(&mmproj, [0; 50]).unwrap();

        let mut model = local(first, Some(1000));
        model.extra.push(mmproj);
        let need = local_vram_need(&model).unwrap();
        assert_eq!(need.file_bytes, header.len() as u64 + 150);
        // 36 Schichten x 8 Köpfe x (128 + 128) x 2 Byte je Token.
        assert_eq!(
            need.required_bytes,
            need.file_bytes + 147_456_000 + VRAM_RESERVE
        );
        assert!(need.with_context);

        model.context = None;
        let need = local_vram_need(&model).unwrap();
        assert_eq!(need.required_bytes, need.file_bytes + VRAM_RESERVE);
        assert!(!need.with_context);
    }

    #[test]
    fn unreadable_header_gives_a_lower_bound_and_relative_paths_nothing() {
        let directory = tempfile::TempDir::new().unwrap();
        let path = directory.path().join("kein-gguf.gguf");
        fs::write(&path, "Text").unwrap();
        let need = local_vram_need(&local(path, Some(4096))).unwrap();
        assert!(!need.with_context);
        assert_eq!(local_vram_need(&local("m.gguf".into(), None)), None);
    }
}
