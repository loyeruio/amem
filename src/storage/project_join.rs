//! Join two explicitly evidenced, reversible relations. A query orders a
//! reading path, never creates an edge or asserts causality.
use super::super::{super::Trail, technical};
use super::{fact, handoff, json, review_hints, Hit, ProjectScope, Result, SqliteStore, Value};
use crate::quality::contains_keyword;
use std::collections::HashSet;

pub(in super::super) fn observation(line: &str) -> bool {
    if review_hints::review_reason(line).is_some() {
        return false;
    }
    if technical::eligible(line, "same_excerpt") {
        return true;
    }
    // A measured, negative system limit cannot be a grant. Only use the
    // structured observation on a cue, never on a permission/handoff edge.
    let Some((before, after)) = fact(line).split_once("不允许") else {
        return false;
    };
    line.starts_with("[PC5D] F:")
        && before.contains(|c: char| c.is_ascii_digit())
        && before
            .split_whitespace()
            .any(|w| matches!(w, "GB" | "MB" | "TB" | "GiB" | "MiB" | "ms"))
        && ["并发", "重复分配", "超额", "超量", "超出"]
            .iter()
            .any(|s| after.starts_with(s))
        && ![
            "本人",
            "用户",
            "管理员",
            "授权",
            "撤回",
            "批准",
            "许可",
            "同意",
            "你",
            "我",
        ]
        .iter()
        .any(|s| line.contains(s))
        && !review_hints::permission_claim(&line.replacen("不允许", "", 1))
}

pub(super) fn reversible(a: &Hit, b: &Hit) -> bool {
    a.compatible(b)
        && [a, b].iter().all(|h| {
            handoff::owner(&h.text, true) == handoff::owner(&h.text, false)
                && ![
                    "交给",
                    "转交",
                    "移交",
                    "转给",
                    "顺带提及",
                    "顺便提到",
                    "仅供参考",
                    "仅引用",
                    "无关引用",
                    "handed off",
                    "transferred to",
                    "handoff to",
                    "assigned to",
                    "for reference only",
                ]
                .iter()
                .any(|s| h.text.to_ascii_lowercase().contains(s))
        })
}

// First distinctive mention of either end. Never match isolated English
// substrings (eg "it" in "audit") or use the copied excerpt to order hits.
fn mention(q: &str, a: &Hit, b: &Hit, middle: &Hit) -> Option<usize> {
    let a = fact(&a.text).to_lowercase();
    let b = format!("{} {}", fact(&b.text), fact(&middle.text)).to_lowercase();
    let cn = q
        .char_indices()
        .zip(q.chars().skip(1))
        .find_map(|((pos, x), y)| {
            if !matches!(x, '一'..='鿿') || !matches!(y, '一'..='鿿') {
                return None;
            }
            let s = &q[pos..pos + x.len_utf8() + y.len_utf8()];
            (a.contains(s)
                && !b.contains(s)
                && !matches!(
                    s,
                    "什么"
                        | "怎么"
                        | "可以"
                        | "一个"
                        | "那次"
                        | "这个"
                        | "当时"
                        | "是否"
                        | "问题"
                        | "那个"
                        | "之前"
                ))
            .then_some(pos)
        });
    let en = q
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| s.len() >= 4)
        .find_map(|s| {
            (contains_keyword(&a, s) && !contains_keyword(&b, s))
                .then(|| q.find(s))
                .flatten()
        });
    cn.into_iter().chain(en).min()
}

struct Link {
    left: usize,
    right: usize,
    cue: Option<(String, String)>,
}

