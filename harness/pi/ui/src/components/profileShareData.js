const angles = ["partner", "focus", "contrast", "first_look", "other"];

export function exportReviews(reviews) {
  const weight = ({ agent }) => (agent?.session_count || 0) * 3 + (agent?.memory_count || 0);
  const rank = new Map(["partner", "focus", "contrast", "first_look", "other"].map((a, i) => [a, i]));
  return reviews.filter(({ impression }) => impression.card_comment && impression.role_badge)
    .map(({ agent, impression }) => ({
      agent: agent.agent,
      quote: impression.card_comment,
      role: impression.role_badge,
      angle: impression.card_angle,
      weight: weight({ agent }),
    }))
    .sort((a, b) => b.weight - a.weight || (rank.get(a.angle) ?? 9) - (rank.get(b.angle) ?? 9))
    .slice(0, 4)
    .sort((a, b) => Number(b.angle === "partner") - Number(a.angle === "partner") || b.weight - a.weight);
}

export function publicRules(rules, corpus) {
  const names = [...(corpus.top_projects || []).map(({ name }) => name),
    ...(corpus.agents || []).flatMap(({ top_projects }) => top_projects || [])]
    .filter((name) => name?.length > 2).map((name) => name.toLocaleLowerCase());
  const safe = (text) => text && !/[@<>\\\x60]|https?:\/\/|[\w]\/[\w]|\b\d{1,3}(?:\.\d{1,3}){3}\b|\b[\w.-]+\.(?:js|jsx|tsx?|rs|py|json|toml|log|md|sql|yaml|env|db|com|cn|net)\b|\[redacted\]|\b(?:sk-|password|api[_ -]?key|bearer|session\.id)|零知识可接手|接口鉴权/i.test(text)
    && !names.some((name) => text.toLocaleLowerCase().includes(name));
  return rules.filter((rule) => rule.enabled)
    .map((rule) => ({
      ...rule,
      title: safe(rule.title) ? rule.title.trim() : "",
      rule: safe(rule.rule) ? rule.rule.trim() : "",
    }))
    .filter((rule) => rule.title || rule.rule)
    .sort((a, b) => Number(b.severity === "must") - Number(a.severity === "must"));
}
