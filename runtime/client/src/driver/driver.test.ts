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
import { RowDisconnected } from "./connection.ts";
import { EngineSession } from "./engine.ts";
import { baselineMode } from "../protocol/binary.ts";
import { decodeOutcomeQuery } from "../protocol/codec.ts";
import { encodePresence } from "../protocol/presence.ts";
import {
  bindSigningSocket,
  holdsWrites,
  WebSocketRowTransport,
} from "../host/transport.ts";
import { parseDid, SigningKey } from "../identity/mod.ts";
import {
  type Bytes,
  decodeClientMessage,
  decodeDescription,
  decodeResolution,
  decodeServerMessage,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  eventProvenance,
  FrameWriter,
} from "../protocol/mod.ts";
import { decodeSigned, spaceDigest, verify } from "../trusted/interaction.ts";
import { DirectoryBusy, RowDriver, RowUnavailable } from "./mod.ts";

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

/** Opens the principal's own space on a device socket. */
function signedDirectory(
  socket: WebSocket,
  key: SigningKey,
  shared = false,
  offers?: readonly string[],
) {
  const binding = { sessionSlot: 0, sessionAnchor: new Uint8Array(32) };
  bindSigningSocket(
    socket,
    {
      kind: "welcome",
      offers,
      principal: key.did,
      expires: 60000n,
      renewalNonce: new Uint8Array(16),
      retryWindowMs: 100n,
      token: new Uint8Array(32),
      limits: { message: 65536, window: 50, eventsPerSecond: 1 },
      serverSignature: new Uint8Array(),
    },
    binding,
    key,
  );
  const engine = shared ? new EngineSession(socket) : undefined;
  const driver = RowDriver.directory(
    socket,
    parseDid(key.did)!.toHex(),
    key,
    engine,
  );
  return { driver, binding, engine };
}

/** Lets a test choose the delivery order across two spaces on one session. */
function directoryPair(shared = false, offers?: readonly string[]) {
  const sent: Bytes[] = [];
  const socket = Object.assign(new EventTarget(), {
    url: "wss://home.test/ws",
    readyState: Number(WebSocket.OPEN),
    send(bytes: Bytes) {
      sent.push(bytes);
    },
    close() {
      if (this.readyState === WebSocket.CLOSED) return;
      this.readyState = WebSocket.CLOSED;
      socket.dispatchEvent(new CloseEvent("close"));
    },
  }) as WebSocket;
  const key = new SigningKey();
  const { driver: home, binding, engine } = signedDirectory(
    socket,
    key,
    shared,
    offers,
  );
  socket.addEventListener("close", (event) => socket.onclose?.(event));
  socket.addEventListener("message", (event) => socket.onmessage?.(event));
  const deliver = (bytes: Bytes) =>
    socket.dispatchEvent(new MessageEvent("message", { data: bytes.buffer }));
  const targetKey = new SigningKey();
  const target = home.forSpace(parseDid(targetKey.did)!.toHex());
  return {
    home,
    target,
    key,
    targetKey,
    binding,
    sent,
    deliver,
    socket,
    engine,
  };
}

