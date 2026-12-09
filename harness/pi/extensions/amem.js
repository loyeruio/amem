import { AmemDaemonClient } from "../components/amem-client.js";
import { MemoryBridge } from "../components/memory-bridge.js";
import { registerWikiCurator } from "../components/wiki-curator.js";

export default function amemExtension(pi) {
  const client = new AmemDaemonClient();
  const memoryBridge = new MemoryBridge(client);
  memoryBridge.register(pi);
  registerWikiCurator(pi, client);
}
