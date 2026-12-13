import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { FrameWriter } from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { buildFixture } from "../../../row-client/scripts/native-fixture.ts";
import { SigningKey } from "../../../row-client/src/identity/mod.ts";
import {
  connectRowAdapter,
  enqueueHarnessTask,
  type HarnessTaskSite,
  type RowObservation,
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
    const serverDid = new SigningKey().did;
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
  it("isolates signed sessions and checks views and verb outcomes before disclosure", async () => {
    await withServer(async (url, server, a, b) => {
      let restricted = false;
      const policy: RowObservation = {
        ceiling: [],
        label: (observation) => {
          if (
            observation.kind === "view" && !observation.delivery.rows.length
          ) return undefined;
          return restricted && observation.kind !== "interface"
            ? { confidentiality: ["secret"] }
            : {};
        },
      };
      const alice = await connectRowAdapter(url, a, server, policy);
      try {
        const bob = await connectRowAdapter(url, b, server, {
          ceiling: [],
          label: () => ({}),
        });
        try {
          expect(alice.principal).toBe(a.did);
          expect(bob.principal).toBe(b.did);
          expect(alice.sessionId).not.toBe(bob.sessionId);
          expect(alice.discover().verbs.map((v) => v.name)).toEqual(["add"]);
          const view = alice.discover().views[0];
          const before = await alice.read(view);
          expect(before.label).toEqual({});
          const args = new FrameWriter("payload");
          args.u32(1);
          args.u32(0);
          args.u8(2);
          args.u64(7n);
          const result = await alice.call("add", args.finish());
          expect(result.value.kind).toBe("committed");
          expect(await alice.read(view)).not.toEqual(before);
          expect(() => alice.startTask("add", "harness", new Uint8Array()))
            .toThrow("non-repeatable");
          restricted = true;
          await expect(alice.read(view)).rejects.toThrow(
            "Opaque row observation",
          );
          await expect(alice.call("add", new Uint8Array())).rejects.toThrow(
            "Opaque row observation",
          );
          expect((await bob.read(view)).value).toBeInstanceOf(Uint8Array);
          await expect(bob.call("missing", new Uint8Array())).rejects.toThrow(
            "Unknown row verb",
          );
        } finally {
          await bob.close();
        }
      } finally {
        await alice.close();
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
