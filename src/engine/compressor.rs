/// AOCI-CODE inspired 4-char coordinate tag [SDIT] + single-line F/C/G/W slots.
pub fn build_compact_code(scope: &str, domain: &str, importance: f32, mem_type: &str) -> String {
    let s = match scope {
        "global" => 'G',
        "project" => 'P',
        "session" => 'S',
        _ => 'E',
    };
    let d = match domain.to_lowercase().as_str() {
        "env" | "ops" | "infra" => 'E',
        "code" | "arch" => 'C',
        "pref" | "style" => 'P',
        "biz" | "domain" => 'B',
        _ => 'T',
    };
    let i = ((importance.clamp(0.0, 1.0) * 9.0).round() as u8).min(9);
    let t = match mem_type.to_lowercase().as_str() {
        "gotcha" | "fix" | "bug" | "knowledge" => 'K',
        "rule" | "constraint" => 'R',
        "decision" | "adr" => 'D',
        _ => 'S',
    };
    format!("[{}{}{}{}]", s, d, i, t)
}

pub fn format_compact_line(
    compact_code: &str,
    fact: &str,
    context: Option<&str>,
    gotcha: Option<&str>,
    wiki_slug: Option<&str>,
) -> String {
    let clean = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut parts = vec![format!(
        "{} F:{}",
        compact_code,
        truncate_chars(&clean(fact), 180)
    )];
    if let Some(c) = context.map(clean).filter(|v| !v.is_empty()) {
        parts.push(format!("C:{}", truncate_chars(&c, 90)));
    }
    if let Some(g) = gotcha.map(clean).filter(|v| !v.is_empty()) {
        parts.push(format!("G:{}", truncate_chars(&g, 120)));
    }
    if let Some(w) = wiki_slug.map(clean).filter(|v| !v.is_empty()) {
        parts.push(format!("W:{}", w));
    }
    parts.join(" | ")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Zero-cost local signal pre-filter for passive log collection.
/// Drops chitchat / empty lines / massive raw stack dumps; keeps fixes, decisions, preferences.
pub fn is_valuable_signal(text: &str) -> bool {
    let trimmed = crate::quality::omit_context(text);
    !crate::quality::is_noise(trimmed)
}

/// Lightweight local keyword extractor fallback when caller omits explicit keywords.
pub fn extract_fallback_keywords(text: &str, max_kw: usize) -> Vec<String> {
    let stop = [
        "the", "and", "for", "with", "that", "this", "from", "have", "will", "not", "are", "需要",
        "使用", "可以", "一个", "我们", "问题", "今天", "这个", "那个", "进行",
    ];
    let mut seen = Vec::new();
    for tok in text.split(|c: char| {
        !c.is_alphanumeric() && c != '-' && c != '_' && !('\u{4e00}'..='\u{9fff}').contains(&c)
    }) {
        let t = tok.trim();
        let len = t.chars().count();
        if !(2..=24).contains(&len) {
            continue;
        }
        let lower = t.to_lowercase();
        if stop.contains(&lower.as_str()) {
            continue;
        }
        if !seen.iter().any(|x: &String| x.eq_ignore_ascii_case(&lower)) {
            seen.push(t.to_string());
            if seen.len() >= max_kw {
                break;
            }
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_line_format_matches_spec() {
        let code = build_compact_code("global", "env", 0.9, "gotcha");
        assert_eq!(code, "[GE8K]");
    }

    #[test]
    fn filter_detects_fix_signals() {
        assert!(is_valuable_signal(
            "排查发现 Colima 拉取超时，配置 dns 后解决"
        ));
        assert!(!is_valuable_signal("ok thanks"));
    }
}
