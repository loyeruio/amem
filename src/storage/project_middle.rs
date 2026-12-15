//! Two existing outward paths may describe one undirected reading trail.
//! Never reverse the meaning of an edge or pretend a new seed was retrieved.
use super::super::super::{Traversal, TOTAL_CHECKS};
use super::{fact, join, json, Hit, Result, SqliteStore, Value};
use crate::quality::contains_keyword;
use std::collections::{HashMap, HashSet};

struct Arm<'a> {
    nodes: Vec<&'a str>,
    edges: &'a [Value],
    strength: u64,
}

fn arm<'a>(row: &'a Value, seeds: &HashSet<&str>) -> Option<Arm<'a>> {
    let edges = row["path"].as_array()?;
    let first = edges.first()?["from"].as_str()?;
    if !seeds.contains(first) {
        return None;
    }
    let mut nodes = vec![first];
    for edge in edges {
        let to = edge["to"].as_str()?;
        if edge["from"].as_str() != nodes.last().copied()
            || seeds.contains(to)
            || nodes.contains(&to)
            || !matches!(
                edge["kind"].as_str(),
                None | Some("same_excerpt" | "shared_phrase")
            )
        {
            return None;
        }
        nodes.push(to);
    }
    if nodes.last().copied() != row["memory_id"].as_str() {
        return None;
    }
    Some(Arm {
        nodes,
        edges,
        strength: row["activation"].as_u64()?,
    })
}

// A cue in the context field may still be in the underlying source. When
// only one fact names it, require a separate witness in the other source
// or a shared quantitative object ("GB 的池", "ms 延迟" etc.).
fn grounded_cue(a: &Hit, b: &Hit, cue: &str) -> bool {
    let left = fact(&a.text).to_lowercase();
    let right = fact(&b.text).to_lowercase();
    match (contains_keyword(&left, cue), contains_keyword(&right, cue)) {
        (true, true) => true,
        (false, false) => false,
        (found, _) => {
            let other = if found { b } else { a };
            if !contains_keyword(&other.text.to_lowercase(), cue) {
                return false;
            }
            if contains_keyword(&other.passage.to_lowercase(), cue) {
                return true;
            }
            left.split_whitespace()
                .zip(left.split_whitespace().skip(1))
                .any(|(n, u)| {
                    n.parse::<u64>().is_ok()
                        && matches!(u, "mb" | "gb" | "tb" | "mib" | "gib" | "ms")
                        && right
                            .split_whitespace()
                            .zip(right.split_whitespace().skip(1))
                            .any(|(m, v)| u == v && m.parse::<u64>().is_ok())
                        && left.split(u).skip(1).any(|tail| {
                            let object: String = tail
                                .trim_start()
                                .chars()
                                .take_while(|c| matches!(c, '一'..='鿿'))
                                .take(2)
                                .collect();
                            object.chars().count() == 2
                                && right
                                    .split(u)
                                    .skip(1)
                                    .any(|r| r.trim_start().starts_with(&object))
                        })
                })
        }
    }
}

// A keyword echoed by the question needs a second witness in the facts.
// Exclude the cue itself, the query and any copied context.
fn independent_detail(a: &str, b: &str, cue: &str, query: &str) -> bool {
    let a = fact(a).to_lowercase();
    let b = fact(b).to_lowercase();
    if !contains_keyword(&a, cue) || !contains_keyword(&b, cue) {
        return false;
    }
    let other = b.replace(cue, " ");
    a.replace(cue, " ")
        .chars()
        .take(320)
        .collect::<Vec<_>>()
        .windows(5)
        .any(|s| {
            if !s.iter().all(|c| matches!(c, '一'..='鿿')) {
                return false;
            }
            let detail = s.iter().collect::<String>();
            !query.contains(&detail) && other.contains(&detail)
        })
}

