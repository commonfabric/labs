import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { buildFixture } from "../../scripts/native-fixture.ts";
import { SigningKey } from "../identity/mod.ts";
import { FrameWriter } from "../protocol/mod.ts";
import { RowDriver } from "./mod.ts";

/** Writes the add verb's single integer field in event-record order. */
function argumentsForAdd() {
  const writer = new FrameWriter("payload");
  writer.u32(1);
  writer.u32(0);
  writer.u8(2);
  writer.u64(7n);
  return writer.finish();
}

/** Uses the address chosen by the server when it binds port zero. */
async function runServer(
  dir: string,
  run: (connect: () => Promise<RowDriver>) => Promise<void>,
) {
  const source = fromFileUrl(
    new URL("../../../core/server/tests/driver.rs", import.meta.url),
  );
  const { fixture, server } = await buildFixture(dir, source);
  const written = await new Deno.Command(fixture, { cwd: dir }).output();
  expect(written.success).toBe(true);
  const key = new SigningKey();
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
      principals: [key.did],
      pattern_owners: { [space]: key.did },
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
  const logs = child.stderr.pipeThrough(new TextDecoderStream())
    .pipeTo(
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
  const drivers: RowDriver[] = [];
  try {
    const url = await listening.promise;
    await run(async () => {
      const driver = await RowDriver.connect(url, key, serverDid);
      drivers.push(driver);
      return driver;
    });
  } finally {
    await Promise.all(drivers.map((driver) => driver.close()));
    stopServer(child);
    await Promise.all([child.status, logs]);
  }
}

function stopServer(child: Deno.ChildProcess) {
  try {
    child.kill("SIGTERM");
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
}

describe("RowDriver", () => {
  // The package's read-only test task has no loopback or fixture permissions.
  const ignore =
    Deno.permissions.querySync({ name: "net" }).state !== "granted";
  it("returns a minted row, resumes delivery, and replays its receipt", {
    ignore,
  }, async () => {
    const dir = await Deno.makeTempDir();
    try {
      await runServer(dir, async (connect) => {
        const driver = await connect();
        expect(driver.root.instanceId).not.toBe(driver.root.planHash);
        const first = await driver.subscribe(1);
        if (first.kind !== "first") throw new Error("Expected a baseline");
        expect(first.seq).toBe(1n);
        expect(
          (await driver.window(1, { cursor: new Uint8Array(), count: 10 }))
            .kind,
        ).toBe("frame");
        expect((await driver.source()).result.kind).toBe("no-source");
        const event = driver.event(0, argumentsForAdd(), "42");
        const result = await driver.invoke(event);
        if (result.kind !== "committed") throw new Error(result.kind);
        expect(result.minted.length).toBe(1);
        expect(result.result).toEqual({
          kind: "value",
          value: { kind: "ref", value: result.minted[0].id },
        });
        expect(result.positions.space > first.positions.space).toBe(true);
        const badArgs = driver.event(0, new Uint8Array());
        const badProof = {
          ...driver.event(0, argumentsForAdd()),
          evidence: Uint8Array.of(1),
        };
        const [invalid, denied] = await Promise.all([
          driver.invoke(badArgs),
          driver.invoke(badProof),
        ]);
        expect(invalid.clientEventId).toBe(badArgs.clientEventId);
        expect(denied.clientEventId).toBe(badProof.clientEventId);
        if (invalid.kind !== "rejected") throw new Error(invalid.kind);
        expect(invalid.reason.class).toBe("invalid");
        if (denied.kind !== "refused") throw new Error(denied.kind);
        expect(denied.reason.class).toBe("evidence");
        driver.unsubscribe(1);
        const pending = driver.receive();
        await Promise.all([
          expect(pending).rejects.toThrow("Row session closed"),
          driver.close(),
        ]);

        const retry = await connect();
        expect(retry.root).toEqual(driver.root);
        const resumed = await retry.subscribe(1, first.positions);
        if (resumed.kind !== "frame") {
          throw new Error("Expected a resume delta");
        }
        expect(resumed.seq).toBe(1n);
        expect(resumed.deltas[0].positions.space).toBe(result.positions.space);
        expect(resumed.deltas[0].delta.length).toBeGreaterThan(0);
        expect(await retry.invoke(event)).toEqual(result);

        const entry = "main.tsx";
        const text =
          `import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
export const App = pattern((s: PatternState<{title: string}>) => ({[UI]: <div>{s.title}</div>}));`;
        const modules = new Map([[entry, new TextEncoder().encode(text)]]);
        const saved = await retry.save({ entry, modules }, "init");
        if (saved.result.kind !== "accepted") {
          throw new Error(saved.result.kind);
        }
        const outcome = saved.result.outcome;
        if (outcome.kind !== "committed") throw new Error(outcome.kind);
        if (
          outcome.result.kind !== "value" ||
          outcome.result.value.kind !== "bytes"
        ) {
          throw new Error("Missing installation digest");
        }
        expect(outcome.result.value.value.length).toBe(32);
        expect(outcome.requestId).toBe(saved.requestId);
        expect(retry.messages.map((m) => m.seq)).toEqual(
          retry.messages.map((_, i) => BigInt(i + 1)),
        );
      });
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
