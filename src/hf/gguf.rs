//! Minimaler GGUF-Kopfparser für Kontextlänge und Speicherbedarf.

/// Angaben zum Modellaufbau. Listen haben einen Eintrag je Schicht oder einen
/// einzigen für alle; leer heißt „keine Angabe“.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GgufHeader {
    pub architecture: Option<String>,
    pub context_length: Option<u64>,
    pub block_count: Option<u64>,
    pub embedding_length: Option<u64>,
    pub head_count: Vec<u64>,
    pub head_count_kv: Vec<u64>,
    pub key_length: Option<u64>,
    pub value_length: Option<u64>,
    /// 1 für rekurrente Schichten, die keinen Kontext speichern.
    pub recurrent_layers: Vec<u64>,
    /// Jede n-te Schicht hat vollen Kontext, die übrigen sind rekurrent.
    pub full_attention_interval: Option<u64>,
    pub sliding_window: Option<u64>,
    /// 1 für Schichten mit begrenztem Fenster, oder ein einzelnes Intervall.
    pub sliding_window_pattern: Vec<u64>,
    pub expert_count: Option<u64>,
    /// Zusätzliche Schichten zur Vorhersage mehrerer Token (MTP).
    pub mtp_layers: u64,
}

impl GgufHeader {
    /// Mixture of Experts.
    pub fn is_moe(&self) -> bool {
        self.expert_count.is_some_and(|count| count > 1)
    }
}

/// Mehr Schichten hat kein Modell; längere Listen (Wortlisten) entfallen.
const MAX_CAPTURED_VALUES: u64 = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GgufParse {
    Found(Box<GgufHeader>),
    NeedMore,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    NeedMore,
    Invalid,
}

pub(super) struct GgufCursor<'a> {
    pub(super) data: &'a [u8],
    pub(super) position: usize,
}

