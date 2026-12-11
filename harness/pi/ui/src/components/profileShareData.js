import { cleanText } from "./memoryText.js";

export function exportReviews(reviews, corpus) {
  const safe = publicText(corpus);
  return reviews.flatMap(({ agent, impression, submission }) => {
    const quote = [submission?.comment, impression.card_comment]
      .map(cleanText).find(safe);
    if (!quote) return [];
    const archetype = impression.mbti_archetype;
    const code = archetype?.code;
    return [{
      agent: agent.agent,
      quote,
      role: safe(impression.role_badge) ? impression.role_badge : "",
      submittedAt: quote === cleanText(submission?.comment) ? submission.submitted_at : null,
      generatedAt: impression.generated_at,
      archetype: /^[EI][NS][FT][JP]$/.test(code ?? "") ? {
        code,
        title: safe(archetype.title) ? archetype.title : "",
      } : null,
    }];
  });
}

function publicText(corpus) {
  const names = [...(corpus.top_projects || []).map(({ name }) => name),
    ...(corpus.agents || []).flatMap(({ top_projects }) => top_projects || [])]
    .filter((name) => name?.length > 2).map((name) => name.toLocaleLowerCase());
  return (text) => text && !/[@<>\\\x60]|https?:\/\/|[\w]\/[\w]|\b\d{1,3}(?:\.\d{1,3}){3}\b|\b[\w.-]+\.(?:js|jsx|tsx?|rs|py|json|toml|log|md|sql|yaml|env|db|com|cn|net)\b|\[redacted\]|\b(?:sk-|password|api[_ -]?key|bearer|session\.id)|零知识可接手|接口鉴权/i.test(text)
    && !names.some((name) => text.toLocaleLowerCase().includes(name));
}

export function publicRules(rules, corpus) {
  const safe = publicText(corpus);
  return rules.filter((rule) => rule.enabled)
    .map((rule) => ({
      ...rule,
      title: safe(rule.title) ? rule.title.trim() : "",
      rule: safe(rule.rule) ? rule.rule.trim() : "",
    }))
    .filter((rule) => rule.title || rule.rule)
    .sort((a, b) => Number(b.severity === "must") - Number(a.severity === "must"));
}
