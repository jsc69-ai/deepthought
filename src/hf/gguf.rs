//! Minimaler GGUF-Kopfparser für die Kontextlänge.

// ---------------------------------------------------------------------------
// GGUF-Kopf (Kontextlänge)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GgufParse {
    Found(Option<u64>),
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

    pub(super) fn value(
        &mut self,
        value_type: u32,
        depth: u32,
        capture: bool,
    ) -> Result<Option<u64>, Step> {
        if depth > 4 {
            return Err(Step::Invalid);
        }
        let integer = match value_type {
            0 => Some(u64::from(self.u8()?)),
            1 => {
                let value = self.u8()? as i8;
                (value >= 0).then_some(value as u64)
            }
            2 => Some(u64::from(self.u16()?)),
            3 => {
                let value = self.u16()? as i16;
                (value >= 0).then_some(value as u64)
            }
            4 => Some(u64::from(self.u32()?)),
            5 => {
                let value = self.u32()? as i32;
                (value >= 0).then_some(value as u64)
            }
            6 => {
                self.bytes(4)?;
                None
            }
            7 => {
                let byte = self.u8()?;
                if byte > 1 {
                    return Err(Step::Invalid);
                }
                None
            }
            8 => {
                let _value = self.string()?;
                None
            }
            9 => {
                let element_type = self.u32()?;
                let count = self.u64()?;
                if count > 10_000_000 {
                    return Err(Step::Invalid);
                }
                for _ in 0..count {
                    self.value(element_type, depth + 1, false)?;
                }
                None
            }
            10 => Some(self.u64()?),
            11 => {
                let value = self.u64()? as i64;
                (value >= 0).then_some(value as u64)
            }
            12 => {
                self.bytes(8)?;
                None
            }
            _ => return Err(Step::Invalid),
        };
        let integer = integer.filter(|value| *value > 0);
        if capture { Ok(integer) } else { Ok(None) }
    }
}

pub(super) type ParsedGgufHeader = (Option<String>, Vec<(String, u64)>);

pub(super) fn parse_gguf_context(data: &[u8]) -> GgufParse {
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
    let mut cursor = GgufCursor { data, position: 4 };
    let version = match cursor.u32() {
        Ok(version) => version,
        Err(Step::NeedMore) => return GgufParse::NeedMore,
        Err(Step::Invalid) => return GgufParse::Invalid,
    };
    if version != 2 && version != 3 {
        return GgufParse::Invalid;
    }
    let parse = (|| -> Result<ParsedGgufHeader, Step> {
        let _tensor_count = cursor.u64()?;
        let kv_count = cursor.u64()?;
        if kv_count > 1_000_000 {
            return Err(Step::Invalid);
        }
        let mut architecture = None;
        let mut contexts = Vec::new();
        for _ in 0..kv_count {
            let key = cursor.string()?.to_owned();
            let value_type = cursor.u32()?;
            if key == "general.architecture" && value_type == 8 {
                architecture = Some(cursor.string()?.to_owned());
            } else if key == "general.context_length" || key.ends_with(".context_length") {
                if let Some(value) = cursor.value(value_type, 0, true)? {
                    contexts.push((key, value));
                }
            } else {
                cursor.value(value_type, 0, false)?;
            }
        }
        Ok((architecture, contexts))
    })();
    let (architecture, contexts) = match parse {
        Ok(result) => result,
        Err(Step::NeedMore) => return GgufParse::NeedMore,
        Err(Step::Invalid) => return GgufParse::Invalid,
    };
    let preferred = architecture
        .as_deref()
        .map(|architecture| format!("{architecture}.context_length"))
        .and_then(|key| {
            contexts
                .iter()
                .find(|(candidate, _)| *candidate == key)
                .map(|(_, value)| *value)
        });
    let fallback = contexts
        .iter()
        .find(|(key, _)| key == "general.context_length")
        .or_else(|| contexts.first())
        .map(|(_, value)| *value);
    GgufParse::Found(preferred.or(fallback))
}
