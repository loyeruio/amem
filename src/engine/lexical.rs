use crate::engine::graph::NodeRef;
use jieba_rs::Jieba;
use regex::Regex;
use rust_stemmers::{Algorithm, Stemmer};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

const MAX_DOCUMENT_CHARS: usize = 2400;
const MAX_QUERY_CHARS: usize = 240;
const MAX_RESULTS: usize = 32;
const MAX_KEYWORD_RESULTS: usize = 128;
static JIEBA: OnceLock<Jieba> = OnceLock::new();

#[derive(Debug, Default)]
pub(crate) struct LexicalIndex {
    postings: HashMap<String, Vec<Posting>>,
    // Only distinct spellings are added here. The original posting lists
    // remain the source of truth for literals, mixed queries and identifiers.
    forms: HashMap<String, Vec<String>>,
    lengths: HashMap<NodeRef, u16>,
    total_length: u64,
}

#[derive(Clone, Debug)]
struct Posting {
    node: NodeRef,
    frequency: u8,
}

#[derive(Clone, Copy)]
enum TermKind {
    Fragment,
    Word,
    Identifier,
    Concept,
}

impl TermKind {
    fn weight(self) -> f32 {
        match self {
            Self::Fragment => 0.28,
            Self::Word => 1.0,
            Self::Identifier => 1.18,
            Self::Concept => 0.88,
        }
    }
}

#[derive(Clone, Copy)]
struct Term {
    kind: TermKind,
    frequency: u8,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LexicalMatch {
    pub node: NodeRef,
    pub score: f32,
    pub confident: bool,
}

#[derive(Default)]
struct Evidence {
    relevance: f32,
    coverage: f32,
    words: usize,
    han_words: usize,
    fragments: usize,
    concepts: usize,
    concept_weight: f32,
    anchor_concepts: u32,
}

const GLOBAL_ANCHORED_TOPIC_COUNT: usize = 3;
const ANCHORED_TOPICS: [[&str; 3]; 7] = [
    ["@load_test", "@concurrent_requests", "@tail_latency"],
    ["@auth", "@health", "@service_availability"],
    ["@activation", "@boundary", "@full_text_index"],
    ["@deployment", "@rollback", "@prior_build"],
    ["@parallel_tasks", "@task_cancel", "@task_isolation"],
    ["@graph", "@hover", "@graph_edge"],
    ["@credential", "@browser_storage", "@live_subscription"],
];

fn english_root(word: &str) -> Cow<'_, str> {
    static STEMMER: OnceLock<Stemmer> = OnceLock::new();
    if !(3..=48).contains(&word.len()) || !word.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Cow::Borrowed(word);
    }
    STEMMER
        .get_or_init(|| Stemmer::create(Algorithm::English))
        .stem(word)
}

impl LexicalIndex {
    pub fn insert(&mut self, node: NodeRef, fields: &[&str]) {
        let text = fields.join(" ");
        let terms = analyze(&text, MAX_DOCUMENT_CHARS);
        let length = terms.values().map(|term| u16::from(term.frequency)).sum();
        self.lengths.insert(node, length);
        self.total_length += u64::from(length);
        for (term, entry) in terms {
            self.postings
                .entry(term)
                .or_insert_with_key(|word| {
                    let root = english_root(word);
                    if root != *word {
                        self.forms
                            .entry(root.into_owned())
                            .or_default()
                            .push(word.clone());
                    }
                    Vec::with_capacity(1)
                })
                .push(Posting {
                    node,
                    frequency: entry.frequency,
                });
        }
    }