// Each edge must be independently grounded. Repeated use of a passage,
// keyword or generic connector cannot establish a second side.
fn supported(a: &Arm, b: &Arm, hits: &HashMap<&str, Option<Hit>>, query: &str) -> Option<usize> {
    let mut cues = HashSet::new();
    let mut excerpts = HashSet::new();
    let mut named = false;
    for edge in a.edges.iter().chain(b.edges) {
        let x = hits.get(edge["from"].as_str()?)?.as_ref()?;
        let y = hits.get(edge["to"].as_str()?)?.as_ref()?;
        if !join::reversible(x, y) || fact(&x.text) == fact(&y.text) {
            return None;
        }
        match edge["kind"].as_str() {
            Some("same_excerpt") => {
                if x.passage != y.passage || !excerpts.insert(&x.passage) {
                    return None;
                }
            }
            Some("shared_phrase") => {
                if named || !super::super::shared_phrase(&x.text, &y.text) {
                    return None;
                }
                named = true;
            }
            None => {
                let cue = edge["keyword"].as_str()?.to_lowercase();
                if cue.chars().filter(|c| c.is_alphanumeric()).count() < 2
                    || (query.contains(&cue) && !independent_detail(&x.text, &y.text, &cue, query))
                    || matches!(
                        cue.as_str(),
                        "前端"
                            | "后端"
                            | "验证"
                            | "测试"
                            | "按钮"
                            | "页面"
                            | "接口"
                            | "数据库"
                            | "frontend"
                            | "backend"
                            | "verification"
                            | "testing"
                            | "button"
                            | "page"
                            | "api"
                            | "database"
                            | "codex"
                            | "workbuddy"
                            | "claude"
                            | "agent"
                            | "chatgpt"
                    )
                    || !grounded_cue(x, y, &cue)
                    || !cues.insert(cue)
                {
                    return None;
                }
            }
            _ => return None,
        }
    }
    // A list of loosely related tags is not a chain of source evidence.
    let grounded = excerpts.len() + usize::from(named);
    (grounded > 0 && (!cues.is_empty() || named)).then_some(grounded)
}

impl SqliteStore {
    // The far side of an off-centre hit may need more passage links than
    // a normal search. Require the same proof as the final output, using
    // one real neighbour on the opposite side. Never publish the trial.
    pub(in super::super::super) fn confirmed_extension(
        &self,
        traversal: Traversal<'_>,
        seeds: &[Value],
        related: &[Value],
        trial: Vec<Value>,
        checks: &mut usize,
        capped: &mut bool,
    ) -> Result<bool> {
        let Some(last) = trial.last() else {
            return Ok(false);
        };
        let mut arms: Vec<_> = related
            .iter()
            .filter(|row| row["depth"] == 1 && row["memory_id"] != trial[0]["to"])
            .cloned()
            .collect();
        if arms.is_empty() {
            return Ok(false);
        }
        let length = trial.len() + 1;
        arms.push(json!({"path":trial,"memory_id":last["to"],"activation":0}));
        let max_pairs = arms.len() * (arms.len() - 1) / 2;
        let verified = self.middle_paths(
            Traversal {
                hops: length,
                limit: max_pairs,
                ..traversal
            },
            seeds,
            &arms,
            checks,
            capped,
        )?;
        // All other pairs consist of just two single-hop neighbours.
        Ok(verified.iter().any(|r| {
            r["memory_ids"]
                .as_array()
                .is_some_and(|ids| ids.len() == length + 1)
        }))
    }

