use super::{editorial::SharePrivacy, pi::ReadQuote, AgentImpression, RawSynthesis};
use crate::{
    config::{data_dir, sha256_hex},
    quality::redact,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{collections::BTreeMap, fs, io::Write, path::PathBuf};
use ulid::Ulid;

const MAX_SECTION_BYTES: usize = 20_000;
const MAX_EVIDENCE_TURNS: usize = 160;
const COPY_REVISION: u32 = 11;
const SECTIONS: &[&str] = &["notes", "portrait", "roundtable", "guidelines"];
pub(super) const FINAL_SECTIONS: &[&str] = &["roundtable", "portrait", "guidelines"];

pub(super) const READ: &str = "profile_workspace_read";
pub(super) const SAVE: &str = "profile_workspace_save";

const PORTRAIT_FIELDS: &[&str] = &[
    "voice_style",
    "persona_title",
    "one_liner",
    "share_summary",
    "signature_quotes",
    "signature_quote",
    "signature_session_id",
    "signature_turn_index",
    "synthesis_summary",
    "identity_tags",
    "mbti_archetype",
];

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Checkpoint {
    model: String,
    reuse_evidence: bool,
    copy_revision: u32,
    card_prompt_revision: String,
    perspectives_revision: String,
    previous_copy: BTreeMap<String, Value>,
    impressions: Vec<AgentImpression>,
    evidence: Vec<ReadQuote>,
    sections: BTreeMap<String, Value>,
}

pub(super) struct Workspace {
    file: PathBuf,
    chinese: bool,
    checkpoint: Checkpoint,
}

impl Workspace {
    pub(super) fn exists(zh: bool) -> bool {
        Self::path(zh).is_file()
    }

    pub(super) fn uses_existing_evidence(zh: bool, model: &str) -> bool {
        fs::read(Self::path(zh))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Checkpoint>(&bytes).ok())
            .is_some_and(|draft| draft.model == model && draft.reuse_evidence)
    }

    fn path(zh: bool) -> PathBuf {
        data_dir().join(if zh {
            "personal-insights-draft.zh-CN.json"
        } else {
            "personal-insights-draft.en.json"
        })
    }

    pub(super) fn load(
        zh: bool,
        model: &str,
        reuse_evidence: bool,
        card_instructions: &str,
        perspectives: String,
    ) -> Self {
        let mut workspace = Self::open(Self::path(zh), model, reuse_evidence);
        workspace.chinese = zh;
        workspace.use_perspectives(perspectives);
        if workspace.checkpoint.copy_revision != COPY_REVISION {
            for section in ["portrait", "roundtable"] {
                if let Some(copy) = workspace.checkpoint.sections.remove(section) {
                    workspace
                        .checkpoint
                        .previous_copy
                        .insert(section.to_owned(), copy);
                }
            }
            workspace.checkpoint.copy_revision = COPY_REVISION;
        }
        workspace.use_card_instructions(card_instructions);
        workspace
    }

    fn use_perspectives(&mut self, revision: String) {
        let saved = &mut self.checkpoint;
        if saved.perspectives_revision != revision {
            // Notes, researched summaries and previous drafts can all carry a withdrawn reading.
            *saved = Checkpoint {
                model: saved.model.clone(),
                reuse_evidence: saved.reuse_evidence,
                perspectives_revision: revision,
                ..Checkpoint::default()
            };
        }
    }

    pub(super) fn grounded_comments(&self, agents: &[Value]) -> Vec<Value> {
        let Some(cards) = self
            .checkpoint
            .sections
            .get("roundtable")
            .and_then(|round| round["cards"].as_array())
        else {
            return Vec::new();
        };
        cards.iter().filter_map(|card| {
            let agent = card["agent"].as_str()?;
            let id = card["evidence_session_id"].as_str()?;
            let index = card["evidence_turn_index"].as_u64()?;
            let turns = agents.iter().find(|a| a["agent"] == agent)?["verified_user_turns"].as_array()?;
            turns.iter().find(|turn| turn["session_id"] == id && turn["turn_index"] == index)?;
            Some(json!({"agent":agent, "comment":card["card_comment"].as_str()?.chars().take(240).collect::<String>(),
                "session_id":id, "turn_index":index}))
        }).take(6).collect()
    }

    fn use_card_instructions(&mut self, instructions: &str) {
        let revision = sha256_hex(instructions);
        if self.checkpoint.card_prompt_revision != revision {
            self.checkpoint.sections.remove("roundtable");
            self.checkpoint.card_prompt_revision = revision;
        }
    }

    fn open(file: PathBuf, model: &str, reuse_evidence: bool) -> Self {
        let checkpoint = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Checkpoint>(&bytes).ok())
            .filter(|draft| draft.model == model && draft.reuse_evidence == reuse_evidence)
            .unwrap_or_else(|| Checkpoint {
                model: model.to_owned(),
                reuse_evidence,
                ..Checkpoint::default()
            });
        Self {
            file,
            chinese: false,
            checkpoint,
        }
    }

    pub(super) fn impressions(&self) -> &[AgentImpression] {
        &self.checkpoint.impressions
    }

    pub(super) fn evidence(&self) -> &[ReadQuote] {
        &self.checkpoint.evidence
    }

    pub(super) fn save_impression(
        &mut self,
        impression: AgentImpression,
        evidence: Vec<ReadQuote>,
    ) -> Result<()> {
        self.checkpoint.impressions.push(impression);
        self.remember(evidence);
        self.persist()
    }

    pub(super) fn remember(&mut self, evidence: impl IntoIterator<Item = ReadQuote>) {
        for quote in evidence {
            if !quote.is_user
                || self.checkpoint.evidence.iter().any(|old| {
                    old.session_id == quote.session_id
                        && old.turn_index == quote.turn_index
                        && old.text.contains(&quote.text)
                })
            {
                continue;
            }
            self.checkpoint.evidence.push(quote);
        }
        let excess = self
            .checkpoint
            .evidence
            .len()
            .saturating_sub(MAX_EVIDENCE_TURNS);
        self.checkpoint.evidence.drain(..excess);
    }

    pub(super) fn save_evidence(&mut self, evidence: Vec<ReadQuote>) -> Result<()> {
        self.remember(evidence);
        self.persist()
    }

    pub(super) fn section_names(&self) -> Vec<&str> {
        self.checkpoint
            .sections
            .keys()
            .map(String::as_str)
            .collect()
    }

    pub(super) fn previous_copy(&self, section: &str) -> Option<&Value> {
        self.checkpoint.previous_copy.get(section)
    }

    pub(super) fn has_section(&self, section: &str) -> bool {
        self.checkpoint.sections.contains_key(section)
    }

    pub(super) fn completed_sections(&self) -> usize {
        FINAL_SECTIONS
            .iter()
            .filter(|section| self.has_section(section))
            .count()
    }

    pub(super) fn tool_definitions() -> [Value; 2] {
        [
            json!({
                "name": READ, "description": "Read a saved profile draft section, or list the available sections when omitted.",
                "inputSchema": {"type":"object", "properties":{"section":{"type":"string","enum":SECTIONS}}}
            }),
            json!({
                "name": SAVE, "description": "Persist or revise one profile draft section locally. notes is plain text; portrait, roundtable and guidelines each take a JSON object encoded as a string.",
                "inputSchema": {"type":"object", "properties":{
                    "section":{"type":"string","enum":SECTIONS}, "content":{"type":"string"}
                }, "required":["section","content"]}
            }),
        ]
    }

    pub(super) fn call(
        &mut self,
        name: &str,
        args: &Value,
        privacy: &SharePrivacy,
    ) -> Result<String> {
        let section = args["section"].as_str();
        if name == READ {
            return Ok(match section {
                Some(section) => {
                    json!({"section": section, "content": self.checkpoint.sections.get(section)})
                }
                None => json!({"saved_sections": self.section_names()}),
            }
            .to_string());
        }
        let section = section
            .filter(|section| SECTIONS.contains(section))
            .context("Unknown draft section")?;
        let content = args["content"].as_str().context("A draft requires text")?;
        ensure!(
            content.len() <= MAX_SECTION_BYTES,
            "Draft section is too large"
        );
        let safe = redact(content);
        let value = if section == "notes" {
            Value::String(safe.into_owned())
        } else {
            let value: Value =
                serde_json::from_str(&safe).context("Write this section as one JSON object")?;
            let Value::Object(mut object) = value else {
                anyhow::bail!("Write this section as one JSON object")
            };
            match section {
                "portrait" => {
                    for field in [
                        "persona_title",
                        "one_liner",
                        "share_summary",
                        "synthesis_summary",
                    ] {
                        ensure!(
                            object
                                .get(field)
                                .and_then(Value::as_str)
                                .is_some_and(|text| !text.trim().is_empty()),
                            "Missing portrait field: {field}"
                        );
                    }
                    privacy.validate_portrait(&object, self.chinese)?;
                }
                "roundtable" => {
                    let cards = object
                        .get_mut("cards")
                        .and_then(Value::as_array_mut)
                        .context("Roundtable needs a cards array")?;
                    if !cards.is_empty() {
                        // Keep valid cards when an unrelated comment has to be omitted.
                        let mut first_error = None;
                        cards.retain(|card| {
                            match privacy
                                .validate_roundtable(std::slice::from_ref(card), self.chinese)
                            {
                                Ok(()) => true,
                                Err(error) => {
                                    first_error.get_or_insert(error);
                                    false
                                }
                            }
                        });
                        if cards.is_empty() {
                            return Err(first_error.expect("nonempty roundtable had no valid card"));
                        }
                    }
                }
                "guidelines" => ensure!(
                    object.get("guidelines").is_some_and(Value::is_array),
                    "Guidelines needs a guidelines array"
                ),
                _ => unreachable!(),
            }
            let fields = match section {
                "portrait" => PORTRAIT_FIELDS,
                "roundtable" => &["cards"],
                "guidelines" => &["guidelines"],
                _ => unreachable!(),
            };
            let scoped = Value::Object(
                object
                    .iter()
                    .filter(|(key, _)| fields.contains(&key.as_str()))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            );
            serde_json::from_value::<RawSynthesis>(scoped.clone())
                .context("Draft field types do not match the profile schema")?;
            scoped
        };
        let previous = self.checkpoint.sections.insert(section.to_owned(), value);
        if let Err(error) = self.persist() {
            if let Some(previous) = previous {
                self.checkpoint
                    .sections
                    .insert(section.to_owned(), previous);
            } else {
                self.checkpoint.sections.remove(section);
            }
            return Err(error);
        }
        Ok(json!({"saved":section,"saved_sections":self.section_names()}).to_string())
    }

    pub(super) fn synthesis(&self) -> Option<RawSynthesis> {
        let mut combined = Map::new();
        for (section, keys) in [
            ("portrait", PORTRAIT_FIELDS),
            ("roundtable", &["cards"][..]),
            ("guidelines", &["guidelines"][..]),
        ] {
            let values = self.checkpoint.sections.get(section)?.as_object()?;
            combined.extend(keys.iter().filter_map(|key| {
                values
                    .get(*key)
                    .map(|value| (key.to_string(), value.clone()))
            }));
        }
        serde_json::from_value(Value::Object(combined)).ok()
    }

    fn persist(&self) -> Result<()> {
        let temporary = self.file.with_extension(format!("{}.tmp", Ulid::new()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let result = (|| -> Result<()> {
            let mut file = options.open(&temporary)?;
            serde_json::to_writer(&mut file, &self.checkpoint)?;
            file.flush()?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &self.file)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }

    pub(super) fn finish(&self) -> Result<()> {
        match fs::remove_file(&self.file) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_card_instructions_refresh_only_the_roundtable_draft() {
        let path = std::env::temp_dir().join(format!("amem-persona-{}.json", Ulid::new()));
        let mut workspace = Workspace::open(path.clone(), "test", true);
        workspace.use_card_instructions("first draft style");
        for section in SECTIONS {
            workspace
                .checkpoint
                .sections
                .insert((*section).into(), json!({}));
        }
        workspace.persist().unwrap();
        let mut resumed = Workspace::open(path, "test", true);
        resumed.use_card_instructions("first draft style");
        assert_eq!(resumed.completed_sections(), 3);
        resumed.use_card_instructions("different style");
        assert_eq!(
            resumed.section_names(),
            vec!["guidelines", "notes", "portrait"]
        );
        assert!(resumed.synthesis().is_none());
        resumed.finish().unwrap();
    }

    #[test]
    fn resumes_partial_sections_and_keeps_unrelated_fields_out() {
        let path = std::env::temp_dir().join(format!("amem-persona-{}.json", Ulid::new()));
        let mut workspace = Workspace::open(path.clone(), "test", true);
        let privacy =
            SharePrivacy::new(&crate::storage::sqlite::profile_corpus::ProfileCorpus::default());
        let write = |ws: &mut Workspace, section, content: Value| {
            ws.call(
                SAVE,
                &json!({"section":section,"content":content.to_string()}),
                &privacy,
            )
        };
        write(
            &mut workspace,
            "portrait",
            json!({
                "persona_title":"Calm builder",
                "one_liner":"You ask for clear facts before touching a line.",
                "share_summary":"Across hundreds of talks, you stay calm and hate bluffing.",
                "synthesis_summary":"Private summary",
                "guidelines":[{}]
            }),
        )
        .unwrap();
        assert!(workspace.synthesis().is_none());
        let too_long = json!({"cards":[{
            "agent":"codex","angle":"partner","role_badge":"Teammate","evidence_session_id":"test",
            "card_comment":"This line exceeds the character cap. ".repeat(8)
        }]});
        assert!(write(&mut workspace, "roundtable", too_long)
            .unwrap_err()
            .to_string()
            .contains("complete"));
        let third_person = json!({"cards":[{
            "agent":"codex","angle":"partner","role_badge":"Teammate","evidence_session_id":"test",
            "card_comment":"Codex thinks you like checking facts.", "private_summary":"This user checks results."
        }]});
        assert!(write(&mut workspace, "roundtable", third_person.clone())
            .unwrap_err()
            .to_string()
            .contains("private_summary"));
        let mut resumed = Workspace::open(path.clone(), "test", true);
        assert!(resumed
            .call(READ, &json!({"section":"portrait"}), &privacy)
            .unwrap()
            .contains("Calm builder"));
        assert!(Workspace::open(path.clone(), "another model", true)
            .section_names()
            .is_empty());
        let mixed = json!({"cards":[third_person["cards"][0].clone(), {
            "agent":"codex", "angle":"partner", "evidence_session_id":"session", "evidence_turn_index":2,
            "card_comment":"I see how much you care about the next person who has to make sense of the work.",
            "private_summary":"You asked me to leave a written handoff."
        }]});
        write(&mut resumed, "roundtable", mixed).unwrap();
        let saved = resumed
            .call(READ, &json!({"section":"roundtable"}), &privacy)
            .unwrap();
        let saved: Value = serde_json::from_str(&saved).unwrap();
        let cards = saved["content"]["cards"].as_array().unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0]["evidence_turn_index"], 2);
        write(&mut resumed, "guidelines", json!({"guidelines":[]})).unwrap();
        assert!(resumed.synthesis().unwrap().guidelines.is_empty());
        assert!(resumed
            .call(
                SAVE,
                &json!({"section":"../elsewhere","content":"anything"}),
                &privacy
            )
            .is_err());
        resumed.finish().unwrap();
        assert!(!path.exists());
    }
}
