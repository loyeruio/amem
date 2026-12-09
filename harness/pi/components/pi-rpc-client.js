import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { EventEmitter } from "node:events";
import { fileURLToPath } from "node:url";

export class PiRpcClient extends EventEmitter {
  constructor({ command = process.execPath, args = ["pio.js"], cwd = fileURLToPath(new URL("..", import.meta.url)) } = {}) {
    super();
    this.command = command;
    this.args = args;
    this.cwd = cwd;
    this.pending = new Map();
    this.buffer = "";
    this.process = null;
  }

  async start() {
    if (this.process) return;
    this.process = spawn(this.command, this.args, {
      cwd: this.cwd,
      stdio: ["pipe", "pipe", "pipe"],
      windowsHide: true,
    });
    this.process.stdout.setEncoding("utf8");
    this.process.stdout.on("data", (chunk) => this.#consume(chunk));
    this.process.stderr.on("data", (chunk) => this.emit("stderr", chunk.toString()));
    this.process.on("error", (error) => this.#failAll(error));
    this.process.on("exit", (code) => {
      this.process = null;
      this.#failAll(new Error(`Pi RPC exited with code ${code}`));
      this.emit("exit", code);
    });
  }

  async request(command) {
    await this.start();
    const id = command.id ?? randomUUID();
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.process.stdin.write(`${JSON.stringify({ ...command, id })}\n`, (error) => {
        if (error) {
          this.pending.delete(id);
          reject(error);
        }
      });
    });
  }

  #consume(chunk) {
    this.buffer += chunk;
    const lines = this.buffer.split("\n");
    this.buffer = lines.pop() ?? "";
    for (const line of lines) {
      if (!line.trim()) continue;
      let message;
      try {
        message = JSON.parse(line.endsWith("\r") ? line.slice(0, -1) : line);
      } catch (error) {
        this.emit("protocol_error", error, line);
        continue;
      }
      if (message.type === "response" && message.id && this.pending.has(message.id)) {
        const pending = this.pending.get(message.id);
        this.pending.delete(message.id);
        if (message.success) pending.resolve(message);
        else pending.reject(new Error(message.error ?? `Pi command failed: ${message.command}`));
      } else {
        this.emit("event", message);
      }
    }
  }

  #failAll(error) {
    for (const pending of this.pending.values()) pending.reject(error);
    this.pending.clear();
  }

  async stop() {
    const child = this.process;
    if (!child) return;
    this.process = null;
    child.stdin.end();
    child.kill();
    this.#failAll(new Error("Pi RPC client stopped"));
  }
}
