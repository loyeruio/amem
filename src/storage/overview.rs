//! Project purpose is often stated as a definition without repeating the question.
use super::{
    chain::{HAS_NATIVE_SESSION, PRIMARY_SESSION},
    sqlite::SqliteStore,
};
use crate::{
    config::workspace_hash,
    engine::lexical::{focus_question, has_han, lookup_plan},
    protocol::types::SessionSummary,
    quality,
};
use anyhow::Result;
use rusqlite::params;
use std::collections::HashSet;

pub(crate) fn asks_purpose(query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    q.chars().count() <= 80
        && ([
            "核心定位",
            "产品定位",
            "项目定位",
            "系统定位",
            "核心价值",
            "主要用途",
            "用来做什么",
            "是干嘛的",
            "做什么用",
            "有什么用",
            "是做什么的",
            "解决什么问题",
            "解决哪些问题",
            "想解决的问题",
            "项目愿景",
            "project purpose",
            "core value",
        ]
        .iter()
        .any(|key| q.contains(key))
            || (q.starts_with("what is ") && q.trim_end_matches('?').ends_with(" for")))
}

pub(crate) fn useful(text: &str, query: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty()
        || [
            "购买加量包",
            "insufficient_quota",
            "rate_limit_exceeded",
            "quota exceeded",
            "too many requests",
            "context length exceeded",
        ]
        .iter()
        .any(|key| lower.contains(key))
        || lower.starts_with("api error:")
    {
        return false;
    }
    let q = query.trim().to_ascii_lowercase();
    // Keep diagnostic reports searchable when the question is about the test itself.
    let testing = [
        "压测",
        "测试",
        "基准",
        "评测",
        "评分",
        "耗时",
        "时延",
        "延迟",
        "latency",
        "benchmark",
        "实测",
        "验收",
    ]
    .iter()
    .any(|t| q.contains(t));
    if !testing
        && ((lower.contains("project_context.current") && lower.contains("needs_review"))
            || (lower.contains("memory_recall")
                && (lower.contains("memory_recall(")
                    || lower.contains("没命中")
                    || lower.contains("命中率")
                    || lower.contains("复测")))
            || lower.contains("latency_ms")
            || lower.contains("mcp 只读召回")
            || lower.contains("mcp 只读调用"))
    {
        return false;
    }
    if lower.contains(&q)
        && ((lower.contains("memory_recall")
            && (lower.contains("project_context") || lower.contains("session_search")))
            || (lower.contains('|') && (lower.contains("ms |") || lower.contains("ms|")))
            || (lower == q && q.ends_with(['？', '?'])))
    {
        return false;
    }
    true
}
/// Evidence must cover independent parts of the question. Do not count
/// overlapping fragments or the two halves of an identifier as separate votes.
pub(crate) struct PassageQuery {
    pub(crate) literal: String,
    pub(crate) identifier: Option<String>,
    words: Vec<(usize, String)>,
    labels: Vec<String>,
}
impl PassageQuery {
    pub(crate) fn new(query: &str) -> Self {
        let literal = focus_question(query.trim()).to_ascii_lowercase();
        let identifier = literal
            .split(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c))
            .map(|s| s.trim_matches(['-', '_', '.']))
            .find(|s| {
                s.len() >= 4
                    && s.contains(['-', '_', '.'])
                    && s.contains(|c: char| c.is_ascii_alphabetic())
            })
            .map(str::to_owned);
        let mut words = Vec::new();
        let mut labels = Vec::new();
        if has_han(&literal) && literal.chars().count() <= 100 {
            let (keys, anchors) = lookup_plan(&literal);
            // Mixed project names and severity labels may be separated from
            // their Chinese context by punctuation or a paragraph break.
            labels = literal
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|s| s.len() >= 2 && s.bytes().any(|b| b.is_ascii_alphabetic()))
                .take(4)
                .map(str::to_owned)
                .collect();
            // Longer fragments can mask two independent hits (ABC vs AB + CD).
            // Keep one two-character probe per position. Complete gaps caused
            // by the term limit, but do not reconstruct a removed spoken prefix.
            let first = anchors
                .iter()
                .chain(&keys)
                .filter(|s| has_han(s) && s.chars().count() == 2)
                .filter_map(|s| literal.find(s))
                .min()
                .unwrap_or(0);
            let mut indices = literal[first..].char_indices().peekable();
            while let Some((pos, ch)) = indices.next() {
                let Some(&(next, tail)) = indices.peek() else {
                    break;
                };
                let start = first + pos;
                let mid = first + next;
                let end = mid + tail.len_utf8();
                let word = &literal[start..end];
                if !has_han(&literal[start..mid])
                    || !has_han(&literal[mid..end])
                    || matches!(
                        word,
                        "上次"
                            | "之前"
                            | "当时"
                            | "记得"
                            | "改了"
                            | "了什"
                            | "来着"
                            | "最近"
                            | "后来"
                            | "这个"
                            | "那个"
                            | "一下"
                            | "怎么"
                            | "哪些"
                            | "了哪"
                            | "还在"
                            | "在吗"
                            | "什么"
                    )
                    || ch == '的'
                    || matches!(tail, '了' | '的')
                    || words.iter().any(|(_, w)| w == word)
                {
                    continue;
                }
                words.push((start, word.to_owned()));
            }
        }
        Self {
            literal,
            identifier,
            words,
            labels,
        }
    }

    /// A pair of short Han words cannot be sought with trigram MATCH.
    /// Use a bounded scoped read only in that case, never across all workspaces.
    pub(crate) fn probes(&self) -> Option<(&str, &str)> {
        let mut pairs = self.words.iter();
        let (i, first) = pairs.next()?;
        let (_, second) = pairs.find(|(pos, _)| *pos >= i + first.len())?;
        Some((first, second))
    }

    /// A bounded set of indexable terms for conversational queries. Never
    /// scan the whole transcript table for a global two-character term.
    pub(crate) fn search_alternatives(&self) -> Vec<String> {
        if self.words.is_empty() || self.identifier.is_some() {
            return Vec::new();
        }
        let mut terms: Vec<_> = self
            .labels
            .iter()
            .filter(|w| w.len() >= 3)
            .map(|w| format!("\"{w}\""))
            .collect();
        for (pos, word) in &self.words {
            let tail = &self.literal[pos + word.len()..];
            let Some(next) = tail.chars().next() else {
                continue;
            };
            if has_han(&tail[..next.len_utf8()]) {
                terms.push(format!("\"{}{next}\"", word.replace('"', "\"\"")));
                if terms.len() == 12 {
                    break;
                }
            }
        }
        terms
    }

    fn coverage(&self, text: &str) -> usize {
        let mut end = 0;
        let mut count = 0;
        let mut adjacent = 0;
        for (start, word) in &self.words {
            if text.contains(word) {
                if *start >= end {
                    count += 1;
                    end = start + word.len();
                } else {
                    adjacent += 1;
                }
            }
        }
        // Overlapping pairs only break ties after independent terms matched.
        if count >= 2 {
            2 * count + adjacent
        } else {
            2 * count
        }
    }

    pub(crate) fn score(&self, passage: &str) -> usize {
        if !useful(passage, &self.literal) {
            return 0;
        }
        let lower = passage.to_ascii_lowercase();
        if let Some(name) = &self.identifier {
            let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
            if !lower.match_indices(name).any(|(i, _)| {
                !lower[..i].ends_with(part) && !lower[i + name.len()..].starts_with(part)
            }) {
                return 0;
            }
        }
        if lower.contains(&self.literal) {
            return 100;
        }
        // Require a local match before using the rest of the excerpt to
        // break ties. A title, finding and severity often occupy separate lines.
        let best = lower
            .split(['。', '！', '？', '\n', '；'])
            .filter(|sentence| {
                self.identifier
                    .as_ref()
                    .is_none_or(|id| sentence.contains(id))
            })
            .map(|sentence| self.coverage(sentence))
            .max()
            .unwrap_or_default();
        if self.identifier.is_some() {
            return best;
        }
        let labels = self
            .labels
            .iter()
            .filter(|name| lower.contains(name.as_str()))
            .count();
        if best < 4 && (best < 2 || labels == 0) {
            return 0;
        }
        best + 2 * labels + usize::from(self.coverage(&lower) >= best + 4)
    }
}