impl SqliteStore {
    pub(in super::super::super) fn join_evidence(
        &self,
        scope: &ProjectScope,
        seeds: &[Value],
        query: &str,
        open: fn(&str) -> bool,
        checks: &mut usize,
        capped: &mut bool,
    ) -> Result<Vec<Value>> {
        if query.chars().take(9).count() < 9 {
            return Ok(vec![]);
        }
        let query = query.trim().to_lowercase();
        let mut hits = Vec::new();
        let mut seen = HashSet::new();
        for seed in seeds {
            let Some(id) = seed["memory_id"].as_str() else {
                continue;
            };
            if !seen.insert(id.to_owned()) {
                continue;
            }
            *checks += 1;
            if let Some(hit) = self.peer_hit(scope, id, open, true)? {
                hits.push(hit);
            }
        }
        let direct = hits.len();
        if direct < 2 {
            return Ok(vec![]);
        }
        let mut links = Vec::new();
        let mut neighbors = Vec::new();
        for (i, h) in hits.iter().enumerate() {
            if !hits.iter().any(|other| h.compatible(other)) {
                continue;
            }
            for (cue_id, cue, targets) in
                self.cue_neighbors(scope, &h.id, &h.text, &Trail::default(), capped)?
            {
                let key = cue.to_lowercase();
                if targets.len() > 4
                    || key.chars().filter(|c| c.is_alphanumeric()).count() < 4
                    || query.contains(&key)
                    || !targets.contains(&h.id)
                {
                    continue;
                }
                for target in targets {
                    if target != h.id {
                        neighbors.push((i, target, cue_id.clone(), cue.clone()));
                    }
                }
            }
        }
        // Look on either side of each hit, within the existing indexed
        // session window. At most one missing node per accepted triple.
        for i in 0..direct {
            if !(0..direct).any(|j| hits[i].compatible(&hits[j])) {
                continue;
            }
            for row in self.bridge_rows(scope, &hits[i].id, false, capped)? {
                if seen.contains(&row.id) || row.source.is_none() {
                    continue;
                }
                if row.source.as_ref() != Some(&hits[i].passage)
                    && !super::super::shared_phrase(&hits[i].text, &row.line)
                    && !neighbors
                        .iter()
                        .any(|(k, id, _, _)| *k == i && id == &row.id)
                {
                    continue;
                }
                if seen.len() >= seeds.len() + 8 {
                    *capped = true;
                    return Ok(vec![]);
                }
                seen.insert(row.id.clone());
                *checks += 1;
                if let Some(h) = self.peer_hit(scope, &row.id, open, true)? {
                    hits.push(h);
                }
            }
        }
        for i in 0..hits.len() {
            for j in i + 1..hits.len() {
                let (a, b) = (&hits[i], &hits[j]);
                if !reversible(a, b)
                    || a.passage == b.passage
                    || ![a, b].iter().all(|h| {
                        !review_hints::permission_claim(&h.text)
                            || (observation(&h.text) && h.text.contains("不允许"))
                    })
                {
                    continue;
                }
                if a.names(b, &query) {
                    links.push(Link {
                        left: i,
                        right: j,
                        cue: None,
                    });
                } else if let Some((_, _, cid, cue)) = neighbors.iter().find(|(k, id, _, term)| {
                    ((*k == i && id == &b.id) || (*k == j && id == &a.id))
                        && [a, b]
                            .iter()
                            .all(|h| contains_keyword(&h.text.to_lowercase(), &term.to_lowercase()))
                }) {
                    links.push(Link {
                        left: i,
                        right: j,
                        cue: Some((cid.clone(), cue.clone())),
                    });
                }
            }
        }
        let mut choice = None;
        for link in &links {
            for (end, mid) in [(link.left, link.right), (link.right, link.left)] {
                for (idx, same) in hits.iter().enumerate() {
                    if same.passage != hits[mid].passage
                        || !reversible(same, &hits[mid])
                        || [idx, mid, end].iter().filter(|&&k| k < direct).count() < 2
                        || ![same, &hits[mid]]
                            .iter()
                            .all(|h| technical::eligible(&h.text, "same_excerpt"))
                        || links.iter().any(|l| {
                            [l.left, l.right].contains(&idx) && [l.left, l.right].contains(&end)
                        })
                    {
                        continue;
                    }
                    let left = mention(&query, &hits[end], same, &hits[mid]);
                    let right = mention(&query, same, &hits[end], &hits[mid]);
                    if left.is_none() && right.is_none() {
                        continue;
                    }
                    let start_same = idx < direct
                        && (end >= direct
                            || right.unwrap_or(usize::MAX) < left.unwrap_or(usize::MAX));
                    let (first, last) = if start_same { (idx, end) } else { (end, idx) };
                    if first >= direct {
                        continue;
                    }
                    if choice.is_some() {
                        return Ok(vec![]);
                    }
                    choice = Some((first, mid, last, start_same, link));
                }
            }
        }
        let Some((first, mid, last, start_same, link)) = choice else {
            return Ok(vec![]);
        };
        let mut path = Vec::new();
        let mut out = Vec::new();
        for (i, j, excerpt) in [(first, mid, start_same), (mid, last, !start_same)] {
            let (a, b) = (&hits[i], &hits[j]);
            let mut edge = json!({"from":a.id,"to":b.id,"requires_review":true});
            if let Some((cid, cue)) = link.cue.as_ref().filter(|_| !excerpt) {
                edge["keyword"] = json!(cue);
                edge["via"] = json!(cid);
            } else {
                edge["kind"] = json!(if excerpt {
                    "same_excerpt"
                } else {
                    "shared_phrase"
                });
                edge["keyword"] = edge["kind"].clone();
            }
            path.push(edge);
            out.push(json!({"memory_id":b.id,"path":path,"requires_review":true,"basis":b.basis,
                "activation":if path.len()==1{700}else{490},"depth":path.len(),"also_current":j<direct,
                "text":b.text.chars().take(260).collect::<String>()}));
        }
        Ok(out)
    }
}
