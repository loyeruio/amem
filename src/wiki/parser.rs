use crate::config::sha256_hex;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct ParsedWikiPage {
    pub slug: String,
    pub rel_path: String,
    pub title: String,
    pub compact_summary: String,
    pub scope: String,
    pub tags: Vec<String>,
    pub headings: Vec<String>,
    pub wikilinks: Vec<String>,
    pub content_sha256: String,
}

pub fn parse_wiki_markdown(wiki_root: &Path, file_path: &Path, raw: &str) -> ParsedWikiPage {
    let rel = file_path
        .strip_prefix(wiki_root)
        .unwrap_or(file_path)
        .to_string_lossy()
        .replace('\\', "/");
    let slug = rel.trim_end_matches(".md").to_string();
    let scope = if slug.starts_with("projects/") {
        "project"
    } else if slug.starts_with("concepts/") {
        "concept"
    } else {
        "global"
    }
    .to_string();

    let mut title = slug.rsplit('/').next().unwrap_or(&slug).replace('-', " ");
    let mut summary = String::new();
    let mut tags: Vec<String> = Vec::new();
    let mut headings: Vec<String> = Vec::new();

    let mut body = raw;
    if let Some(rest) = raw.strip_prefix("---\n") {
        if let Some(end_idx) = rest.find("\n---\n") {
            let fm = &rest[..end_idx];
            body = &rest[end_idx + 5..];
            for line in fm.lines() {
                let line = line.trim();
                if let Some(v) = line.strip_prefix("title:") {
                    let v = v.trim().trim_matches('"').trim_matches('\'');
                    if !v.is_empty() {
                        title = v.to_string();
                    }
                } else if let Some(v) = line.strip_prefix("summary:") {
                    summary = v.trim().trim_matches('"').trim_matches('\'').to_string();
                } else if let Some(v) = line.strip_prefix("tags:") {
                    let cleaned = v.trim().trim_start_matches('[').trim_end_matches(']');
                    for t in cleaned.split(',') {
                        let t = t.trim().trim_matches('"').trim_matches('\'');
                        if !t.is_empty() {
                            tags.push(t.to_string());
                        }
                    }
                }
            }
        }
    }

    for line in body.lines() {
        let t = line.trim();
        if let Some(h1) = t.strip_prefix("# ") {
            if !h1.trim().is_empty()
                && title == slug.rsplit('/').next().unwrap_or(&slug).replace('-', " ")
            {
                title = h1.trim().to_string();
            }
        } else if let Some(h2) = t.strip_prefix("## ") {
            headings.push(h2.trim().to_string());
        } else if let Some(h3) = t.strip_prefix("### ") {
            headings.push(h3.trim().to_string());
        } else if summary.is_empty()
            && !t.is_empty()
            && !t.starts_with('#')
            && !t.starts_with("```")
        {
            summary = t.chars().take(160).collect();
        }
    }

    if tags.is_empty() {
        tags.push(title.clone());
    }
    let wikilinks = extract_wikilinks(body);
    let content_sha256 = sha256_hex(raw);

    ParsedWikiPage {
        slug,
        rel_path: rel,
        title,
        compact_summary: summary,
        scope,
        tags,
        headings,
        wikilinks,
        content_sha256,
    }
}

pub fn extract_wikilinks(text: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        if let Some(end) = after.find("]]") {
            let inner = after[..end].trim();
            let target = inner.split('|').next().unwrap_or(inner).trim();
            if !target.is_empty() && !links.iter().any(|x| x == target) {
                links.push(target.to_string());
            }
            rest = &after[end + 2..];
        } else {
            break;
        }
    }
    links
}

