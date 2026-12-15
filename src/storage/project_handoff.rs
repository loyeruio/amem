//! Narrow checks for a directed hand-off between two labelled records.
//! Ordinary shared topics have no implied direction or exclusive successor.
use regex::Regex;
use std::sync::LazyLock;

#[derive(Default)]
pub(super) struct Step {
    pub reason: Option<&'static str>,
    pub successor: Option<String>,
}

// Only treat a single, explicit destination as a hand-off. Never normalize
// digits or strip internal punctuation to make two identifiers coincide.
fn destination(text: &str) -> Option<String> {
    static NEXT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)(?:下一(?:项|步|单|站)(?:是|为)?|转到|转至|移交至|另开了?|",
            r"->|→|\bnext(?: step)?(?: is)?\s+|\bforwarded to\s+)",
            r"\s*[:：]?\s*([a-z0-9][a-z0-9_/-]{2,63})(?:$|[，。、；;,.!\s]|\p{Han})"
        ))
        .expect("handoff destination")
    });
    let mut matches = NEXT.captures_iter(text);
    let id = matches.next()?[1].to_ascii_lowercase();
    (matches.next().is_none() && id.bytes().any(|b| b.is_ascii_digit())).then_some(id)
}

pub(super) fn owner(text: &str, outgoing: bool) -> Option<&str> {
    static RECEIVER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:交给|转交|移交给?|转给)\s*([\p{Han}A-Za-z]{1,10}(?:组|团队|部门))(?:处理|跟进|接手|负责|$|[，。；\s])").expect("handoff recipient")
    });
    static TEAM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[:：，。；\s]|归属)([\p{Han}A-Za-z]{1,10}(?:组|团队|部门))(?:受理|负责|接手|处理|跟进|$|[，。；\s])").expect("explicit team")
    });
    if let Some(recipient) = RECEIVER.captures(text) {
        // Incoming team is not always stated on a transfer.
        return outgoing.then(|| recipient.get(1).unwrap().as_str());
    }
    TEAM.captures(text)?
        .get(1)
        .map(|m| m.as_str().trim_start_matches("归属"))
}

pub(super) fn check(parent: &str, cue: &str, candidate: &str) -> Step {
    let Some(target) = destination(parent) else {
        return Step::default();
    };
    if !target.eq_ignore_ascii_case(cue) {
        return Step::default();
    }
    let successor = destination(candidate);
    let reason = if successor.as_ref() == Some(&target) {
        Some("reverse_reference")
    } else if ["顺带提及", "顺便提到", "仅供参考", "仅引用", "无关引用"]
        .iter()
        .any(|s| candidate.contains(s))
    {
        Some("incidental_reference")
    } else if owner(parent, true)
        .zip(owner(candidate, false))
        .is_some_and(|(a, b)| a != b)
    {
        Some("different_owner")
    } else {
        None
    };
    Step { reason, successor }
}