impl<'a> GgufCursor<'a> {
    pub(super) fn bytes(&mut self, count: usize) -> Result<&'a [u8], Step> {
        let end = self.position.checked_add(count).ok_or(Step::Invalid)?;
        if end > self.data.len() {
            return Err(Step::NeedMore);
        }
        let slice = &self.data[self.position..end];
        self.position = end;
        Ok(slice)
    }

    pub(super) fn u8(&mut self) -> Result<u8, Step> {
        Ok(self.bytes(1)?[0])
    }

    pub(super) fn u16(&mut self) -> Result<u16, Step> {
        let bytes = self.bytes(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    pub(super) fn u32(&mut self) -> Result<u32, Step> {
        let bytes = self.bytes(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub(super) fn u64(&mut self) -> Result<u64, Step> {
        let bytes = self.bytes(8)?;
        let mut array = [0u8; 8];
        array.copy_from_slice(bytes);
        Ok(u64::from_le_bytes(array))
    }

    pub(super) fn string(&mut self) -> Result<&'a str, Step> {
        let length = self.u64()?;
        let length = usize::try_from(length).map_err(|_| Step::Invalid)?;
        if length > 16 * 1024 * 1024 {
            return Err(Step::Invalid);
        }
        let bytes = self.bytes(length)?;
        std::str::from_utf8(bytes).map_err(|_| Step::Invalid)
    }

    /// Überspringt einen Wert. Mit `captured` werden ganze Zahlen und
    /// Wahrheitswerte gesammelt, auch aus kurzen Listen; negative gelten als 0.
    pub(super) fn value(
        &mut self,
        value_type: u32,
        depth: u32,
        mut captured: Option<&mut Vec<u64>>,
    ) -> Result<(), Step> {
        if depth > 4 {
            return Err(Step::Invalid);
        }
        let number = match value_type {
            0 => u64::from(self.u8()?),
            1 => u64::try_from(self.u8()? as i8).unwrap_or(0),
            2 => u64::from(self.u16()?),
            3 => u64::try_from(self.u16()? as i16).unwrap_or(0),
            4 => u64::from(self.u32()?),
            5 => u64::try_from(self.u32()? as i32).unwrap_or(0),
            7 => match self.u8()? {
                byte @ (0 | 1) => u64::from(byte),
                _ => return Err(Step::Invalid),
            },
            10 => self.u64()?,
            11 => u64::try_from(self.u64()? as i64).unwrap_or(0),
            6 => return self.bytes(4).map(|_| ()),
            8 => return self.string().map(|_| ()),
            12 => return self.bytes(8).map(|_| ()),
            9 => {
                let element_type = self.u32()?;
                let count = self.u64()?;
                if count > 10_000_000 {
                    return Err(Step::Invalid);
                }
                if count > MAX_CAPTURED_VALUES {
                    captured = None;
                }
                for _ in 0..count {
                    self.value(element_type, depth + 1, captured.as_deref_mut())?;
                }
                return Ok(());
            }
            _ => return Err(Step::Invalid),
        };
        if let Some(captured) = captured {
            captured.push(number);
        }
        Ok(())
    }
}

/// Liest den Kopf bis zu den Wortlisten (`tokenizer.*`), die nur Platz kosten.
/// Endet `data` vorher, genügt es, wenn der Modellaufbau schon bekannt ist.
pub(super) fn parse_gguf_header(data: &[u8]) -> GgufParse {
    if data.len() < 4 {
        return if b"GGUF".starts_with(data) {
            GgufParse::NeedMore
        } else {
            GgufParse::Invalid
        };
    }
    if &data[..4] != b"GGUF" {
        return GgufParse::Invalid;
    }
    let mut fields = Vec::new();
    let mut architecture = None;
    let result = read_fields(data, &mut architecture, &mut fields);
    if result == Err(Step::Invalid) {
        return GgufParse::Invalid;
    }
    let header = build_header(architecture, &fields);
    let complete = header.context_length.is_some() && header.block_count.is_some();
    if result.is_ok() || complete {
        GgufParse::Found(Box::new(header))
    } else {
        GgufParse::NeedMore
    }
}

type NumberFields = Vec<(String, Vec<u64>)>;

fn read_fields(
    data: &[u8],
    architecture: &mut Option<String>,
    fields: &mut NumberFields,
) -> Result<(), Step> {
    let mut cursor = GgufCursor { data, position: 4 };
    if !matches!(cursor.u32()?, 2 | 3) {
        return Err(Step::Invalid);
    }
    let _tensor_count = cursor.u64()?;
    let count = cursor.u64()?;
    if count > 1_000_000 {
        return Err(Step::Invalid);
    }
    for _ in 0..count {
        let key = cursor.string()?;
        let value_type = cursor.u32()?;
        if key == "general.architecture" && value_type == 8 {
            *architecture = Some(cursor.string()?.to_owned());
            continue;
        }
        let has_context = || {
            fields
                .iter()
                .any(|(key, _)| key.ends_with(".context_length"))
        };
        if key.starts_with("tokenizer.") && has_context() {
            return Ok(());
        }
        let mut numbers = Vec::new();
        cursor.value(value_type, 0, Some(&mut numbers))?;
        if !numbers.is_empty() {
            fields.push((key.to_owned(), numbers));
        }
    }
    Ok(())
}

fn build_header(architecture: Option<String>, fields: &NumberFields) -> GgufHeader {
    let prefix = architecture.as_deref().unwrap_or("general").to_owned();
    let list = |name: &str| {
        let wanted = format!("{prefix}.{name}");
        fields
            .iter()
            .find(|(key, _)| *key == wanted)
            .map(|(_, numbers)| numbers.clone())
            .unwrap_or_default()
    };
    let number = |name: &str| list(name).first().copied().filter(|value| *value > 0);
    let any_context = || {
        let of = |wanted: &dyn Fn(&str) -> bool| {
            fields
                .iter()
                .filter(|(key, _)| wanted(key))
                .find_map(|(_, numbers)| numbers.first().copied().filter(|value| *value > 0))
        };
        of(&|key| key == "general.context_length")
            .or_else(|| of(&|key| key.ends_with(".context_length")))
    };
    GgufHeader {
        context_length: number("context_length").or_else(any_context),
        block_count: number("block_count"),
        embedding_length: number("embedding_length"),
        head_count: list("attention.head_count"),
        head_count_kv: list("attention.head_count_kv"),
        key_length: number("attention.key_length"),
        value_length: number("attention.value_length"),
        recurrent_layers: list("attention.recurrent_layers"),
        full_attention_interval: number("full_attention_interval"),
        sliding_window: number("attention.sliding_window"),
        sliding_window_pattern: list("attention.sliding_window_pattern"),
        expert_count: number("expert_count"),
        mtp_layers: number("nextn_predict_layers").unwrap_or(0),
        architecture,
    }
}
