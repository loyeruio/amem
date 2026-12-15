//! Extra evidence for conversational Chinese inside the bounded project shortlist.
//! This pass neither scans the database nor weakens the transcript or Wiki matcher.
use super::{has_han, matches_keyword, project_focus::Intent, Search};
use std::collections::HashSet;

pub(super) struct NoteQuery<'a> {
    search: &'a Search,
    pub(super) intent: Intent,
    characters: HashSet<char>,
    identifiers: Vec<String>,
    facets: Vec<&'static [&'static str]>,
}

pub(super) struct Hit {
    pub weight: usize,
    pub offset: usize,
    pub tentative: bool,
}

// Query-time aliases for existing indexes. Never reinterpret arbitrary labels or
// store the expansion as an assertion. A single paraphrase is not a hit.
const FACETS: &[&[&str]] = &[
    &[
        "重启",
        "重新启动",
        "关掉再开",
        "关了再开",
        "重开进程",
        "重新拉起",
    ],
    &["前端", "网页", "网站", "静态资源", "样式表"],
    &["导航", "侧边栏", "左侧栏", "左边的入口", "导航栏"],
    &["顺序", "排序", "先后", "排在", "排列"],
    &["收藏", "书签", "收藏夹"],
    &["对话", "会话", "聊天"],
    &["虚拟机", "云主机", "云服务器", "选盘", "机器"],
    &["不存在", "未找到", "找不到", "已不存在"],
    &["备份", "副本", "备份件"],
    &["容量", "空间", "占用", "用量"],
    &["归零", "清零", "变成零", "没占", "为零"],
    &["死锁", "互相等", "相互等待", "循环等待"],
    &["授权", "权限", "授予", "开权限"],
    &["导出", "下载报表", "export"],
    &["扩容", "加空间", "增加容量", "扩大容量"],
    &["起床", "几点起", "作息", "早起"],
    &["饮食", "口味", "喝什么", "吃什么", "爱喝"],
    &["实测", "跑过", "实际运行", "跑一遍"],
    &["审阅", "看代码", "代码审查", "代码评审"],
    &["故障", "已复现问题", "线上问题", "异常问题"],
    &["回滚", "回退", "还原", "恢复快照"],
    &["引导式", "分步", "一步一步", "分步骤"],
    &["上手", "易用性", "用不惯", "不习惯", "难用"],
];

fn facets(raw: &str) -> Vec<&'static [&'static str]> {
    FACETS
        .iter()
        .copied()
        .filter(|group| {
            group.iter().any(|label| {
                if label.is_ascii() {
                    matches_keyword(&[raw], label)
                } else {
                    raw.contains(label)
                }
            })
        })
        .take(6)
        .collect()
}

pub(super) fn add_probes(raw: &str, probes: &mut Vec<String>) {
    let groups = facets(raw);
    if groups.len() < 2 {
        return;
    }
    // Keep exact and identifier probes first. Reuse the existing 20-posting cap.
    for group in groups.iter().rev() {
        let key = group[0].to_string();
        if !probes.contains(&key) {
            probes.insert(probes.len().min(6), key);
        }
    }
}

fn informative(c: char) -> bool {
    ('\u{3400}'..='\u{9fff}').contains(&c)
        && !"的了是在得就有会到我你他这那个么怎为吗呢吧啊呀和要不能把没什哪们过还可于上下来去以之前后时能看一下".contains(c)
}

impl<'a> NoteQuery<'a> {
    pub fn new(search: &'a Search, raw: &str) -> Self {
        // Also catch IDs adjoining Chinese, including short module numbers.
        let identifiers = raw
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/')))
            .map(|s| s.trim_matches(['_', '-', '.', '/']))
            .filter(|s| {
                s.bytes().any(|b| b.is_ascii_alphabetic())
                    && s.bytes().filter(u8::is_ascii_digit).count() >= 3
            })
            .map(str::to_ascii_lowercase)
            .collect();
        Self {
            search,
            intent: Intent::new(raw),
            identifiers,
            facets: facets(raw),
            characters: search
                .terms
                .iter()
                .flat_map(|s| s.chars())
                .filter(|&c| informative(c))
                .collect(),
        }
    }

