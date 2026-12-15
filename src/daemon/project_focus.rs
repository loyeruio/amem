//! Topic continuity for project recall. Only compare already visible facts.
//! A co-mention in one source may describe several unrelated tasks.
use super::{matches_keyword, Value};
use crate::storage::sqlite::project_context::project_hops::Expansion;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

// Local equivalents, grouped by meaning. A single alias is never enough to
// promote a record. No generated terms are written back to the index.
const CONCEPTS: &[&[&str]] = &[
    &["提炼", "提取", "入库", "整理", "归档"],
    &["本地", "本机", "这台电脑", "这台机器", "内部模型"],
    &["等待", "待处理", "积压", "堆积", "排队", "队列", "堵住"],
    &[
        "没有启动",
        "没启动",
        "没触发",
        "未触发",
        "未被触发",
        "卡住",
        "卡在",
    ],
    &["模型", "推理服务", "算力"],
    &["会话", "聊天", "对话", "聊的", "聊了", "聊过"],
    &["接着问", "继续问", "提问", "追问", "询问", "接着聊"],
    &["上下文", "前文", "上文", "之前那句", "之前那段", "原来的话"],
    &["引用", "出处", "原文", "原话", "回到之前", "跳回", "来源"],
    &["切换", "跳转", "点过去", "转到", "进入", "切到"],
    &["恢复", "还原", "续上", "续接", "接上", "接着做", "继续上次"],
    &[
        "候选",
        "试哪",
        "选哪个",
        "挑哪个",
        "选哪",
        "挑哪",
        "选中",
        "选择",
    ],
    &["相似", "差不多", "很像", "相近"],
    &["开机", "自启", "启动项", "启动路径", "自动启动"],
    &[
        "主库",
        "旧库",
        "数据库",
        "库版本",
        "哪个库",
        "哪个数据源",
        "用的库",
    ],
    &["录屏", "录制", "录视频", "屏幕录像", "录下屏幕"],
    &["查找", "检索", "搜索", "搜", "找不到", "命中", "查不到"],
    &[
        "关键词",
        "关键字",
        "同义词",
        "叫法",
        "说法",
        "换个词",
        "换了一种",
        "换了个词",
        "近义词",
    ],
    &["缺陷", "错误记录", "bug", "反馈问题", "故障"],
    &["容量", "空间", "超额分配", "用量", "配额", "gb", "gib"],
    &["并发", "同时", "一块申请", "并行"],
    &["备份", "副本", "备了", "备了份"],
    &["正文", "原始内容"],
    &["同步", "游标", "同步状态"],
    &["入口", "导航", "菜单", "侧边栏", "切换按钮"],
    &["部署", "上线", "更新包", "发布包", "上生产", "先上"],
    &["网关", "反向代理", "代理转发", "gateway"],
    &["前缀", "路径开头", "统一路径", "根路径"],
    &["批次", "这一批", "这批"],
    &["终止", "中止", "停止", "叫停"],
    &["历史", "之前的记录", "历史记录"],
    &["验收", "实测", "核验", "算通过", "测过", "测一下"],
    &[
        "内存", "性能", "延迟", "耗时", "速度", "占用", "优化", "开销",
    ],
    &["前端", "网页", "页面", "浏览器"],
    &["告警", "报警", "警报", "预警"],
    &["进度", "怎么样了", "完成情况", "汇报", "进展"],
    &["版本", "哪一版", "哪个版本", "几版"],
    &["微服务", "服务端", "后端", "服务"],
    &["拉起来", "启动", "拉起", "跑起来"],
    &["实例", "副本数", "台机器"],
    &["工作区", "项目目录", "哪个目录"],
    &["提示词", "prompt", "指令"],
    &["管理", "单独管", "设置", "配置"],
    &["报错", "错误", "出问题", "出错", "坏了"],
];
static QUANTITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)([零一二两三四五六七八九十]{1,4}|[0-9]{1,8})\s*个?\s*(gib|gb|g|mb|ms|秒|分钟|次|个|份|台|人|条|轮|笔|回)"
).unwrap()
});
fn number(s: &str) -> Option<u32> {
    if let Ok(n) = s.parse() {
        return Some(n);
    }
    let digit = |t: &str| match t {
        "两" => Some(2),
        _ if t.chars().count() == 1 => "零一二三四五六七八九"
            .chars()
            .position(|c| t.starts_with(c))
            .map(|n| n as u32),
        _ => None,
    };
    if let Some((a, b)) = s.split_once('十') {
        let tens = if a.is_empty() { 1 } else { digit(a)? };
        let ones = if b.is_empty() { 0 } else { digit(b)? };
        return Some(10 * tens + ones);
    }
    digit(s)
}
fn quantities(text: &str) -> HashSet<(u32, String)> {
    QUANTITY
        .captures_iter(text)
        .filter_map(|c| {
            let m = c.get(0)?;
            if text[..m.start()].ends_with(|p: char| p.is_ascii_digit() || ".百千万".contains(p))
                || text[m.end()..].starts_with(|p: char| p.is_ascii_alphabetic())
            {
                return None;
            }
            let unit = match &*c[2].to_lowercase() {
                "g" => "gb".to_owned(),
                "回" => "次".to_owned(),
                s => s.to_owned(),
            };
            Some((number(&c[1])?, unit))
        })
        .collect()
}
fn concept(text: &str, group: &[&str]) -> Option<usize> {
    group
        .iter()
        .filter_map(|w| {
            if w.is_ascii() && !matches_keyword(&[text], w) {
                return None;
            }
            text.find(w)
        })
        .min()
}

