use super::redact_insight as redact;
use super::{pi::ReadQuote, EvidenceRef, PersonalInsightsStore};
use crate::storage::sqlite::profile_corpus::{clean_display_snippet, ProfileCorpus};
use anyhow::{bail, ensure, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

// Rank moments, never people. Count each kind of cue once, so repeating a
// demand (or adding exclamation marks) cannot drown out a quiet change of mind.
pub(super) fn moment_score(text: &str) -> u8 {
    let lower = text.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let reaction = any(&[
        "受够",
        "不敢相信",
        "没想到",
        "居然",
        "一下子",
        "我怕",
        "担心",
        "难受",
        "太吵",
        "终于",
        "最怕",
        "忘不了",
        "记不住",
        "想不起来",
        "惊喜",
        "震撼",
        "松了口气",
        "开心",
        "心疼",
        "失望",
        "舍不得",
        "我愣",
        "这才是",
        "我最在意",
        "太好了",
        "surprised",
        "i'm worried",
        "i felt",
        "relieved",
        "finally",
        "i love",
        "i hate",
    ]);
    let choice = any(&[
        "宁可",
        "宁愿",
        "哪怕",
        "就算",
        "也得",
        "也不能",
        "也要",
        "改主意",
        "我错了",
        "我收回",
        "想了想",
        "后来",
        "原来以为",
        "才发现",
        "我是说",
        "再想想",
        "rather than",
        "i'd rather",
        "changed my mind",
        "turns out",
        "even if",
        "i was wrong",
    ]);
    let scene = any(&[
        "那天",
        "上次",
        "那次",
        "第一次",
        "刚才",
        "昨天",
        "半天",
        "一遍",
        "点开",
        "打开",
        "关掉",
        "看到",
        "听到",
        "读完",
        "看完",
        "试了",
        "客户",
        "同事",
        "别人",
        "用了",
        "last time",
        "yesterday",
        "when i",
        "first time",
        "opened",
        "clicked",
        "my team",
    ]);
    let reason = any(&[
        "因为",
        "所以",
        "否则",
        "不然",
        "为了",
        "只有",
        "才会",
        "反而",
        "误会",
        "意味着",
        "because",
        "otherwise",
        "so that",
        "i realized",
        "instead of",
    ]);
    let preference = any(&[
        "易懂", "易用", "全局", "坦诚", "在乎", "在意", "我想", "prefer",
    ]);
    4 * u8::from(reaction)
        + 4 * u8::from(choice)
        + 2 * u8::from(scene)
        + 2 * u8::from(reason)
        + u8::from(preference)
        + 4 * u8::from((reaction || choice) && (scene || reason))
}

// Keep excerpts contiguous for exact turn verification. Start at a sentence
// boundary if the strongest passage would otherwise fall outside the window.
pub(super) fn moment_excerpt(text: &str, limit: usize) -> String {
    if text.chars().nth(limit).is_none() {
        return text.to_owned();
    }
    let mut start = 0;
    let mut best = 0;
    let mut end = 0;
    let mut offset = 0;
    for sentence in text.split_inclusive(['。', '！', '？', '\n', '!', '?', '.']) {
        let score = moment_score(sentence);
        if score > best {
            best = score;
            start = offset;
            end = offset + sentence.len();
        }
        offset += sentence.len();
    }
    if start > 0 && text[..end].chars().nth(limit).is_none() {
        start = 0;
    }
    text[start..].trim_start().chars().take(limit).collect()
}

pub(super) fn ranked_turns<'a>(quotes: impl Iterator<Item = &'a ReadQuote>) -> Vec<&'a ReadQuote> {
    let mut ranked: Vec<_> = quotes.filter(|q| q.is_card_evidence()).collect();
    ranked.sort_by_cached_key(|q| std::cmp::Reverse(moment_score(&q.text)));
    let mut turns = HashSet::new();
    let mut texts = HashSet::new();
    ranked.retain(|q| turns.insert((&q.session_id, q.turn_index)) && texts.insert(q.text.trim()));
    // Give other conversations a chance before using a second turn from one session.
    let mut sessions = HashSet::new();
    let (mut first, rest): (Vec<_>, Vec<_>) = ranked
        .into_iter()
        .partition(|q| sessions.insert(&q.session_id));
    first.extend(rest);
    first
}

