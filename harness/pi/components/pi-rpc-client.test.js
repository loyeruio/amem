import assert from "node:assert/strict";
import test from "node:test";
import { PiRpcClient } from "./pi-rpc-client.js";

test("real Pi RPC process responds to get_state", { timeout: 20_000 }, async () => {
  const client = new PiRpcClient();
  try {
    const response = await client.request({ type: "get_state" });
    assert.equal(response.command, "get_state");
    assert.equal(response.success, true);
    assert.ok(response.data);
  } finally {
    await client.stop();
  }
});