fn fact(text: &str) -> &str {
    let body = text
        .strip_prefix('[')
        .and_then(|s| s.split_once("] F:"))
        .filter(|(code, _)| code.len() <= 12 && code.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map_or(text, |(_, body)| body);
    body.split(" | ").next().unwrap_or(body)
}
pub(super) struct Intent {
    concepts: Vec<&'static [&'static str]>,
    amounts: HashSet<(u32, String)>,
    anchors: Vec<String>,
    names: Vec<String>,
}
impl Intent {
    pub(super) fn new(raw: &str) -> Self {
        let lower = raw.to_lowercase();
        let mut concepts = Vec::new();
        let mut slots = HashSet::new();
        for group in CONCEPTS {
            if let Some(pos) = concept(&lower, group) {
                if slots.insert(pos) {
                    concepts.push(*group)
                }
            }
        }
        let anchors = lower
            .split(|c: char| !c.is_ascii_alphanumeric() && !"_/-.".contains(c))
            .map(|w| w.trim_matches(['-', '_', '/', '.']))
            .filter(|w| {
                w.len() >= 2
                    && !(w
                        .strip_suffix("gb")
                        .or_else(|| w.strip_suffix("g"))
                        .is_some_and(|n| n.parse::<u32>().is_ok()))
                    && (w.contains(['.', '/', '_', '-'])
                        || w.bytes().any(|c| c.is_ascii_alphabetic())
                            && w.bytes().any(|c| c.is_ascii_digit()))
            })
            .map(String::from)
            .collect();
        let names = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| {
                (3..=48).contains(&s.len())
                    && s.bytes().all(|b| b.is_ascii_alphabetic())
                    && !matches!(
                        *s,
                        "the"
                            | "how"
                            | "what"
                            | "where"
                            | "why"
                            | "for"
                            | "does"
                            | "can"
                            | "and"
                            | "agent"
                            | "http"
                            | "https"
                            | "bug"
                    )
            })
            .take(4)
            .map(str::to_owned)
            .collect();
        Self {
            concepts,
            names,
            anchors,
            amounts: quantities(&lower),
        }
    }
    pub(super) fn eligible(&self) -> bool {
        self.concepts.len() >= 2
            || ((!self.amounts.is_empty() || !self.names.is_empty()) && !self.concepts.is_empty())
    }
    pub(super) fn permits(&self, text: &str) -> bool {
        self.anchors.iter().all(|id| matches_keyword(&[text], id))
    }
    // Two independent ideas must occur close together in the fact, not
    // just somewhere in the extraction's background or goal.
    pub(super) fn support(&self, text: &str) -> Option<(usize, usize)> {
        if !self.eligible() {
            return None;
        }
        let lower = fact(text).to_lowercase();
        let mut at = self
            .concepts
            .iter()
            .filter_map(|c| concept(&lower, c))
            .collect::<Vec<_>>();
        if at.is_empty() {
            return None;
        }
        // A named system can disambiguate a short colloquial question.
        // Do not let a name in the context suffix endorse the fact.
        for name in &self.names {
            if matches_keyword(&[&lower], name) {
                if let Some(pos) = lower.find(name) {
                    at.push(pos);
                    break;
                }
            }
        }
        at.sort_unstable();
        at.dedup();
        let mut offset = *at.first()?;
        let mut count = 0;
        for (i, &pos) in at.iter().enumerate() {
            let n = at[i..].iter().take_while(|&&q| q - pos <= 192).count();
            if n > count {
                offset = pos;
                count = n;
            }
        }
        let mut weight = count;
        if !self.amounts.is_empty() {
            let have = quantities(&lower);
            let common = self.amounts.intersection(&have).count();
            if common == 0
                && have
                    .iter()
                    .any(|(_, u)| self.amounts.iter().any(|(_, unit)| u == unit))
            {
                return None;
            }
            if common > 0
                && (count >= 2
                    || self
                        .amounts
                        .iter()
                        .any(|(n, u)| (*n >= 10 || u == "gb") && have.contains(&(*n, u.clone()))))
            {
                weight += common;
            }
        }
        (weight >= 2).then(|| (weight, lower[..offset].chars().count()))
    }
}