/// Extract a single Markdown section by heading name (H2/H3) for low-token progressive reading.
pub fn extract_section(raw: &str, section_name: &str) -> Option<String> {
    let target = section_name.trim().to_lowercase();
    if target.is_empty() {
        return None;
    }
    let mut fence: Option<(char, usize)> = None;
    let mut capturing = false;
    let mut capture_level = 0usize;
    let mut buf = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        // Headings inside a fenced example neither open nor end a section.
        let in_code = fence.is_some();
        if let Some(mark @ ('`' | '~')) = trimmed.chars().next() {
            let width = trimmed.chars().take_while(|c| *c == mark).count();
            match fence {
                None if width >= 3 => fence = Some((mark, width)),
                Some((m, n)) if m == mark && width >= n && trimmed[width..].trim().is_empty() => {
                    fence = None
                }
                _ => {}
            }
        }
        let heading_level = trimmed.bytes().take_while(|b| *b == b'#').count();
        if !in_code
            && (1..=6).contains(&heading_level)
            && trimmed[heading_level..].starts_with(char::is_whitespace)
        {
            let h_text = trimmed.trim_start_matches('#').trim().to_lowercase();
            if capturing {
                if heading_level <= capture_level {
                    break;
                }
            } else if h_text == target {
                capturing = true;
                capture_level = heading_level;
                buf.push(line);
                continue;
            }
        }
        if capturing {
            buf.push(line);
        }
    }

    if buf.is_empty() {
        None
    } else {
        Some(buf.join("\n"))
    }
}

fn is_project_digest(value: &str) -> bool {
    value.len() == 16
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn project_wiki_directory(workspace: &str) -> Option<String> {
    if let Some(hash) = workspace
        .strip_prefix("repo:")
        .filter(|hash| is_project_digest(hash))
    {
        Some(format!("projects/repo-{hash}/concepts"))
    } else if is_project_digest(workspace) {
        Some(format!("projects/ws-{workspace}/concepts"))
    } else {
        None
    }
}

pub(crate) fn session_wiki_slug(session_id: &str) -> String {
    format!(
        "projects/session-{}/concepts/conversation",
        sha256_hex(session_id)
    )
}

pub(crate) fn project_wiki_workspace(slug: &str) -> Option<String> {
    let mut parts = slug.split('/');
    if parts.next()? != "projects" {
        return None;
    }
    let identity = parts.next()?;
    if parts.next()? != "concepts" {
        return None;
    }
    let page = parts.next()?;
    if page.is_empty() || parts.next().is_some() {
        return None;
    }
    if let Some(hash) = identity.strip_prefix("session-").filter(|hash| {
        hash.len() == 64
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }) {
        Some(format!("session:{hash}"))
    } else if let Some(hash) = identity
        .strip_prefix("repo-")
        .filter(|hash| is_project_digest(hash))
    {
        Some(format!("repo:{hash}"))
    } else {
        identity
            .strip_prefix("ws-")
            .filter(|hash| is_project_digest(hash))
            .map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_lookup_never_returns_the_wrong_article() {
        let md = "## Rollout plan\nold\n~~~md\n## Rollout\n~~~\n## Rollout\nok\n#### Details\nmore\n## Next\nend";
        assert_eq!(
            extract_section(md, " rollout ").as_deref(),
            Some("## Rollout\nok\n#### Details\nmore")
        );
        for name in [" ", "missing", "plan", "Roll"] {
            assert!(extract_section(md, name).is_none());
        }
    }

    #[test]
    fn parses_frontmatter_headings_and_wikilinks() {
        let md = "---\ntitle: Docker 网络手册\nsummary: 代理与 DNS 排查\ntags: [docker, colima]\n---\n\n## DNS 异常排查\n参考 [[global/preferences]] 设定。\n## 镜像源\n配置国内源。\n";
        let parsed = parse_wiki_markdown(
            Path::new("/tmp/wiki"),
            Path::new("/tmp/wiki/global/local-env-docker.md"),
            md,
        );
        assert_eq!(parsed.slug, "global/local-env-docker");
        assert_eq!(parsed.tags, vec!["docker", "colima"]);
        assert_eq!(parsed.headings, vec!["DNS 异常排查", "镜像源"]);
        assert_eq!(parsed.wikilinks, vec!["global/preferences"]);
        let sec = extract_section(md, "DNS 异常排查").unwrap();
        assert!(sec.contains("global/preferences"));
        assert!(!sec.contains("配置国内源"));
    }
}