pub(super) fn default_voice_style() -> String {
    "playful_ally".into()
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct RawSignatureQuote {
    quote: String,
    session_id: String,
    turn_index: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct EditorialCopy {
    voice_style: String,
    pub(super) persona_title: String,
    pub(super) one_liner: String,
    pub(super) share_summary: String,
    signature_quotes: Vec<RawSignatureQuote>,
    signature_quote: Option<String>,
    signature_session_id: Option<String>,
    signature_turn_index: Option<usize>,
    pub(super) cards: Vec<EditorialCard>,
}

#[derive(Deserialize)]
pub(super) struct EditorialCard {
    pub(super) agent: String,
    #[serde(default)]
    angle: String,
    #[serde(default)]
    role_badge: String,
    pub(super) card_comment: String,
    #[serde(default)]
    pub(super) private_summary: String,
    pub(super) evidence_session_id: String,
    #[serde(default)]
    pub(super) evidence_turn_index: Option<usize>,
    #[serde(default)]
    mbti_archetype: Option<Value>,
}

#[derive(Serialize)]
pub(super) struct QuoteCandidate<'a> {
    session_id: &'a str,
    turn_index: usize,
    text: &'a str,
}

pub(super) fn uses_assistant_voice(text: &str, zh: bool) -> bool {
    if zh {
        return text.contains('我') && text.contains('你');
    }
    let lower = text.to_ascii_lowercase();
    let words = lower
        .split(|c: char| !c.is_alphanumeric())
        .collect::<HashSet<_>>();
    ["i", "me", "my"].iter().any(|word| words.contains(word))
        && ["you", "your"].iter().any(|word| words.contains(word))
}

fn reads_like_report(text: &str) -> bool {
    static REPORT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)[%％]|百分之|如期交付|\bmet (?:the|all) requirements?\b"
        ))
        .expect("valid work-report filter")
    });
    REPORT.is_match(text)
}

fn comment_phrases(text: &str, zh: bool) -> HashSet<String> {
    if zh {
        let chars: Vec<_> = text.chars().filter(|c| c.is_alphanumeric()).collect();
        chars.windows(5).map(|span| span.iter().collect()).collect()
    } else {
        let words: Vec<_> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect();
        words.windows(3).map(|span| span.join(" ")).collect()
    }
}

pub(super) struct SharePrivacy {
    names: Vec<Regex>,
}

impl SharePrivacy {
    pub(super) fn new(corpus: &ProfileCorpus) -> Self {
        let names: HashSet<_> = corpus
            .top_projects
            .iter()
            .map(|project| project.name.as_str())
            .chain(corpus.agents.iter().flat_map(|agent| {
                agent.top_projects.iter().map(String::as_str).chain(
                    agent
                        .sample_sessions
                        .iter()
                        .filter_map(|session| session.project.as_deref()),
                )
            }))
            .map(str::trim)
            .filter(|name| name.chars().count() >= 2)
            .collect();
        Self {
            names: names
                .into_iter()
                .filter_map(|name| {
                    let name_pattern = regex::escape(name);
                    // Match complete Latin identifiers and match CJK names inside an unspaced sentence.
                    let pattern = if name.is_ascii() {
                        format!(r"(?i)(?-u:\b){name_pattern}(?-u:\b)")
                    } else {
                        format!("(?i){name_pattern}")
                    };
                    Regex::new(&pattern).ok()
                })
                .collect(),
        }
    }

