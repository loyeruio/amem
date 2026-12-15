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
  if (role !== "user" || typeof text !== "string") return text;
  const continuation = "Please continue with the conversation based on the summarized context above. Maintain the same level of detail and helpfulness as before the summarization.";
  const start = "<send_user_message_question_reply>";
  const end = "</send_user_message_question_reply>";
  for (let i = 0; i < 8; ++i) {
    const value = text.trim();
    if (value.startsWith(continuation)) {
      text = value.slice(continuation.length).trim();
    } else if (value.startsWith("<user_query>") && value.endsWith("</user_query>")) {
      const body = value.slice("<user_query>".length, -"</user_query>".length);
      if (body.includes("</user_query>") && !body.trim().startsWith("<user_query>")) return text;
      text = body.trim();
    } else if (value.startsWith(start)) {
      if (!value.endsWith(end) || value.length > 131072) return "";
      try {
        return JSON.parse(value.slice(start.length, -end.length))
          .map(item => typeof item?.answer === "string" ? item.answer.trim() : "").filter(Boolean).join("\n");
      } catch { return ""; }
    } else {
      const prefix = value.match(/^<(system-reminder|environment_context|conversation_history_summary|manually_attached_skills)(?:\s[^>]*)?>/u);
      if (!prefix) break;
      const close = "</" + prefix[1] + ">";
      const at = value.indexOf(close);
      if (at < 0) return "";
      text = value.slice(at + close.length).trim();
    }
  }
  return text;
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

// Excerpts may start or end halfway through a Markdown span. Keep code identifiers
// and path separators intact, without invoking a full renderer for every list row.
function previewRows(value) {
  // Some clients fold both Markdown hard breaks and table rows into a single line.
  const text = value.replace(/\|(?:\\n)+\|/g, "|\n|").replace(/(^|[\s|])\\+(?:[ \t]+\\+)*(?=\s|$|\|)/gu, "$1 ")
    .replace(/\\\r?\n/g, "\n");
  if (!text.includes("|") || !/(?:^|\|)\s*:?-{2,}:?\s*\|/mu.test(text)) return text;

  const lines = text.replace(/\|[ \t]+\|/g, "|\n|").split(/\r?\n/);
  const cells = line => line.trim().replace(/^\||\|$/g, "").split(/(?<!\\)\|/).map(s => s.trim().replace(/\\\|/g, "|"));
  const result = [];
  for (let i = 0; i < lines.length; i++) {
    const columns = cells(lines[i]);
    if (columns.length < 2 || !columns.every(cell => /^:?-{2,}:?$/.test(cell))) {
      result.push(lines[i]);
      continue;
    }
    const headers = cells(result.at(-1) ?? "");
    // A one-line excerpt may run directly from prose into the first cell.
    const hasHeader = headers.length === columns.length || headers.length === columns.length + 1;
    if (hasHeader) {
      result.pop();
      if (headers.length > columns.length) result.push(headers.shift());
    }
    const rows = [];
    let tail = "";
    while (i + 1 < lines.length) {
      const row = cells(lines[i + 1]);
      tail = row.length === columns.length + 1 ? row.pop() : "";
      if (row.length !== columns.length) break;
      rows.push(row.map((value, j) => j && hasHeader && headers[j] && value
        ? headers[j] + " " + value : value).filter(Boolean).join(" · "));
      i++;
      if (tail) break;
    }
    if (rows.length) result.push(rows.join(" / "));
    else if (hasHeader) result.push(headers.join(" · "));
    if (tail) result.push(tail);
  }
  return result.join(" ");
}

export function previewText(value) {
  return previewRows(value ?? "")
    .replace(/^\s*\\-[ \t]+/u, "")
    .replace(/\s\\-(?=[ \t])/gu, " ·")
    .replace(/\\([#*`])/g, "$1")
    .replace(/(?:^|\s)#{1,6}(?=\s)/g, " ")
    .replace(/!?\[([^\]\n]+)\]\([^\n)]*\)/g, "$1")
    .replace(/(?:\*\*|`+)/g, "")
    .replace(/(^|\s)(__|\*)([^\n]+?)\2(?=\s|[.,!?，。！？]|$)/g, "$1$3")
    .replace(/\s+/g, " ").trim();
}

export function memoryLabel(value) {
  return describeMemory(value).title;
}