    // Each document contributes to document frequency only once per family,
    // even if it contains both "deploy" and "deployed".
    fn postings_for(&self, term: &str, english: bool) -> Option<Cow<'_, [Posting]>> {
        let literal = self.postings.get(term);
        let Some(forms) = self.forms.get(term).filter(|_| english) else {
            return literal.map(|items| Cow::Borrowed(items.as_slice()));
        };
        if literal.is_none() && forms.len() == 1 {
            return Some(Cow::Borrowed(&self.postings[&forms[0]]));
        }
        let mut frequencies = HashMap::<NodeRef, u8>::new();
        for posting in literal
            .into_iter()
            .chain(forms.iter().map(|form| &self.postings[form]))
            .flatten()
        {
            let frequency = frequencies.entry(posting.node).or_default();
            *frequency = frequency.saturating_add(posting.frequency);
        }
        Some(Cow::Owned(
            frequencies
                .into_iter()
                .map(|(node, frequency)| Posting { node, frequency })
                .collect(),
        ))
    }

    /// Eligibility is resolved against the current graph before ranking, including validity windows.
    pub fn search(
        &self,
        query: &str,
        keywords: Option<&[String]>,
        local_scope: impl Fn(NodeRef, Option<&[String]>) -> Option<bool>,
    ) -> Vec<LexicalMatch> {
        let body = question_body(query);
        let hits = self.rank(body, keywords, &local_scope);
        // Commas can separate conversational clauses as well as keyword lists.
        // Keep concise terms strict and only try concept matching after a literal miss.
        let chinese_clauses = keywords.is_some_and(|terms| match terms {
            [term] => term.chars().all(is_han) && term.chars().count() > 3,
            [..] => {
                terms.len() > 1
                    && terms
                        .iter()
                        .all(|term| term.chars().all(is_han) && term.chars().count() >= 5)
            }
        });
        if hits.is_empty() && chinese_clauses {
            return self.rank(body, None, &local_scope);
        }
        hits
    }

    fn rank(
        &self,
        body: &str,
        keywords: Option<&[String]>,
        local_scope: impl Fn(NodeRef, Option<&[String]>) -> Option<bool>,
    ) -> Vec<LexicalMatch> {
        if self.lengths.is_empty() {
            return Vec::new();
        }
        let terms = match keywords {
            Some(keywords) => keywords
                .iter()
                .flat_map(|word| keyword_postings(word))
                .map(|word| {
                    (
                        word,
                        Term {
                            kind: TermKind::Word,
                            frequency: 1,
                        },
                    )
                })
                .collect::<HashMap<_, _>>(),
            None => question_terms(body),
        };
        let exact_count = keywords.map(|_| terms.len());
        let english = keywords.is_none() && english_text(body);
        let documents = self.lengths.len() as f32;
        let average_length = (self.total_length as f32 / documents).max(1.0);
        let mut evidence = HashMap::<NodeRef, Evidence>::new();
        let mut query_weight = 0.0;
        let mut unseen_word_weight = 0.0;
        let mut identifiers = 0;
        let mut query_concept_weight = 0.0;
        // Stable traversal also keeps floating point ties reproducible between processes.
        let mut terms: Vec<_> = terms.into_iter().collect();
        if english {
            terms.retain(|(word, _)| !question_word(word));
            for (word, _) in &mut terms {
                let root = english_root(word);
                if root != *word {
                    *word = root.into_owned();
                }
            }
        }
        terms.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        terms.dedup_by(|a, b| a.0 == b.0);
        for (term, query_term) in terms {
            let family = self.postings_for(&term, english);
            let postings = family.as_deref();
            // Keep the corpus size as a common normalizer, but don't let
            // invisible hits make a project's only match look ubiquitous.
            let frequency = postings.map_or(0.0, |items| {
                if english {
                    items
                        .iter()
                        .filter(|p| local_scope(p.node, None).is_some())
                        .count() as f32
                } else {
                    items.len() as f32
                }
            });
            let rarity = (1.0 + (documents - frequency + 0.5) / (frequency + 0.5)).ln();
            let mut weight = if english {
                query_term.kind.weight() * rarity
            } else {
                query_term.kind.weight() * rarity.clamp(0.2, 4.0)
            };
            if postings.is_none() && matches!(query_term.kind, TermKind::Fragment) {
                weight *= 0.5;
            }
            identifiers += usize::from(matches!(query_term.kind, TermKind::Identifier));
            if postings.is_none() && matches!(query_term.kind, TermKind::Word) {
                unseen_word_weight += weight;
            }
            query_weight += weight;
            let is_concept = matches!(query_term.kind, TermKind::Concept);
            let anchor = if is_concept {
                ANCHORED_TOPICS
                    .iter()
                    .flatten()
                    .position(|name| *name == term.as_str())
                    .map_or(0, |position| 1 << position)
            } else {
                0
            };
            if is_concept {
                query_concept_weight += weight;
            }
            let Some(postings) = postings else { continue };
            for posting in postings {
                let item = evidence.entry(posting.node).or_default();
                let length_ratio = f32::from(self.lengths[&posting.node]) / average_length;
                let tf = f32::from(posting.frequency);
                // BM25 term-frequency saturation and length normalization.
                let bm25 = tf * 2.2 / (tf + 1.2 * (0.55 + 0.45 * length_ratio));
                item.relevance += weight * bm25;
                item.coverage += weight;
                match query_term.kind {
                    TermKind::Fragment => item.fragments += 1,
                    TermKind::Concept => {
                        item.concepts += 1;
                        item.concept_weight += weight;
                        item.anchor_concepts |= anchor;
                    }
                    TermKind::Word | TermKind::Identifier => {
                        item.words += 1;
                        item.han_words += usize::from(term.starts_with(is_han));
                    }
                }
            }
        }

        let mut ranked = Vec::new();
        for (node, item) in evidence {
            if exact_count.is_some_and(|count| item.words != count) {
                continue;
            }
            let Some(in_scope) = local_scope(node, keywords) else {
                continue;
            };
            let coverage = item.coverage / query_weight;
            let independent_matches = if english {
                // A rare subject may be the only literal overlap with a short reply.
                // Keep the stricter confidence check below for skipping semantic search.
                item.words >= 2 || item.words == 1 && coverage >= 0.25
            } else if in_scope {
                item.han_words >= 1 && (item.words + item.concepts >= 2 || item.fragments >= 3)
                    || item.concepts >= 2 && (item.words >= 1 || item.concepts >= 3)
                    || item.fragments >= 5
            } else {
                // Product names alone can match many unrelated questions. A global
                // candidate needs additional evidence from the query's subject.
                item.han_words >= 2
                    || item.han_words >= 1 && (item.fragments >= 3 || item.concepts >= 2)
                    || item.concepts >= 3
            };
            let minimum_coverage = if in_scope { 0.115 } else { 0.255 };
            let concept_coverage = item.concept_weight / query_concept_weight.max(1.0);
            let concept_match = in_scope && item.concepts >= 3 && concept_coverage >= 0.44;
            // These three independent anchors identify the same question even if it contains
            // conversational phrasing with few literal tokens in common with a benchmark report.
            let anchored_topic = (0..ANCHORED_TOPICS.len()).any(|index| {
                let mask = 0b111 << (3 * index);
                (in_scope || index < GLOBAL_ANCHORED_TOPIC_COUNT)
                    && item.anchor_concepts & mask == mask
            });
            // On a small project, unmatched conversational fragments have a
            // higher IDF than the only document mentioning the subject. Accept
            // a scoped lead only with all identifiers and an actual Han word.
            let named_subject = in_scope
                && !english
                && identifiers > 0
                && item.han_words > 0
                && item.words - item.han_words == identifiers
                && item.coverage >= minimum_coverage * (query_weight - 0.5 * unseen_word_weight);
            let relevant = match exact_count {
                Some(count) => item.words == count,
                None => {
                    anchored_topic
                        || concept_match
                        || named_subject
                        || independent_matches && coverage >= minimum_coverage
                }
            };
            if !relevant {
                continue;
            }
            let concept_bonus = if item.concepts >= 2 {
                0.13 * concept_coverage
            } else if in_scope && item.concepts == 1 && item.words >= 2 {
                // Prefer a whole matching concept over an incidental shared
                // word once multiple literal terms locate the subject.
                0.06 * concept_coverage
            } else {
                0.0
            };
            let lexical = if english {
                item.relevance / query_weight
            } else {
                0.72 * coverage + 0.28 * item.relevance / query_weight
            };
            let score = (lexical + concept_bonus + if anchored_topic { 0.18 } else { 0.0 })
                * if in_scope { 1.32 } else { 1.0 };
            ranked.push(LexicalMatch {
                node,
                score,
                confident: exact_count.is_some()
                    || anchored_topic && in_scope
                    || coverage >= 0.40 && item.words >= 2,
            });
        }
        ranked.sort_unstable_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| stable_order(a.node).cmp(&stable_order(b.node)))
        });
        ranked.truncate(if keywords.is_some() {
            MAX_KEYWORD_RESULTS
        } else {
            MAX_RESULTS
        });
        ranked
    }
}

fn stable_order(node: NodeRef) -> (u8, u32) {
    match node {
        NodeRef::Memory(id) => (0, id),
        NodeRef::Wiki(id) => (1, id),
        NodeRef::Cue(id) => (2, id),
    }
}

pub(crate) fn has_han(text: &str) -> bool {
    text.chars().any(is_han)
}

pub(crate) fn lookup_terms(text: &str) -> Vec<String> {
    lookup_plan(text).0
}

// In an explicit contrast a rejected alternative should not get a
// positive vote. Only drop complete, short correction clauses when another
// alternative is named. Preserve questions ("是不是"), negated requirements,
// identifiers, and generic statements like "不要删除原文".
pub(crate) fn focus_question(query: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    if !["不是", "不要", "别查", "不看"]
        .iter()
        .any(|w| query.contains(w))
    {
        return Cow::Borrowed(query);
    }
    let mut result = String::new();
    let mut removed = false;
    for clause in query.split_inclusive(['，', ',', '。', '；', ';']) {
        let trimmed = clause
            .trim()
            .trim_end_matches(['，', ',', '。', '；', ';'])
            .trim();
        let negative = ["不是", "我不要", "不要", "别查", "不看"]
            .iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix))
            .map(|s| s.trim_end_matches('的').trim());
        // Limit implicit alternatives to unambiguous paired client terms.
        // Other noun phrases need an explicit correction marker.
        if negative.is_some_and(|noun| {
            (2..=8).contains(&noun.chars().count())
                && noun.chars().all(is_han)
                && (COMPETING.iter().any(|(a, b)| {
                    (*a == noun && query.contains(b)) || (*b == noun && query.contains(a))
                }) || trimmed.starts_with("不是")
                    && ["要的是", "找的是", "查的是", "而是"]
                        .iter()
                        .any(|m| query.contains(m)))
        }) {
            removed = true;
            result.push(' ');
        } else {
            result.push_str(clause);
        }
    }
    if removed && result.chars().any(char::is_alphanumeric) {
        Cow::Owned(result)
    } else {
        Cow::Borrowed(query)
    }
}