    pub(super) fn safe(&self, text: &str) -> bool {
        static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
            r"(?i)[@<>\\\x60]|https?://|www\.|[a-z0-9_]/[a-z0-9_]|[a-z]:\\|",
            r"(?-u:\b)\d{1,3}(?:\.\d{1,3}){3}(?-u:\b)|(?:\+?\d[\s().-]*){7,}|",
            r"(?-u:\b)[a-z0-9][a-z0-9_.-]*\.(?:rs|js|json|jsx|tsx?|py|md|yaml|toml|sql|log|exe|db|com|cn|dev|io|net)(?-u:\b)|",
            r"(?-u:\b)[a-z]+_[a-z0-9_]+(?-u:\b)|(?-u:\b)(?:session\.id|sha-?256|github|gitlab|zero.knowledge handoff|webgl)(?-u:\b)|",
            r"零知识可接手|零知识交接|回归测试|回归验证|子代理|只读模式|项目代号|接口鉴权|这位用户|该用户|(?-u:\b)(?:the user|this user)(?-u:\b)"
        )).expect("valid public-copy filter")
        });
        static INTERNAL: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?-u:\b)(?:[A-Z][A-Z0-9]{2,}|[a-z]+[A-Z][A-Za-z0-9]+)(?-u:\b)")
                .expect("valid identifier filter")
        });

        !text.contains("[REDACTED]")
            && redact(text) == text
            && !PRIVATE.is_match(text)
            && !INTERNAL.is_match(text)
            && !self.names.iter().any(|name| name.is_match(text))
    }

    fn field(&self, raw: &str, minimum: usize, limit: usize, zh: bool) -> String {
        let clean = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if !self.safe(&clean) {
            return String::new();
        }
        let at_limit = clean.char_indices().nth(limit).map(|(byte, _)| byte);
        let text = at_limit
            .map_or(clean.as_str(), |byte| {
                let prefix = &clean[..byte];
                if zh {
                    return prefix;
                }
                prefix.rsplit_once(' ').map_or(prefix, |(prefix, _)| prefix)
            })
            .trim()
            .trim_end_matches(['，', '、', ',', '：', ':', '；', ';', '…']);
        if text.chars().count() < minimum {
            return String::new();
        }
        text.to_owned()
    }

    fn validate_public_text(
        &self,
        field_name: &str,
        raw: &str,
        minimum: usize,
        maximum: usize,
    ) -> Result<()> {
        let clean = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let count = clean.chars().count();
        ensure!(
            count >= minimum && count <= maximum,
            "{field_name} has {count} characters; rewrite it as one complete phrase/sentence of {minimum}–{maximum} characters instead of truncating mid-word."
        );
        if !self.safe(&clean) {
            bail!(
                "{field_name} contains a project name, filename, internal identifier, or private detail; rewrite it in plain everyday language for non-technical friends."
            );
        }
        Ok(())
    }

    fn ensure_second_person(&self, field_name: &str, raw: &str, zh: bool) -> Result<()> {
        let direct = if zh {
            raw.contains('你') || raw.contains('您')
        } else {
            raw.split(|c: char| !c.is_alphanumeric())
                .any(|word| word.eq_ignore_ascii_case("you") || word.eq_ignore_ascii_case("your"))
        };
        ensure!(direct, "{field_name} should address the reader in second person. First-person pronouns are optional.");
        Ok(())
    }

    pub(super) fn validate_portrait(&self, object: &Map<String, Value>, zh: bool) -> Result<()> {
        let title = object
            .get("persona_title")
            .and_then(Value::as_str)
            .unwrap_or_default();
        self.validate_public_text(
            "persona_title",
            title,
            if zh { 4 } else { 5 },
            if zh { 12 } else { 48 },
        )?;

        let one_liner = object
            .get("one_liner")
            .and_then(Value::as_str)
            .unwrap_or_default();
        self.validate_public_text("one_liner", one_liner, 6, if zh { 72 } else { 145 })?;
        self.ensure_second_person("one_liner", one_liner, zh)?;

        let share_summary = object
            .get("share_summary")
            .and_then(Value::as_str)
            .unwrap_or_default();
        self.validate_public_text(
            "share_summary",
            share_summary,
            8,
            if zh { 140 } else { 300 },
        )?;
        self.ensure_second_person("share_summary", share_summary, zh)?;

        if let Some(tags) = object.get("identity_tags").and_then(Value::as_array) {
            ensure!(tags.len() <= 5, "identity_tags can have at most 5 items.");
            for (index, item) in tags.iter().enumerate() {
                let tag = item.as_str().unwrap_or_default();
                self.validate_public_text(
                    &format!("identity_tags[{index}]"),
                    tag,
                    3,
                    if zh { 8 } else { 28 },
                )?;
            }
        }

        if let Some(items) = object.get("signature_quotes").and_then(Value::as_array) {
            ensure!(
                items.len() <= 6,
                "signature_quotes can have at most 6 items."
            );
            for (index, item) in items.iter().enumerate() {
                let raw_quote = item
                    .get("quote")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let trimmed = raw_quote.trim().trim_matches(['“', '”', '"', '‘', '’']);
                self.validate_public_text(&format!("signature_quotes[{index}]"), trimmed, 4, 80)?;
                let sid = item
                    .get("session_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim();
                ensure!(
                    !sid.is_empty(),
                    "signature_quotes[{index}].session_id must be a real session_id."
                );
                ensure!(
                    item.get("turn_index").and_then(Value::as_u64).is_some(),
                    "signature_quotes[{index}].turn_index must be an integer."
                );
            }
        }
        if let Some(quote) = object.get("signature_quote").and_then(Value::as_str) {
            let trimmed = quote.trim().trim_matches(['“', '”', '"', '‘', '’']);
            if !trimmed.is_empty() {
                self.validate_public_text("signature_quote", trimmed, 4, 80)?;
            }
        }
        Ok(())
    }

    pub(super) fn validate_roundtable(&self, cards: &[Value], zh: bool) -> Result<()> {
        let (min_comment, max_comment) = if zh { (6, 110) } else { (8, 240) };
        let (min_role, max_role) = if zh { (2, 10) } else { (4, 32) };
        for card in cards {
            let role = card["role_badge"].as_str().unwrap_or_default();
            if !role.trim().is_empty() {
                self.validate_public_text("role_badge", role, min_role, max_role)?;
            }

            let comment = card["card_comment"].as_str().unwrap_or_default().trim();
            self.validate_public_text("card_comment", comment, min_comment, max_comment)?;
            ensure!(!reads_like_report(comment), "The share comment reads like a status report. Remove metrics and stock phrases. Use one concrete, recognizable reaction.");
            let summary = card["private_summary"].as_str().unwrap_or_default().trim();
            self.ensure_second_person("card_comment", comment, zh)?;
            self.ensure_second_person("private_summary", summary, zh)?;
            ensure!(card["evidence_session_id"].as_str().is_some_and(|id| !id.trim().is_empty())
                && card["evidence_turn_index"].as_u64().is_some_and(|turn| turn > 0),
                "Copy evidence_session_id and evidence_turn_index from this Agent's verified original user turn.");
            if let Some(value) = card.get("mbti_archetype").filter(|value| !value.is_null()) {
                let archetype =
                    super::parse_mbti_archetype(Some(value.clone())).ok_or_else(|| {
                        anyhow::anyhow!(
                            "Use a standard MBTI code with a title and behavioral reason, or null."
                        )
                    })?;
                self.validate_public_text("mbti_archetype.title", &archetype.title, 2, 44)?;
            }
        }
        Ok(())
    }

    pub(super) fn quote_candidates<'a>(&self, quotes: &'a [ReadQuote]) -> Vec<QuoteCandidate<'a>> {
        static MECHANICAL_OR_SPEC: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
                r"^(?:请继续|继续执行|继续推进|跑一下|先跑|只改)|",
                r"(?i)(?:^|[^a-z0-9])(?:2d|3d|png|svg|css|html|json|yaml|toml|sql|http|api|mcp|cli|port|rgb|fps)(?:$|[^a-z0-9])|",
                r"#",
            ))
            .expect("valid quote exclusion filter")
        });
        let mut ranked: Vec<(i32, QuoteCandidate<'a>)> = Vec::new();
        let mut seen = HashSet::new();
        let mut session_counts: HashMap<&str, usize> = HashMap::new();
        for quote in quotes.iter().filter(|quote| quote.is_card_evidence()) {
            let clean_turn = clean_display_snippet(&quote.text);
            if clean_turn.is_empty() {
                continue;
            }
            for sentence in quote
                .text
                .split_inclusive(['。', '！', '？', '；', '\n', '!', '?', ';'])
            {
                let trimmed_sentence = sentence
                    .trim()
                    .trim_matches(['“', '”', '"', '‘', '’'])
                    .trim_end_matches(['。', '！', '？', '；', '，', '!', '?', ';', ','])
                    .trim();
                let slen = trimmed_sentence.chars().count();
                let pieces: Vec<&str> = if slen <= 80 {
                    vec![trimmed_sentence]
                } else {
                    sentence
                        .split_inclusive(['，', ','])
                        .map(|part| {
                            part.trim()
                                .trim_matches(['“', '”', '"', '‘', '’'])
                                .trim_end_matches([
                                    '。', '！', '？', '；', '，', '!', '?', ';', ',',
                                ])
                                .trim()
                        })
                        .collect()
                };
                for text in pieces {
                    let len = text.chars().count();
                    if !(4..=80).contains(&len)
                        || MECHANICAL_OR_SPEC.is_match(text)
                        || !self.safe(text)
                        || !seen.insert(text)
                    {
                        continue;
                    }
                    let score = i32::from(moment_score(text)) * 2 + i32::from(slen <= 80);
                    ranked.push((
                        score,
                        QuoteCandidate {
                            session_id: &quote.session_id,
                            turn_index: quote.turn_index,
                            text,
                        },
                    ));
                }
            }
        }
        ranked.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.session_id.cmp(b.1.session_id))
                .then_with(|| a.1.turn_index.cmp(&b.1.turn_index))
        });
        let mut candidates = Vec::new();
        for (_, candidate) in ranked {
            let count = session_counts.entry(candidate.session_id).or_default();
            if *count >= 2 {
                continue;
            }
            *count += 1;
            candidates.push(candidate);
            if candidates.len() >= 40 {
                break;
            }
        }
        candidates
    }

    pub(super) fn apply(
        &self,
        store: &mut PersonalInsightsStore,
        copy: EditorialCopy,
        researched_agents: &HashSet<&str>,
        quotes: &[ReadQuote],
        owned_sessions: &HashMap<String, HashMap<String, String>>,
        zh: bool,
    ) {
        store.voice_style = match copy.voice_style.as_str() {
            "sharp_partner" | "warm_companion" | "calm_craftsman" => copy.voice_style,
            _ => default_voice_style(),
        };
        store.persona_title = self.field(
            &copy.persona_title,
            if zh { 4 } else { 5 },
            if zh { 12 } else { 48 },
            zh,
        );
        store.one_liner = self.field(&copy.one_liner, 6, if zh { 72 } else { 145 }, zh);
        store.share_summary = self.field(&copy.share_summary, 8, if zh { 140 } else { 300 }, zh);

        let mut raw_signatures: Vec<(&str, &str, usize)> = Vec::new();
        for item in &copy.signature_quotes {
            if let Some(turn_index) = item.turn_index {
                raw_signatures.push((item.quote.as_str(), item.session_id.as_str(), turn_index));
            }
        }
        if let (Some(q), Some(sid), Some(turn_index)) = (
            copy.signature_quote.as_deref(),
            copy.signature_session_id.as_deref(),
            copy.signature_turn_index,
        ) {
            raw_signatures.push((q, sid, turn_index));
        }

        let mut verified_distinct = Vec::new();
        let mut verified_extra = Vec::new();
        let mut seen_sig_texts = HashSet::new();
        let mut seen_sig_sessions = HashSet::new();
        for (draft, sid_raw, turn_index) in raw_signatures {
            let text = draft.trim().trim_matches(['“', '”', '"', '‘', '’']);
            let sid = sid_raw.trim();
            if !(4..=80).contains(&text.chars().count()) || !self.safe(text) || sid.is_empty() {
                continue;
            }
            let Some(_) = quotes.iter().find(|q| {
                q.is_user
                    && q.session_id == sid
                    && q.turn_index == turn_index
                    && q.text.contains(text)
            }) else {
                continue;
            };
            let norm = super::norm_text(text);
            if !seen_sig_texts.insert(norm) {
                continue;
            }
            let raw_label = store
                .agent_impressions
                .iter()
                .flat_map(|item| &item.evidence_sessions)
                .find(|source| source.session_id == sid)
                .map(|source| source.label.as_str())
                .or_else(|| {
                    owned_sessions
                        .values()
                        .find_map(|map| map.get(sid).map(String::as_str))
                })
                .unwrap_or_default();
            let entry = EvidenceRef {
                session_id: sid.to_owned(),
                turn_index: Some(turn_index),
                label: clean_display_snippet(raw_label),
                quote: text.to_owned(),
            };
            if seen_sig_sessions.insert(sid.to_owned()) {
                verified_distinct.push(entry);
            } else {
                verified_extra.push(entry);
            }
        }
        verified_distinct.sort_by_key(|entry| std::cmp::Reverse(moment_score(&entry.quote)));
        verified_distinct.extend(verified_extra);
        verified_distinct.truncate(5);
        store.signature_quotes = verified_distinct;
        store.signature_source = store.signature_quotes.first().cloned();
        store.signature_quote = store
            .signature_source
            .as_ref()
            .map(|source| source.quote.clone());

        for item in &mut store.agent_impressions {
            item.generated_at = None;
            item.role_badge.clear();
            item.card_comment.clear();
            item.card_angle.clear();
        }
        let mut seen_agents = HashSet::new();
        let mut seen_comments = HashSet::new();
        let mut previous_phrases: Vec<HashSet<String>> = Vec::new();
        for card in copy.cards {
            let agent = card.agent.trim();
            let angle = match card.angle.trim() {
                known @ ("partner" | "focus" | "contrast" | "first_look") => known,
                _ => "other",
            };
            if !researched_agents.contains(agent) || seen_agents.contains(agent) {
                continue;
            }
            let max_comment = if zh { 110 } else { 240 };
            if card.card_comment.trim().chars().count() > max_comment
                || self
                    .ensure_second_person("card_comment", &card.card_comment, zh)
                    .is_err()
                || reads_like_report(&card.card_comment)
            {
                continue;
            }
            let comment = self.field(&card.card_comment, if zh { 6 } else { 8 }, max_comment, zh);
            let role = self.field(
                &card.role_badge,
                if zh { 2 } else { 4 },
                if zh { 10 } else { 32 },
                zh,
            );
            if comment.is_empty() {
                continue;
            }
            let evidence_id = card.evidence_session_id.trim();
            let Some(evidence) = quotes.iter().find(|turn| {
                turn.is_user
                    && turn.session_id == evidence_id
                    && Some(turn.turn_index) == card.evidence_turn_index
            }) else {
                continue;
            };
            let Some(item) = store.agent_impressions.iter_mut().find(|impression| {
                impression.agent == agent
                    && (impression
                        .evidence_sessions
                        .iter()
                        .any(|source| source.session_id == evidence_id)
                        || owned_sessions
                            .get(agent)
                            .is_some_and(|map| map.contains_key(evidence_id)))
            }) else {
                continue;
            };
            let key = super::norm_text(&comment);
            let phrases = comment_phrases(&comment, zh);
            // A shared phrase or perspective can come from genuinely different
            // experiences. Compare whole comments in pairs, never their union.
            if seen_comments.contains(&key)
                || previous_phrases.iter().any(|previous| {
                    let size = previous.len().max(phrases.len());
                    size > 0 && phrases.intersection(previous).count() * 4 >= size * 3
                })
            {
                continue;
            }
            seen_comments.insert(key);
            previous_phrases.push(phrases);
            seen_agents.insert(agent.to_owned());
            // The first link should explain this comment, even when reusing older research.
            let label = item
                .evidence_sessions
                .iter()
                .find(|source| source.session_id == evidence_id)
                .map(|source| source.label.as_str())
                .or_else(|| {
                    owned_sessions
                        .get(agent)
                        .and_then(|sessions| sessions.get(evidence_id))
                        .map(String::as_str)
                })
                .unwrap_or_default();
            let anchor = EvidenceRef {
                session_id: evidence_id.to_owned(),
                label: clean_display_snippet(label),
                quote: clean_display_snippet(&moment_excerpt(&evidence.text, 140)),
                turn_index: Some(evidence.turn_index),
            };
            item.evidence_sessions.retain(|source| {
                source.session_id != anchor.session_id || source.turn_index != anchor.turn_index
            });
            item.evidence_sessions.insert(0, anchor);
            if let Some(archetype) = super::parse_mbti_archetype(card.mbti_archetype)
                .filter(|type_| self.safe(&type_.title))
            {
                item.mbti_archetype = Some(archetype);
            }
            item.role_badge = role;
            item.card_comment = comment;
            let summary = redact(card.private_summary.trim());
            if self
                .ensure_second_person("private_summary", &summary, zh)
                .is_ok()
            {
                item.summary = summary.chars().take(360).collect();
            }
            item.card_angle = angle.to_owned();
        }
    }

    pub(super) fn tags(&self, tags: Vec<String>, zh: bool) -> Vec<String> {
        let mut seen = HashSet::new();
        tags.into_iter()
            .map(|tag| self.field(&tag, 3, if zh { 8 } else { 28 }, zh))
            .filter(|tag| !tag.is_empty() && seen.insert(super::norm_text(tag)))
            .take(5)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::sqlite::profile_corpus::ProjectStat;

    #[test]
    fn public_fields_drop_secrets_before_clipping_and_respect_unicode_limits() {
        let corpus = ProfileCorpus {
            top_projects: vec![
                ProjectStat {
                    name: "内部归档".into(),
                    session_count: 1,
                },
                ProjectStat {
                    name: "amem-rust".into(),
                    session_count: 4,
                },
            ],
            ..Default::default()
        };
        let policy = SharePrivacy::new(&corpus);
        assert_eq!(
            policy
                .field("你总能把没说清的话再问一遍", 4, 10, true)
                .chars()
                .count(),
            10
        );
        assert_eq!(
            policy.field(
                "Check this first, then contact name@example.com",
                4,
                10,
                false
            ),
            ""
        );
        for text in [
            "处理内部归档时问清楚",
            "使用AMEM-RUST时先核实",
            "you work on src/store.rs",
            "use session.id",
            "别忘了 sk-abcdefghijklmno123456",
        ] {
            assert!(!policy.safe(text), "{text}");
        }
        assert!(policy.safe("你给我留足时间找证据"));
    }

    #[test]
    fn synthesis_preserves_only_supported_distinct_card_angles() {
        let raw: super::super::RawSynthesis = serde_json::from_value(serde_json::json!({
            "voice_style": "sharp_partner",
            "persona_title": "证据比嗓门大",
            "cards": [
                {"agent":"a","angle":"partner","role_badge":"并肩老搭档","card_comment":"我知道你开口就想先看看事情到底做成了没有","evidence_session_id":"s","evidence_turn_index":2,"mbti_archetype":{"code":"ENTP","title":"好奇心大过进度","reason":"会比较不同做法的效果。"}},
                {"agent":"b","angle":"partner","role_badge":"另一位搭档","card_comment":"我知道你开口就想先看看事情到底做成了没有","evidence_session_id":"s","evidence_turn_index":2},
                {"agent":"b","angle":"focus","role_badge":"问题侦察员","card_comment":"你手上明明有条路偏要再看看拐弯处藏着什么","evidence_session_id":"missing","evidence_turn_index":2},
                {"agent":"b","angle":"partner","role_badge":"刚见面的我","card_comment":"我知道你开口前还会等那个刚来的人先把话说完","evidence_session_id":"s","evidence_turn_index":2}
            ]
        })).unwrap();
        let policy = SharePrivacy::new(&ProfileCorpus::default());
        let mut profile: PersonalInsightsStore = serde_json::from_value(serde_json::json!({
            "agent_impressions": [
                {"agent":"a","headline":"old","summary":"old","evidence_sessions":[{"session_id":"s","label":"reference","quote":"grounding"}]},
                {"agent":"b","headline":"old","summary":"old","evidence_sessions":[{"session_id":"s","label":"reference","quote":"other turn","turn_index":1},{"session_id":"s","label":"reference","quote":"stale text","turn_index":2}]}
            ]
        })).unwrap();
        policy.apply(
            &mut profile,
            raw.editorial,
            &HashSet::from(["a", "b"]),
            &[ReadQuote {
                session_id: "s".into(),
                turn_index: 2,
                text: "Grounding".into(),
                is_user: true,
            }],
            &HashMap::new(),
            true,
        );
        assert_eq!(profile.voice_style, "sharp_partner");
        assert_eq!(profile.persona_title, "证据比嗓门大");
        assert_eq!(profile.agent_impressions[0].card_angle, "partner");
        assert_eq!(
            profile.agent_impressions[0]
                .mbti_archetype
                .as_ref()
                .unwrap()
                .code,
            "ENTP"
        );
        for item in &profile.agent_impressions {
            assert_eq!(item.evidence_sessions.len(), 2);
            assert_eq!(item.evidence_sessions[0].turn_index, Some(2));
            assert_eq!(item.evidence_sessions[0].quote, "Grounding");
        }
        assert_eq!(
            profile.agent_impressions[1].evidence_sessions[1].turn_index,
            Some(1)
        );
        assert!(profile.agent_impressions[1].mbti_archetype.is_none());
        assert_eq!(profile.agent_impressions[1].card_angle, "partner");
        assert!(profile.agent_impressions[1]
            .card_comment
            .contains("等那个刚来的人"));
        assert_eq!(profile.agent_impressions[1].headline, "old");
    }

    #[test]
    fn roundtable_rejects_metrics_and_weak_anchors() {
        let policy = SharePrivacy::new(&ProfileCorpus::default());
        let card = |comment: &str, turn: usize| {
            serde_json::json!({
                "card_comment": comment, "private_summary": "我看你会先问什么地方没弄明白。",
                "evidence_session_id": "codex:source", "evidence_turn_index": turn,
                "mbti_archetype": {"code":"ENTP","title":"好奇心大过进度","reason":"反复比较不同做法。"},
            })
        };
        let paragraph = "有时候我以为事情已经可以收尾了，你还会回头看看第一次来用的人会在哪里发愣。我一开始有点着急，后来发现你愿意花时间想这个，才让交出去的东西好用不少。";
        assert!(paragraph.chars().count() > 28);
        assert!(policy
            .validate_roundtable(&[card(paragraph, 2)], true)
            .is_ok());
        assert!(policy
            .validate_roundtable(&[card("你还记得他没看懂的那一步。", 2)], true)
            .is_ok());
        assert!(policy
            .validate_roundtable(&[card("我对你那百分之五点零五，到现在还记着。", 2)], true)
            .is_err());
        assert!(policy
            .validate_roundtable(
                &[card("我说拿不准，你让我查。我要是装懂，你才追问。", 0)],
                true
            )
            .is_err());
    }

    #[test]
    fn reactions_need_a_scene_and_keep_their_source() {
        let entry = |sid: &str, turn_index, is_user, text: &str| ReadQuote {
            session_id: sid.into(),
            turn_index,
            is_user,
            text: text.into(),
        };
        let moment = "昨天我才发现，客户根本没看到那个按钮";
        let quotes = [
            entry("a", 0, true, "必须先做应该做的事情！！！！"),
            entry("a", 1, false, "第一次看到这里，我终于松了口气"),
            entry("a", 2, true, moment),
            entry("a", 3, true, "我宁可晚一天也要把这个问题弄清楚"),
            entry("b", 4, true, "请帮我确认一下现在的状态"),
            entry("b", 5, true, moment),
        ];
        let ranked = ranked_turns(quotes.iter());
        assert_eq!(
            ranked.iter().map(|q| q.turn_index).collect::<Vec<_>>(),
            [2, 4, 3, 0]
        );
        let policy = SharePrivacy::new(&ProfileCorpus::default());
        let candidates = policy.quote_candidates(&quotes);
        assert_eq!(candidates[0].text, moment);
        assert_eq!(candidates[0].turn_index, 2);
        assert!(candidates.iter().all(|q| q.turn_index != 1));
        assert!(
            moment_score("When I clicked it, I changed my mind")
                > moment_score("must do this now!!!")
        );
    }

    #[test]
    fn an_entire_lived_sentence_can_be_quoted_without_splitting_on_commas() {
        let line = "那天我以为他们会嫌步骤太多，后来才发现，真正难的是第一步不知道点哪儿";
        let quotes = [ReadQuote {
            session_id: "s".into(),
            turn_index: 4,
            is_user: true,
            text: line.into(),
        }];
        let policy = SharePrivacy::new(&ProfileCorpus::default());
        assert_eq!(policy.quote_candidates(&quotes)[0].text, line);
    }

    #[test]
    fn later_recollection_is_contiguous_and_bounded() {
        let detail = "那次我很担心同事也得从头再讲一遍。";
        let text = format!("{}{}", "请检查页面。".repeat(85), detail);
        let excerpt = moment_excerpt(&text, 140);
        assert_eq!(excerpt, detail);
        assert!(text.contains(&excerpt));
        assert_eq!(
            moment_excerpt(&"普通内容".repeat(100), 140).chars().count(),
            140
        );
    }

    #[test]
    fn signature_requires_exact_safe_user_turn() {
        let policy = SharePrivacy::new(&ProfileCorpus::default());
        let line = "别急着给建议，先把事实告诉我";
        let quote = |is_user: bool| ReadQuote {
            session_id: "s1".into(),
            turn_index: 3,
            text: line.into(),
            is_user,
        };
        let draft = |text: &str| EditorialCopy {
            signature_quote: Some(text.into()),
            signature_session_id: Some("s1".into()),
            signature_turn_index: Some(3),
            ..Default::default()
        };
        let mut profile = PersonalInsightsStore::default();
        policy.apply(
            &mut profile,
            draft(line),
            &HashSet::new(),
            &[quote(false)],
            &HashMap::new(),
            true,
        );
        assert_eq!(profile.signature_quote, None);
        policy.apply(
            &mut profile,
            draft("请把事实先告诉我"),
            &HashSet::new(),
            &[quote(true)],
            &HashMap::new(),
            true,
        );
        assert_eq!(profile.signature_quote, None);
        policy.apply(
            &mut profile,
            draft(line),
            &HashSet::new(),
            &[quote(true)],
            &HashMap::new(),
            true,
        );
        assert_eq!(profile.signature_quote.as_deref(), Some(line));
        assert_eq!(profile.signature_source.unwrap().turn_index, Some(3));
    }

    #[test]
    fn validates_portrait_bounds_and_ranks_human_signature_candidates() {
        let policy = SharePrivacy::new(&ProfileCorpus::default());
        let bad = serde_json::json!({
            "persona_title": "冷静造物主",
            "one_liner": "你容不下假装做完了的事，对好用却格外较真。",
            "share_summary": "你平时很讨厌敷衍，真做起喜欢的东西比谁都投入。",
            "identity_tags": ["要事实不要设想呢这句太长"]
        });
        let err = policy
            .validate_portrait(bad.as_object().unwrap(), true)
            .unwrap_err();
        assert!(err.to_string().contains("identity_tags[0]"));

        let third_person_summary = serde_json::json!({
            "persona_title": "较真又爱玩",
            "one_liner": "你对糊弄零容忍，可碰上真正想做的体验又比谁都在意。",
            "share_summary": "两年里他换过好几个帮手，脾气始终一样，从来不吃敷衍那一套。",
            "identity_tags": ["反画饼体质", "要事实不要设想"]
        });
        assert!(policy
            .validate_portrait(third_person_summary.as_object().unwrap(), true)
            .unwrap_err()
            .to_string()
            .contains("second person"));

        let good = serde_json::json!({
            "persona_title": "较真又爱玩",
            "one_liner": "你对糊弄零容忍，可碰上真正想做的体验又比谁都在意。",
            "share_summary": "上千场对话里，你绝不听假大空的漂亮话，却总能为了一点直觉和好玩死磕到底。",
            "identity_tags": ["反画饼体质", "要事实不要设想"]
        });
        policy
            .validate_portrait(good.as_object().unwrap(), true)
            .unwrap();

        let quotes = vec![
            ReadQuote {
                session_id: "s1".into(),
                turn_index: 0,
                is_user: true,
                text: "召回是3D应该是立体的。请继续执行任务。".into(),
            },
            ReadQuote {
                session_id: "s2".into(),
                turn_index: 1,
                is_user: true,
                text: "系统要简单，易懂易用，多处要有全局视野。".into(),
            },
            ReadQuote {
                session_id: "s3".into(),
                turn_index: 2,
                is_user: true,
                text: "找不到问题就明说未发现，不要编造。".into(),
            },
        ];
        let candidates = policy.quote_candidates(&quotes);
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].text, "系统要简单，易懂易用，多处要有全局视野");

        let multi_copy: EditorialCopy = serde_json::from_value(serde_json::json!({
            "signature_quotes": [
                {"quote": "系统要简单，易懂易用，多处要有全局视野", "session_id": "s2", "turn_index": 1},
                {"quote": "找不到问题就明说未发现，不要编造", "session_id": "s3", "turn_index": 2},
                {"quote": "系统要简单，易懂易用，多处要有全局视野", "session_id": "s2", "turn_index": 1},
                {"quote": "这段不在原文里", "session_id": "s2", "turn_index": 1}
            ]
        })).unwrap();
        let mut store = PersonalInsightsStore::default();
        policy.apply(
            &mut store,
            multi_copy,
            &HashSet::new(),
            &quotes,
            &HashMap::new(),
            true,
        );
        assert_eq!(store.signature_quotes.len(), 2);
        assert_eq!(
            store.signature_quote.as_deref(),
            Some("系统要简单，易懂易用，多处要有全局视野")
        );
    }
}
