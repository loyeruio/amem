//! Conservative local equivalence for explicitly directed work. Never remove
//! punctuation from identifiers or let a bag of similar words decide direction.
use regex::Regex;
use std::sync::LazyLock;

static TICKET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:工单|订单号|任务编号|\bticket\b|\bissue\b)\s*[:：#]?\s*([a-z0-9][a-z0-9_/-]{1,63})")
        .expect("work reference")
});
static NEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?:下一项|下一步|转到|转至|移交至|交接给|→|->)(?:是|为)?\s*[:：]?\s*([^。，；;.,!？?\n|]{2,64})(?:$|[。，；;.,!？?\n|])"
).expect("destination")
});
static START: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?:^|[。；\n]|F:)\s*(?:[\p{Han}A-Za-z]{1,12}(?:组|团队|部门)(?:受理|负责|接手|跟进)|从|处理任务|任务[:：])\s*([^。，；;,\n|]{2,64}?)(?:\s*转到|[。，；;,\n|]|$)"
).expect("subject")
});
static RENAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?:^|[：:\s])([a-zA-Z0-9][a-zA-Z0-9_/-]+)\s*(?:已更名为|已改名为|正式更名为)\s*([a-zA-Z0-9][a-zA-Z0-9_/-]+)(?:$|[。\s，,|])"
).expect("explicit rename")
});
static GUARD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?:\d|[零一二三四五六七八九十百千万两]+(?:次|日|月|号|年|点|份|个|人|天|周)|之前|之后|等到|除非|只有在|如果|仅当|直到|可能|打算|计划|是否|建议|不要|不能|不再|不应|不许|不可|禁止|停止|重新发布|重新上线|恢复发布|重新上架|不得|不允许|拒绝|无需|未曾|已经取消|改为|待定|或者|以及|同时)"
).expect("qualifiers")
});
pub(super) fn ticket(s: &str) -> Option<&str> {
    TICKET.captures(s)?.get(1).map(|v| v.as_str())
}
pub(super) fn compatible(a: &str, b: &str) -> bool {
    let (x, y) = (ticket(a), ticket(b));
    x == y
        && [a, b]
            .iter()
            .all(|s| TICKET.captures_iter(s).all(|m| Some(&m[1]) == x))
}

fn one<'a>(pat: &Regex, s: &'a str) -> Option<&'a str> {
    let mut rows = pat.captures_iter(s);
    let first = rows.next()?.get(1)?.as_str().trim();
    rows.next().is_none().then_some(first)
}
pub(super) fn target(text: &str) -> Option<&str> {
    let next = one(&NEXT, text)?;
    // Menus and breadcrumbs often use arrows. A UI path is not a
    // directed handoff, and should still be eligible for source matching.
    if (text.contains('→') || text.contains("->")) && !identifier(next) {
        return None;
    }
    Some(next)
}
pub(super) fn subject(text: &str) -> Option<&str> {
    one(&START, text)
}
pub(super) fn rename<'a>(text: &'a str, old: &str) -> Option<&'a str> {
    if text.contains(['?', '？'])
        || text.contains("如需")
        || text.contains("示例")
        || text.contains("计划")
    {
        return None;
    }
    let m = RENAME.captures(text)?;
    (&m[1] == old && m[1] != m[2] && RENAME.captures_iter(text).count() == 1)
        .then_some(m.get(2)?.as_str())
}
pub(super) fn identifier(s: &str) -> bool {
    s.bytes().any(|b| b.is_ascii_digit())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-/".contains(&b))
}