// Consecutive statements can belong to unrelated work. Require something
// more than a shared paragraph, the name of a tool or an isolated verb.
fn continuity(a: &str, b: &str) -> bool {
    let (x, y) = (fact(a).to_lowercase(), fact(b).to_lowercase());
    // Terms such as 对话页 contain grammatical characters, but identify
    // the same object. A field alone cannot establish the relationship.
    if [
        "对话页",
        "会话页",
        "详情页",
        "项目页",
        "工作目录",
        "独立地址",
    ]
    .iter()
    .any(|name| x.contains(name) && y.contains(name))
    {
        return true;
    }
    let han = |c: char| ('一'..='鿿').contains(&c);
    for word in x.split(|c| !han(c)) {
        let chars: Vec<_> = word.chars().collect();
        if chars.windows(3).any(|part| {
            let t = part.iter().collect::<String>();
            !t.contains(|ch: char| {
                "的了是在能被可要会需应有对须通过以将使当其从与和而时".contains(ch)
            }) && !matches!(
                t.as_str(),
                "工作台"
                    | "已验证"
                    | "用户端"
                    | "上下文"
                    | "客户端"
                    | "新版本"
                    | "服务端"
                    | "生产环"
                    | "产环境"
            ) && y.contains(&t)
        }) {
            return true;
        }
    }
    if x.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .any(|s| {
            (s.len() >= 4 || s.len() >= 3 && s.bytes().any(|c| c.is_ascii_digit()))
                && s.bytes().any(|c| c.is_ascii_alphabetic())
                && !matches!(
                    s,
                    "http"
                        | "https"
                        | "user"
                        | "system"
                        | "codex"
                        | "workbuddy"
                        | "project"
                        | "amem"
                        | "claude"
                        | "agent"
                        | "edge"
                        | "linux"
                        | "api"
                        | "model"
                        | "default"
                        | "windows"
                        | "localhost"
                )
                && matches_keyword(&[&y], s)
        })
    {
        return true;
    }
    let mut from = HashSet::new();
    let mut to = HashSet::new();
    for group in CONCEPTS {
        if matches!(
            group[0],
            "内存" | "验收" | "管理" | "前端" | "微服务" | "候选" | "切换" | "版本"
        ) {
            continue;
        }
        if let (Some(p), Some(q)) = (concept(&x, group), concept(&y, group)) {
            from.insert(p);
            to.insert(q);
        }
    }
    from.len() >= 2 && to.len() >= 2
}

