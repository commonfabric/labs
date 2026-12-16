import { expect } from "@std/expect";

import {
  CodexJsonlClient,
  type CodexServerRequestHandler,
} from "../../src/drivers/codex-jsonl-client.ts";
import { describe, it } from "@commonfabric/test-support/test";

/**
 * A server that asks its client a question. `ask` sends the request
 * `question` and answers the `ask` with the client's reply to it. `ask-deaf`
 * closes its own input before it sends `question`, and then stays running.
 * `strays` answers with every reply the server received to a request it did
 * not send.
 */
const ASKING_SERVER = String.raw`#!/usr/bin/env python3
import json, os, signal, sys

def send(message):
    print(json.dumps(message), flush=True)

QUESTION = {"jsonrpc": "2.0", "id": "question", "method": "question", "params": {}}
asker = None
strays = []
for line in sys.stdin:
    message = json.loads(line)
    method = message.get("method")
    if method is None:
        if asker is not None and message.get("id") == "question":
            send({"id": asker, "result": message})
            asker = None
        else:
            strays.append(message)
    elif "id" not in message:
        continue
    elif method == "ask":
        asker = message["id"]
        send(QUESTION)
    elif method == "ask-deaf":
        os.close(0)
        send(QUESTION)
        signal.pause()
    elif method == "strays":
        send({"id": message["id"], "result": {"strays": strays}})
    else:
        send({"id": message["id"], "result": {}})
`;

/** A client over the asking server; `stop()` ends the server. */
async function setup(handleServerRequest: CodexServerRequestHandler) {
  const directory = await Deno.makeTempDir({ prefix: "codex-asking-server-" });
  const server = `${directory}/server`;
  await Deno.writeTextFile(server, ASKING_SERVER);
  await Deno.chmod(server, 0o755);
  const client = new CodexJsonlClient([server], undefined, {
    handleServerRequest,
  });
  await client.start();
  const stop = async () => {
    await client.stop();
    await Deno.remove(directory, { recursive: true });
  };
  return { client, stop };
}

describe("CodexJsonlClient", () => {
  describe("instance members", () => {
    describe("start()", () => {
      it("sends a server started after a stop no answer to a request the stopped server made", async () => {
        // A promise resolved with a promise waits for it, hence the wrapper.
        const asked = Promise.withResolvers<{ answered: Promise<void> }>();
        const decided = Promise.withResolvers<unknown>();
        const f = await setup((_method, _params, answered) => {
          asked.resolve({ answered });
          return decided.promise;
        });
        try {
          const ask = f.client.call("ask").catch(() => undefined);
          const { answered } = await asked.promise;
          await f.client.stop();
          await ask;
          await f.client.start();
          decided.resolve({ late: true });
          await answered;
          expect(await f.client.call("strays")).toEqual({ strays: [] });
        } finally {
          await f.stop();
        }
      });
    });

    describe("stop()", () => {
      it("resolves the `answered` promise of a server request whose handler has not settled", async () => {
        const asked = Promise.withResolvers<{ answered: Promise<void> }>();
        const never = Promise.withResolvers<unknown>();
        const f = await setup((_method, _params, answered) => {
          asked.resolve({ answered });
          return never.promise;
        });
        try {
          const ask = f.client.call("ask").catch(() => "rejected");
          const { answered } = await asked.promise;
          await f.client.stop();
          expect(await answered).toBe(undefined);
          expect(await ask).toBe("rejected");
        } finally {
          await f.stop();
        }
      });
    });

    describe("call()", () => {
      it("answers a server request whose handler returns a value JSON cannot carry with a JSON-RPC error", async () => {
        const f = await setup(() => ({ count: 1n }));
        try {
          expect(await f.client.call("ask")).toMatchObject({
            id: "question",
            error: { code: -32603 },
          });
        } finally {
          await f.stop();
        }
      });

      it("rejects a pending request, and each later one, once the answer to a server request cannot be written to a running server", async () => {
        const f = await setup(() => ({}));
        try {
          await expect(f.client.call("ask-deaf")).rejects.toThrow();
          await expect(f.client.call("anything")).rejects.toThrow(
            "Codex App Server is not running",
          );
        } finally {
          await f.stop();
        }
      });
    });
  });
});
