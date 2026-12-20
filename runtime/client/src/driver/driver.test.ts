import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { withServer } from "../../integration/browser.ts";
import {
  createSpace,
  instantiate,
  invalidReview,
} from "../../integration/directory.ts";
import { buildFixture } from "../../scripts/native-fixture.ts";
import { spaceDatabase } from "../../scripts/space-path.ts";
import { bindSigningSocket } from "../host/transport.ts";
import { parseDid, SigningKey } from "../identity/mod.ts";
import {
  decodeClientMessage,
  decodeDescription,
  decodeResolution,
  encodeMessage,
  encodeResolution,
  FrameWriter,
} from "../protocol/mod.ts";
import { decodeSigned } from "../trusted/interaction.ts";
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
  const key = new SigningKey();
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const serverDid = new SigningKey(seed).did;
  const file = join(dir, "deployment.seed");
  await Deno.writeFile(file, seed, { mode: 0o600 });
  const lineage = "01".repeat(32);
  await Deno.writeTextFile(
    join(dir, "creation.json"),
    JSON.stringify({ creators: { [key.did]: 1 } }),
  );
  await Deno.mkdir(join(dir, "public"));
  const config = join(dir, "server.json");
  await Deno.writeTextFile(
    config,
    JSON.stringify({
      listen: "127.0.0.1:0",
      server: serverDid,
      data_dir: dir,
      static_dir: join(dir, "public"),
    }),
  );
  const serve = (visit: (url: string) => Promise<void>) =>
    withServer(
      server,
      ["--compile-mode", "in-process", config],
      (host) => visit("http://" + host),
      { CF_SIGNING_SEED_FILE: file },
    );
  // The hand-authored plan is installed into the stopped space, then
  // instantiated by its owner through the permanent space instance.
  let space = "";
  await serve(async (url) => {
    ({ space } = await createSpace(url, serverDid, key, lineage));
  });
  const written = await new Deno.Command(fixture, {
    cwd: dir,
    args: [spaceDatabase(dir, space)],
  }).output();
  expect(written.success).toBe(true);
  await serve(async (url) => {
    const owner = await RowDriver.connectDirectory(url, key, serverDid, space);
    try {
      await instantiate(owner, lineage);
    } finally {
      await owner.close();
    }
    const drivers: RowDriver[] = [];
    try {
      await run(async () => {
        const driver = await RowDriver.connect(
          url + "/spaces/" + space,
          key,
          serverDid,
        );
        drivers.push(driver);
        return driver;
      });
    } finally {
      await Promise.all(drivers.map((driver) => driver.close()));
    }
  });
}