describe("EngineSession", () => {
  const empty = new Uint8Array();
  const sub = {
    space: "01".repeat(32),
    instance: "02".repeat(32),
    view: 1,
    includeChanges: false,
    parameters: empty,
    window: { cursor: empty, count: 10 },
  };

  const lineage = "04".repeat(32);
  const plan = "05".repeat(32);
  const description = (owner?: string) =>
    encodeDescription({
      kind: "described",
      requestId: 2,
      seq: 2n,
      lineage,
      planHash: plan,
      exports: [{
        kind: "view",
        name: "[UI]",
        ...(owner &&
          { origin: { instance: owner, lineage, planHash: "06".repeat(32) } }),
        id: sub.view,
        parameters: [],
        effects: [],
        requirements: [],
        rows: { kind: "record", fields: [] },
        work: {
          rowsReturned: true,
          changesSinceRead: false,
          relationsScanned: [],
          referenceHops: 0,
          otherSpaces: 0,
          firstResultRoundTrips: 1,
        },
      }],
    });

  it("releases the pending screen when an export shares the UI number only", async () => {
    const { target, targetKey, engine, sent, deliver } = directoryPair(true);
    const space = parseDid(targetKey.did)!.toHex();
    const address = `cf://home.test/${targetKey.did}/~root/action`;
    engine!.prepareFirstView(address);
    const pending = engine!.firstScreen;
    deliver(encodeResolution({
      kind: "resolved",
      requestId: 1,
      seq: 1n,
      result: {
        kind: "found",
        entity: sub.instance,
        space,
        canonical: address,
        target: { kind: "export", what: "verb", export: sub.view },
      },
    }));
    deliver(description());
    await target.resolve(address);
    await target.describe(sub.instance);
    await expect(pending).rejects.toThrow("No opening view");
    expect(sent).toHaveLength(0);
    await target.close();
  });

  for (const inherited of [false, true]) {
    it(
      inherited
        ? "adopts an inherited opening view only on its declaring instance"
        : "adopts opening replies that arrive before the panel is ready",
      async () => {
        const { target, targetKey, engine, sent, deliver } = directoryPair(
          true,
        );
        const space = parseDid(targetKey.did)!.toHex();
        const address = `cf://home.test/${targetKey.did}/~root`;
        engine!.prepareFirstView(address);
        deliver(encodeResolution({
          kind: "resolved",
          requestId: 1,
          seq: 1n,
          result: {
            kind: "found",
            entity: sub.instance,
            space,
            canonical: address,
            target: { kind: "instance", lineage, plan },
          },
        }));
        const owner = inherited ? "08".repeat(32) : sub.instance;
        deliver(description(inherited ? owner : undefined));
        deliver(encodeMessage({
          kind: "first",
          requestId: 3,
          seq: 3n,
          subId: 65536,
          positions: { space: 1n, generation: 1n },
          rows: empty,
          plans: empty,
          identifiers: empty,
          supportRows: empty,
          labels: empty,
        }));
        expect((await target.resolve(address)).kind).toBe("found");
        expect((await target.describe(sub.instance)).planHash).toBe(plan);
        const ui = {
          ...sub,
          instance: owner,
          space,
          subId: 1,
          window: { cursor: empty, count: 65536 },
        };
        if (inherited) {
          expect(engine!.takeFirst({ ...ui, instance: sub.instance }, () => {}))
            .toBeUndefined();
        }
        expect(engine!.takeFirst({ ...ui, view: 2 }, () => {})).toBeUndefined();
        // The opening view carries its changes, which a page draws at once.
        const first = engine!.takeFirst(
          { ...ui, includeChanges: true },
          () => {},
        )!;
        expect((await first.screen).requestId).toBe(first.view.nextRequest());
        expect(sent).toHaveLength(0);
        expect(engine!.nextRequest()).toBe(4);
        expect(engine!.takeFirst(ui, () => {})).toBeUndefined();
        first.view.close();
        await target.close();
      },
    );
  }

  it("lets a later resolve retry a missing opening address", async () => {
    const { home, engine, sent, deliver } = directoryPair(true);
    const address = "cf://home.test";
    engine!.prepareFirstView(address);
    deliver(encodeResolution({
      kind: "resolved",
      requestId: 1,
      seq: 1n,
      result: { kind: "notFound" },
    }));
    expect((await home.resolve(address)).kind).toBe("notFound");
    expect(engine!.takeFirst({ ...sub, subId: 1 }, () => {})).toBeUndefined();
    const retry = home.resolve(address);
    expect(decodeResolution(sent[0]).requestId).toBe(4);
    deliver(encodeResolution({
      kind: "resolved",
      requestId: 4,
      seq: 2n,
      result: { kind: "notFound" },
    }));
    await retry;
    await home.close();
  });

  it("releases the opening view on a directory refusal", async () => {
    const { home, engine, sent, deliver } = directoryPair(true);
    const address = "cf://home.test";
    engine!.prepareFirstView(address);
    const screen = engine!.firstScreen;
    deliver(encodeMessage({
      kind: "refusal",
      seq: 1n,
      subId: 0,
      requestId: 1,
      reason: "refused",
      code: "not-found",
    }));
    await expect(home.resolve(address)).rejects.toThrow(
      "This page does not exist, or you cannot open it.",
    );
    await expect(screen).rejects.toThrow("No opening view");
    expect(engine!.firstScreen).toBeUndefined();
    expect(sent).toHaveLength(0);
    expect(engine!.nextRequest()).toBe(4);
    await home.close();
  });

  it("tells an instance that cannot run from one that does not exist", async () => {
    const instance = "22".repeat(32);
    for (const code of ["not-found", "unavailable"] as const) {
      const { home, sent, deliver } = directoryPair();
      const description = home.describe(instance);
      const { requestId } = decodeDescription(sent[0]);
      const view = home.read(2, { instance });
      const subscription = decodeClientMessage(sent[1]);
      if (subscription.kind !== "subscribe") throw new Error("Unexpected kind");
      const refusal = { kind: "refusal", reason: "refused", code } as const;
      deliver(encodeMessage({ ...refusal, seq: 1n, subId: 0, requestId }));
      deliver(encodeMessage({
        ...refusal,
        seq: 2n,
        subId: subscription.subId,
        requestId: subscription.requestId,
      }));
      for (const read of [description, view]) {
        const error = await read.catch((error) => error);
        expect(error).toBeInstanceOf(RowUnavailable);
        expect(error.code).toBe(code === "unavailable" ? code : undefined);
        expect(error.message).toBe(
          code === "unavailable"
            ? "This page is unavailable."
            : "This page does not exist, or you cannot open it.",
        );
      }
      await home.close();
    }
  });

  it("leaves the proposal panel's subscription with the directory", async () => {
    const { home, engine } = directoryPair(true);
    const response = {
      kind: "first" as const,
      seq: 1n,
      requestId: 1,
      subId: 0x7fff_fff0,
      positions: { space: 1n, generation: 1n },
      rows: empty,
      supportRows: empty,
      plans: empty,
      identifiers: empty,
      labels: empty,
    };
    expect(engine!.receive(response, encodeMessage(response))).toBe(response);
    await home.close();
  });

  it("shares the space for 256 subscriptions across mounted pages", async () => {
    const { home, engine } = directoryPair(true);
    const a = engine!.mount();
    const b = engine!.mount();
    const parts = Array.from({ length: 254 }, () => a.nextPart());
    expect(new Set(parts).size).toBe(254);
    expect(b.nextPart()).toBeUndefined();
    a.forget(parts[0]!);
    expect(b.nextPart()).toBeGreaterThan(parts.at(-1)!);
    await home.close();
  });

  it("delivers a part and its page together, apart from other mounts", async () => {
    const { home, engine, socket, deliver, sent } = directoryPair(true);
    const page = engine!.mount();
    const other = engine!.mount();
    const part = page.nextPart()!;
    const transport = new WebSocketRowTransport();
    transport.connect(socket, page);
    const received: number[][] = [];
    transport.listen({
      connected() {},
      receive(bytes) {
        const message = decodeServerMessage(bytes);
        if (message.kind === "frame") {
          received.push(message.deltas.map((d) => d.subId));
        }
        if (message.kind === "first") received.push([message.subId]);
      },
      fail(error) {
        throw error;
      },
    });
    const requestId = page.nextRequest();
    transport.send(
      encodeMessage({
        ...sub,
        kind: "subscribe",
        subId: part,
        view: 0,
        page: "private",
        requestId,
        heldPlanHashes: [],
      }),
    );
    expect(decodeClientMessage(sent[0])).toMatchObject({
      page: "private",
      view: 0,
      subId: part,
    });
    const positions = { space: 1n, generation: 1n };
    const dictionaries = { plans: empty, identifiers: empty, labels: empty };
    deliver(
      encodeMessage({
        ...dictionaries,
        kind: "first",
        seq: 1n,
        requestId,
        subId: part,
        positions,
        rows: empty,
        supportRows: empty,
      }),
    );
    deliver(
      encodeMessage({
        ...dictionaries,
        kind: "frame",
        seq: 2n,
        outcomes: [],
        deltas: [page.subId, part, other.subId].map((subId) => ({
          subId,
          positions,
          delta: empty,
        })),
      }),
    );
    expect(received).toEqual([[part], [page.subId, part]]);
    transport.close();
    expect(sent.slice(1).map((bytes) => decodeClientMessage(bytes))).toEqual([
      { kind: "unsubscribe", subId: page.subId },
      { kind: "unsubscribe", subId: part },
    ]);
    await home.close();
  });

  it("keeps the wire sequence and replacement mode across directory reads", async () => {
    const { home, engine, socket, sent, deliver } = directoryPair(true);
    const view = engine!.mount();
    const subId = view.subId;
    const ready = view.open({ ...sub, subId });
    const read = home.resolve("cf://home.test");
    const opening = decodeClientMessage(sent[0]);
    if (opening.kind !== "subscribe") throw new Error("Expected subscribe");
    const { requestId } = decodeResolution(sent[1]);
    expect(requestId).not.toBe(opening.requestId);
    deliver(
      encodeResolution({
        kind: "resolved",
        seq: 1n,
        requestId,
        result: { kind: "notFound" },
      }),
    );
    await read;
    const first = (seq: bigint, requestId: number) =>
      deliver(
        encodeMessage({
          kind: "first",
          seq,
          subId,
          requestId,
          positions: { space: seq, generation: 1n },
          rows: empty,
          plans: empty,
          identifiers: empty,
          supportRows: empty,
          labels: empty,
        }),
      );
    first(2n, opening.requestId);
    await ready;
    first(3n, 3);
    const transport = new WebSocketRowTransport();
    transport.connect(socket, view);
    const received: Bytes[] = [];
    const wire: bigint[] = [];
    transport.listen({
      connected() {},
      receive(bytes) {
        const message = decodeServerMessage(bytes);
        received.push(bytes);
        if ("seq" in message) {
          wire.push(transport.deliverySequence(message.seq));
        }
      },
      fail(error) {
        throw error;
      },
    });
    transport.send(
      encodeMessage({ ...opening, requestId: view.nextRequest() }),
    );
    expect(sent.length).toBe(2);
    expect(wire).toEqual([2n, 3n]);
    expect(received.map((bytes) => decodeServerMessage(bytes))).toMatchObject([{
      seq: 1n,
      kind: "first",
    }, { seq: 2n, kind: "frame" }]);
    expect(baselineMode.get(received[1])).toBe("live");
    expect(home.messages).toHaveLength(1);
    transport.close();
    expect(decodeClientMessage(sent[2])).toMatchObject({
      kind: "unsubscribe",
      subId,
    });
    await home.close();
  });

  it("settles a sent gesture after its worker closes and advances requests on renewal", async () => {
    const { home, engine, deliver } = directoryPair(true);
    const received: string[] = [];
    const view = engine!.mount(
      undefined,
      (outcome) => received.push(outcome.clientEventId),
    );
    const clientEventId = "12".repeat(32);
    view.track(clientEventId);
    view.close();
    deliver(
      encodeMessage({
        kind: "frame",
        seq: 1n,
        plans: empty,
        labels: empty,
        identifiers: empty,
        deltas: [],
        outcomes: [{ kind: "undisclosed", generation: 1n, clientEventId }],
      }),
    );
    expect(received).toEqual([clientEventId]);
    expect(home.messages).toHaveLength(0);
    const next = directoryPair(true);
    engine!.nextRequest();
    const last = engine!.nextRequest();
    next.engine!.continueAfter(engine!);
    expect(next.engine!.mount(view.subId).nextRequest()).toBe(last + 1);
    await next.home.close();
    await home.close();
  });

  it("gives a view on a new lease the outcomes of the events that it sent before", async () => {
    for (const unsettled of [true, false]) {
      const { home, engine, deliver } = directoryPair(true);
      const clientEventId = "12".repeat(32);
      const view = engine!.mount(
        undefined,
        undefined,
        unsettled ? [clientEventId] : [],
      );
      const received: number[] = [];
      view.listen((bytes) => {
        const message = decodeServerMessage(bytes);
        if (message.kind === "frame") received.push(message.outcomes.length);
      });
      deliver(encodeMessage({
        kind: "frame",
        seq: 1n,
        plans: empty,
        labels: empty,
        identifiers: empty,
        deltas: [{
          subId: view.subId,
          positions: { space: 1n, generation: 1n },
          delta: empty,
        }],
        outcomes: [{ kind: "undisclosed", generation: 1n, clientEventId }],
      }));
      expect(received).toEqual([unsettled ? 1 : 0]);
      await home.close();
    }
  });

  it("hands off a retry when its inline view closes before the receipt", async () => {
    const { home, engine, deliver } = directoryPair(true);
    const received: string[] = [];
    const view = engine!.mount(
      undefined,
      (outcome) => received.push(outcome.kind),
    );
    const clientEventId = "12".repeat(32);
    const acknowledged = "13".repeat(32);
    const interrupted = "14".repeat(32);
    const attempts = [clientEventId, acknowledged, interrupted];
    for (const id of attempts) view.track(id);
    const frame = {
      kind: "frame",
      plans: empty,
      labels: empty,
      identifiers: empty,
      deltas: [],
    } as const;
    deliver(encodeMessage({
      ...frame,
      seq: 1n,
      outcomes: attempts.map((clientEventId) => ({
        kind: "busy",
        clientEventId,
        retryAfterMs: 1,
      })),
    }));
    view.acknowledge(acknowledged, "busy");
    expect(view.owns(clientEventId)).toBe(true);
    // A new attempt can start before the worker acknowledges the old one.
    view.track(clientEventId);
    view.acknowledge(clientEventId, "busy");
    view.close();
    // Only the interrupted attempt needs its busy receipt handed off.
    expect(received).toEqual(["busy"]);
    deliver(encodeMessage({
      ...frame,
      seq: 2n,
      outcomes: [{ kind: "undisclosed", generation: 1n, clientEventId }],
    }));
    expect(received).toEqual(["busy", "undisclosed"]);
    expect(home.messages).toHaveLength(0);
    await home.close();
  });

  it("routes an unchanged signed save on a busy retry and a new lease", async () => {
    const first = directoryPair(true);
    const next = directoryPair(true);
    const view = first.engine!.mount();
    const transport = new WebSocketRowTransport();
    const results: string[] = [];
    transport.connect(first.socket, view);
    transport.listen({
      connected() {},
      receive(bytes) {
        const message = decodeServerMessage(bytes);
        if (message.kind === "saved") results.push(message.result.kind);
      },
      fail(error) {
        throw error;
      },
    });
    const requestId = view.nextRequest();
    const space = parseDid(first.key.did)!.toHex();
    const save = encodeMessage({
      kind: "save",
      requestId,
      space,
      clientEventId: "ab".repeat(32),
      createdAtMs: 123n,
      lockMode: "init",
      bundle: {
        entry: "main.tsx",
        modules: new Map([["main.tsx", Uint8Array.of(65)]]),
      },
    });
    const busy = { kind: "busy", retryAfterMs: 1 } as const;
    for (const seq of [1n, 2n]) {
      expect(transport.send(save)).toBe(true);
      first.deliver(
        encodeMessage({ kind: "saved", requestId, seq, result: busy }),
      );
    }
    next.engine!.continueAfter(first.engine!);
    next.engine!.learn(space, first.key.publicKey);
    transport.connect(next.socket, next.engine!.mount(view.subId));
    expect(transport.send(save)).toBe(true);
    next.deliver(encodeMessage({
      kind: "saved",
      requestId,
      seq: 1n,
      result: { kind: "refused" },
    }));
    expect(results).toEqual(["busy", "busy", "refused"]);
    expect(first.home.messages).toHaveLength(0);
    expect(next.home.messages).toHaveLength(0);
    transport.close();
    await first.home.close();
    await next.home.close();
  });

  it("holds an event until it knows the key of the event's space", async () => {
    const { home, engine, sent, deliver, socket, targetKey } = directoryPair(
      true,
    );
    const transport = new WebSocketRowTransport();
    transport.connect(socket, engine!.mount());
    transport.listen({
      connected() {},
      receive() {},
      fail(error) {
        throw error;
      },
    });
    const space = parseDid(targetKey.did)!.toHex();
    const event = home.event(1, empty, undefined, {
      instance: sub.instance,
      planHash: plan,
    });
    expect(transport.send(encodeMessage({ ...event, space }))).toBe(true);
    expect(transport.send(encodeMessage({
      ...event,
      space,
      clientEventId: "ab".repeat(32),
    }))).toBe(true);
    // Only the question for the key has left the page.
    expect([sent.length, holdsWrites(socket)]).toEqual([1, true]);
    deliver(encodeResolution({
      kind: "resolved",
      requestId: decodeResolution(sent[0]).requestId,
      seq: 1n,
      spaceKey: targetKey.publicKey,
      result: { kind: "notFound" },
    }));
    await new Promise((resolve) => setTimeout(resolve));
    expect([sent.length, holdsWrites(socket)]).toEqual([3, false]);
    transport.close();
    await home.close();
  });

  it("names the limit that an opening view reached", async () => {
    const { home, engine, sent, deliver } = directoryPair(true);
    const opening = engine!.mount();
    const ready = opening.open({ ...sub, subId: opening.subId });
    const request = decodeClientMessage(sent[0]);
    if (request.kind !== "subscribe") throw new Error("Expected subscribe");
    deliver(encodeMessage({
      kind: "refusal",
      seq: 1n,
      subId: opening.subId,
      requestId: request.requestId,
      reason: "refused",
      code: "budget",
      bound: { limit: "rows", value: 65_536n },
    }));
    await expect(ready).rejects.toThrow("reached the limit “rows” (65536)");
    await home.close();
  });

  it("hands shared texts to each view that shows one of them", async () => {
    const { target, engine, deliver } = directoryPair(true);
    const views = [0, 1, 2].map(() => {
      const view = engine!.mount();
      const received: Bytes[] = [];
      view.listen((bytes) => received.push(bytes));
      return { view, received };
    });
    const editor = (view: number, mount: number) => ({
      subId: views[view].view.subId,
      view: 1,
      hole: 0,
      at: {
        space: sub.space,
        instance: sub.instance,
        path: [],
        planHash: plan,
        template: 0,
        mount,
      },
    });
    const texts = (seq: bigint) =>
      encodeMessage({
        kind: "editors",
        seq,
        updates: [
          {
            update: { kind: "snapshot", version: 0n, text: "Milk" },
            editors: [editor(0, 1), editor(1, 1)],
          },
          {
            update: { kind: "presence", admitted: true, peers: [] },
            editors: [editor(0, 1), editor(0, 2)],
          },
        ],
      });
    deliver(texts(1n));
    expect(views.map(({ received }) => received))
      .toEqual([[texts(1n)], [texts(1n)], []]);
    // A text for a view that is gone reaches the others.
    views[0].view.close();
    deliver(texts(2n));
    expect(views.map(({ received }) => received.length)).toEqual([1, 2, 0]);
    await target.close();
  });

  it("isolates presence from opening and failed views", async () => {
    const { home, engine, sent, deliver } = directoryPair(true);
    const opening = engine!.mount();
    const ready = opening.open({ ...sub, subId: opening.subId });
    const failed = engine!.mount();
    const sibling = engine!.mount();
    let directory = 0;
    let rendered = 0;
    home.onPresence(() => directory++);
    failed.listen(() => {
      throw new Error("Room unavailable");
    });
    sibling.listen(() => rendered++);
    const presence = encodePresence({
      kind: "presence",
      status: "notRelayed",
      room: {
        space: sub.space,
        ownerKind: "instance",
        owner: sub.instance,
        field: 1,
        channel: "field",
      },
    });
    // More than the startup queue holds must not crowd out a baseline.
    for (let i = 0; i < 257; i++) deliver(presence);
    expect([directory, rendered]).toEqual([257, 257]);
    const request = decodeClientMessage(sent[0]);
    if (request.kind !== "subscribe") throw new Error("Expected subscribe");
    deliver(encodeMessage({
      kind: "first",
      seq: 1n,
      subId: opening.subId,
      requestId: request.requestId,
      positions: { space: 1n, generation: 1n },
      rows: empty,
      plans: empty,
      identifiers: empty,
      supportRows: empty,
      labels: empty,
    }));
    expect((await ready).subId).toBe(opening.subId);
    await home.close();
  });

  it("hands off only receipts that the closing worker has not processed", async () => {
    const { home, engine, deliver } = directoryPair(true);
    const settled: string[] = [];
    const view = engine!.mount(
      undefined,
      (outcome) => settled.push(outcome.clientEventId),
    );
    const ids = ["ab".repeat(32), "cd".repeat(32)];
    for (const id of ids) view.track(id);
    deliver(
      encodeMessage({
        kind: "frame",
        seq: 1n,
        plans: empty,
        labels: empty,
        identifiers: empty,
        deltas: [],
        outcomes: ids.map((clientEventId) => ({
          kind: "undisclosed",
          generation: 1n,
          clientEventId,
        })),
      }),
    );
    view.acknowledge(ids[0], "undisclosed");
    view.close();
    expect(settled).toEqual([ids[1]]);
    await home.close();
  });

  it("throws `RowDisconnected` when the socket closes before the first screen", async () => {
    const { engine, socket } = directoryPair(true);
    const view = engine!.mount();
    const screen = view.open({ ...sub, subId: view.subId });
    socket.close();
    await expect(screen).rejects.toThrow(RowDisconnected);
    expect(() => view.listen(() => {})).toThrow(RowDisconnected);
  });

  it("separates mixed receipts and keeps a sibling active after cancellation", async () => {
    const { home, engine, deliver } = directoryPair(true);
    const one = engine!.mount();
    const two = engine!.mount();
    const canceled = one.open({ ...sub, subId: one.subId });
    one.close();
    await expect(canceled).rejects.toThrow("Engine connection closed");
    const ids = ["aa".repeat(32), "bb".repeat(32)];
    const seen: Bytes[] = [];
    two.listen((bytes) => seen.push(bytes));
    two.track(ids[0]);
    deliver(
      encodeMessage({
        kind: "frame",
        seq: 1n,
        plans: empty,
        labels: empty,
        identifiers: empty,
        deltas: [],
        outcomes: ids.map((clientEventId) => ({
          kind: "undisclosed",
          generation: 1n,
          clientEventId,
        })),
      }),
    );
    expect(decodeServerMessage(seen[0])).toMatchObject({
      outcomes: [{ clientEventId: ids[0] }],
    });
    expect(home.messages).toMatchObject([{
      outcomes: [{ clientEventId: ids[1] }],
    }]);
    expect(two.owns(ids[0])).toBe(false);
    await home.close();
  });
});