    pub fn rank(&self, text: &str) -> Option<Hit> {
        if !self.intent.permits(text) {
            return None;
        }
        let mut hit = self.lexical(text);
        if let Some((count, offset)) = self.intent.support(text) {
            let literal = hit.as_ref().map_or(0, |h| h.weight);
            // Never invent a missing filename, number or product reference.
            if self
                .search
                .terms
                .iter()
                .filter(|term| !has_han(term))
                .all(|t| matches_keyword(&[text], t) || matches!(t.as_str(), "g" | "gb" | "bug"))
            {
                hit = Some(Hit {
                    weight: literal + count.min(4) * 21,
                    offset,
                    tentative: false,
                });
            }
        }
        hit
    }

    fn lexical(&self, text: &str) -> Option<Hit> {
        if self
            .identifiers
            .iter()
            .any(|id| !matches_keyword(&[text], id))
        {
            return None;
        }
        let mut strict = self.search.score(text);
        // Independent facets can support one another, never a missing literal
        // reference. This runs again against the authorized evidence text.
        if self.facets.len() >= 2
            && self
                .search
                .terms
                .iter()
                .all(|t| has_han(t) || matches_keyword(&[text], t))
        {
            let mut offsets = self
                .facets
                .iter()
                .filter_map(|group| {
                    group
                        .iter()
                        .filter_map(|label| {
                            if label.is_ascii() && !matches_keyword(&[text], label) {
                                return None;
                            }
                            text.find(label).map(|pos| text[..pos].chars().count())
                        })
                        .min()
                })
                .collect::<Vec<_>>();
            offsets.sort_unstable();
            offsets.dedup();
            if offsets.windows(2).any(|pair| pair[1] - pair[0] <= 64) {
                let (score, offset) = strict.unwrap_or((0, offsets[0]));
                strict = Some((score + offsets.len() * 5, offset));
            }
        }
        if self.characters.len() < 3 {
            return strict.map(|(weight, offset)| Hit {
                weight,
                offset,
                tentative: false,
            });
        }
        let mut covered = HashSet::new();
        let mut pair = None;
        let mut previous = None;
        for (pos, c) in text.chars().enumerate() {
            if self.characters.contains(&c) {
                covered.insert(c);
                if let Some(prev) = previous {
                    if pair.is_none() && self.characters.contains(&prev) {
                        let key = String::from_iter([prev, c]);
                        if self.search.terms.contains(&key) {
                            pair = Some(pos - 1);
                        }
                    }
                }
            }
            previous = Some(c);
        }
        let overlap = covered.len();
        if let Some((score, offset)) = strict {
            // Saturate repeated overlapping n-grams: a single long match should
            // not drown out a second, independent part of the question.
            let weight = 16 + score.min(4) * 2 + score.ilog2() as usize + 5 * overlap.min(12);
            return Some(Hit {
                weight,
                offset,
                tentative: false,
            });
        }
        // A second, weaker route must not bypass a missing filename, code or number.
        if overlap < 3
            || self
                .search
                .terms
                .iter()
                .any(|t| !has_han(t) && !matches_keyword(&[text], t))
        {
            return None;
        }
        Some(Hit {
            weight: overlap.min(12),
            offset: pair?,
            tentative: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paraphrases_need_two_facets_and_preserve_ids() {
        let raw = "网页更新要关了再开吗";
        let search = Search::new(raw);
        let q = NoteQuery::new(&search, raw);
        assert!(!q.rank("前端不需要重启").unwrap().tentative);
        assert!(q.rank("数据库需要重启").is_none());
        let raw = "ABC123 网页更新要关了再开吗";
        let search = Search::new(raw);
        assert!(NoteQuery::new(&search, raw)
            .rank("ABC124 前端重启")
            .is_none());
    }
}
