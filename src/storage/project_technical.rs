//! Only technical observations with independent evidence may cross an
//! otherwise ambiguous permission word. This never authorizes an action.
use super::{fact, review_hints, Row};
use regex::Regex;
use std::sync::LazyLock;

static ORDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:加锁顺序|锁定顺序|锁顺序)(?:统一)?(?:是|为|按|[:：])\s*([\p{Han}A-Za-z_]{1,12})\s*(?:→|->)\s*([\p{Han}A-Za-z_]{1,12})(?:[，。,;；\s]|$)").unwrap()
});
static FIRST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:首先|先)(?:锁定|锁住|锁)([\p{Han}A-Za-z_]{1,12}?)(?:记录|行)?(?:[，。,;；\s]|$)",
    )
    .unwrap()
});
static ENTITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"授权[/、与]回收的(?:加锁|锁定|锁)顺序").unwrap());
static DEFECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:系统|平台|页面|接口|服务端)[^。！？；\n]{0,65}(?:仍|依然|却)[^。！？；\n]{0,15}允许(?:提交|创建|写入|保存|上传|下载|修改|删除|访问)[^。！？；\n]{0,28}(?:校验缺失|校验漏洞|校验失效|校验缺陷|缺少校验|未做校验)").unwrap()
});

pub(super) fn eligible(line: &str, kind: &str) -> bool {
    if !review_hints::permission_claim(line) {
        return true;
    }
    // Retain the global conservative rule for directed actions, similarity,
    // actual permission, mixed claims and all non-structured notes.
    if review_hints::review_reason(line).is_some()
        || [
            "本人",
            "用户",
            "管理员",
            "我",
            "你",
            "已批准",
            "撤销",
            "撤回",
            "许可",
            "同意",
        ]
        .iter()
        .any(|w| line.contains(w))
    {
        return false;
    }
    match kind {
        "same_excerpt" if line.starts_with("[PC5K] F:") && DEFECT.is_match(fact(line)) => {
            !review_hints::permission_claim(&line.replacen("允许", "", 1))
        }
        "same_first_lock" if line.starts_with("[PC5D] F:") && ENTITY.is_match(fact(line)) => {
            // The operation name can also occur in the context field.
            let stripped = ENTITY.replace(fact(line), "");
            !review_hints::permission_claim(&stripped)
                && line.split(" | ").skip(1).all(|piece| {
                    !review_hints::permission_claim(&piece.replace("授权与回收操作", "操作"))
                })
        }
        _ => false,
    }
}

// Compare explicit order in one fact with an independently recorded first
// lock in the other. Both excerpts must support the order and mention the
// other resource. An isolated lock name, or reversed order, cannot suffice.
fn corroborated(order: &str, source: &str, first: &str, other: &str) -> bool {
    let Some(pair) = ORDER.captures(order) else {
        return false;
    };
    let (a, b) = (&pair[1], &pair[2]);
    if a == b
        || ORDER.find_iter(order).count() != 1
        || FIRST.find_iter(first).count() != 1
        || FIRST.find_iter(other).count() != 1
        || ORDER.is_match(first)
        || FIRST.is_match(order)
        || !FIRST.captures(first).is_some_and(|v| &v[1] == a)
        || !FIRST.captures(other).is_some_and(|v| &v[1] == a)
        || !other.contains(b)
    {
        return false;
    }
    let normalized: String = source.chars().filter(|c| !c.is_whitespace()).collect();
    let normalized = normalized.replace("->", "→");
    normalized.contains(&format!("{a}→{b}"))
        && !normalized.contains(&format!("{b}→{a}"))
        && normalized.contains("锁")
}

pub(super) fn lock_link(a: &Row, b: &Row) -> Option<&'static str> {
    let (s, t) = (a.source.as_deref()?, b.source.as_deref()?);
    let (x, y) = (fact(&a.line), fact(&b.line));
    if !x.contains("锁")
        || !y.contains("锁")
        || [x, y, s, t].iter().any(|v| {
            v.contains(['?', '？'])
                || [
                    "禁止",
                    "不先锁",
                    "误以为",
                    "不要",
                    "应该先锁",
                    "假如",
                    "计划",
                    "不再",
                    "撤回",
                    "不能先锁",
                    "不要先锁",
                    "禁止先锁",
                    "并非",
                    "取消",
                    "不应",
                    "假设",
                    "示例",
                    "原先",
                    "撤销",
                    "未采用",
                    "可能先锁",
                ]
                .iter()
                .any(|w| v.contains(w))
        })
    {
        return None;
    }
    (corroborated(x, s, y, t) || corroborated(y, t, x, s)).then_some("same_first_lock")
}

#[cfg(test)]
mod tests {
    use super::{eligible, lock_link, Row};
    #[test]
    fn only_a_reported_defect_can_pass_the_shared_passage_gate() {
        let defect = "[PC5K] F:页面仍允许保存已过期表单，属于校验漏洞";
        assert!(eligible(defect, "same_excerpt"));
        for kind in [
            "stored_vector",
            "shared_phrase",
            "handoff",
            "same_first_lock",
        ] {
            assert!(!eligible(defect, kind));
        }
        for s in [
            "允许保存",
            "用户允许保存",
            "之前曾允许保存",
            "已撤回许可",
            "[PC5K] F:平台允许提交备份",
            "[PC5K] F:管理员要求系统仍允许提交，这是校验缺失",
            "[PC5K] F:服务端仍允许保存表单，属于校验漏洞 | G:批准调用",
        ] {
            assert!(!eligible(s, "same_excerpt"), "{s}");
        }
    }

    #[test]
    fn first_lock_needs_an_independent_order_and_no_reverse_or_ambiguous_evidence() {
        let row = |line: &str, quote: &str| Row {
            id: String::new(),
            line: line.into(),
            source: Some(quote.into()),
            embedding: None,
        };
        let order = row("扣款的加锁顺序为账户→账本。", "按账户→账本顺序加锁。");
        let first = row(
            "先锁账户记录，再更新账本。",
            "做账本同步先锁账户记录，再处理账本。",
        );
        assert_eq!(lock_link(&order, &first), Some("same_first_lock"));
        assert_eq!(lock_link(&first, &order), Some("same_first_lock"));
        for other in [
            row("先锁账本记录，再更新账户。", "应先锁账本记录，再更新账户。"),
            row(
                "不要先锁账户记录，再更新账本。",
                "先锁账户记录，再更新账本。",
            ),
            row("先锁账户记录，再更新账本。", "先锁车辆记录，再处理账本。"),
            row(
                "先锁账户记录，再更新账本。",
                "先锁账户记录，再处理外部请求。",
            ),
            row("先锁账户记录，再更新账本。", "先锁账户记录，或者先锁账本。"),
        ] {
            assert!(lock_link(&order, &other).is_none());
        }
        assert!(!eligible(
            "[PC5D] F:批准授权/回收的加锁顺序为账户→账本",
            "same_first_lock"
        ));
    }
}