#[cfg(test)]
fn relevant_digest(text: &str, query: &str) -> bool {
    PassageQuery::new(query).score(text) > 0
}

const PURPOSE: &[&str] = &[
    "这个系统是",
    "这个项目是",
    "这个产品是",
    "项目的目标",
    "项目旨在",
    "产品的定位",
    "系统的定位",
    "产品定位是",
    "主要用来",
    "核心场景是",
    "核心功能",
    "项目目标是",
    "主要功能是",
    "is designed to",
];
fn concept(query: &str, workspace: &str) -> (String, bool) {
    let leaf = workspace
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let q = query.to_ascii_lowercase();
    let subject = q
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
        .find(|s| {
            s.len() >= 2
                && ![
                    "what", "is", "for", "the", "project", "purpose", "of", "core", "value",
                ]
                .contains(s)
        });
    let name = subject.unwrap_or_else(|| {
        leaf.split(['-', '_'])
            .next()
            .filter(|v| !v.is_empty())
            .unwrap_or(&leaf)
    });
    let own = leaf == name
        || leaf
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with(['-', '_', '.']));
    (name.to_owned(), own)
}
fn definition(name: &str) -> Vec<String> {
    [
        " 是",
        "是",
        " is ",
        " 的定位",
        "的定位",
        " 的目标",
        "的目标",
        " 旨在",
        " 的核心价值",
    ]
    .into_iter()
    .map(|s| format!("{name}{s}"))
    .collect()
}
pub(crate) fn purpose_fact(query: &str, path: &str, line: &str) -> bool {
    let (name, own) = concept(query, path);
    let body = line.to_ascii_lowercase();
    (own || body.contains(&name))
        && (definition(&name).iter().any(|s| body.contains(s))
            || PURPOSE
                .iter()
                .chain(["定位", "愿景", "核心价值", "主要解决", "设计目标"].iter())
                .any(|s| body.contains(s)))
}
impl SqliteStore {
    pub(super) fn project_overview(
        &self,
        query: &str,
        workspace: &str,
    ) -> Result<Vec<SessionSummary>> {
        let (name, own) = concept(query, workspace);
        if name.is_empty() {
            return Ok(Vec::new());
        }
        let prefixes = definition(&name);
        let mut clauses = prefixes.clone();
        if own {
            clauses.extend(PURPOSE.iter().map(|s| s.to_string()));
        }
        let phrase = clauses
            .iter()
            .filter(|s| s.chars().count() >= 3)
            .map(|s| format!("\"{}\"", s.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" OR ");
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt=db.prepare_cached(&format!(
       "WITH hits AS MATERIALIZED (
         SELECT session_id,turn_index,substr(body,1,4096) AS passage FROM session_turns_fts
         WHERE session_turns_fts MATCH ?1 ORDER BY rowid DESC LIMIT 192)
        SELECT s.session_id,s.agent_product,s.workspace_path,s.mission,s.status,s.last_active_at,h.passage,h.turn_index
        FROM hits h JOIN sessions s ON s.session_id=h.session_id
        WHERE s.workspace_hash=?2 AND {PRIMARY_SESSION} AND {HAS_NATIVE_SESSION}"))?;
        let mut rows = stmt.query(params![phrase, workspace_hash(Some(workspace))])?;
        let mut candidates = vec![];
        while let Some(row) = rows.next()? {
            let raw: String = row.get(6)?;
            let lower = raw.to_ascii_lowercase();
            let Some((index, start)) = clauses
                .iter()
                .enumerate()
                .find_map(|(i, c)| lower.find(c).map(|offset| (i, offset)))
            else {
                continue;
            };
            let sentence = raw[start..]
                .split_inclusive(['。', '\n', '?', '？'])
                .next()
                .unwrap_or("");
            // A spoken declarative often ends in a tag question ("…，是吧？").
            let sentence = ["，是吧？", ",是吧?", "，对吧？", ",对吧?"]
                .iter()
                .find_map(|suffix| sentence.strip_suffix(suffix))
                .unwrap_or(sentence);
            if clauses[index] == "核心功能" && !sentence.chars().take(10).any(|ch| ch == '是')
            {
                continue;
            }
            if sentence.ends_with(['?', '？'])
                || sentence.chars().count() < 10
                || ["是否", "什么问题", "什么用", "干嘛", "是不是", "|"]
                    .iter()
                    .any(|q| sentence.contains(q))
            {
                continue;
            }
            let lead = raw[..start]
                .rmatch_indices(['。', '\n', '！', '？'])
                .next()
                .map_or(0, |(i, sep)| i + sep.len());
            let start = if start - lead <= 90 { lead } else { start };
            let excerpt = raw[start..].chars().take(290).collect::<String>();
            let Some(clean) = quality::session_digest(&excerpt) else {
                continue;
            };
            if !useful(&clean, query) || clean.contains("memory_recall") || clean.contains("&#x20;")
            {
                continue;
            }
            let score = (index < prefixes.len(), sentence.chars().count().min(48));
            let turn: i64 = row.get(7)?;
            let summary = SessionSummary {
                session_id: row.get(0)?,
                agent_product: row.get(1)?,
                workspace_path: row.get(2)?,
                mission: String::new(),
                status: row.get(4)?,
                last_active_at: row.get(5)?,
                rolling_digest: format!("[turn {turn}] {}", clean),
            };
            candidates.push((score, summary));
        }
        candidates.sort_by_key(|(score, s)| std::cmp::Reverse((*score, s.last_active_at)));
        let mut seen = HashSet::new();
        Ok(candidates
            .into_iter()
            .filter_map(|(_, s)| seen.insert(s.session_id.clone()).then_some(s))
            .take(6)
            .collect())
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn conversational_ranking_preserves_subject_and_action() {
        let plan = PassageQuery::new("访客账号冻结后操作记录还在吗");
        let precise = plan.score("访客账号冻结后，操作记录仍然可查。");
        assert!(precise > plan.score("访客账号可以看操作记录。"));
        assert!(precise > plan.score("冻结后有记录。访客账号可以操作。"));
        let plan = PassageQuery::new("Orchid前端走查发现了哪些问题");
        assert!(plan.score("前端与后端联合走查。Orchid") > plan.score("Orchid 发布了版本说明。"));
    }

    #[test]
    fn spoken_question_requires_separate_details() {
        for question in [
            "上次星图拖拽动效改了什么",
            "上次星图拖拽动效改了什么？",
            "三维记忆星图 拨弦拖拽 动效",
        ] {
            let plan = PassageQuery::new(question);
            let precise = plan.score("三维记忆星图的拨弦拖拽回弹、星光涟漪与游星彗尾动效。");
            assert_eq!(plan.score("星图。你用了什么动效插件？"), 0);
            let weak = plan.score("星图，另一个组件动效");
            assert!(
                precise > weak && precise >= 3,
                "{question} {:?} precise={precise} weak={weak}",
                plan.words
            );
            assert_eq!(plan.score("星图从工作台打开"), 0);
            assert_eq!(
                plan.score(&format!("我问 memory_recall({question})，没命中。")),
                0
            );
        }
    }

    use super::*;
    use crate::collector::adapters::TranscriptTurn;
    #[test]
    fn project_purpose_matches_definitions_not_questions() {
        let db = SqliteStore::open(std::path::Path::new(":memory:")).unwrap();
        for (id, path) in [("a", "D:/Orchid"), ("b", "D:/other")] {
            db.upsert_session(id, "qoder", Some(path), Some("task"), None, "idle")
                .unwrap();
            let turns = [
                "memory_recall | Orchid 是用来解决什么问题的？ | 2ms",
                "Orchid 是给小说作者整理人物关系的小工具。",
                "购买加量包",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, t)| TranscriptTurn {
                role: "user".into(),
                text: t.into(),
                timestamp: None,
                turn_index: i + 1,
            })
            .collect::<Vec<_>>();
            db.index_transcript(id, "test.jsonl", "r1", &turns).unwrap();
        }
        for query in [
            "Orchid 核心定位 价值 设计",
            "项目定位",
            "Orchid 到底是干嘛的",
            "What is Orchid for?",
        ] {
            let hits = db
                .raw_session_matches(query, Some("D:/Orchid"), None)
                .unwrap();
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].session_id, "a");
            assert!(hits[0].rolling_digest.starts_with("[turn 2]"));
        }
        assert!(db
            .raw_session_matches("Other 产品定位", Some("D:/Orchid"), None)
            .unwrap()
            .is_empty());
        db.index_transcript(
            "a",
            "test.jsonl",
            "r2",
            &[TranscriptTurn {
                role: "user".into(),
                turn_index: 3,
                timestamp: None,
                text: "它的核心功能其实就是把账单自动归类，是吧？".into(),
            }],
        )
        .unwrap();
        let results = db
            .raw_session_matches("Orchid 核心定位", Some("D:/Orchid"), None)
            .unwrap();
        assert!(results[0].rolling_digest.contains("账单自动归类"));
        assert!(!asks_purpose("定位登录卡顿"));
        assert!(useful("retention approved", "retention approved"));
        assert!(!useful("一次 MCP 只读调用，未返回 latency_ms", "多跳召回"));
        assert!(useful("一次 MCP 只读调用，未返回 latency_ms", "测试耗时"));
        assert!(!useful(
            "问题 | Orchid 项目定位 | 31ms | 标题",
            "Orchid 项目定位"
        ));
        assert!(!relevant_digest("API Error: 429 购买加量包", "写作"));
        assert!(!relevant_digest("内存不足", "写作"));
    }
}