describe("RowDriver", () => {
  // The package's read-only test task has no loopback or fixture permissions.
  const ignore =
    Deno.permissions.querySync({ name: "net" }).state !== "granted";
  it("routes every branch request without narrowing its unsigned ID", {
    ignore,
  }, async () => {
    const branch = 0xfedc_ba98_7654_3210n;
    const instance = "02".repeat(32);
    const sent: unknown[] = [];
    const server = Deno.serve(
      { hostname: "127.0.0.1", port: 0, onListen() {} },
      (request) => {
        const { socket, response } = Deno.upgradeWebSocket(request);
        socket.binaryType = "arraybuffer";
        socket.onmessage = ({ data }) => {
          const bytes = new Uint8Array(data);
          const m = bytes[5] === 20
            ? decodeResolution(bytes)
            : bytes[5] === 22
            ? decodeDescription(bytes)
            : bytes[5] === 41 || bytes[5] === 42
            ? decodeSigned(bytes)
            : decodeClientMessage(bytes);
          sent.push(m);
          const seq = BigInt(sent.length);
          if (m.kind === "resolve") {
            socket.send(
              encodeResolution({
                kind: "resolved",
                seq,
                requestId: m.requestId,
                result: { kind: "notFound" },
              }),
            );
          } else if (m.kind === "event") {
            socket.send(encodeMessage({
              kind: "frame",
              seq,
              plans: new Uint8Array(),
              identifiers: new Uint8Array(),
              labels: new Uint8Array(),
              deltas: [],
              outcomes: [{
                kind: "rejected",
                clientEventId: typeof m.clientEventId === "string"
                  ? m.clientEventId
                  : m.clientEventId.toHex(),
                reason: { class: "not-found" },
              }],
            }));
          } else if (m.kind === "subscribe" || m.kind === "describe") {
            socket.send(
              encodeMessage({
                kind: "refusal",
                seq,
                subId: m.kind === "subscribe" ? m.subId : 0,
                requestId: m.requestId,
                reason: "refused",
                code: "not-found",
              }),
            );
          } else if (m.kind === "save") {
            socket.send(
              encodeMessage({
                kind: "saved",
                seq,
                requestId: m.requestId,
                result: { kind: "refused" },
              }),
            );
          }
        };
        return response;
      },
    );
    const socket = new WebSocket("ws://127.0.0.1:" + server.addr.port);
    socket.binaryType = "arraybuffer";
    await new Promise<void>((resolve) => socket.onopen = () => resolve());
    const key = new SigningKey();
    bindSigningSocket(
      socket,
      {
        kind: "welcome",
        principal: key.did,
        expires: 60000n,
        renewalNonce: new Uint8Array(16),
        retryWindowMs: 100n,
        token: new Uint8Array(32),
        limits: { message: 65536, window: 50, eventsPerSecond: 1 },
        serverSignature: new Uint8Array(),
      },
      { sessionSlot: 0, sessionAnchor: new Uint8Array(32) },
      key,
    );
    const driver = RowDriver.directory(socket, parseDid(key.did)!.toHex(), key);
    try {
      await driver.resolve("cf://example.org", { branch });
      await expect(driver.describe(instance, { branch })).rejects.toThrow(
        "refused",
      );
      await expect(driver.read(4, { instance, branch })).rejects.toThrow(
        "unavailable",
      );
      await driver.subscribe(1, undefined, { instance, branch, view: 4 });
      const event = driver.event(5, new Uint8Array(), undefined, {
        instance,
        branch,
      });
      expect(event.branch).toBe(branch);
      await expect(driver.queryOutcome(event)).rejects.toThrow("branch event");
      await driver.call(5, new Uint8Array(), {
        instance,
        branch,
        planHash: "03".repeat(32),
      });
      await driver.save(
        {
          entry: "main.tsx",
          modules: new Map([["main.tsx", Uint8Array.of(1)]]),
        },
        "init",
        undefined,
        { branch },
      );
      expect(sent).toMatchObject([
        { kind: "resolve", branch },
        { kind: "describe", instance, branch },
        { kind: "subscribe", once: true, instance, branch, view: 4 },
        { kind: "subscribe", subId: 1, instance, branch, view: 4 },
        {
          kind: "event",
          target: { handler: 5, instance: Uint8Array.fromHex(instance) },
          branch,
        },
        { kind: "save", branch },
      ]);
    } finally {
      await driver.close();
      await server.shutdown();
    }
  });

  it("returns a minted row, resumes delivery, and replays its receipt", {
    ignore,
  }, async () => {
    const dir = await Deno.makeTempDir();
    try {
      await runServer(dir, async (connect) => {
        const driver = await connect();
        expect(driver.root.instanceId).not.toBe(driver.root.planHash);
        const space = "ab".repeat(32);
        const message = "Cannot use root defaults in another space";
        await expect(driver.describe(undefined, { space })).rejects.toThrow(
          message,
        );
        await expect(driver.read(4, { space })).rejects.toThrow(message);
        await expect(driver.subscribe(1, undefined, { space, view: 4 })).rejects
          .toThrow(message);
        await expect(
          driver.subscribe(1, undefined, { space, instance: "02".repeat(32) }),
        ).rejects.toThrow(message);
        const first = await driver.subscribe(1);
        if (first.kind !== "first") throw new Error("Expected a baseline");
        expect(first.seq).toBe(1n);
        expect(
          (await driver.window(1, { cursor: new Uint8Array(), count: 10 }))
            .kind,
        ).toBe("frame");
        expect((await driver.source()).result.kind).toBe("no-source");
        const event = driver.event(0, argumentsForAdd(), "42".repeat(32));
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
          evidence: invalidReview(driver.root, first),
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
        if (resumed.kind !== "first") {
          throw new Error("Expected a replacement baseline");
        }
        expect(resumed.seq).toBe(1n);
        expect(resumed.positions.space).toBe(result.positions.space);
        expect(resumed.rows.length).toBeGreaterThan(0);
        expect(await retry.invoke(event)).toEqual(result);

        const entry = "main.tsx";
        const text =
          `import {pattern, type PatternState, UI} from "@commonfabric/pattern-language";
export const App = pattern((s: PatternState<{title: string}>) => ({[UI]: <div>{s.title}</div>}));`;
        const modules = new Map([[entry, new TextEncoder().encode(text)]]);
        const saved = await retry.save({ entry, modules }, "init", undefined, {
          condition: { kind: "first" },
        });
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