pub(crate) fn asks_latest(query: &str) -> bool {
    ["最后", "最终", "最新", "现行", "后来", "现在", "目前"]
        .iter()
        .any(|s| query.contains(s))
        && !asks_original(query)
}

fn asks_original(query: &str) -> bool {
    ["最初", "一开始", "最早", "原本", "原先", "原方案"]
        .iter()
        .any(|s| query.contains(s))
}

pub(crate) fn handoff_question(query: &str) -> bool {
    !asks_original(query)
        && (asks_latest(query)
            || [
                "接着",
                "继续",
                "原话",
                "怎么定",
                "之前",
                "当时",
                "到底",
                "记得",
                "还是",
            ]
            .iter()
            .any(|s| query.contains(s)))
}

/// Keep the subject of a handoff separate from instructions about the answer.
/// Only remove a delivery clause after a substantive question. A technical
/// identifier in a follow-up can change the scope, so never discard it.
pub(crate) fn dialogue_question(query: &str) -> Cow<'_, str> {
    use std::sync::LazyLock;
    static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:请|麻烦|你)?(?:帮我|给我|接着|继续|再|先|把|按|回到|翻翻|找找|给个|写一条)",
            r".*(?:原话|依据|用例|对话|记录|接着|继续|查一下)"
        ))
        .unwrap()
    });
    static FRAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:麻烦|请|你|咱们|我)?(?:帮我|帮忙|我记得|记得|看看|接着|继续|之前|上次)+(?:接着|继续)?(?:做|弄|改)?|",
            r"(?:最后|最终|到底|后来)(?:是|的)?(?:怎么|如何)?(?:定的|决定的|处理的|说的)?|",
            r"怎么(?:处理|说|定)的?|(?:之后|以后|的时候)(?:[，,]|$)|要是|还是|当时"
        )).unwrap()
    });
    let focused = focus_question(query);
    if !has_han(&focused) || focused.chars().count() < 10 || !handoff_question(&focused) {
        return focused;
    }
    let mut subject = focused.as_ref();
    for (at, ch) in focused.match_indices(['？', '?', '，', ',', '。']) {
        let suffix = focused[at + ch.len()..].trim();
        if focused[..at]
            .chars()
            .filter(|c| c.is_alphanumeric())
            .count()
            >= 4
            && REQUEST.is_match(suffix)
            && !suffix.contains(|c: char| c.is_ascii_alphanumeric())
            && !suffix.contains(['？', '?'])
        {
            subject = &focused[..at + ch.len()];
            break;
        }
    }
    let terms = FRAME.replace_all(subject, " ");
    if terms.chars().filter(|c| c.is_alphanumeric()).count() >= 4 {
        Cow::Owned(terms.trim().to_owned())
    } else {
        focused
    }
}

const COMPETING: &[(&str, &str)] = &[
    ("移动端", "桌面端"),
    ("手机端", "电脑端"),
    ("客户端", "服务端"),
    ("前端", "后端"),
    ("测试环境", "生产环境"),
    ("导入", "导出"),
    ("上传", "下载"),
];

/// The word index splits on non-ASCII letters. Allow typographic punctuation
/// in English prose, leaving other scripts to their own retrieval paths.
pub(crate) fn english_text(text: &str) -> bool {
    text.bytes().any(|c| c.is_ascii_alphabetic())
        && !text.chars().any(|c| !c.is_ascii() && c.is_alphabetic())
}

fn question_word(term: &str) -> bool {
    matches!(
        term,
        "who"
            | "when"
            | "where"
            | "which"
            | "why"
            | "did"
            | "does"
            | "do"
            | "was"
            | "were"
            | "are"
            | "is"
            | "has"
            | "have"
            | "had"
            | "would"
            | "could"
            | "can"
            | "to"
            | "of"
            | "in"
            | "on"
            | "at"
            | "an"
            | "it"
            | "he"
            | "she"
            | "they"
            | "we"
            | "you"
            | "his"
            | "her"
            | "their"
    )
}

// Conversational padding otherwise consumes most of the limited FTS probes
// and dilutes BM25 coverage. Keep literal keyword search and stored text intact.
fn question_terms(text: &str) -> HashMap<String, Term> {
    static FRAME: OnceLock<Regex> = OnceLock::new();
    let text: String = text.chars().take(MAX_QUERY_CHARS).collect();
    if !has_han(&text) || text.chars().count() < 10 && !text.contains(['，', ',']) {
        return analyze(&text, MAX_QUERY_CHARS);
    }
    let frame = FRAME.get_or_init(|| {
        Regex::new(concat!(
            "麻烦|能不能|能否|帮我|帮忙|请问|有没有|我印象里|记不记得|还记得|我记得|",
            "回忆一下|确认一下|查一下|看一下|想问一下|当时|上次|的时候|怎么定的|",
            "是什么|为什么[要会]?|怎么回事|哪一个|这个|那个|来着"
        ))
        .unwrap()
    });
    analyze(
        &frame.replace_all(&focus_question(&text), " "),
        MAX_QUERY_CHARS,
    )
}

// A concept is one piece of evidence even if several of its aliases occur.
// Restrict expansion to labels already used by the local lexical index.
pub(crate) fn concept_labels(key: &str) -> Option<&'static [&'static str]> {
    CONCEPTS
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, labels)| *labels)
}

// A long numbered reference is more specific than surrounding prose.
// Leave short product names, protocol versions and numbers alone.
pub(crate) fn numbered_reference(token: &str) -> bool {
    let stem = token.trim_end_matches(|c: char| c.is_ascii_digit());
    token.len() <= 64
        && token.len() - stem.len() >= 4
        && stem.len() >= 2
        && stem
            .bytes()
            .all(|c| c.is_ascii_alphabetic() || matches!(c, b'_' | b'-'))
        && stem.bytes().any(|c| c.is_ascii_alphabetic())
}

pub(crate) fn lookup_plan(text: &str) -> (Vec<String>, Vec<String>) {
    let mut terms: Vec<_> = question_terms(question_body(text)).into_iter().collect();
    terms.sort_by(|(a, x), (b, y)| {
        y.kind
            .weight()
            .total_cmp(&x.kind.weight())
            .then_with(|| b.len().cmp(&a.len()))
            .then_with(|| a.cmp(b))
    });
    let mut anchors: Vec<_> = terms
        .iter()
        .filter(|(_, t)| {
            matches!(
                t.kind,
                TermKind::Word | TermKind::Identifier | TermKind::Concept
            )
        })
        .map(|(s, _)| s.clone())
        .take(16)
        .collect();
    let mut keys: Vec<_> = terms.into_iter().map(|(s, _)| s).take(16).collect();
    if let Some(words) = keyword_terms(text) {
        for w in words.into_iter().rev() {
            if !anchors.contains(&w) {
                anchors.insert(0, w.clone());
            }
            if !keys.contains(&w) {
                keys.insert(0, w);
            }
        }
    }
    (keys, anchors)
}

