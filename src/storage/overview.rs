//! Project purpose is often stated as a definition without repeating the question.
use super::{
    chain::{HAS_NATIVE_SESSION, PRIMARY_SESSION},
    sqlite::SqliteStore,
};
use crate::{
    config::workspace_hash,
    engine::lexical::{dialogue_question, has_han, lookup_plan},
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

pub(crate) fn is_meta_query(query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    [
        "压测",
        "复测",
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
        "回查",
        "抽查",
        "自我污染",
    ]
    .iter()
    .any(|t| q.contains(t))
}

pub(crate) fn is_self_referential_recall_log(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if (lower.contains("project_context.current") && lower.contains("needs_review"))
        || lower.contains("memory_recall(")
        || (lower.contains("memory_recall")
            && [
                "没命中",
                "未命中",
                "命中率",
                "命中",
                "复测",
                "召回",
                "深搜",
                "首条",
                "无工作区",
                "不传 workspace_path",
                "project_context",
                "session_search",
                "session_read",
            ]
            .iter()
            .any(|k| lower.contains(k)))
        || lower.contains("latency_ms")
        || lower.contains("mcp 只读召回")
        || lower.contains("mcp 只读调用")
        || lower.contains("新会话回查实验")
        || (lower.contains("普通召回") && lower.contains("深搜"))
    {
        return true;
    }
    let has_recall_audit_action = [
        "抽查发现",
        "复测发现",
        "实测发现",
        "采进索引",
        "采进了索引",
        "进入索引",
        "进索引",
        "优先捞出",
        "搜到了总结",
        "搜到总结",
    ]
    .iter()
    .any(|k| lower.contains(k));
    let has_recall_audit_subject = [
        "验收总结",
        "总结表",
        "测试报告",
        "评测记录",
        "刚修好",
        "又失败",
        "没命中",
        "未命中",
        "依据不足",
        "自我污染",
    ]
    .iter()
    .any(|k| lower.contains(k));
    if has_recall_audit_action && has_recall_audit_subject {
        return true;
    }
    lower.contains("|---")
        && [
            "普通召回",
            "开启深搜",
            "首条命中",
            "实际提问",
            "改前首段",
            "改后首段",
            "改后判断",
            "最终判断",
            "优化前",
            "优化后",
            "耗时",
        ]
        .iter()
        .any(|header| lower.contains(header))
}

// A search report may quote the question verbatim and outrank its own
// sources. Check the matching line, not metrics on an unrelated line.
fn lookup_report(line: &str, query: &str) -> bool {
    let Some((before, after)) = line.split_once(query) else {
        return false;
    };
    let before = before.trim_end();
    let after = after.trim_start_matches(['?', '？']).trim_start();
    if before.ends_with('|') && after.starts_with('|') {
        return after
            .split('|')
            .map(str::trim)
            .filter(|cell| !cell.is_empty())
            .any(|cell| {
                if matches!(
                    cell,
                    "✅" | "❌"
                        | "⚠️"
                        | "pass"
                        | "fail"
                        | "通过"
                        | "失败"
                        | "无需补查"
                        | "未命中"
                        | "没命中"
                        | "同上"
                        | "依据不足"
                        | "insufficient"
                        | "excerpt"
                        | "memory"
                        | "context"
                        | "conflict"
                ) || cell.starts_with(['✅', '❌', '⚠'])
                {
                    return true;
                }
                let turn_pointer = (cell.contains('第') && cell.contains('轮'))
                    || cell.contains("[turn ")
                    || cell.contains("turn ");
                if turn_pointer
                    && (cell.ends_with('轮')
                        || [
                            "找到",
                            "命中",
                            "测试报告",
                            "评测记录",
                            "原始说明",
                            "原话",
                            "复测",
                            "抽查",
                            "antigravity",
                            "codex",
                            "workbuddy",
                            "qoder",
                            "claude",
                            "优化",
                            "改前",
                            "改后",
                        ]
                        .iter()
                        .any(|k| cell.contains(k)))
                {
                    return true;
                }
                cell.ends_with("ms")
                    || cell.ends_with(" ms")
                    || ["测试报告", "评测记录", "测试说明"]
                        .iter()
                        .any(|k| cell.contains(k))
            });
    }
    if !before.ends_with(['「', '“', '"', '`']) || !after.starts_with(['」', '”', '"', '`']) {
        return false;
    }
    [
        "复测",
        "抽查",
        "命中",
        "召回",
        "深搜",
        "补读",
        "首轮",
        "全局搜索",
        "找回",
        "首条",
        "评测",
        "测试报告",
        "测试说明",
    ]
    .iter()
    .any(|k| before.contains(k) || after.contains(k))
        || (after.contains("这题")
            && ["提问", "依据不足", "模型", "搜到", "失败", "通过"]
                .iter()
                .any(|k| after.contains(k)))
}

// A recap can contain an exact copy of several queries. Require a search outcome
// together with a reporting format, rather than hiding ordinary project tests.
fn reports_lookup_result(text: &str) -> bool {
    let outcome = [
        "命中",
        "漏召",
        "找到了",
        "未找到",
        "原话轮次",
        "自我污染",
        "没找到",
    ]
    .iter()
    .any(|word| text.contains(word));
    (text.contains("验收总结") && (text.contains("首轮") || text.contains("检索")))
        || (outcome
            && (text.contains("复测")
                || text.contains("实机库")
                || text.contains("全局搜索")
                || text.contains("召回测试")
                || text.lines().any(|line| {
                    line.matches('|').count() >= 2
                        && [
                            "首轮",
                            "提问",
                            "原话",
                            "正确答案",
                            "查询",
                            "验收总结",
                            "未命中",
                        ]
                        .iter()
                        .any(|label| line.contains(label))
                })))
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
    let testing = is_meta_query(&q);
    if !testing && (is_self_referential_recall_log(&lower) || reports_lookup_result(&lower)) {
        return false;
    }
    if lower.contains(&q)
        && ((!testing && lower.lines().any(|line| lookup_report(line, &q)))
            || (lower.contains("memory_recall")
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
    handoff: bool,
}
impl PassageQuery {
    pub(crate) fn new(query: &str) -> Self {
        let literal = dialogue_question(query.trim()).to_ascii_lowercase();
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
            handoff: crate::engine::lexical::handoff_question(query),
        }
    }

    fn correction(text: &str) -> bool {
        static REVISION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(concat!(
                r"改为|改成|改用|调整为|不再|改回|换成|取消了|纠正|更正|别再|不要|不用|而不是|",
                r"(?:^|[，。；：、\s])只[^是]"
            ))
            .unwrap()
        });
        REVISION.is_match(text)
    }

    /// A correction can omit a qualifier, but it still has to share the
    /// subject and an independent action with the leading result.
    pub(crate) fn revision_peer(&self, lead: &str, candidate: &str) -> bool {
        if self.identifier.is_some() || self.words.len() < 2 {
            return false;
        }
        let lead = lead.to_ascii_lowercase();
        let candidate = candidate.to_ascii_lowercase();
        if lead.contains(&self.literal)
            || self
                .labels
                .iter()
                .any(|s| lead.contains(s) && !candidate.contains(s))
            || candidate.contains(['?', '？', '|'])
            || crate::quality::is_lookup_progress(&candidate)
        {
            return false;
        }
        // Do not let a long response pool matches from unrelated sentences.
        let required = self.independent_count(&lead);
        candidate.split(['。', '！', '\n', '；']).any(|sentence| {
            let mut end = 0;
            let mut shared = 0;
            for (start, word) in &self.words {
                if *start >= end && sentence.contains(word) && lead.contains(word) {
                    end = start + word.len();
                    shared += 1;
                }
            }
            if shared < 2 || shared * 2 < required || !Self::correction(sentence) {
                return false;
            }
            // If the entire old outcome was rephrased, require a direct
            // replacement of the shared subject, not a change elsewhere.
            shared + 1 >= required
                || ["改为", "改成", "调整为", "改用", "换成", "改回"]
                    .iter()
                    .any(|marker| {
                        let Some((before, _)) = sentence.split_once(marker) else {
                            return false;
                        };
                        let subject = before
                            .rsplit(['，', ',', '：', ':'])
                            .next()
                            .unwrap_or_default()
                            .trim();
                        self.independent_count(subject) >= 2
                            && self
                                .words
                                .iter()
                                .any(|(_, word)| subject.ends_with(word) && lead.contains(word))
                    })
        })
    }

    /// A pair of short Han words cannot be sought with trigram MATCH.
    /// Use a bounded scoped read only in that case, never across all workspaces.
    pub(crate) fn probes(&self) -> Option<(&str, &str)> {
        let mut pairs = self.words.iter();
        let (i, first) = pairs.next()?;
        // Cover a second clause when the first sentence is just task context.
        let boundary = self
            .literal
            .find(['。', '！', '？', '\n'])
            .unwrap_or(usize::MAX);
        let (_, second) = pairs
            .clone()
            .find(|(pos, _)| *pos > boundary)
            .or_else(|| pairs.find(|(pos, _)| *pos >= i + first.len()))?;
        Some((first, second))
    }

    /// Limit local context expansion to focused questions and brief progress notes.
    pub(crate) fn dialogue_anchor(&self, text: &str) -> bool {
        self.identifier.is_none()
            && text.chars().take(161).count() <= 160
            && (text
                .split(['。', '！', '\n'])
                .next()
                .is_some_and(|first| first.contains(['?', '？']))
                || crate::quality::is_lookup_progress(text))
    }

    /// A quoted technical term can carry the entire subject of a spoken question.
    /// Keep the two words together, including the boundary between them.
    pub(crate) fn label_pair(&self) -> Option<String> {
        let [left, right] = self.labels.as_slice() else {
            return None;
        };
        if self.identifier.is_some() || left == right || left.len() < 3 || right.len() < 3 {
            return None;
        }
        let phrase = format!("{left} {right}");
        self.literal.contains(&phrase).then_some(phrase)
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
        let mut fragments = Vec::new();
        for (pos, word) in &self.words {
            let tail = &self.literal[pos + word.len()..];
            let Some(next) = tail.chars().next() else {
                continue;
            };
            if has_han(&tail[..next.len_utf8()]) {
                fragments.push(format!("\"{}{next}\"", word.replace('"', "\"\"")));
            }
        }
        let take = fragments.len().min(12 - terms.len());
        for i in 0..take {
            let position = i * (fragments.len() - 1) / take.saturating_sub(1).max(1);
            terms.push(fragments[position].clone());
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
            2 * count
                + if self.handoff {
                    adjacent.min(1)
                } else {
                    adjacent
                }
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
            if labels == 2 {
                if let Some(pair) = self.label_pair() {
                    let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
                    if lower.match_indices(&pair).any(|(i, _)| {
                        !lower[..i].ends_with(part) && !lower[i + pair.len()..].starts_with(part)
                    }) {
                        return 4;
                    }
                }
            }
            return 0;
        }
        let score = best + 2 * labels + usize::from(self.coverage(&lower) >= best + 4);
        // Do not reward a long report just for quoting the terms. A direct
        // correction still needs a local match before it can earn this bonus.
        if self.handoff && lower.chars().take(201).count() <= 200 {
            // One correction can span two short sentences. Never join
            // separate turns or use the extra terms to pass the threshold.
            let support = self.coverage(&lower).saturating_sub(best).min(2);
            let correction = lower.split(['。', '！', '？', '\n', '；']).any(|sentence| {
                Self::correction(sentence)
                    && (self.coverage(sentence) >= 4
                        || self.labels.iter().any(|name| sentence.contains(name)))
            });
            return best + support + 2 * labels + 2 * usize::from(correction);
        }
        score
    }

    fn independent_count(&self, text: &str) -> usize {
        let mut end = 0;
        let mut count = 0;
        for (start, word) in &self.words {
            if text.contains(word) && *start >= end {
                count += 1;
                end = start + word.len();
            }
        }
        count
    }

    pub(crate) fn concept_tier(&self, passage: &str) -> usize {
        let lower = passage.to_ascii_lowercase();
        let best_count = lower
            .split(['。', '！', '？', '\n', '；'])
            .filter(|sentence| {
                self.identifier
                    .as_ref()
                    .is_none_or(|id| sentence.contains(id))
            })
            .map(|sentence| self.independent_count(sentence))
            .max()
            .unwrap_or_default();
        let labels = self
            .labels
            .iter()
            .filter(|name| lower.contains(name.as_str()))
            .count();
        best_count + labels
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
    fn ordinary_questions_skip_meta_reports_and_preserve_direct_tests() {
        let report = "升级完成，实机库复测通过，弹窗文案命中第 5 轮。";
        assert!(!useful(report, "弹窗文案还记得吗"));
        assert!(useful(report, "实机库复测通过了几个"));
        assert!(!useful(
            "问「剪辑怎么收尾」，首轮仍会先给验收总结",
            "剪辑怎么收尾"
        ));
        assert!(useful("停用后无法调用，历史调用记录仍保留。", "停用以后呢"));
        assert!(useful(
            "在验收测试里，缓存命中率达到 95%。",
            "缓存命中率多少"
        ));
    }

    #[test]
    fn quoted_lookup_reports_do_not_displace_actual_answers() {
        let query = "仓库冻结后还可以下载吗";
        let plan = PassageQuery::new(query);
        for note in [
            "另一道「仓库冻结后还可以下载吗」这题，模型只看到了提问。",
            "| 仓库冻结后还可以下载吗 | 找到 Agent 第 27 轮 |",
            "我复测了“仓库冻结后还可以下载吗”，首条命中了测试说明。",
            "| 仓库冻结后还可以下载吗 | ❌ | ❌ |",
            "| 仓库冻结后还可以下载吗 | 找到测试报告 | 找到 Antigravity 第 57 轮原始说明 |",
            "| 仓库冻结后还可以下载吗 | Antigravity 第 57 轮 | 13 ms |",
            "再测 memory_recall(\"仓库冻结后还可以下载吗\")，直接命中 Codex",
        ] {
            assert_eq!(plan.score(note), 0, "{note}");
        }
        for answer in [
            "| 仓库冻结后还可以下载吗 | 仅管理员可以下载 |",
            "对于「仓库冻结后还可以下载吗」，答案是仅管理员可以下载。",
            "仓库冻结后还可以下载吗",
        ] {
            assert!(plan.score(answer) > 0, "{answer}");
        }
        assert_eq!(
            PassageQuery::new("上次星图拖拽动效改了什么")
                .score("| 上次星图拖拽动效改了什么 | ❌ | ❌ |"),
            0
        );
        assert_eq!(
            PassageQuery::new("上次星图拖拽动效改了什么").score(
                "| 上次星图拖拽动效改了什么 | 找到测试报告 | 找到 Antigravity 第 57 轮原始说明 |"
            ),
            0
        );
        assert_eq!(
            PassageQuery::new("上次星图拖拽动效改了什么")
                .score("| 上次星图拖拽动效改了什么 | Antigravity 第 57 轮 | 13 ms |"),
            0
        );
        assert_eq!(
            PassageQuery::new("蓝鲸镜头最后怎么剪")
                .score("| 蓝鲸镜头最后怎么剪 | 找到之前的评测记录 | 找到第 6 轮具体剪辑要求 |"),
            0
        );
        assert_eq!(
            PassageQuery::new("蓝鲸镜头最后怎么剪")
                .score("再测 memory_recall(\"蓝鲸镜头最后怎么剪\")，直接命中 Codex"),
            0
        );
        assert!(useful(
            "| 上次星图拖拽动效改了什么 | ❌ | ❌ |",
            "验收报告 召回 复测"
        ));
        let audit_recap = "GPT 停机前刚抽查发现一个很扎心的复发：星图拖拽动效、蓝鲸镜头这两道刚修好的题又失败了——原因是验收总结表也被采进了索引，优先捞出了总结表。";
        assert_eq!(
            PassageQuery::new("上次星图拖拽动效改了什么").score(audit_recap),
            0
        );
        assert_eq!(
            PassageQuery::new("蓝鲸镜头最后怎么剪").score(audit_recap),
            0
        );
        assert!(useful(audit_recap, "记忆自我污染 抽查"));
        let star_plan = PassageQuery::new("上次星图拖拽动效改了什么");
        assert_eq!(star_plan.concept_tier("关于星图拖拽动效"), 3);
        assert_eq!(
            star_plan.concept_tier("三维记忆星图的拨弦拖拽回弹、星光涟漪与游星彗尾动效"),
            3
        );
        assert_eq!(star_plan.concept_tier("星图，另一个组件动效"), 2);
        assert!(useful("| 下载复测 | 找到第 27 轮 |", "下载复测"));
    }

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
