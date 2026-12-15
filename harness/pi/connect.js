import { setTimeout as sleep } from "node:timers/promises";

// Only repeat a connection attempt known to have failed before the POST.
// Never replay a model turn after an ambiguous reset or an HTTP response.
export async function connectModel(fetchRequest, url, init) {
  const replayable = (typeof url === "string" || url instanceof URL)
    && init?.method === "POST" && typeof init.body === "string";
  if (!replayable) return fetchRequest(url, init);
  const { signal } = init;
  for (let attempt = 0; ; attempt++) {
    signal?.throwIfAborted();
    try {
      return await fetchRequest(url, init);
    } catch (error) {
      const cause = error?.cause;
      const beforeSend = cause?.code === "UND_ERR_CONNECT_TIMEOUT"
        || (cause?.code === "EAI_AGAIN" && cause.syscall === "getaddrinfo")
        || (cause?.code === "ECONNRESET" && cause.message ===
          "Client network socket disconnected before secure TLS connection was established");
      if (!beforeSend || signal?.aborted || attempt >= 2) throw error;
      await sleep(300 * (attempt + 1), undefined, { signal });
    }
  }
}