// Structural recall with a numeric budget remains inspectable. In automatic
// mode remove whole descendants, including any telemetry or joined trail
// relying on a discarded edge. Never remove a caution.
pub(super) fn focus(exp: &mut Expansion, seeds: &[Value], automatic: bool, query: &str) -> usize {
    let mut keep = Vec::with_capacity(exp.related.len());
    let mut edges = HashSet::new();
    let mut facts = HashMap::new();
    for row in seeds.iter().chain(&exp.related) {
        if let (Some(id), Some(text)) = (row["memory_id"].as_str(), row["text"].as_str()) {
            facts.insert(id, text);
        }
    }
    // A vector-only match can remain a lead, but continuing beyond it needs corroboration.
    let mut checked = HashMap::new();
    let mut aligned = |a, b| *checked.entry((a, b)).or_insert_with(|| continuity(a, b));
    let text = |id: &Value| id.as_str().and_then(|k| facts.get(k).copied());
    // If the first hit clearly names the subject, a different loose match
    // must not open an unrelated branch. It is still a visible direct hit.
    let primary = seeds
        .first()
        .and_then(|r| text(&r["memory_id"]))
        .filter(|first| seeds.len() > 1 && aligned(query, first));
    for row in &exp.related {
        let ok = row["path"].as_array().is_some_and(|path| {
            let Some(root) = path.first().and_then(|e| text(&e["from"])) else {
                return false;
            };
            if primary.is_some_and(|first| {
                first != root && !aligned(query, root) && !aligned(first, root)
            }) {
                return false;
            }
            let mut weak = false;
            path.iter().enumerate().all(|(index, e)| {
                let generic = e["keyword"].as_str().is_some_and(|word| {
                    matches!(
                        word.to_ascii_lowercase().as_str(),
                        "mcp"
                            | "codex"
                            | "agent"
                            | "前端"
                            | "后端"
                            | "验证"
                            | "数据库"
                            | "上下文"
                            | "会话"
                            | "模型"
                    )
                });
                let vector = e["kind"] == "stored_vector";
                let local_check = e["kind"] == "same_excerpt"
                    || generic
                    || (vector && e["to"] != row["memory_id"]);
                weak |= local_check || vector;
                // A co-mention is not transitive. After a weak step, every
                // subsequent fact must still fit the original question or
                // this branch's own starting fact, never another seed.
                let global_check = weak && index > 0;
                if !local_check && !global_check {
                    return true;
                }
                let Some(to) = text(&e["to"]) else {
                    return false;
                };
                (!local_check || text(&e["from"]).is_some_and(|from| aligned(from, to)))
                    && (!global_check || aligned(root, to) || aligned(query, to))
            })
        });
        keep.push(ok);
    }
    let dropped = keep.iter().filter(|v| !**v).count();
    if dropped == 0 || !automatic {
        return dropped;
    }
    let mut flags = keep.into_iter();
    exp.related.retain(|row| {
        if !flags.next().unwrap_or(false) {
            return false;
        }
        for e in row["path"].as_array().into_iter().flatten() {
            if let (Some(a), Some(b)) = (e["from"].as_str(), e["to"].as_str()) {
                edges.insert((a.to_owned(), b.to_owned()));
            }
        }
        true
    });
    let linked = |a: &Value, b: &Value| edges.iter().any(|(x, y)| a == x && b == y);
    exp.middle.retain(|m| {
        let Some(idx) = m["anchor_index"].as_u64() else {
            return false;
        };
        m["memory_ids"].as_array().is_some_and(|v| {
            v.windows(2).enumerate().all(|(i, w)| {
                if i < idx as usize {
                    linked(&w[1], &w[0])
                } else {
                    linked(&w[0], &w[1])
                }
            })
        })
    });
    for wave in &mut exp.waves {
        wave.retain(|e| linked(&e["from"], &e["to"]));
    }
    while exp.waves.last().is_some_and(|w| w.is_empty()) {
        exp.waves.pop();
    }
    exp.depth = exp.waves.len();
    exp.limited = true;
    if exp.stopped != "budget" {
        exp.stopped = "topic_boundary";
    }
    dropped
}

#[cfg(test)]
mod tests {
    use super::{continuity, focus, quantities, Expansion, Intent};
    use serde_json::json;

    #[test]
    fn colloquial_clues_require_independent_local_support() {
        let question = Intent::new("上次那批聊天都堵住了，是这台机器没启动吗？");
        assert!(question.support("会话仍在队列里，尚未触发处理").is_some());
        assert!(question.support("只有会话 | C: 本地队列").is_none());
        assert!(question
            .support(&format!("会话{}队列", "久".repeat(70)))
            .is_none());
        assert!(Intent::new("搜一搜怎么搜").support("检索").is_none());
        let named = Intent::new("R3 那批怎么上线的");
        assert!(!named.permits("R30 更新包部署说明"));
        assert!(named.permits("R3 更新包部署说明"));
    }

    #[test]
    fn quantities_are_compared_as_numbers_with_units() {
        assert_eq!(
            quantities("六十四个 G，四十个 GB"),
            quantities("40GB 64 gb")
        );
        assert!(quantities("3.64 GB，三百四十个 G，64GHz").is_empty());
        let q = Intent::new("六十四个 G 的空间怎么办");
        assert!(q.support("64GB 已超出容量").is_some());
        assert!(q.support("164 GB，超过容量").is_none());
        assert!(q.support("64次用量").is_none());
    }