    pub(in super::super::super) fn middle_paths(
        &self,
        traversal: Traversal<'_>,
        seeds: &[Value],
        rows: &[Value],
        checks: &mut usize,
        capped: &mut bool,
    ) -> Result<Vec<Value>> {
        let Traversal {
            scope,
            query,
            hops,
            limit,
            open_question: open,
        } = traversal;
        let direct = seeds
            .iter()
            .filter_map(|s| s["memory_id"].as_str())
            .collect();
        let arms: Vec<_> = rows.iter().filter_map(|row| arm(row, &direct)).collect();
        let mut hits = HashMap::new();
        let mut pairs = Vec::new();
        let query = query.to_lowercase();
        for (i, a) in arms.iter().enumerate() {
            for b in &arms[..i] {
                let depth = a.edges.len() + b.edges.len();
                if depth > hops
                    || a.nodes[0] != b.nodes[0]
                    || a.nodes[1..].iter().any(|id| b.nodes.contains(id))
                {
                    continue;
                }
                for &id in a.nodes.iter().chain(&b.nodes) {
                    if hits.contains_key(id) {
                        continue;
                    }
                    if *checks >= TOTAL_CHECKS {
                        *capped = true;
                        return Ok(Vec::new());
                    }
                    *checks += 1;
                    hits.insert(id, self.peer_hit(scope, id, open, true)?);
                }
                let Some(support) = supported(a, b, &hits, &query) else {
                    continue;
                };
                let (left, right) = if a.nodes[1] < b.nodes[1] {
                    (a, b)
                } else {
                    (b, a)
                };
                let ids: Vec<_> = left.nodes[1..]
                    .iter()
                    .rev()
                    .chain(&right.nodes)
                    .copied()
                    .collect();
                let score = (support, depth, left.strength.min(right.strength));
                pairs.push((score, ids, left.edges.len()));
            }
        }
        pairs.sort_by(|x, y| y.0.cmp(&x.0).then_with(|| x.1.cmp(&y.1)));
        // Keep distinct forks ahead of shorter versions of the same branch.
        let mut forks = HashSet::new();
        let mut extra = Vec::new();
        let mut selected = Vec::new();
        for (_, ids, at) in pairs {
            if forks.insert((ids[at - 1], ids[at], ids[at + 1])) {
                selected.push((ids, at));
            } else {
                extra.push((ids, at));
            }
        }
        let mut out = Vec::new();
        let mut emitted: Vec<Vec<&str>> = Vec::new();
        for (ids, at) in selected.into_iter().chain(extra) {
            // A shorter prefix of either arm adds no evidence.
            if emitted
                .iter()
                .any(|path| path.windows(ids.len()).any(|w| w == ids))
            {
                continue;
            }
            if out.len() >= limit {
                *capped = true;
                break;
            }
            out.push(json!({"anchor":ids[at],"anchor_index":at,"memory_ids":ids,
                "direction":"undirected","requires_review":true}));
            emitted.push(ids);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::memory_scope::EXTRACTED_EVIDENCE_MARKER;
    use std::path::Path;

    const A: &str = "仓库的发货台用蓝桥队列，打包结束后直接进入队列，不需要重复操作。";
    const B: &str = "蓝桥队列通过山雀网关转发，接收端还要把对应的发货号写到本地。";

    fn add(
        db: &SqliteStore,
        project: &str,
        sid: &str,
        text: &str,
        passage: &str,
        words: &[&str],
    ) -> Value {
        let line = format!("[PC5D] F:{text}");
        let id = db
            .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                compact_code: "PC5D",
                compact_line: &line,
                raw_content: &format!("{line}{EXTRACTED_EVIDENCE_MARKER}{passage}"),
                scope: "project",
                workspace_path: Some(project),
                source_agent: "codex",
                source_session_id: Some(sid),
                ingest_mode: "explicit",
                importance: 0.7,
                keywords: &words.iter().map(|w| w.to_string()).collect::<Vec<_>>(),
            })
            .unwrap()
            .memory_id;
        json!({"memory_id":id,"text":line})
    }