// Only the derived FTS field is augmented. Returned text always comes from the source row.
pub(crate) fn index_body(text: &str, workspace: Option<&str>) -> String {
    let mut result = text.to_owned();
    if let Some(ws) = workspace {
        result.push_str(" amemws");
        result.push_str(&hex::encode(ws));
    }
    if has_han(text) {
        let mut terms: Vec<_> = analyze(text, MAX_DOCUMENT_CHARS).into_keys().collect();
        terms.sort_unstable();
        for term in terms
            .into_iter()
            .filter(|s| has_han(s) || s.starts_with('@'))
            .take(512)
        {
            result.push(' ');
            result.push_str(&term);
        }
    }
    result
}

// A short A-not-A question (留没留, 支持不支持) is not a literal search term.
// Only called for short runs of Han characters, never technical identifiers.
fn is_choice_question(term: &str) -> bool {
    let chars: Vec<_> = term.chars().collect();
    [1, 2].into_iter().any(|width| {
        chars
            .windows(width * 2 + 1)
            .any(|part| matches!(part[width], '没' | '不') && part[..width] == part[width + 1..])
    })
}

pub(crate) fn keyword_terms(query: &str) -> Option<Vec<String>> {
    let query = question_body(query)
        .trim()
        .trim_end_matches(['?', '？'])
        .trim_end();
    if query.is_empty() || query.len() > 96 {
        return None;
    }
    let query: String = query.chars().map(normalize_ascii).collect();
    let body = if technical_anchors(&query).is_empty() {
        &query
    } else {
        [
            "的问题根因",
            "的根本原因",
            "的根因",
            "的原因",
            "的问题",
            "根因是什么",
        ]
        .iter()
        .find_map(|tail| query.strip_suffix(tail))
        .unwrap_or(&query)
    };
    let mut terms = Vec::new();
    for part in body.split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '、')) {
        let mut remaining = part;
        while let Some(first) = remaining.chars().next() {
            let han = is_han(first);
            let end = remaining
                .char_indices()
                .find_map(|(idx, ch)| (is_han(ch) != han).then_some(idx))
                .unwrap_or(remaining.len());
            let (term, rest) = remaining.split_at(end);
            remaining = rest;
            let term = if RECORDING_ALIASES.contains(&term) {
                "录屏"
            } else {
                term
            };
            let term = if han {
                term
            } else {
                term.trim_matches(['-', '/', '_', '.'])
            };
            let valid = if han {
                (2..=8).contains(&term.chars().count())
                    // A short clause can be a question even after an entity or
                    // a space. Requiring that whole clause loses the answer.
                    && ![
                        "如何", "怎么", "怎样", "什么", "何时", "为何", "哪些", "哪个",
                        "哪条", "哪里", "是否", "能否", "帮我", "请问",
                    ]
                    .iter()
                    .any(|marker| term.contains(marker))
                    && !is_choice_question(term)
                    && !term.ends_with(['吗', '呢', '嘛'])
            } else {
                let length = if term.bytes().all(|ch| ch.is_ascii_digit()) {
                    3
                } else {
                    2
                };
                (length..=40).contains(&term.len())
                    && term.chars().all(identifier_char)
                    && (!term.contains(['-', '/', '_', '.']) || term.len() >= 4)
            };
            if !valid
                || is_stop(term)
                || matches!(term, "ok" | "hi" | "hello" | "thanks" | "你好" | "谢谢")
            {
                return None;
            }
            if !terms.iter().any(|item| item == term) {
                terms.push(term.to_owned());
            }
        }
    }
    (1..=3).contains(&terms.len()).then_some(terms)
}

const RECORDING_ALIASES: &[&str] = &["屏幕录制", "录制屏幕", "屏幕录像"];

pub(crate) fn technical_anchors(query: &str) -> Vec<String> {
    let query: String = query.chars().map(normalize_ascii).collect();
    query
        .split(|ch| !identifier_char(ch))
        .map(|token| token.trim_matches(['-', '/', '_', '.']))
        .filter(|token| {
            is_file_identifier(token)
                || numbered_reference(token)
                || token.strip_prefix('p').is_some_and(|p| {
                    (2..=4).contains(&p.len()) && p.bytes().all(|ch| ch.is_ascii_digit())
                })
        })
        .map(str::to_owned)
        .collect()
}

pub(crate) fn is_file_identifier(token: &str) -> bool {
    (4..=64).contains(&token.len())
        && token.rsplit_once('.').is_some_and(|(stem, extension)| {
            !stem.is_empty()
                && (1..=8).contains(&extension.len())
                && extension.bytes().all(|ch| ch.is_ascii_alphabetic())
                && token.chars().all(identifier_char)
        })
}

fn keyword_postings(word: &str) -> Vec<String> {
    if !word.starts_with(is_han) || word.chars().count() <= 3 {
        return vec![word.to_owned()];
    }
    // Longer phrases use existing trigram postings as candidates. The caller verifies the full text.
    let offsets: Vec<_> = word
        .char_indices()
        .map(|(offset, _)| offset)
        .chain([word.len()])
        .collect();
    offsets
        .windows(4)
        .map(|window| &word[window[0]..window[3]])
        .filter(|fragment| !is_stop(fragment))
        .map(str::to_owned)
        .collect()
}

pub(crate) fn matches_keyword(fields: &[&str], term: &str) -> bool {
    fields.iter().any(|field| {
        if term.starts_with(is_han) {
            return field.contains(term)
                || term == "录屏" && RECORDING_ALIASES.iter().any(|alias| field.contains(alias));
        }
        let normalized: String = field.chars().map(normalize_ascii).collect();
        if term.contains(['-', '/', '_', '.']) {
            normalized
                .split(|ch| !identifier_char(ch))
                .any(|token| token.trim_matches(['-', '/', '_', '.']) == term)
        } else {
            normalized
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|token| token == term)
        }
    })
}

fn identifier_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '-' | '/' | '_' | '.')
}

fn normalize_ascii(ch: char) -> char {
    match ch {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(ch as u32 - 0xfee0)
            .unwrap()
            .to_ascii_lowercase(),
        _ => ch.to_ascii_lowercase(),
    }
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}')
}

fn question_body(query: &str) -> &str {
    let Some((intro, body)) = query.split_once(['。', '！', '!', '；', ';', '\n']) else {
        return query;
    };
    if intro.is_empty() || intro.chars().count() > 24 || body.trim().is_empty() {
        return query;
    }
    static PREFACE: OnceLock<Regex> = OnceLock::new();
    let generic = PREFACE.get_or_init(|| {
        Regex::new(concat!(
            r"^(?:(?:请|帮我|帮忙|麻烦|先|查阅|核对|核实|复核|查看|回顾|复盘|查|一下|这条|那条|这|的|之前",
            r"|相关|历史|会话|聊天|记录|内容|资料|信息)\s*)+$"
        )).expect("valid generic preface pattern")
    });
    if generic.is_match(intro.trim()) {
        body.trim_start()
    } else {
        query
    }
}

