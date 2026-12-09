import { tr } from "./i18n/index.js";
import { PiBrowserRpc } from "./pi-rpc";

function visibleText(message) {
  if (typeof message?.content === "string") return message.content;
  return (message?.content ?? []).filter((part) => part.type === "text").map((part) => part.text).join("\n");
}

export async function runPiTurn(prompt, { signal, onUpdate }) {
  signal.throwIfAborted();
  let resolveTurn;
  let rejectTurn;
  const finished = new Promise((resolve, reject) => {
    resolveTurn = resolve;
    rejectTurn = reject;
  });
  let lastAssistant;
  const rpc = new PiBrowserRpc((event) => {
    if (signal.aborted) return;
    if (event.type === "message_update" && event.assistantMessageEvent?.type === "text_delta") {
      onUpdate(visibleText(event.message));
    }
    if (event.type === "message_end" && event.message?.role === "assistant") lastAssistant = event.message;
    if (event.type === "agent_end") {
      const message = event.messages?.findLast((item) => item.role === "assistant") ?? lastAssistant;
      const text = visibleText(message).trim();
      if (message?.stopReason === "error") rejectTurn(new Error(tr("本机任务未完成，执行环境返回了错误。")));
      else if (!text) rejectTurn(new Error(tr("本机执行结束，但没有返回文字结果。")));
      else resolveTurn(text);
    }
    if (event.type === "process_exit" || event.type === "client_error") {
      rejectTurn(new Error(tr("本机执行连接已断开。")));
    }
  });
  const stop = () => rejectTurn(signal.reason);
  signal.addEventListener("abort", stop, { once: true });
  try {
    const [, text] = await Promise.all([
      rpc.start().then(() => {
        signal.throwIfAborted();
        return rpc.request({ type: "prompt", message: prompt });
      }),
      finished,
    ]);
    return text;
  } finally {
    signal.removeEventListener("abort", stop);
    if (signal.aborted && rpc.sessionId) {
      await Promise.race([
        rpc.send({ type: "abort" }).catch(() => {}),
        new Promise((resolve) => setTimeout(resolve, 800)),
      ]);
    }
    rpc.close();
  }
}
