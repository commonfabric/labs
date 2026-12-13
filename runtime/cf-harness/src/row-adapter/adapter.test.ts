import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { FrameWriter } from "@commonfabric/row-client/protocol";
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
    planBytes: Uint8Array,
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
    const planBytes = await Deno.readFile(join(dir, "root.plan"));
    try {
      await run(await listening.promise, serverDid, a, b, planBytes);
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
    await withServer(async (url, server, a, b, planBytes) => {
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
      const alice = await connectRowAdapter(
        url,
        a,
        server,
        policy,
        undefined,
        planBytes,
      );
      try {
        const bob = await connectRowAdapter(
          url,
          b,
          server,
          {
            ceiling: [],
            label: () => ({}),
          },
          undefined,
          planBytes,
        );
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

  it("describes, reads and replays the same model action without plan bytes", async () => {
    await withServer(async (url, server, key) => {
      const client = await connectRowAdapter(url, { key }, server, {
        ceiling: [],
        label: () => ({}),
      });
      try {
        const { tools, views } = client.discover();
        expect(tools.find((t) => t.name === "add")?.toolClass).toBe("write");
        await expect(client.readTool(views[0], {}, { projection: [999] }))
          .rejects.toThrow("projection");
        const before = await client.readTool(views[0]);
        const add = () => client.callTool("add", { "0": 7 }, "response", 0);
        const [first, concurrent] = await Promise.all([add(), add()]);
        expect(first.status).toBe("committed");
        if (first.status !== "committed") throw new Error("Missing commit");
        expect(first.handles).toEqual([first.value]);
        expect(concurrent).toEqual(first);
        const after = await client.readTool(views[0], {}, { projection: [0] });
        expect(after.positions.space > before.positions.space).toBe(true);
        expect(after.value.edits.some((e) => e.kind === "update")).toBe(true);
        expect(await add()).toEqual(first);
        await expect(client.callTool("add", { "0": 8 }, "response", 0)).rejects
          .toThrow("Conflicting");
        expect(await client.readTool(views[0], {}, { projection: [0] }))
          .toEqual(after);
        client.beginTurn();
        const next = await client.readTool(views[0]);
        expect(next.value.edits[0].handle).not.toEqual(
          after.value.edits[0].handle,
        );
        await expect(client.call("add", new Uint8Array())).rejects.toThrow(
          "callTool",
        );
      } finally {
        await client.close();
      }
    });
  });

  it("redelivers a call after reconnecting under the same principal", async () => {
    await withServer(async (url, server, key) => {
      const created = Date.now();
      const apply = async () => {
        const client = await connectRowAdapter(url, { key }, server, {
          ceiling: [],
          label: () => ({}),
        });
        try {
          const outcome = await client.callTool(
            "add",
            { "0": 42 },
            "durable",
            1,
            created,
          );
          expect(outcome.status).toBe("committed");
          const read = await client.readTool(client.discover().views[0]);
          return read.positions;
        } finally {
          await client.close();
        }
      };
      const first = await apply();
      expect(await apply()).toEqual(first);
    });
  });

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
