import { useT } from "../i18n/index.js";
import { Laptop, Sparkles, Network, ListFilter, Search, Layers2, MessageSquare } from "../icons.js";
import "./modelChoices.css";

const examples = [
  [Laptop, "不配置模型", "No model",
    "记得原词就够了", "Search by the words you remember",
    "搜「停用令牌」找原话、看已有 Wiki、手写批注。接入 MCP 的 Agent 也能自己查。Amem 不会自动提炼。",
    "Search for “disable token”, read the original chat or Wiki and add notes. Your MCP agent can look things up too. No automatic summaries."],
  [Sparkles, "只配语言模型", "Language only",
    "把聊过的事整理下来", "Organize the conversation",
    "可以把讨论提炼成「停用后保留历史记录」这样的记忆，整理 Wiki、生成 AI 印象。检索仍以本机索引为主。",
    "Turn a discussion into a note such as “Keep past logs after disabling a token”, build a Wiki or generate a portrait. Search still uses local indexes."],
  [Network, "只配向量模型", "Embeddings only",
    "换个说法也能找", "Match related wording",
    "问「之前的请求还能查吗」，也有机会找到写着「保留调用记录」的记忆。需要先有已建向量索引的记忆，不能代写总结。",
    "“Can I see old requests?” can match “Keep call logs” once saved memories have been indexed. Embeddings do not write summaries."],
  [ListFilter, "只配重排模型", "Reranker only",
    "相关的结果往前排", "Sort by relevance",
    "深搜时，可把讲「调用记录」的候选排在「如何创建令牌」之前。找不到的内容无法靠排序补上。",
    "Deep search can rank a note about call logs ahead of token creation. It can only sort candidates already found."],
  [Search, "只配决策模型", "Decision only",
    "看看证据够不够", "Check the evidence",
    "深搜时，从候选里挑能回答问题的依据。原话只说「不能再调用」时，可能还要看前后文。遇到矛盾会保留原记录。",
    "Deep search selects evidence. “No more calls allowed” leaves the log question open, so nearby turns may help. Conflicting records are kept."],
  [Layers2, "全部配置", "All models",
    "从整理到核对", "From notes to verification",
    "语言模型先整理，向量模型帮你找相似说法，重排和决策按需筛选证据。仍能回看原话，普通搜索不会每次调用全部模型。",
    "Organize notes, match paraphrases, then rank and check evidence as needed. You can still open the source. A normal search does not run every model."],
];

export default function ModelChoices() {
  const zh = useT().language === "zh-CN";
  return <div className="model-choices">
    <div className="model-question">
      <MessageSquare size={18} aria-hidden="true" />
      <span>{zh ? "举个例子" : "Example"}</span>
      <strong>{zh ? "令牌停用了，以前的调用记录还在吗？" : "If I disable a token, can I still see past calls?"}</strong>
    </div>
    <dl>
      {examples.map(([Icon, label, enLabel, title, enTitle, detail, enDetail]) =>
        <div key={enLabel}>
          <dt><Icon size={17} aria-hidden="true" />{zh ? label : enLabel}</dt>
          <dd><strong>{zh ? title : enTitle}</strong><span>{zh ? detail : enDetail}</span></dd>
        </div>)}
    </dl>
    <div className="model-disclosure">{zh
      ? "可自由组合。使用云服务时，服务商会收到任务所需的文本，可能计费。决策模型只接收问题和有限的候选片段，可能包含会话原文。关闭它或调用失败时，原有检索照常工作。"
      : "Mix and match. Hosted services receive task text and may charge for usage. The decision service receives the query and short candidate snippets, which may include chat text. Search still works when it is off or unavailable."}</div>
  </div>;
}