fn analyze(text: &str, max_chars: usize) -> HashMap<String, Term> {
    let normalized: String = text
        .chars()
        .take(max_chars)
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0)
                .unwrap()
                .to_ascii_lowercase(),
            _ => c.to_ascii_lowercase(),
        })
        .collect();
    let mut terms = HashMap::new();
    for word in normalized.split(|c: char| !c.is_ascii_alphanumeric()) {
        if word.len() >= 2 && !is_stop(word) {
            add_term(&mut terms, word, TermKind::Identifier);
        }
    }
    for token in normalized
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '/' | '_' | '.')))
    {
        let token = token.trim_matches(['-', '/', '_', '.']);
        if (4..=64).contains(&token.len()) && token.contains(['-', '/', '_', '.']) {
            add_term(&mut terms, token, TermKind::Identifier);
        }
    }
    for run in normalized
        .split(|c: char| !is_han(c))
        .filter(|run| run.chars().nth(1).is_some())
    {
        let segmenter = JIEBA.get_or_init(Jieba::new);
        for token in segmenter.cut_for_search(run, false) {
            if token.word.chars().nth(1).is_some() && !is_stop(token.word) {
                add_term(&mut terms, token.word, TermKind::Word);
            }
        }
        let offsets: Vec<_> = run
            .char_indices()
            .map(|(offset, _)| offset)
            .chain([run.len()])
            .collect();
        for size in [2, 3] {
            for window in offsets.windows(size + 1) {
                let fragment = &run[window[0]..window[size]];
                if !is_stop(fragment) && !terms.contains_key(fragment) {
                    add_term(&mut terms, fragment, TermKind::Fragment);
                }
            }
        }
    }
    if RECORDING_ALIASES
        .iter()
        .any(|alias| normalized.contains(alias))
        && !terms.contains_key("录屏")
    {
        add_term(&mut terms, "录屏", TermKind::Word);
    }
    for (concept, labels) in CONCEPTS {
        if labels.iter().any(|label| {
            if label.is_ascii() && !label.contains(' ') {
                terms.contains_key(*label)
            } else if label.is_ascii() {
                normalized.match_indices(label).any(|(begin, matched)| {
                    let end = begin + matched.len();
                    !normalized[..begin].ends_with(|c: char| c.is_ascii_alphanumeric())
                        && !normalized[end..].starts_with(|c: char| c.is_ascii_alphanumeric())
                })
            } else {
                normalized.contains(label)
            }
        }) {
            add_term(&mut terms, concept, TermKind::Concept);
        }
    }
    terms
}

fn add_term(terms: &mut HashMap<String, Term>, text: &str, kind: TermKind) {
    let term = terms
        .entry(text.to_owned())
        .or_insert(Term { kind, frequency: 0 });
    if kind.weight() > term.kind.weight() {
        term.kind = kind;
    }
    term.frequency = term.frequency.saturating_add(1).min(6);
}

fn is_stop(word: &str) -> bool {
    matches!(
        word,
        "的确"
            | "如何"
            | "怎么"
            | "怎样"
            | "什么"
            | "哪些"
            | "是否"
            | "哪个"
            | "哪条"
            | "哪一"
            | "为何"
            | "为什么"
            | "能否"
            | "能不能"
            | "有没有"
            | "是不是"
            | "应该"
            | "一下"
            | "这条"
            | "帮我"
            | "请问"
            | "通过"
            | "the"
            | "and"
            | "for"
            | "this"
            | "how"
            | "with"
            | "from"
            | "what"
    )
}

