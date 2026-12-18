import { expect } from "@std/expect";

import { CodexJsonlClient } from "../../src/drivers/codex-jsonl-client.ts";
import { describe, it } from "@commonfabric/test-support/test";

/**
 * A server that sends the notification `event` with a request's params, and
 * then answers the request.
 */
const NOTIFYING_SERVER = String.raw`#!/usr/bin/env python3
import json, sys

for line in sys.stdin:
    message = json.loads(line)
    if "id" not in message:
        continue
    if message.get("method") == "notify":
        print(json.dumps({"method": "event", "params": message["params"]}), flush=True)
    print(json.dumps({"id": message["id"], "result": {}}), flush=True)
`;

/** A started client over the notifying server; `stop()` ends the server. */
async function setup() {
  const directory = await Deno.makeTempDir({
    prefix: "codex-notifying-server-",
  });
  const server = `${directory}/server`;
  await Deno.writeTextFile(server, NOTIFYING_SERVER);
  await Deno.chmod(server, 0o755);
  const client = new CodexJsonlClient([server]);
  await client.start();
  const stop = async () => {
    await client.stop();
    await Deno.remove(directory, { recursive: true });
  };
  return { client, stop };
}

describe("CodexJsonlClient", () => {
  describe("instance members", () => {
    describe("onNotification()", () => {
      it("delivers a notification to a listener registered after one that throws", async () => {
        const f = await setup();
        try {
          const heard: unknown[] = [];
          f.client.onNotification(() => {
            throw new Error("listener failed");
          });
          f.client.onNotification((notification) => {
            heard.push(notification.params);
          });
          await f.client.call("notify", { count: 1 });
          expect(heard).toEqual([{ count: 1 }]);
        } finally {
          await f.stop();
        }
      });

      it("delivers no notification to a listener once the function it returned has been called", async () => {
        const f = await setup();
        try {
          const heard: unknown[] = [];
          const remove = f.client.onNotification((notification) => {
            heard.push(notification.params);
          });
          await f.client.call("notify", { count: 1 });
          remove();
          await f.client.call("notify", { count: 2 });
          expect(heard).toEqual([{ count: 1 }]);
        } finally {
          await f.stop();
        }
      });
    });
  });
});