// Composable action/object signatures. Unknown, mixed or qualified requests
// abstain. Some paraphrases will consequently be missed.
const ACTIONS: &[&[&str]] = &[
    &["下载", "导出", "另存", "导到本机", "保存一份"],
    &["上传", "导入", "上载"],
    &[
        "取消", "停用", "停掉", "关闭", "收回", "撤销", "退掉", "撤回", "下架", "别再", "撤了",
        "关了",
    ],
    &["开启", "打开", "启用", "开通"],
    &["找回", "恢复", "还原", "复原"],
    &["删除", "抹除", "清除", "清空"],
    &["重置", "重新设置"],
    &["修改", "变更", "更换", "更改"],
    &["延长", "推迟", "往后调", "延后"],
    &["提前", "缩短"],
    &["补发", "重发", "再次给", "再次发送", "重新发送"],
    &["回滚", "回退"],
    &["迁往", "转存", "搬到", "迁移"],
    &["创建", "新增", "新建"],
    &["重启", "重新启动"],
    &["查看", "查询", "查找"],
    &["允许", "可以", "开放"],
    &["仅本人", "只有自己", "不让其他人"],
];
const SUBJECTS: &[&[&str]] = &[
    &["发票", "票据"],
    &["自动续费", "自动扣", "续订"],
    &["相册", "照片集", "图片", "照片"],
    &["门禁", "门卡", "通行卡"],
    &["预约", "预订", "订好"],
    &["密码", "口令"],
    &["收货地址", "收件地点", "收件地址"],
    &["付款", "支付"],
    &["短信", "短消息"],
    &["公告", "通知"],
    &["备份", "快照"],
    &["账号", "账户"],
    &["提问", "发问", "问题提交"],
    &["评论", "留言"],
    &["服务", "进程"],
    &["数据表", "表格"],
    &["缓存"],
    &["权限", "授权"],
];
fn group(s: &str, groups: &[&[&str]]) -> Option<usize> {
    // In an attributive compound only the head names the object. Do not
    // discard independent mentions, e.g. a separate account and a password.
    let normalized = s
        .replace("账户口令", "口令")
        .replace("账号密码", "密码")
        .replace("账户密码", "密码")
        .replace("门卡权限", "门卡")
        .replace("门禁权限", "门禁")
        .replace("门禁资格", "门禁");
    let s = normalized.as_str();
    let mut hits = groups
        .iter()
        .enumerate()
        .filter(|(_, words)| words.iter().any(|v| s.contains(v)));
    let (k, _) = hits.next()?;
    hits.next().is_none().then_some(k)
}
fn compatible_details(a: &str, b: &str) -> bool {
    const DETAILS: &[&[&str]] = &[
        &["匿名", "不署名", "不显示姓名"],
        &["实名"],
        &["下周", "下星期"],
        &["这周", "本周"],
        &["今天", "今日"],
        &["明天", "明日"],
        &["昨天", "昨日"],
        &["本月"],
        &["每月"],
        &["每周"],
        &["临时工", "短期员工", "临时员工"],
        &["候补", "等位"],
        &["异地", "外地"],
        &["全部", "所有"],
        &["离线", "断网", "网络不通"],
        &["仅本人", "只有自己", "不让其他人"],
        &["排练"],
        &["线上", "生产环境"],
        &["测试环境"],
    ];
    DETAILS
        .iter()
        .all(|words| words.iter().any(|w| a.contains(w)) == words.iter().any(|w| b.contains(w)))
}
// Ambiguity is asymmetric. An unknown way to do the same thing
// may block a unique handoff even if it cannot establish it.
pub(super) fn competes(a: &str, b: &str) -> bool {
    let Some(object) = group(a, SUBJECTS) else {
        return false;
    };
    if group(b, SUBJECTS) != Some(object) {
        return false;
    }
    if let (Some(left), Some(right)) = (group(a, ACTIONS), group(b, ACTIONS)) {
        if left != right {
            return false;
        }
    }
    // A privacy change with a different audience is not an alternative.
    let public = |s: &str| s.contains("对所有人") || s.contains("所有人可见");
    public(a) == public(b) && !b.contains("重新发布")
}

pub(super) fn same_action(a: &str, b: &str) -> bool {
    if a == b
        || a.len() > 150
        || b.len() > 150
        || GUARD.is_match(a)
        || GUARD.is_match(b)
        || !compatible_details(a, b)
        || a.chars()
            .chain(b.chars())
            .any(|c| c.is_ascii_alphanumeric())
    {
        return false;
    }
    let Some(action) = group(a, ACTIONS) else {
        return false;
    };
    let Some(object) = group(a, SUBJECTS) else {
        return false;
    };
    group(b, ACTIONS) == Some(action) && group(b, SUBJECTS) == Some(object)
}
#[cfg(test)]
mod tests {
    use super::{compatible, rename, same_action, subject, target};
    #[test]
    fn no_reversal_or_missing_conditions() {
        assert!(same_action("导出电子发票", "把发票下载到本机"));
        assert_eq!(target("导航为「首页 → 工作区 → 设置」。"), None);
        assert_eq!(target("A11 → B22。"), Some("B22"));
        for (a, b) in [
            ("导出电子发票", "上传发票"),
            ("取消下周预约", "取消今天的预约"),
            ("启用匿名提问", "启用实名提问"),
            ("超过三次启用权限", "三次以上启用权限"),
            ("停用账户", "不要停用账号"),
        ] {
            assert!(!same_action(a, b));
        }
        assert!(compatible("受理 TicketH185，下一步是 T55。", "受理 T55。"));
        assert!(!compatible("工单 R55。", "工单 R56。"));
        assert!(!compatible("工单 R55。", ""));
        assert!(!compatible("工单 R55。工单 R56。", "工单 R55。"));
        assert_eq!(
            target("接手 A，下一项是 重新设置密码。"),
            Some("重新设置密码")
        );
        assert_eq!(
            subject("工单 R55。运营组受理 下载发票，下一项是 B。"),
            Some("下载发票")
        );
        assert_eq!(rename("变更：T12 已更名为 T_12。", "T12"), Some("T_12"));
        assert_eq!(rename("变更：T12 已更名为 T_12？", "T12"), None);
    }
}

#[test]
fn distinguish_compounds_from_multiple_objects() {
    assert!(same_action("重置登录密码", "重新设置账户口令"));
    assert!(same_action(
        "收回短期员工门禁资格",
        "撤销临时员工的门卡权限"
    ));
    assert!(!same_action("重置登录密码", "重置账户和口令"));
    assert!(!same_action("撤销门卡权限", "开通门禁资格"));
}