    #[test]
    fn co_mentions_must_share_more_than_boilerplate() {
        assert!(!continuity(
            "[PC5K] F:新会话能被正确提炼 | C: 工作单查询",
            "[PC5K] F:同义词能被正确识别 | C: 工作单查询"
        ));
        assert!(!continuity("客户端的 MCP，版本 R6", "MCP 服务器配置 R6"));
        assert!(continuity("回访时要填写报修单号", "报修单号重复导致失败"));
        assert!(continuity("从会话进入对话页", "对话页支持收藏"));
        assert!(continuity("旧库同步状态", "主库的同步游标"));
        assert!(continuity("本机提炼遇到问题", "这台机器的归档状态待确认"));
    }

    #[test]
    fn a_valid_next_edge_can_still_leave_the_original_topic() {
        let seeds = [
            json!({"memory_id":"s","text":"蓝桥工单的进展"}),
            json!({"memory_id":"other","text":"影院票务与预约排期"}),
        ];
        let a = json!({"from":"s","to":"b","kind":"same_excerpt"});
        let b = json!({"from":"b","to":"c","keyword":"预约排期"});
        let c = json!({"from":"c","to":"d","keyword":"影院票务"});
        for (query, remaining) in [("蓝桥工单", 1), ("蓝桥工单的预约排期", 2)] {
            let mut paths = Expansion {
                related: vec![
                    json!({"memory_id":"b","text":"蓝桥工单涉及预约排期","path":[a]}),
                    json!({"memory_id":"c","text":"预约排期转到影院票务","path":[a,b]}),
                    json!({"memory_id":"d","text":"影院票务明天开放","path":[a,b,c]}),
                ],
                review: vec![],
                middle: vec![],
                limited: false,
                stopped: "depth",
                checks: 7,
                depth: 3,
                waves: vec![vec![a.clone()], vec![b.clone()], vec![c.clone()]],
            };
            assert_eq!(focus(&mut paths, &seeds, false, query), 3 - remaining);
            assert_eq!(paths.related.len(), 3);
            focus(&mut paths, &seeds, true, query);
            assert_eq!(paths.related.len(), remaining);
            assert_eq!(paths.waves.len(), remaining);
            assert_eq!(paths.checks, 7);
        }
    }

    #[test]
    fn secondary_hits_cannot_start_a_separate_topic() {
        let seeds = [
            json!({"memory_id":"s","text":"寄存柜编号失效"}),
            json!({"memory_id":"other","text":"编号登记的发票"} ),
        ];
        let link = json!({"from":"other","to":"x","keyword":"发票编号"});
        let mut paths = Expansion {
            related: vec![json!({"memory_id":"x","text":"发票编号","path":[link]})],
            middle: vec![],
            review: vec![],
            checks: 2,
            depth: 1,
            limited: false,
            stopped: "depth",
            waves: vec![vec![link]],
        };
        assert_eq!(focus(&mut paths, &seeds, true, "寄存柜的编号呢"), 1);
        assert_eq!(paths.depth, 0);
    }

    #[test]
    fn pruning_is_branch_local_and_keeps_warnings_and_explicit_depth() {
        let start = json!({"memory_id":"s","text":"行李寄存柜编号"});
        let good = json!({"from":"s","to":"b","kind":"same_excerpt"});
        let bad = json!({"from":"s","to":"c","kind":"same_excerpt"});
        let last = json!({"from":"c","to":"d","keyword":"电影院"});
        let review = json!({"memory_id":"x","reason":"possible_withdrawal"});
        let mut paths = Expansion {
            related: vec![
                json!({"memory_id":"b","text":"寄存柜编号重复","path":[good]}),
                json!({"memory_id":"c","text":"电影院的排片","path":[bad]}),
                json!({"memory_id":"d","text":"电影院下周开放","path":[bad,last]}),
            ],
            review: vec![review.clone()],
            middle: vec![json!({"anchor_index":1,"memory_ids":["b","s","c","d"]})],
            limited: false,
            stopped: "budget",
            checks: 96,
            depth: 2,
            waves: vec![vec![good.clone(), bad], vec![last]],
        };
        assert_eq!(
            focus(&mut paths, std::slice::from_ref(&start), false, "寄存柜"),
            2
        );
        assert_eq!(
            (paths.middle.len(), paths.related.len(), paths.depth),
            (1, 3, 2)
        );
        assert_eq!(focus(&mut paths, &[start], true, "寄存柜"), 2);
        assert_eq!(
            (paths.middle.len(), paths.related.len(), paths.depth),
            (0, 1, 1)
        );
        assert_eq!(paths.waves, vec![vec![good]]);
        assert_eq!(paths.review, vec![review]);
        assert_eq!(paths.stopped, "budget");
        assert!(paths.limited);
        assert_eq!(paths.checks, 96);
    }
}