describe("RowDriver", () => {
  describe("instance members", () => {
    describe("forSpace()", () => {
      it("routes concurrent resolutions by request ID in one ordered transcript", async () => {
        const { home, target, sent, deliver } = directoryPair();
        const first = home.resolve("cf://home.test");
        const second = target.resolve("cf://target.test");
        const [homeRequest, targetRequest] = sent.map(decodeResolution);
        expect(homeRequest).toMatchObject({ address: "cf://home.test" });
        expect(targetRequest).toMatchObject({
          address: "cf://target.test",
          coordinates: true,
        });
        expect(homeRequest.requestId).not.toBe(targetRequest.requestId);
        const missing = { kind: "notFound" } as const;
        const busy = { kind: "unavailable", retryAfterMs: 10 } as const;
        deliver(encodeResolution({
          kind: "resolved",
          seq: 1n,
          requestId: targetRequest.requestId,
          result: busy,
        }));
        deliver(encodeResolution({
          kind: "resolved",
          seq: 2n,
          requestId: homeRequest.requestId,
          result: missing,
        }));
        expect(await Promise.all([first, second])).toEqual([missing, busy]);
        expect(home.messages).toMatchObject([
          { seq: 1n, result: busy },
          { seq: 2n, result: missing },
        ]);
        expect(target.messages).toEqual(home.messages);
        await home.close();
      });

      it("separates simultaneous follows and ignores unrelated baselines", async () => {
        const { home, target, sent, deliver } = directoryPair();
        const stop = new AbortController();
        const one = home.follow("11".repeat(32), 17, {
          signal: stop.signal,
          wholeList: true,
        });
        const two = target.follow("22".repeat(32), 17);
        const a = one.next();
        const b = two.next();
        const [left, right] = sent.map((bytes) => decodeClientMessage(bytes));
        if (left.kind !== "subscribe" || right.kind !== "subscribe") {
          throw new Error("Expected two subscriptions");
        }
        expect(left.subId).not.toBe(right.subId);
        const empty = new Uint8Array();
        const baseline = (seq: bigint, subId: number, requestId: number) =>
          deliver(encodeMessage({
            kind: "first",
            seq,
            subId,
            requestId,
            positions: { generation: 1n, space: seq },
            rows: empty,
            plans: empty,
            identifiers: empty,
            supportRows: empty,
            labels: empty,
          }));
        baseline(1n, right.subId, right.requestId);
        baseline(2n, left.subId, left.requestId);
        expect((await a).value).toMatchObject({ message: { seq: 2n } });
        expect((await b).value).toMatchObject({ message: { seq: 1n } });
        const next = two.next();
        baseline(3n, 7, 8);
        baseline(4n, right.subId, right.requestId);
        expect((await next).value).toMatchObject({ message: { seq: 4n } });
        const idle = one.next();
        stop.abort();
        expect((await idle).done).toBe(true);
        await two.return();
        expect(sent.slice(2).map((bytes) => decodeClientMessage(bytes)))
          .toMatchObject([
            { kind: "unsubscribe", subId: left.subId },
            { kind: "unsubscribe", subId: right.subId },
          ]);
        await home.close();
      });

      it("signs saves for each space with one principal and event sequence", async () => {
        const { home, target, key, targetKey, binding, sent, deliver } =
          directoryPair();
        expect(() => target.bindSpaceKey(key.publicKey)).toThrow(
          "Wrong space key",
        );
        target.bindSpaceKey(targetKey.publicKey);
        const bundle = {
          entry: "main.tsx",
          modules: new Map([["main.tsx", Uint8Array.of(1)]]),
        };
        const first = target.save(bundle, "init");
        const second = home.save(bundle, "init");
        const saves = sent.map(decodeSigned);
        expect(saves).toMatchObject([
          { kind: "save", eventSeq: 1n },
          { kind: "save", eventSeq: 2n },
        ]);
        expect(saves[0].requestId).not.toBe(saves[1].requestId);
        for (const [index, save] of saves.entries()) {
          const space = index === 0 ? targetKey : key;
          expect(verify(save, binding, key.publicKey, {
            digest: spaceDigest(space.publicKey),
            instance: new Uint8Array(32),
            planHash: new Uint8Array(32),
          })).toBe(true);
          deliver(encodeMessage({
            kind: "saved",
            seq: BigInt(index + 1),
            requestId: save.requestId,
            result: { kind: "refused" },
          }));
        }
        expect(await Promise.all([first, second])).toMatchObject([
          { seq: 1n },
          { seq: 2n },
        ]);
        await target.close();
      });

      for (const offered of [false, true]) {
        const action = offered ? "signs" : "omits";
        it(`${action} the statement when the server ${offered ? "offers" : "lacks"} event provenance`, async () => {
          const { home, sent, deliver } = directoryPair(
            false,
            offered ? [eventProvenance] : [],
          );
          const clientEventId = "ac".repeat(32);
          const empty = new Uint8Array();
          const event = home.event(1, empty, clientEventId, {
            instance: "11".repeat(32),
            planHash: "22".repeat(32),
          });
          const statement = new Uint8Array(25);
          const receipt = home.invoke({ ...event, statement });
          const signed = decodeSigned(sent[0]);
          expect(signed.kind === "event" && signed.statement).toEqual(
            offered ? statement : undefined,
          );
          deliver(encodeMessage({
            kind: "frame",
            seq: 1n,
            plans: empty,
            identifiers: empty,
            labels: empty,
            deltas: [],
            outcomes: [{ kind: "undisclosed", generation: 1n, clientEventId }],
          }));
          await receipt;
          await home.close();
        });
      }

      it("reserves a receipt ID across spaces only until settlement", async () => {
        const { home, target, targetKey, sent, deliver } = directoryPair();
        target.bindSpaceKey(targetKey.publicKey);
        const clientEventId = "aa".repeat(32);
        const empty = new Uint8Array();
        const event = (driver: RowDriver) =>
          driver.event(1, empty, clientEventId, {
            instance: "11".repeat(32),
            planHash: "22".repeat(32),
          });
        const receipt = (seq: bigint) =>
          deliver(encodeMessage({
            kind: "frame",
            seq,
            plans: empty,
            identifiers: empty,
            labels: empty,
            deltas: [],
            outcomes: [{ kind: "undisclosed", generation: seq, clientEventId }],
          }));
        const first = home.invoke(event(home));
        await expect(target.invoke(event(target))).rejects.toThrow(
          "Event ID already in flight",
        );
        await expect(target.save(
          {
            entry: "main.tsx",
            modules: new Map([["main.tsx", Uint8Array.of(1)]]),
          },
          "init",
          undefined,
          { clientEventId },
        )).rejects.toThrow("Event ID already in flight");
        expect(sent.length).toBe(1);
        receipt(1n);
        expect(await first).toMatchObject({ generation: 1n });
        const second = target.invoke(event(target));
        expect(sent.length).toBe(2);
        receipt(2n);
        expect(await second).toMatchObject({ generation: 2n });
        await home.close();
      });

      it("ends pending reads in both spaces when the target closes", async () => {
        const { home, target, key } = directoryPair();
        const space = parseDid(key.did)!.toHex();
        expect(home.forSpace(space)).toBe(home);
        expect(() => home.forSpace("invalid")).toThrow("Invalid space ID");
        await Promise.all([
          expect(home.receive()).rejects.toThrow("Row session closed"),
          expect(target.receive()).rejects.toThrow("Row session closed"),
          target.close(),
        ]);
        expect(() => target.forSpace(space)).toThrow("Row session closed");
      });
    });
  });

  describe("requests that the server puts off or refuses", () => {
    const instance = "11".repeat(32);
    const empty = new Uint8Array();
    const requests: [string, (driver: RowDriver) => Promise<unknown>][] = [
      ["resolve()", (driver) => driver.resolve("cf://home.test")],
      ["describe()", (driver) => driver.describe(instance)],
      ["source()", (driver) => driver.source("22".repeat(32))],
      ["read()", (driver) => driver.read(2, { instance })],
      ["follow()", (driver) => driver.follow(instance, 17).next()],
    ];

    /** Returns the IDs by which the server answers a request. */
    function ids(bytes: Bytes) {
      if (bytes[5] === 20) return { ...decodeResolution(bytes), subId: 0 };
      if (bytes[5] === 22) return { ...decodeDescription(bytes), subId: 0 };
      const request = decodeClientMessage(bytes);
      if (request.kind === "subscribe") return request;
      if (request.kind !== "source") throw new Error("Unexpected request");
      return { ...request, subId: 0 };
    }

    for (const [name, ask] of requests) {
      it(`${name} throws \`DirectoryBusy\` or \`RowUnavailable\``, async () => {
        const { home, sent, deliver } = directoryPair();
        const busy = expect(ask(home)).rejects.toBeInstanceOf(DirectoryBusy);
        deliver(encodeMessage({
          kind: "refusal",
          seq: 1n,
          subId: ids(sent[0]).subId,
          requestId: ids(sent[0]).requestId,
          reason: "busy",
          retryAfterMs: 250,
        }));
        await busy;
        const refused = expect(ask(home)).rejects.toBeInstanceOf(
          RowUnavailable,
        );
        deliver(encodeMessage({
          kind: "refusal",
          seq: 2n,
          subId: ids(sent[1]).subId,
          requestId: ids(sent[1]).requestId,
          reason: "refused",
        }));
        await refused;
        await home.close();
      });
    }

    it("cancels a follow before the baseline without waiting for another message", async () => {
      const { home, sent } = directoryPair();
      const controller = new AbortController();
      const { signal } = controller;
      const opening = home.follow(instance, 17, { signal }).next();
      const { subId } = ids(sent[0]);
      controller.abort();
      expect((await opening).done).toBe(true);
      expect(decodeClientMessage(sent[1])).toMatchObject({
        kind: "unsubscribe",
        subId,
      });
      expect((await home.follow(instance, 17, { signal }).next()).done).toBe(
        true,
      );
      expect(sent.length).toBe(2);
      await home.close();
    });

    it("follow() throws `DirectoryBusy` when an answered view ends", async () => {
      const { home, sent, deliver } = directoryPair();
      const views = home.follow(instance, 17);
      const first = views.next();
      const { subId, requestId } = ids(sent[0]);
      deliver(encodeMessage({
        kind: "first",
        seq: 1n,
        subId,
        requestId,
        positions: { generation: 1n, space: 1n },
        rows: empty,
        plans: empty,
        identifiers: empty,
        supportRows: empty,
        labels: empty,
      }));
      expect((await first).value).toMatchObject({ message: { seq: 1n } });
      const ended = expect(views.next()).rejects.toBeInstanceOf(DirectoryBusy);
      // The refusal of a window request does not end the view.
      const moved = home.window(subId, { count: 2, cursor: empty });
      const window = decodeClientMessage(sent[1]);
      if (window.kind !== "window") throw new Error("Expected a window");
      deliver(encodeMessage({
        kind: "refusal",
        seq: 2n,
        subId,
        requestId: window.requestId,
        reason: "refused",
      }));
      expect((await moved).kind).toBe("refusal");
      deliver(encodeMessage({
        kind: "refusal",
        seq: 3n,
        subId,
        requestId,
        reason: "busy",
        retryAfterMs: 250,
      }));
      await ended;
      await home.close();
    });
  });

  // The package's read-only test task has no loopback or fixture permissions.
  const ignore =
    Deno.permissions.querySync({ name: "net" }).state !== "granted";
  it("asks for an outcome again when the server is busy", {
    ignore,
  }, async () => {
    const lookups: number[] = [];
    const server = Deno.serve(
      { hostname: "127.0.0.1", port: 0, onListen() {} },
      (request) => {
        const { socket, response } = Deno.upgradeWebSocket(request);
        socket.binaryType = "arraybuffer";
        socket.onmessage = ({ data }) => {
          const { requestId } = decodeOutcomeQuery(new Uint8Array(data));
          lookups.push(requestId);
          const refusal = {
            kind: "refusal",
            seq: BigInt(lookups.length),
            subId: 0,
            requestId,
          } as const;
          socket.send(encodeMessage(
            lookups.length === 1
              ? { ...refusal, reason: "busy", retryAfterMs: 1 }
              : { ...refusal, reason: "refused", code: "not-found" },
          ));
        };
        return response;
      },
    );
    const socket = new WebSocket("ws://127.0.0.1:" + server.addr.port);
    socket.binaryType = "arraybuffer";
    await new Promise<void>((resolve) => socket.onopen = () => resolve());
    const { driver } = signedDirectory(socket, new SigningKey());
    try {
      const event = driver.event(5, new Uint8Array(), undefined, {
        instance: "02".repeat(32),
      });
      expect(await driver.queryOutcome(event)).toEqual({
        kind: "rejected",
        reason: { class: "not-found" },
      });
      expect(lookups.length).toBe(2);
      expect(lookups[1]).toBeGreaterThan(lookups[0]);
    } finally {
      await driver.close();
      await server.shutdown();
    }
  });

  it("stops waiting to look up an outcome when the session ends", {
    ignore,
  }, async () => {
    const server = Deno.serve(
      { hostname: "127.0.0.1", port: 0, onListen() {} },
      (request) => {
        const { socket, response } = Deno.upgradeWebSocket(request);
        socket.binaryType = "arraybuffer";
        socket.onmessage = ({ data }) => {
          const { requestId } = decodeOutcomeQuery(new Uint8Array(data));
          socket.send(encodeMessage({
            kind: "refusal",
            seq: 1n,
            subId: 0,
            requestId,
            reason: "busy",
            retryAfterMs: 2 ** 31 - 1,
          }));
          socket.close();
        };
        return response;
      },
    );
    const socket = new WebSocket("ws://127.0.0.1:" + server.addr.port);
    socket.binaryType = "arraybuffer";
    await new Promise<void>((resolve) => socket.onopen = () => resolve());
    const { driver } = signedDirectory(socket, new SigningKey());
    try {
      const event = driver.event(5, new Uint8Array(), undefined, {
        instance: "02".repeat(32),
      });
      await expect(driver.queryOutcome(event)).rejects.toThrow();
    } finally {
      await driver.close();
      await server.shutdown();
    }
  });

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
    const { driver } = signedDirectory(socket, key);
    try {
      await driver.resolve("cf://example.org", { branch });
      const missing = "This page does not exist, or you cannot open it.";
      await expect(driver.describe(instance, { branch })).rejects.toThrow(
        missing,
      );
      await expect(driver.read(4, { instance, branch })).rejects.toThrow(
        missing,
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
        // Every position is the same number, above every real one.
        const told = BigInt(Number.MAX_SAFE_INTEGER);
        expect(result.positions).toEqual({ space: told });
        expect(first.positions.space).toBe(told);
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
        const reserved = await driver.spaceInstance();
        const exports = (await driver.describe(reserved)).exports;
        const history = exports.find((e) => e.kind !== "verb" && e.id === 10);
        if (!history || history.kind === "verb") {
          throw new Error("Expected the history of the space");
        }
        const ticks = await driver.history();
        expect(ticks.length).toBeGreaterThan(0);
        const items = await driver.list(history, { instance: reserved });
        expect(items).toHaveLength(ticks.length);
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
        expect(resumed.positions.space).toBe(told);
        expect(resumed.rows).not.toEqual(first.rows);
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
