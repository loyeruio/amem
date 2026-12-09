use crate::config::sha256_hex;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, RwLock};

pub(crate) const MAX_PROMPT_CHARS: usize = 8000;

const DEFAULT_EXTRACTION: &str = "从会话中提取可长期复用的信息。优先关注有验证结果的排障根因和解法、明确的决定或约束，以及用户表达的稳定偏好和工作流纠正。";
const DEFAULT_MEMORY: &str = "保留能指导下一次工作的结论、适用条件和避坑点。纯进度、待办、未经核实的推测、寒暄和工具回执不必写入。";
const DEFAULT_WIKI: &str = "按主题把相关记忆合并为易查阅的条目。保留具体命令、路径、端口和错误码。有新证据推翻旧做法时，将旧做法原样移至「已废弃方案」。";
const EN_EXTRACTION: &str = "Extract information that will still help in later conversations. Prioritize verified causes and fixes, explicit decisions and constraints, and the user's durable preferences or corrections to a workflow.";
const EN_MEMORY: &str = "Keep conclusions, the conditions under which they apply, and mistakes to avoid. Skip status updates, to-do lists, unverified guesses, greetings, and raw tool output.";
const EN_WIKI: &str = "Group related memories into pages by topic. Keep exact commands, paths, ports, and error codes. When new evidence supersedes an earlier approach, move the original approach into a Superseded approaches section.";

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) enum PromptLanguage {
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "zh-CN")]
    Chinese,
}

impl PromptLanguage {
    pub(crate) fn text<'a>(self, english: &'a str, chinese: &'a str) -> &'a str {
        match self {
            Self::English => english,
            Self::Chinese => chinese,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct PromptInstructions {
    pub language: PromptLanguage,
    pub extraction: String,
    pub memory: String,
    pub wiki: String,
}

impl Default for PromptInstructions {
    fn default() -> Self {
        Self::defaults(PromptLanguage::default())
    }
}

impl PromptInstructions {
    pub(crate) fn defaults(language: PromptLanguage) -> Self {
        Self {
            language,
            extraction: language.text(EN_EXTRACTION, DEFAULT_EXTRACTION).into(),
            memory: language.text(EN_MEMORY, DEFAULT_MEMORY).into(),
            wiki: language.text(EN_WIKI, DEFAULT_WIKI).into(),
        }
    }

    pub(crate) fn localized(mut self, language: PromptLanguage) -> Self {
        for (current, english, chinese) in [
            (&mut self.extraction, EN_EXTRACTION, DEFAULT_EXTRACTION),
            (&mut self.memory, EN_MEMORY, DEFAULT_MEMORY),
            (&mut self.wiki, EN_WIKI, DEFAULT_WIKI),
        ] {
            if current.is_empty() || current.as_str() == english || current.as_str() == chinese {
                *current = language.text(english, chinese).into();
            }
        }
        self.language = language;
        self
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PromptUpdate {
    language: Option<PromptLanguage>,
    extraction: Option<String>,
    memory: Option<String>,
    wiki: Option<String>,
}

impl PromptInstructions {
    pub(crate) fn updated(self, update: PromptUpdate) -> Option<Self> {
        let language = update.language.unwrap_or(self.language);
        let mut updated = self.localized(language);
        let defaults = Self::defaults(language);
        for (current, next, default) in [
            (&mut updated.extraction, update.extraction, defaults.extraction.as_str()),
            (&mut updated.memory, update.memory, defaults.memory.as_str()),
            (&mut updated.wiki, update.wiki, defaults.wiki.as_str()),
        ] {
            if let Some(next) = next {
                let next = next.trim();
                if next.chars().take(MAX_PROMPT_CHARS + 1).count() > MAX_PROMPT_CHARS {
                    return None;
                }
                *current = if next.is_empty() { default } else { next }.into();
            }
        }
        Some(updated)
    }

    pub(crate) fn uses_custom_extraction(&self) -> bool {
        ![DEFAULT_EXTRACTION, EN_EXTRACTION].contains(&self.extraction.as_str())
            || ![DEFAULT_MEMORY, EN_MEMORY].contains(&self.memory.as_str())
    }

    pub(crate) fn annotation_revision(&self) -> Option<String> {
        // Keep the pre-localization fingerprint for stock text beside a custom instruction.
        let extraction = if self.extraction == EN_EXTRACTION { DEFAULT_EXTRACTION } else { self.extraction.as_str() };
        let memory = if self.memory == EN_MEMORY { DEFAULT_MEMORY } else { self.memory.as_str() };
        self.uses_custom_extraction().then(|| {
            sha256_hex(&format!(
                "{}:{}{}",
                extraction.len(),
                extraction,
                memory,
            ))
        })
    }
}

#[derive(Clone, Default)]
pub(crate) struct PromptSource(Arc<RwLock<PromptInstructions>>);

impl PromptSource {
    pub(crate) fn new(instructions: PromptInstructions) -> Self {
        let language = instructions.language;
        let instructions = instructions.localized(language);
        Self(Arc::new(RwLock::new(instructions)))
    }

    pub(crate) fn read(&self) -> PromptInstructions {
        self.0.read().expect("prompt instructions lock").clone()
    }

    pub(crate) fn replace(&self, instructions: PromptInstructions) {
        *self.0.write().expect("prompt instructions lock") = instructions;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn saved_wiki_instructions_preserve_annotation_progress() {
        let defaults: PromptInstructions = serde_json::from_value(json!({})).unwrap();
        let update = serde_json::from_value(json!({"wiki":"  用表格梳理过程。  "})).unwrap();
        let wiki = defaults.clone().updated(update).unwrap();
        assert_eq!(wiki.wiki, "用表格梳理过程。");
        assert_eq!(wiki.annotation_revision(), defaults.annotation_revision());
        let update = serde_json::from_value(json!({"extraction":"关注设计取舍。"})).unwrap();
        let edited = wiki.updated(update).unwrap();
        assert!(edited.annotation_revision().is_some());
        let reset = serde_json::from_value(json!({"extraction":" "})).unwrap();
        assert_eq!(edited.updated(reset).unwrap().annotation_revision(), None);
    }

    #[test]
    fn switching_default_language_preserves_custom_text_and_checkpoint() {
        let old = PromptInstructions {
            extraction: DEFAULT_EXTRACTION.into(),
            memory: EN_MEMORY.into(),
            wiki: "Use our verified decision format.".into(),
            ..Default::default()
        };
        let english = old.clone().localized(PromptLanguage::English);
        assert_eq!(english.extraction, EN_EXTRACTION);
        let update = serde_json::from_value(json!({"language":"zh-CN"})).unwrap();
        let chinese = english.updated(update).unwrap();
        assert_eq!(chinese.extraction, DEFAULT_EXTRACTION);
        assert_eq!(chinese.memory, DEFAULT_MEMORY);
        assert_eq!(chinese.wiki, old.wiki);
        assert_eq!(chinese.annotation_revision(), None);
        let update = serde_json::from_value(json!({"extraction":"Keep the decision rationale."})).unwrap();
        let custom = chinese.updated(update).unwrap();
        assert_eq!(
            custom.annotation_revision(),
            custom.clone().localized(PromptLanguage::English).annotation_revision(),
        );
    }
}
