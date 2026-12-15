use crate::engine::compressor::format_compact_line;
use crate::quality::redact;
use serde::{Deserialize, Serialize};

pub(super) const PREFIX: &str = "amem:explicit:v1:";

#[derive(Serialize, Deserialize)]
pub(crate) struct MemoryBody {
    pub full_content: String,
    pub context: Option<String>,
    pub gotcha: Option<String>,
    #[serde(default)]
    pub incomplete_fields: Vec<String>,
}

impl MemoryBody {
    pub fn encode(&self) -> anyhow::Result<String> {
        Ok(format!("{PREFIX}{}", serde_json::to_string(self)?))
    }

    pub(super) fn encoded(raw: Option<&str>) -> Option<&str> {
        raw.filter(|v| v.starts_with(PREFIX))
    }

    // Only explicit notes are eligible. Never use an arbitrary extraction
    // payload, source transcript or obsolete edit as the full text.
    pub(super) fn read(line: &str, raw: Option<&str>) -> Option<Self> {
        if let Some(json) = raw.and_then(|s| s.strip_prefix(PREFIX)) {
            if let Ok(body) = serde_json::from_str::<Self>(json) {
                return Some(body);
            }
        }
        let (code, tail) = line.split_once(" F:")?;
        let fact = tail.split(" | ").next()?;
        let field = |k| tail.split(" | ").skip(1).find_map(|x| x.strip_prefix(k));
        let mut incomplete_fields = vec![];
        let content = match raw {
            Some(v)
                if !v.starts_with(PREFIX)
                    && format_compact_line(code, v, None, None, None)
                        == format!("{code} F:{fact}") =>
            {
                v
            }
            _ => {
                if fact.ends_with('…') {
                    incomplete_fields.push("full_content".into());
                }
                fact
            }
        };
        let mut optional = |key, name: &str| {
            field(key).map(|v| {
                if v.ends_with('…') {
                    incomplete_fields.push(name.into());
                }
                redact(v).into_owned()
            })
        };
        Some(Self {
            full_content: redact(content).into_owned(),
            context: optional("C:", "context"),
            gotcha: optional("G:", "gotcha"),
            incomplete_fields,
        })
    }
}
