//! Text can warn a reader about an old permission. It cannot revoke a
//! database record, determine dates, or prove a permission is still valid.
use regex::Regex;
use std::sync::LazyLock;

static WITHDRAWAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:已(?:经)?|随后|后来|最终|现已|正式|决定)(?:被)?(?:撤销|撤回|撤了|取消授权|作废|失效|收回授权|废止)|",
        r"(?:授权|许可|约定|同意书|权限)(?:被)?(?:撤回了|撤销了|撤了|失效了|作废了)|",
        r"不再(?:允许|授权)|\b(?:approval|permission|consent|authorization) (?:was |has been |is )?(?:withdrawn|revoked|rescinded)\b"
    )).expect("withdrawal hints")
});

static FORMER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:曾经?|此前|过去|原本|以前|之前)(?:明确)?(?:允许|批准|许可|同意|授权)|",
        r"\b(?:previously|formerly|once) (?:allowed|approved|authorized|permitted)\b"
    ))
    .expect("historical permission hints")
});

pub(crate) fn review_reason(text: &str) -> Option<&'static str> {
    if WITHDRAWAL.is_match(text) {
        Some("possible_withdrawal")
    } else if FORMER.is_match(text) {
        Some("past_permission")
    } else {
        None
    }
}

pub(super) fn permission_claim(text: &str) -> bool {
    static CLAIM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)允许|授权|同意|许可|批准|\b(?:approved|allowed|authorized|permitted|consent|permission)\b")
            .expect("permission hints")
    });
    CLAIM.is_match(text)
}

// Offer an exact search string, never a new edge or an instruction to act.
pub(crate) fn follow_up(text: &str) -> Option<&str> {
    static REPLACEMENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)(?:改看|改用|替换为|改为查看|\breplaced by\s+|\brefer to\s+)",
            r"\s*[「《]?([\p{Han}a-z0-9][\p{Han}a-z0-9_-]{1,39})[」》]?(?:$|[。！；;,.!\n])"
        ))
        .expect("replacement search hint")
    });
    let withdrawn = WITHDRAWAL.find(text)?;
    let mut hints = REPLACEMENT.captures_iter(&text[withdrawn.end()..]);
    let label = hints.next()?.get(1)?.as_str();
    (hints.next().is_none() && !label.contains("或者") && !label.contains("待定")).then_some(label)
}