    #[test]
    fn middle_is_assembled_only_from_two_returned_paths_within_depth() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = db.projects.scope(Some("app"));
        let a = add(&db, "app", "s", "发货台完成打包", A, &[]);
        let k = add(&db, "app", "s", "仓库使用蓝桥队列", A, &["蓝桥队列"]);
        let b = add(&db, "app", "s", "蓝桥队列由山雀接收", B, &["蓝桥队列"]);
        let c = add(&db, "app", "s", "接收端记录发货号", B, &[]);
        let search = |h| {
            db.project_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "仓库",
                    hops: h,
                    limit: 3,
                    open_question: |_| false,
                },
                std::slice::from_ref(&k),
            )
            .unwrap()
        };
        assert!(search(1).middle.is_empty());
        assert!(search(2)
            .middle
            .iter()
            .all(|x| x["memory_ids"].as_array().unwrap().len() <= 3));
        let result = search(3);
        let want = json!([
            a["memory_id"],
            k["memory_id"],
            b["memory_id"],
            c["memory_id"]
        ]);
        let mut rev = want.clone();
        rev.as_array_mut().unwrap().reverse();
        assert!(
            result
                .middle
                .iter()
                .any(|m| m["memory_ids"] == want || m["memory_ids"] == rev),
            "{:?}",
            result.related
        );
        for m in result.middle {
            let i = m["anchor_index"].as_u64().unwrap() as usize;
            assert_eq!(m["memory_ids"][i], k["memory_id"]);
            assert_eq!(m["direction"], "undirected");
            assert_eq!(m["requires_review"], true);
        }
        assert!(result.checks <= TOTAL_CHECKS);
    }

    #[test]
    fn echoed_cue_requires_an_independent_fact() {
        let a = "投递地址待确定，先绑定收件人信息 | C: 同一条背景";
        let b = "收件人信息已核对，投递地址还缺门牌 | C: 同一条背景";
        assert!(super::independent_detail(
            a,
            b,
            "投递地址",
            "投递地址还缺什么"
        ));
        assert!(!super::independent_detail(
            a,
            b,
            "投递地址",
            "收件人信息和投递地址"
        ));
        assert!(!super::independent_detail(
            a,
            "收件人信息 | C: 投递地址",
            "投递地址",
            ""
        ));
    }

    #[test]
    fn reject_cross_boundary_or_uncorroborated_arms_even_when_rows_look_connected() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = db.projects.scope(Some("app"));
        let k = add(&db, "app", "s", "仓库使用蓝桥队列", A, &[]);
        let a = add(&db, "app", "s", "发货台完成打包", A, &[]);
        let b = add(&db, "app", "s", "蓝桥队列由山雀接收", B, &[]);
        let pair = |other: &Value, kind: &str, q: &str, start: usize| {
            let rows = [
                json!({"memory_id":a["memory_id"],"activation":700,"path":[{"from":k["memory_id"],"to":a["memory_id"],"kind":kind}]}),
                json!({"memory_id":other["memory_id"],"activation":620,"path":[{"from":k["memory_id"],"to":other["memory_id"],"keyword":"蓝桥队列"}]}),
            ];
            let mut capped = false;
            let mut checks = start;
            let r = db
                .middle_paths(
                    Traversal {
                        scope: &scope,
                        query: q,
                        hops: 3,
                        limit: 3,
                        open_question: |_| false,
                    },
                    std::slice::from_ref(&k),
                    &rows,
                    &mut checks,
                    &mut capped,
                )
                .unwrap();
            assert!(checks <= TOTAL_CHECKS);
            if start == TOTAL_CHECKS {
                assert!(capped);
            }
            r.len()
        };
        assert_eq!(pair(&b, "same_excerpt", "仓库", 0), 1);
        for (root, sid, line) in [
            ("app", "t", "外部蓝桥队列"),
            ("other", "s", "另一个蓝桥队列"),
            ("app", "s", "蓝桥队列交给小李"),
            ("app", "s", "无关系的数据"),
        ] {
            let x = add(&db, root, sid, line, B, &[]);
            assert_eq!(pair(&x, "same_excerpt", "仓库", 0), 0);
        }
        assert_eq!(pair(&b, "same_first_lock", "仓库", 0), 0);
        assert_eq!(pair(&b, "same_excerpt", "蓝桥队列", 0), 0);
        assert_eq!(pair(&b, "same_excerpt", "仓库", TOTAL_CHECKS), 0);
        assert_eq!(pair(&a, "same_excerpt", "仓库", 0), 0);
        let direct = HashSet::from(["a"]);
        assert!(arm(&json!({"memory_id":"b","path":[{"from":"a","to":"x"},{"from":"y","to":"b"}],"activation":500}),&direct).is_none());
        assert!(arm(&json!({"memory_id":"b","path":[{"from":"a","to":"b"},{"from":"b","to":"b"}],"activation":500}),&direct).is_none());
    }

    #[test]
    fn eight_links_need_distinct_passages_and_distinct_cues() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = db.projects.scope(Some("app"));
        let words = ["蓝桥队列", "紫荆入口", "黄花仓库", "白云台账"];
        let k = add(&db, "app", "s", "蓝桥队列连接黄花仓库", A, &[]);
        let mk = |side: usize, repeat: bool| {
            let mut last = k["memory_id"].clone();
            let mut path = vec![];
            for i in 0..4 {
                let word = words[2 * side + i / 2];
                let prefix = if repeat && side == 1 && i < 2 {
                    0
                } else {
                    2 * side + i / 2
                };
                let passage = format!(
                    "独立来源第 {prefix} 段，发货时有一批货物完成打包，仓库在收货后会登记台账。"
                );
                let line = format!(
                    "{}{} 的记录 {} {}",
                    word,
                    if i == 1 { words[side * 2 + 1] } else { "" },
                    side,
                    i
                );
                let x = add(&db, "app", "s", &line, &passage, &[]);
                let id = &x["memory_id"];
                path.push(if i % 2 == 0 {
                    json!({"from":last,"to":id,"keyword":word})
                } else {
                    json!({"from":last,"to":id,"kind":"same_excerpt"})
                });
                last = id.clone();
            }
            json!({"memory_id":last,"path":path,"activation":200})
        };
        let rows = [mk(0, false), mk(1, true)];
        let run = |rows: &[Value], hops| {
            db.middle_paths(
                Traversal {
                    scope: &scope,
                    query: "发货",
                    hops,
                    limit: 3,
                    open_question: |_| false,
                },
                std::slice::from_ref(&k),
                rows,
                &mut 0,
                &mut false,
            )
            .unwrap()
        };
        assert!(run(&rows, 8).is_empty());
        let mut valid = rows;
        // Replace one arm with a different passage, without a second copy
        // of the original facts being folded into the first.
        let make = |id: usize, line: &str, passage: &str| {
            add(
                &db,
                "app",
                "s",
                &format!("{line} 的批号 {id}"),
                passage,
                &[],
            )["memory_id"]
                .clone()
        };
        let x = make(1, "黄花仓库", B);
        let y = make(2, "黄花仓库转白云台账", B);
        let path = &mut valid[1]["path"];
        path[0]["to"] = x.clone();
        path[1]["from"] = x;
        path[1]["to"] = y.clone();
        path[2]["from"] = y;
        assert!(run(&valid, 7).is_empty());
        let paths = run(&valid, 8);
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0]["anchor_index"], 4);
        assert_eq!(paths[0]["memory_ids"].as_array().unwrap().len(), 9);
    }

    #[test]
    fn older_literal_page_is_bounded_and_project_scoped() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = db.projects.scope(Some("app"));
        for i in 0..180 {
            let line = if [0, 64, 179].contains(&i) {
                "蔷薇舟船"
            } else {
                "转发记录"
            };
            add(&db, "app", "s", &format!("{line}第{i}项"), A, &[]);
        }
        add(&db, "other", "s", "蔷薇舟船在另一个项目", B, &[]);
        let page = db.older_anchor_notes(&scope, "蔷薇舟船").unwrap();
        assert_eq!(page.len(), 1);
        assert!(page[0].line.contains("第64项"));
    }

    #[test]
    fn off_centre_chain_reaches_seven_steps_only_with_a_witness_on_the_short_side() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = db.projects.scope(Some("app"));
        let labels = [
            "松针门牌",
            "松针门牌",
            "海盐队列",
            "海盐队列",
            "黄花仓库",
            "黄花仓库",
            "紫荆台账",
            "紫荆台账",
            "独立收据",
        ];
        let lines = [
            "已登记",
            "记录发货时间",
            "显示箱号",
            "按序转运",
            "接收单据",
            "保存批号",
            "增加一笔",
            "查到新货",
            "标注日期",
        ];
        let mut rows = Vec::new();
        for i in 0usize..9 {
            let passage = format!(
                "第{}段单独的记录写了这批货物的处理详情，现场信息可以在工作台重新查看。",
                i.div_ceil(2)
            );
            rows.push(add(
                &db,
                "app",
                "s",
                &format!("{}{}", labels[i], lines[i]),
                &passage,
                &[labels[i]],
            ));
        }
        let result = db
            .project_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "发货时间",
                    hops: 8,
                    limit: 3,
                    open_question: |_| false,
                },
                &rows[1..2],
            )
            .unwrap();
        let mut expected: Vec<_> = rows.iter().map(|v| v["memory_id"].clone()).collect();
        let mut matched = result
            .middle
            .iter()
            .any(|m| m["memory_ids"] == json!(expected));
        expected.reverse();
        matched |= result
            .middle
            .iter()
            .any(|m| m["memory_ids"] == json!(expected));
        assert!(matched, "{:?}", result.middle);
        assert!(result.checks <= TOTAL_CHECKS);
        let adjacent = db
            .anchored_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "发货时间",
                    hops: 8,
                    limit: 3,
                    open_question: |_| false,
                },
                &rows[1..3],
                |_| true,
            )
            .unwrap();
        assert!(adjacent.checks <= TOTAL_CHECKS);
        assert!(adjacent
            .middle
            .iter()
            .any(|m| m["memory_ids"].as_array().unwrap().len() == 9));
        assert!(adjacent.related.iter().any(|r| r["also_current"] == true));
        let short = db
            .project_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "发货时间",
                    hops: 7,
                    limit: 3,
                    open_question: |_| false,
                },
                &rows[1..2],
            )
            .unwrap();
        assert!(short
            .middle
            .iter()
            .all(|m| m["memory_ids"].as_array().unwrap().len() <= 8));
        let at_end = db
            .project_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "已登记",
                    hops: 8,
                    limit: 3,
                    open_question: |_| false,
                },
                &rows[..1],
            )
            .unwrap();
        assert!(at_end.middle.is_empty());
        assert!(at_end
            .related
            .iter()
            .all(|m| m["memory_id"] != rows[8]["memory_id"]));
    }
}
