import { tr } from "./i18n/index.js";
import { openPiProcess, sendPiCommand } from "./api";

export class PiBrowserRpc {
  constructor(onMessage) {
    this.onMessage = onMessage;
    this.pending = new Map();
    this.abortController = new AbortController();
  }

  async start() {
    const { response, sessionId } = await openPiProcess(this.abortController.signal);
    this.sessionId = sessionId;
    this.readTask = this.#read(response.body);
    return this;
  }

  async request(command) {
    if (!this.sessionId) throw new Error(tr("Pi RPC 尚未连接"));
    const id = crypto.randomUUID();
    const result = new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
    });
    try {
      await sendPiCommand(this.sessionId, { ...command, id });
    } catch (error) {
      this.pending.delete(id);
      throw error;
    }
    return result;
  }

  send(command) {
    if (!this.sessionId) throw new Error(tr("Pi RPC 尚未连接"));
    return sendPiCommand(this.sessionId, command);
  }

  close() {
    this.abortController.abort();
    for (const { reject } of this.pending.values()) reject(new Error(tr("Pi RPC 已关闭")));
    this.pending.clear();
  }

  async #read(stream) {
    const reader = stream.getReader();
    const decoder = new TextDecoder();
    let buffer = "";
    try {
      while (true) {
        const { value, done } = await reader.read();
        buffer += decoder.decode(value, { stream: !done });
        let boundary = buffer.indexOf("\n");
        while (boundary >= 0) {
          const line = buffer.slice(0, boundary).trim();
          buffer = buffer.slice(boundary + 1);
          if (line) this.#dispatch(JSON.parse(line));
          boundary = buffer.indexOf("\n");
        }
        if (done) break;
      }
      if (buffer.trim()) this.#dispatch(JSON.parse(buffer));
    } catch (error) {
      if (error.name !== "AbortError") this.onMessage({ type: "client_error", error: error.message });
    } finally {
      for (const { reject } of this.pending.values()) reject(new Error(tr("Pi RPC 输出流已关闭")));
      this.pending.clear();
      this.onMessage({ type: "process_exit" });
    }
  }

  #dispatch(message) {
    this.onMessage(message);
    if (message.type !== "response" || !message.id) return;
    const pending = this.pending.get(message.id);
    if (!pending) return;
    this.pending.delete(message.id);
    if (message.success) pending.resolve(message.data);
    else pending.reject(new Error(message.error || tr("{0} 失败", [message.command])));
  }
}
