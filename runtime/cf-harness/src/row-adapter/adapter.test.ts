import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { buildFixture } from "../../../row-client/scripts/native-fixture.ts";
import {
  fullScope,
  issueDelegation,
  SigningKey,
} from "../../../row-client/src/identity/mod.ts";
import {
  connectRowAdapter,
  enqueueHarnessTask,
  type HarnessTaskSite,
} from "./mod.ts";

/** Accepts an early exit when startup already failed. */
function stopServer(child: Deno.ChildProcess) {
  try {
    child.kill("SIGTERM");
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
}

/** Runs the row driver's native fixture on a private loopback port. */
async function withServer(
  run: (
    url: string,
    server: string,
    a: SigningKey,
    b: SigningKey,
  ) => Promise<void>,
) {
  const dir = await Deno.makeTempDir();
  try {
    const source = fromFileUrl(
      new URL("../../../core/server/tests/driver.rs", import.meta.url),
    );
    const { fixture, server } = await buildFixture(dir, source);
    const installed = await new Deno.Command(fixture, { cwd: dir }).output();
    expect(installed.success).toBe(true);
    const a = new SigningKey();
    const b = new SigningKey();
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const serverDid = new SigningKey(seed).did;
    const file = join(dir, "deployment.seed");
    await Deno.writeFile(file, seed, { mode: 0o600 });
    const space = "01".repeat(32);
    await Deno.mkdir(join(dir, "public"));
    const config = join(dir, "server.json");
    await Deno.writeTextFile(
      config,
      JSON.stringify({
        listen: "127.0.0.1:0",
        server: serverDid,
        principals: [a.did, b.did],
        pattern_owners: { [space]: a.did },
        static_dir: join(dir, "public"),
        database: join(dir, "space.sqlite"),
        space,
        plans: [join(dir, "root.plan")],
      }),
    );
    const child = new Deno.Command(server, {
      env: { CF_ROW_SIGNING_SEED_FILE: file },
      args: ["--compile-mode", "in-process", config],
      stderr: "piped",
    }).spawn();
    const listening = Promise.withResolvers<string>();
    let log = "";
    const logs = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
      new WritableStream({
        write(chunk) {
          log += chunk;
          const address =
            /^Compiled-row server listening on (127\.0\.0\.1:\d+)\n/m.exec(log);
          if (address) listening.resolve("http://" + address[1]);
        },
        close() {
          listening.reject(new Error("Server exited before listening\n" + log));
        },
      }),
    );
    try {
      await run(await listening.promise, serverDid, a, b);
    } finally {
      stopServer(child);
      await Promise.all([child.status, logs]);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

describe("Harness row adapter", () => {
  it("never retries an unsupported bound or delegation as an unrestricted session", async () => {
    await withServer(async (url, server, issuer, key) => {
      const link = issueDelegation(issuer, {
        delegate: key.did,
        kind: "acts-for",
        scope: fullScope,
        notBefore: 0n,
        expires: BigInt(Date.now() + 60000),
      });
      for (
        const agent of [{ key, readBound: [] }, {
          key,
          delegationChain: [link],
        }]
      ) {
        await expect(connectRowAdapter(url, agent, server, {
          ceiling: [],
          label: () => ({}),
        })).rejects.toThrow("authentication");
      }
    });
  });

  it("stages an immutable non-repeatable request only through a handler", () => {
    const staged: Parameters<HarnessTaskSite["enqueue"]>[0][] = [];
    const site: HarnessTaskSite = {
      sink: "harness",
      origin: "handler",
      repeatable: false,
      enqueue: (request) => staged.push(request),
    };
    const payload = Uint8Array.of(1, 2);
    enqueueHarnessTask(site, payload, 3);
    payload.fill(0);
    for (const wrong of [{ origin: "derived" }, { repeatable: true }]) {
      expect(() =>
        enqueueHarnessTask(Object.assign({}, site, wrong), payload, 3)
      ).toThrow("Invalid harness task site");
    }
    expect(staged).toEqual([{
      sink: "harness",
      repeatable: false,
      payload: Uint8Array.of(1, 2),
      label: 3,
    }]);
  });
});
