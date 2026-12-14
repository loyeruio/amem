import { tr } from "../i18n/index.js";
const scopeLabels = { get G() { return tr("全局"); }, get P() { return tr("项目"); }, get S() { return tr("会话"); }, get E() { return tr("临时"); } };
const domainLabels = { get E() { return tr("环境"); }, get C() { return tr("代码"); }, get P() { return tr("偏好"); }, get B() { return tr("业务"); }, get T() { return tr("通用"); } };
const codePrefix = /^\[([A-Z][A-Z][0-9][A-Z])\]\s*/i;
const fieldSeparator = /\s+\|\s+(?=[CGW]:)/;
const sentenceEnd = /[。！？]|[.!?](?=\s|$)/u;
const receiptPattern = /(?:script (?:completed|running|failed))\s*(?:with cell id[^\n]*|wall time\b)|"chunk_id"\s*:|"exit_code"\s*:/i;
const reminder = /^<system-reminder(?:\s+(?:[^<>"']|"[^"]*"|'[^']*')*)?>[\s\S]*?(?:<\/system-reminder>|$)\s*/u;
const taskNotice = /^<task-notification(?:\s[^>]*)?>[\s\S]*?(?:<\/task-notification>|$)\s*/u;
const attachedContext = /^(?:<(environment_context|app-context|permissions instructions|manually_attached_skills|skills_instructions|in-app-browser-context)\b[^>]*>[\s\S]*?(?:<\/\1>|$)\s*)/u;

// Older WorkBuddy indexes may still contain the protocol envelope. Keep the
// source turn untouched because its original bytes are hashed for annotations.
export function displayUserQuery(agent, text, role = "user") {
  if (role !== "user" || agent?.toLowerCase() !== "workbuddy" || typeof text !== "string") return text;
  const wrapped = text.trim();
  if (!wrapped.startsWith("<user_query>") || !wrapped.endsWith("</user_query>")) return text;
  const body = wrapped.slice("<user_query>".length, -"</user_query>".length);
  if (!body.trim() || /<\/?user_query>/u.test(body)) return text;
  return body;
}

export function cleanText(value) {
  let text = typeof value === "string" ? value.trim() : "";
  let last;
  do {
    last = text;
    text = text.replace(reminder, "").replace(taskNotice, "").replace(attachedContext, "").trim();
  } while (last !== text);
  const generated = text.startsWith("# AGENTS.md instructions") || text.startsWith("# Browser comments:")
    || text.startsWith("[SYSTEM NOTIFICATION - NOT USER INPUT]")
    || (text.startsWith("Use the TaskOutput tool with task_id=") && text.includes("[SYSTEM NOTIFICATION - NOT USER INPUT]"))
    || text === "Interrupted by user";
  return generated ? "" : text;
}

function splitFields(value) {
  if (value[0] !== "{" && value[0] !== "[") return value.split(fieldSeparator);
  let depth = 0;
  let quoted = false;
  for (let index = 0; index < value.length; index += 1) {
    const char = value[index];
    if (quoted && char === "\\") { index += 1; continue; }
    if (char === '"') { quoted = !quoted; continue; }
    if (quoted) continue;
    if (char === "{" || char === "[") depth += 1;
    if ((char === "}" || char === "]") && --depth === 0) {
      const [tail, ...fields] = value.slice(index + 1).split(fieldSeparator);
      return [value.slice(0, index + 1) + tail, ...fields];
    }
  }
  return value.split(fieldSeparator);
}

function readableFact(value) {
  const firstLine = value.split(/\r?\n/u).find((line) => line.trim())?.trim() || "";
  if (/^#\s*Files mentioned by the user:/iu.test(firstLine)) {
    const request = /#\s*My request:\s*(.*)/iu.exec(value)?.[1]?.trim();
    return request ? readableFact(request) : tr("附件相关会话");
  }
  if (/^<manually_attached_skills>/iu.test(firstLine)) {
    const trailing = value.split(/<\/manually_attached_skills>/iu)[1]?.trim();
    return trailing ? readableFact(trailing) : tr("带有技能上下文的会话");
  }
  if (receiptPattern.test(firstLine) && /^(?:\{|script\s)/i.test(firstLine)) return tr("工具执行回执");
  if (/^\*\*[^*]{2,80}\*\*$/u.test(firstLine)) {
    const cleanStep = firstLine.replace(/^\*\*|\*\*$/gu, "").trim();
    return tr("过程记录：{0}", [cleanStep]);
  }
  const normalizedLine = firstLine.replace(/^#+\s+/u, "").replace(/\*\*([^*]+)\*\*/gu, "$1").trim();
  const structured = /^[{[]/u.test(value) ? 0 : firstLine.search(/\s(?=\{\s*"|\[\s*[{"]|```)/u);
  if (structured >= 0) {
    const prefix = firstLine.slice(0, structured).trim().replace(/[:：]\s*$/u, "");
    if (prefix) return prefix.slice(0, 180);
    try {
      const parsed = JSON.parse(value);
      const summary = [parsed.summary, parsed.title, parsed.message, parsed.text, parsed.error?.message]
        .find((item) => typeof item === "string" && !/^\s*[{[]/u.test(item));
      if (summary) return readableFact(summary);
    } catch {
      // Truncated compact records are valid to display.
    }
    return tr("结构化记录");
  }
  const end = normalizedLine.search(sentenceEnd);
  const sentence = end < 0 ? normalizedLine : normalizedLine.slice(0, end + 1);
  return sentence.length > 180 ? `${sentence.slice(0, 179)}…` : sentence;
}

export function describeMemory(value = "") {
  const original = typeof value === "string" ? value : "";
  const prefix = original.trim().match(codePrefix);
  const body = original.trim().replace(codePrefix, "");
  const [fact, ...fields] = splitFields(body.replace(/^F:\s*/u, ""));
  const parts = new Map(fields.map((field) => [field[0], field.slice(2).trim()]));
  const code = prefix?.[1].toUpperCase();
  return {
    fact: fact.trim(),
    title: readableFact(fact) || tr("记忆记录"),
    tags: code ? [scopeLabels[code[0]], domainLabels[code[1]]].filter(Boolean) : [],
    context: parts.get("C"),
    gotcha: parts.get("G"),
    wiki: parts.get("W"),
    original,
  };
}

export function memoryLabel(value) {
  return describeMemory(value).title;
}