// Common engineering terms that preserve meaning across Chinese narration and English logs.
// A concept contributes one feature even if a field contains multiple synonyms.
const CONCEPTS: &[(&str, &[&str])] = &[
    (
        "@load_test",
        &["压测", "压力测试", "负载测试", "load test", "stress test"],
    ),
    (
        "@concurrent_requests",
        &[
            "并发",
            "一起压测",
            "一起请求",
            "同时请求",
            "同时访问",
            "concurrent",
            "concurrency",
        ],
    ),
    (
        "@tail_latency",
        &[
            "最慢的请求",
            "最慢请求",
            "长尾延迟",
            "尾延迟",
            "尾部耗时",
            "p90",
            "p95",
            "p99",
            "p999",
            "tail latency",
        ],
    ),
    (
        "@auth",
        &[
            "鉴权",
            "校验凭据",
            "凭证校验",
            "凭证检查",
            "认证",
            "授权",
            "未授权",
            "401",
            "authenticate",
            "authentication",
            "unauthorized",
        ],
    ),
    ("@background", &["后台", "background"]),
    (
        "@window_visibility",
        &["窗口", "黑窗", "隐藏终端", "console window", "hide window"],
    ),
    (
        "@agent_handoff",
        &[
            "接手",
            "续接",
            "交接",
            "换了助手",
            "新会话能召回",
            "handoff",
        ],
    ),
    (
        "@recent_work",
        &[
            "刚刚那次",
            "刚写入",
            "最新会话",
            "近期会话",
            "最近会话",
            "latest session",
        ],
    ),
    (
        "@stale_context",
        &[
            "旧记录",
            "旧会话",
            "过去类似的记录",
            "历史相似记录",
            "stale context",
        ],
    ),
    (
        "@full_text_index",
        &[
            "全文检索",
            "全文搜索",
            "排除fts",
            "fts5",
            "full text search",
        ],
    ),
    (
        "@graph_neurons",
        &["图里的节点", "神经元", "图节点", "图谱节点", "graph node"],
    ),
    ("@branding", &["品牌", "标志", "brand", "logo"]),
    ("@cache", &["缓存", "cache"]),
    (
        "@capture",
        &["录屏", "录制", "采集", "capture", "recording"],
    ),
    (
        "@caption",
        &["字幕", "caption", "captions", "subtitle", "subtitles"],
    ),
    ("@cascade", &["级联", "样式覆盖", "cascade", "cascading"]),
    ("@cli", &["命令行", "控制台", "cli", "console", "terminal"]),
    ("@coding", &["编码", "编程", "coding", "programming"]),
    (
        "@column",
        &["表头", "列名", "字段", "column", "field", "header"],
    ),
    (
        "@credential",
        &[
            "凭据",
            "令牌",
            "登录信息",
            "登录凭证",
            "credential",
            "credentials",
            "token",
            "bearer",
        ],
    ),
    (
        "@desktop_client",
        &["桌面端", "电脑端", "电脑上", "桌面客户端", "desktop client"],
    ),
    (
        "@mobile_client",
        &["移动端", "手机端", "手机上", "移动客户端", "mobile client"],
    ),
    ("@daemon", &["守护进程", "服务进程", "daemon"]),
    (
        "@deployment",
        &[
            "部署",
            "发布",
            "发版",
            "发新包",
            "版本上线",
            "deploy",
            "deployment",
            "release",
        ],
    ),
    (
        "@rollback",
        &[
            "回滚",
            "版本回退",
            "还原版本",
            "恢复运行",
            "怎么恢复",
            "如何恢复",
            "换回旧版",
            "回到上一版",
            "rollback",
            "roll back",
            "revert release",
        ],
    ),
    (
        "@prior_build",
        &[
            "旧版本",
            "旧版",
            "上一版",
            "之前的版本",
            "之前程序",
            "旧程序",
            "二进制",
            "last known good",
            "previous build",
            "old binary",
        ],
    ),
    (
        "@parallel_tasks",
        &[
            "并行任务",
            "并发任务",
            "多个任务",
            "多条任务",
            "同时跑",
            "好几项",
            "好几篇",
            "生成多篇",
            "parallel tasks",
            "concurrent tasks",
        ],
    ),
    (
        "@task_cancel",
        &[
            "强停",
            "停掉",
            "停止任务",
            "中止任务",
            "取消执行",
            "取消任务",
            "只取消",
            "中断任务",
            "cancel task",
            "abort task",
            "terminate task",
        ],
    ),
    (
        "@task_isolation",
        &[
            "单独",
            "只停",
            "单个任务",
            "其中一条",
            "其中一篇",
            "互不影响",
            "另一条任务",
            "相互独立",
            "任务隔离",
            "one of them",
            "other tasks",
        ],
    ),
    (
        "@hover",
        &[
            "悬停",
            "指针经过",
            "鼠标经过",
            "鼠标移上",
            "划过",
            "hover",
            "mouseover",
        ],
    ),
    (
        "@graph_edge",
        &[
            "关联线",
            "连线",
            "线路",
            "连边",
            "边颜色",
            "分段着色",
            "edge color",
            "graph edge",
            "link colour",
        ],
    ),
    (
        "@browser_storage",
        &[
            "浏览器持久存储",
            "浏览器存储",
            "浏览器本地存储",
            "localstorage",
            "sessionstorage",
            "web storage",
            "browser storage",
        ],
    ),
    (
        "@live_subscription",
        &[
            "订阅实时",
            "实时通知",
            "实时订阅",
            "事件推送",
            "服务器推送",
            "实时进展",
            "sse",
            "eventsource",
            "server sent events",
        ],
    ),
    ("@dedup", &["去重", "复用旧", "dedup", "deduplication"]),
    ("@embedding", &["嵌入", "向量化", "embedding", "embeddings"]),
    (
        "@extract",
        &["抽取", "提取", "提炼", "extract", "extraction"],
    ),
    (
        "@failure",
        &["失败", "异常", "fail", "failed", "failure", "error"],
    ),
    ("@foreground", &["前台", "foreground"]),
    ("@health", &["探活", "健康检查", "health", "healthcheck"]),
    (
        "@service_availability",
        &[
            "服务没跑起来",
            "服务没启动",
            "服务没起来",
            "服务是否在跑",
            "进程未启动",
            "正常监听",
            "服务在线",
            "http 200",
            "service is down",
            "server is running",
        ],
    ),
    ("@index", &["索引", "index", "indexing"]),
    (
        "@init",
        &["初始化", "种子", "initialize", "initialization", "seed"],
    ),
    ("@layout", &["布局", "同行", "layout", "inline"]),
    ("@media", &["媒体", "成片", "视频", "media", "video"]),
    ("@navigation", &["导航", "菜单", "navigation", "menu"]),
    (
        "@persistence",
        &[
            "持久",
            "保存",
            "存储",
            "durable",
            "persist",
            "persistence",
            "storage",
        ],
    ),
    ("@quota", &["额度", "限额", "配额", "quota", "limit"]),
    ("@ranking", &["排序", "重排", "rank", "ranking", "rerank"]),
    (
        "@recall",
        &[
            "召回",
            "检索",
            "查询",
            "recall",
            "search",
            "query",
            "retrieval",
        ],
    ),
    ("@restart", &["拉起", "重启", "restart", "relaunch"]),
    (
        "@review",
        &["审阅", "审查", "审看", "验收", "review", "review_pending"],
    ),
    ("@session", &["会话", "聊天", "session", "chat"]),
    ("@style", &["样式", "样式表", "css", "style", "stylesheet"]),
    ("@success", &["成功", "success", "passed"]),
    ("@timeout", &["超时", "timeout", "deadline"]),
    (
        "@verify",
        &["核对", "校验", "验证", "verify", "verification", "validate"],
    ),
    ("@write", &["写入", "落盘", "write", "insert"]),
    (
        "@activation",
        &[
            "点亮",
            "激活",
            "叫醒",
            "神经元触发",
            "发放阈值",
            "activation",
            "firing threshold",
        ],
    ),
    (
        "@alert",
        &["告警", "报警", "提醒", "发出警告", "alert", "warning"],
    ),
    (
        "@allocation",
        &[
            "发放",
            "派发",
            "分配",
            "发额度",
            "allocate",
            "allocation",
            "grant",
        ],
    ),
    (
        "@append",
        &[
            "新增条目",
            "新条目",
            "新记录",
            "插入",
            "新增记录",
            "append",
            "insertion",
            "create record",
        ],
    ),
    (
        "@boundary",
        &[
            "隔离",
            "单独验证",
            "排除干扰",
            "单测",
            "隔开",
            "isolation",
            "isolated",
            "isolates",
        ],
    ),
    (
        "@button",
        &["按钮", "操作键", "点击控件", "button", "buttons"],
    ),
    (
        "@count",
        &[
            "计数",
            "次数",
            "连续失败",
            "累计",
            "counter",
            "counting",
            "failure count",
        ],
    ),
    (
        "@drift",
        &[
            "解析漂移",
            "字段变化",
            "格式改了",
            "新格式",
            "兼容旧格式",
            "schema drift",
            "format change",
        ],
    ),
    (
        "@expansion",
        &[
            "扩散",
            "传播",
            "联动扩展",
            "扇出",
            "fan-out",
            "fanout",
            "propagation",
            "spreading",
        ],
    ),
    (
        "@fresh",
        &[
            "最近",
            "刚才",
            "刚刚",
            "刚写入",
            "最新",
            "刚写完",
            "recent",
            "latest",
            "newly created",
        ],
    ),
    (
        "@graph",
        &[
            "图谱",
            "星图",
            "图里的节点",
            "关联关系",
            "节点连接",
            "邻接",
            "graph",
            "adjacency",
            "nodes",
        ],
    ),
    (
        "@handoff",
        &[
            "接手",
            "接续",
            "交接",
            "接班",
            "换了助手",
            "handoff",
            "hand-off",
            "handover",
        ],
    ),
    (
        "@heading",
        &[
            "标题标签",
            "标题元素",
            "标题层级",
            "标题节点",
            "heading",
            "h1",
            "h2",
            "h3",
        ],
    ),
    (
        "@keyword",
        &[
            "关键词",
            "提示词线索",
            "线索词",
            "cue",
            "cues",
            "keyword",
            "keywords",
        ],
    ),
    (
        "@lifecycle",
        &[
            "服务启动",
            "服务没跑",
            "服务已启动",
            "服务起来",
            "进程存活",
            "service startup",
            "service running",
        ],
    ),
    (
        "@override",
        &[
            "优先级",
            "覆盖",
            "盖掉",
            "覆写",
            "优先规则",
            "override",
            "overrides",
            "specificity",
        ],
    ),
    (
        "@parse",
        &[
            "解析",
            "解码",
            "读不懂",
            "无法读取格式",
            "parser",
            "parsing",
            "decode",
        ],
    ),
    (
        "@queue",
        &[
            "队列",
            "排队",
            "等待处理",
            "待办",
            "queue",
            "backlog",
            "pending",
        ],
    ),
    (
        "@regex",
        &[
            "模式匹配",
            "正则表达式",
            "正则",
            "regex",
            "regular expression",
        ],
    ),
    (
        "@row_layout",
        &[
            "同行",
            "同一行",
            "并排",
            "竖着叠",
            "横向排列",
            "inline",
            "horizontal",
            "flex",
        ],
    ),
    (
        "@silent",
        &[
            "静默",
            "被吞",
            "吞掉",
            "无声",
            "未报错",
            "没有错误提示",
            "silent failure",
            "silently",
        ],
    ),
    (
        "@status_code",
        &[
            "状态码",
            "返回码",
            "http status",
            "response status",
            "status code",
        ],
    ),
    (
        "@text_search",
        &[
            "全文检索",
            "全文搜索",
            "全文索引",
            "倒排检索",
            "fts",
            "fts5",
            "full text search",
        ],
    ),
    (
        "@unlimited",
        &[
            "无限额度",
            "无限组",
            "不限量",
            "无上限",
            "不限额",
            "unlimited",
            "uncapped",
        ],
    ),
    (
        "@update",
        &[
            "更新",
            "修改已有",
            "修改现有",
            "修改记录",
            "覆盖已有",
            "upsert",
            "update",
            "put",
        ],
    ),
    (
        "@variant",
        &[
            "外观配置",
            "变体",
            "局部样式",
            "主题变体",
            "variant",
            "variants",
            "theme variant",
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::{
        analyze, keyword_terms, matches_keyword, question_body, LexicalIndex, MAX_QUERY_CHARS,
    };
    use crate::engine::graph::NodeRef;

    #[test]
    fn scoped_bilingual_subject_survives_conversation_in_a_small_library() {
        let mut index = LexicalIndex::default();
        let target = NodeRef::Memory(0);
        let other = NodeRef::Memory(1);
        index.insert(target, &["sunrise 报表实行按月结算，下载前先确认。"]);
        index.insert(other, &["处理报表前，新同事要查看操作记录。"]);
        let query = "sunrise 报表现在到底怎么安排的";
        let hits = index.search(query, keyword_terms(query).as_deref(), |_, _| Some(true));
        assert_eq!(hits.iter().map(|h| h.node).collect::<Vec<_>>(), [target]);
        assert!(index
            .search("sunrise 发票到底怎么开", None, |_, _| Some(true))
            .is_empty());
        assert!(index.search(query, None, |_, _| Some(false)).is_empty());
    }

    #[test]
    fn english_questions_cover_related_forms_without_relaxing_keywords() {
        let mut index = LexicalIndex::default();
        let first = NodeRef::Memory(0);
        let second = NodeRef::Memory(1);
        let foreign = NodeRef::Memory(2);
        index.insert(first, &["Rin: I deployed the scheduler on Tuesday."]);
        index.insert(second, &["Rin: We are deploying the gateway today."]);
        index.insert(foreign, &["Rin: Tomorrow we deploy a secret service."]);
        for i in 3..25 {
            index.insert(NodeRef::Memory(i), &["Rin: the build is ready."]);
        }
        let scope = |node, _: Option<&[String]>| (node != foreign).then_some(true);
        let hits = index.search("What did Rin deploy?", None, scope);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|h| h.node == first));
        assert!(hits.iter().any(|h| h.node == second));
        assert!(index
            .search("deploy", keyword_terms("deploy").as_deref(), scope)
            .is_empty());
        let exact = index.search("deployed", keyword_terms("deployed").as_deref(), scope);
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].node, first);

        let variants = index.search("Did Rin deploy deployed deploying?", None, scope);
        assert_eq!(variants.len(), hits.len());
        for (a, b) in hits.iter().zip(variants) {
            assert_eq!((a.node, a.score), (b.node, b.score));
        }
    }

    #[test]
    fn english_questions_rank_scoped_evidence_before_the_cutoff() {
        let query = "Where did Erin store the telescope after the trip?";
        assert!(keyword_terms(query).is_none());
        for target in [0, 99] {
            let mut index = LexicalIndex::default();
            for idx in 0..100 {
                let text = if idx == target {
                    "Erin: I left my telescope at home."
                } else if idx < 80 {
                    "Erin stored the telescope after the trip in a locker."
                } else {
                    "Erin: Did you enjoy the weather?"
                };
                index.insert(NodeRef::Memory(idx), &[text]);
            }
            let expected = NodeRef::Memory(target);
            let hits = index.search(query, None, |node, _| match node {
                NodeRef::Memory(i) if node == expected || i >= 80 => Some(true),
                _ => None,
            });
            assert_eq!(hits.first().map(|hit| hit.node), Some(expected));
            assert!(!hits[0].confident);
            assert!(index
                .search("Where did we go?", None, |_, _| Some(true))
                .is_empty());
        }
    }

    #[test]
    fn short_keyword_search_requires_literal_evidence_and_respects_scope() {
        let mut index = LexicalIndex::default();
        let maas = NodeRef::Memory(0);
        let other = NodeRef::Memory(1);
        let capture = NodeRef::Memory(2);
        index.insert(maas, &["MaaS 功能需要录屏验收"]);
        index.insert(other, &["后台录屏预览"]);
        index.insert(capture, &["MaaS 日志采集"]);
        let hits = index.search("录屏", keyword_terms("录屏").as_deref(), |_, _| {
            Some(false)
        });
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|hit| hit.node != capture && hit.confident));
        let hits = index.search(
            "MaaS 录屏？",
            keyword_terms("MaaS 录屏？").as_deref(),
            |_, _| Some(false),
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].node, maas);
        assert!(index
            .search(
                "MaaS 录屏",
                keyword_terms("MaaS 录屏").as_deref(),
                |node, _| (node != maas).then_some(false)
            )
            .is_empty());
        assert!(index
            .search(
                "Other 录屏",
                keyword_terms("Other 录屏").as_deref(),
                |_, _| Some(false)
            )
            .is_empty());
    }

    #[test]
    fn keyword_lookup_accepts_compact_inputs_and_verifies_literal_boundaries() {
        for (query, expected) in [
            ("ＭａａＳ录屏", vec!["maas", "录屏"]),
            ("HTTP 401", vec!["http", "401"]),
            ("401", vec!["401"]),
            ("TokenOps", vec!["tokenops"]),
            ("/v1/health", vec!["v1/health"]),
            ("中文分词", vec!["中文分词"]),
        ] {
            assert_eq!(keyword_terms(query).unwrap(), expected, "{query}");
        }
        assert!(keyword_terms("怎么才能恢复录屏？").is_none());
        assert!(keyword_terms("录屏失败了吗？").is_none());
        assert!(matches_keyword(&["返回 HTTP ４０１"], "401"));
        assert!(!matches_keyword(&["返回 4011 或 A401"], "401"));
        assert!(matches_keyword(&["探测 /v1/health"], "v1/health"));
        assert!(!matches_keyword(&["探测 /v1/health-state"], "v1/health"));

        let mut index = LexicalIndex::default();
        let facts = ["中文分词已上线", "中文分段与文分词条目"];
        for (idx, fact) in facts.iter().enumerate() {
            index.insert(NodeRef::Memory(idx as u32), &[*fact]);
        }
        let hits = index.search(
            "中文分词",
            keyword_terms("中文分词").as_deref(),
            |node, terms| {
                let NodeRef::Memory(idx) = node else {
                    return None;
                };
                terms
                    .is_none_or(|terms| {
                        terms
                            .iter()
                            .all(|term| matches_keyword(&[facts[idx as usize]], term))
                    })
                    .then_some(false)
            },
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].node, NodeRef::Memory(0));
    }

    #[test]
    fn terse_technical_question_and_recording_alias_keep_evidence_requirements() {
        assert_eq!(
            keyword_terms("200并发P99的问题根因").unwrap(),
            ["200", "并发", "p99"]
        );
        assert_eq!(keyword_terms("屏幕录制").unwrap(), ["录屏"]);
        assert!(matches_keyword(&["屏幕录制口径"], "录屏"));
        assert!(!matches_keyword(&["采集程序运行日志"], "录屏"));
        assert!(!matches_keyword(
            &["performance-final.jsonl"],
            "performance-final.json"
        ));
        let mut index = LexicalIndex::default();
        let node = NodeRef::Memory(0);
        let line = "[PC5K] F:吞吐已经饱和。 | C:performance-final.json";
        index.insert(node, &[line]);
        let terms = keyword_terms("performance-final.json").unwrap();
        let hits = index.search("performance-final.json", Some(&terms), |_, search| {
            search
                .is_some_and(|tokens| tokens.iter().all(|term| matches_keyword(&[line], term)))
                .then_some(true)
        });
        assert_eq!(hits.first().map(|hit| hit.node), Some(node));
    }

    #[test]
    fn matches_engineering_concepts_across_different_wording() {
        let mut index = LexicalIndex::default();
        let fact = NodeRef::Memory(0);
        index.insert(fact, &["连续解析失败时触发告警，计数跨重启保留。"]);
        let hits = index.search(
            "碰到新格式读不懂会提醒吗？拉起服务后失败次数还在吗？",
            None,
            |_, _| Some(true),
        );
        assert!(hits.iter().any(|item| item.node == fact));
        assert!(index
            .search("可以用火山云预测青蛙的寿命吗？", None, |_, _| Some(true))
            .is_empty());
    }

    #[test]
    fn operational_paraphrases_require_multiple_matching_concepts() {
        let mut index = LexicalIndex::default();
        let exact = NodeRef::Memory(0);
        let weak = NodeRef::Memory(1);
        index.insert(
            exact,
            &["下线新版本前留存上一版二进制，故障时回滚生产部署。"],
        );
        index.insert(weak, &["遇到启动错误，使用 Windows 光盘恢复出厂设置。"]);
        let query = "发版遇到事故，如何恢复之前的版本？";
        let hits = index.search(query, None, |_, _| Some(true));
        assert_eq!(hits.first().map(|hit| hit.node), Some(exact));
        assert!(hits[0].confident);
        let weak_hits = index.search(query, None, |node, _| (node == weak).then_some(true));
        assert!(weak_hits.iter().all(|hit| !hit.confident));
    }

    #[test]
    fn spoken_choices_do_not_turn_into_literal_filters() {
        for query in [
            "以前那个 old-prod 后来到底留没留",
            "项目A 支持不支持",
            "令牌停没停？",
            "主机能不能连接",
            "有没有开关",
            "是不是同一张表",
        ] {
            assert!(keyword_terms(query).is_none(), "{query}");
        }
        for literal in ["old-prod 保留", "不支持", "没启用", "config.json"] {
            assert!(keyword_terms(literal).is_some(), "{literal}");
        }
    }

    #[test]
    fn short_han_questions_do_not_require_verbatim_interrogatives() {
        let mut index = LexicalIndex::default();
        let fact = NodeRef::Memory(0);
        index.insert(fact, &["松塔开关只在错误率连续五分钟超过百分之一时关闭。"]);
        for query in [
            "松塔开关 什么时候关闭",
            "何时关闭松塔开关",
            "松塔开关怎么关",
        ] {
            let terms = keyword_terms(query);
            assert!(terms.is_none(), "{query}");
            let hits = index.search(query, terms.as_deref(), |_, _| Some(true));
            assert_eq!(hits.first().map(|hit| hit.node), Some(fact), "{query}");
        }
        assert!(keyword_terms("TokenOps 哪些问题").is_none());
        assert_eq!(
            keyword_terms("松塔开关 关闭").unwrap(),
            ["松塔开关", "关闭"]
        );
    }

    #[test]
    fn conversational_clauses_can_fall_back_after_an_exact_miss() {
        let mut index = LexicalIndex::default();
        let fact = NodeRef::Memory(0);
        index.insert(fact, &["并行任务支持中止任务，其他任务相互独立。"]);
        let query = "正在跑好几项，单独停掉一条";
        let keywords = keyword_terms(query).unwrap();
        assert_eq!(keywords.len(), 2);
        let hits = index.search(query, Some(&keywords), |_, _| Some(true));
        assert_eq!(hits.first().map(|hit| hit.node), Some(fact));
    }

    #[test]
    fn preserves_identifiers_and_ignores_only_generic_prefaces() {
        let query = "帮我核对这条会话记录。 认证接口／ｖ１／ｈｅａｌｔｈ 返回 HTTP 401";
        let body = question_body(query);
        let terms = analyze(body, MAX_QUERY_CHARS);
        assert!(body.starts_with("认证接口"));
        for expected in ["v1/health", "http", "401", "@auth", "@health"] {
            assert!(terms.contains_key(expected), "missing term {expected}");
        }
        let scoped = "我在排查 Daemon 接口。 帮我确认监听端口";
        assert_eq!(question_body(scoped), scoped);
    }

    #[test]
    fn ranks_relevant_evidence_and_excludes_stale_entries() {
        let mut index = LexicalIndex::default();
        let primary = NodeRef::Memory(0);
        let stale = NodeRef::Memory(1);
        index.insert(
            primary,
            &["Daemon 的健康检查 /v1/health 需要本机令牌鉴权，HTTP 401 表示未授权"],
        );
        index.insert(
            stale,
            &["Daemon 健康检查 /v1/health 返回 HTTP 401 时使用本机令牌"],
        );
        index.insert(
            NodeRef::Wiki(0),
            &["Daemon 启动方式", "通过登录任务启动后台服务"],
        );
        let hits = index.search(
            "Daemon /v1/health 健康检查提示未授权怎么验证？",
            None,
            |node, _| (node != stale).then_some(node == primary),
        );
        assert_eq!(hits.first().map(|hit| hit.node), Some(primary));
        assert!(hits.iter().all(|hit| hit.node != stale));
        assert!(index
            .search(
                "Daemon 通过哪条配置启用飞行器声呐校准？",
                None,
                |_, _| Some(false)
            )
            .is_empty());
    }
}
