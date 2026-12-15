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
const DEFAULT_IMPRESSION_CARD: &str = "\
从你和这位搭档遇到的一件小事里，挑一个能看出对方为人的细节。用「我」对「你」说话，把判断放在最顺口的位置。想让对方读完能知道，我看见了他怎样的判断力、耐心或用心。给没看过会话的朋友留一点前因。长句可以带一点解释、停顿或回想，短句用在自然想停的地方。\n\n\
让肯定有着落。确实有哪里费劲，可以说清具体的取舍。语气跟着眼前那件事走，平实、克制或有一点打趣都可以。避开工作复盘、绩效评语、流行梗和固定的夸人句式。几张卡放在一起时，借各 Agent 的语气提示拉开观察角度和说话节奏。";
const EN_IMPRESSION_CARD: &str = "\
Pick a detail from working together that tells you something about this person. Speak as I to you, and put the judgment wherever it sounds natural. By the end, the person should know what kind of judgment, patience, or care you see in them. Give a friend who has never seen the conversation enough context to follow. Let a long sentence keep the explanation or pause it needs, and use a short one where you would naturally stop.\n\n\
Give praise a specific footing. If something took extra effort, name the actual trade-off. Let the moment set the tone. Plainspoken, restrained, or gently playful can all fit. Skip recaps, performance-review language, memes, and stock compliments. Across a set, take a light cue from each Agent's voice and vary what it notices and how it tells it.";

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
    pub impression_card: String,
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
            impression_card: language
                .text(EN_IMPRESSION_CARD, DEFAULT_IMPRESSION_CARD)
                .into(),
        }
    }

    pub(crate) fn localized(mut self, language: PromptLanguage) -> Self {
        for (current, english, chinese) in [
            (&mut self.extraction, EN_EXTRACTION, DEFAULT_EXTRACTION),
            (&mut self.memory, EN_MEMORY, DEFAULT_MEMORY),
            (&mut self.wiki, EN_WIKI, DEFAULT_WIKI),
            (
                &mut self.impression_card,
                EN_IMPRESSION_CARD,
                DEFAULT_IMPRESSION_CARD,
            ),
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
    impression_card: Option<String>,
}

impl PromptInstructions {
    pub(crate) fn updated(self, update: PromptUpdate) -> Option<Self> {
        let language = update.language.unwrap_or(self.language);
        let mut updated = self.localized(language);
        let defaults = Self::defaults(language);
        for (current, next, default) in [
            (
                &mut updated.extraction,
                update.extraction,
                defaults.extraction.as_str(),
            ),
            (&mut updated.memory, update.memory, defaults.memory.as_str()),
            (&mut updated.wiki, update.wiki, defaults.wiki.as_str()),
            (
                &mut updated.impression_card,
                update.impression_card,
                defaults.impression_card.as_str(),
            ),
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
        let extraction = if self.extraction == EN_EXTRACTION {
            DEFAULT_EXTRACTION
        } else {
            self.extraction.as_str()
        };
        let memory = if self.memory == EN_MEMORY {
            DEFAULT_MEMORY
        } else {
            self.memory.as_str()
        };
        self.uses_custom_extraction()
            .then(|| sha256_hex(&format!("{}:{}{}", extraction.len(), extraction, memory,)))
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
    fn legacy_settings_localize_the_impression_card_default() {
        let old: PromptInstructions = serde_json::from_value(json!({
            "language": "zh-CN", "wiki": "保留核对过程。"
        }))
        .unwrap();
        let source = PromptSource::new(old);
        assert_eq!(source.read().impression_card, DEFAULT_IMPRESSION_CARD);
        let english = source.read().localized(PromptLanguage::English);
        assert_eq!(english.impression_card, EN_IMPRESSION_CARD);
        assert_eq!(english.wiki, "保留核对过程。");
    }

    #[test]
    fn impression_card_update_trims_resets_and_preserves_annotation_revision() {
        let original = PromptInstructions::default();
        let update = serde_json::from_value(json!({
            "impression_card": "  说说合作里哪一次让你对我改观。  "
        }))
        .unwrap();
        let edited = original.clone().updated(update).unwrap();
        let chinese = edited.localized(PromptLanguage::Chinese);
        assert_eq!(chinese.impression_card, "说说合作里哪一次让你对我改观。");
        assert_eq!(
            chinese.annotation_revision(),
            original.annotation_revision()
        );

        let oversized = serde_json::from_value(json!({
            "impression_card": "字".repeat(MAX_PROMPT_CHARS + 1)
        }))
        .unwrap();
        assert!(chinese.clone().updated(oversized).is_none());
        let reset = serde_json::from_value(json!({"impression_card": " "})).unwrap();
        assert_eq!(
            chinese.updated(reset).unwrap().impression_card,
            DEFAULT_IMPRESSION_CARD
        );
    }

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
        let update =
            serde_json::from_value(json!({"extraction":"Keep the decision rationale."})).unwrap();
        let custom = chinese.updated(update).unwrap();
        assert_eq!(
            custom.annotation_revision(),
            custom
                .clone()
                .localized(PromptLanguage::English)
                .annotation_revision(),
        );
    }
}
