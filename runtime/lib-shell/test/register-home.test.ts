import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { FakeTime } from "@std/testing/time";

import {
  type Bytes,
  decodeClientMessage,
  decodeControl,
  decodeDescription,
  decodeResolution,
  decodeSpaceMessage,
  encodeControl,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  encodeSpaceMessage,
  FrameWriter,
  type InterfaceExport,
  readSpaceArguments,
  type ResultValue,
  spaceVerbs,
  type StructuralType,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { SigningKey, welcomeStatement } from "../../client/src/identity/mod.ts";
import { writeValue } from "../../client/src/protocol/outcome.ts";
import { decodeSigned } from "../../client/src/trusted/interaction.ts";
import { registerHome, stagedFollowRelease } from "../src/row/connection.ts";
import { DirectoryBusy, spaceDigest } from "../src/row/device-identity.ts";
import { boundWelcomeBytes } from "./device.fixture.ts";

const base = new URL("https://server.invalid/");
const homeRoot = "0a".repeat(32);
const instance = "0b".repeat(32);
const plan = "0c".repeat(32);
const homePlan = "0d".repeat(32);
const follow = "0e".repeat(32);
const release = "0f".repeat(8);
const none = new Uint8Array();

const text = (value: string): ResultValue => ({ kind: "text", value });
const bytes = (hex: string): ResultValue => ({
  kind: "bytes",
  value: Uint8Array.fromHex(hex),
});

/** The row that each view of the space instance holds, by field. */
type Row = Record<number, ResultValue>;

/** Declares a view whose columns have the types of the values in `row`. */
function view(id: number, row: Row): InterfaceExport {
  return {
    kind: "view",
    id,
    name: "view" + id,
    parameters: [],
    effects: [],
    requirements: [],
    work: {
      rowsReturned: true,
      changesSinceRead: true,
      relationsScanned: [],
      referenceHops: 0,
      otherSpaces: 0,
      firstResultRoundTrips: 1,
    },
    rows: {
      kind: "record",
      fields: Object.entries(row).map(([id, value]) => ({
        id: Number(id),
        name: "field" + id,
        optional: false,
        label: "",
        type: { kind: "scalar", name: value.kind } satisfies StructuralType,
      })),
    },
  };
}

/** Encodes a baseline that holds only `row`, under the ID `follow`, or no row. */
function baseline(view: number, row: Row | undefined) {
  const id = Uint8Array.fromHex(follow);
  const w = new FrameWriter("payload");
  w.u32(0);
  w.u32(1);
  w.u32(view);
  w.u32(0);
  w.u32(row ? 2 : 0);
  if (row) {
    w.u8(1);
    w.bytes(id);
    w.u32(0);
    w.u8(2);
    w.bytes(id);
    w.bool(false);
    w.list(Object.entries(row), ([field, value]) => {
      w.u32(Number(field));
      w.bool(true);
      w.u8(0);
      w.bool(true);
      writeValue(w, value);
      w.u32(0);
      w.u32(0);
    });
  }
  return w.finish();
}

/** Encodes a change that holds only the columns in `row`. */
function change(view: number, row: Row | undefined) {
  const w = new FrameWriter("payload");
  w.u32(1);
  w.u8(3);
  // A baseline has the same windows after its empty list of prediction rows.
  w.bytes(baseline(view, row).subarray(4));
  return w.finish();
}

/** What the server says of a request before it answers it. */
type Delay = "busy" | "unavailable" | "refused";

/**
 * Serves one personal space on a socket, through the bytes that a server sends.
 *
 * `delay` is asked about every request, named by its kind and what it asks for,
 * with the number of times that name was requested before. It returns how the
 * server puts the request off, or `undefined` to have it answered.
 */
function personalSpace(
  {
    exists = false,
    applied = false,
    defaults = false,
    createDelayMs = 0,
    delay = () => undefined,
    refuseSession = false,
  }: {
    exists?: boolean;

    /** Setup stopped after applying the first release. */
    applied?: boolean;
    defaults?: boolean;

    /** How long the server takes to answer the first creation. */
    createDelayMs?: number;
    delay?: (request: string, earlier: number) => Delay | undefined;
    refuseSession?: boolean;
  },
) {
  const server = new SigningKey();
  const person = new SigningKey();
  const space = spaceDigest(person.did);
  const start = Date.now();
  const requests: { name: string; at: number }[] = [];
  const events: {
    handler: number;
    id: string;
    args: ReadonlyMap<number, ResultValue>;
  }[] = [];
  let created = exists || applied;
  let installed = exists || applied;
  let rooted = exists;
  let seq = 0n;

  const metadata = { 2: bytes(homeRoot) };
  const catalog = { 1: bytes(homeRoot), 2: bytes(homePlan) };
  const staged: Row = {
    3: { kind: "bool", value: true },
    17: text("staged"),
    22: bytes(release),
  };
  const exports = [view(2, metadata), view(8, catalog), view(17, staged)];

  const socket = Object.assign(new EventTarget(), {
    url: "wss://server.invalid/ws",
    binaryType: "arraybuffer",
    readyState: Number(WebSocket.OPEN),
    onmessage: null as ((event: MessageEvent) => void) | null,
    onclose: null as (() => void) | null,
    send: (sent: Bytes) => receive(sent),
    close() {
      if (socket.readyState === WebSocket.CLOSED) return;
      socket.readyState = WebSocket.CLOSED;
      socket.dispatchEvent(new CloseEvent("close"));
      socket.onclose?.();
    },
  });
  const deliver = (data: Bytes) => {
    const event = new MessageEvent("message", { data: data.slice().buffer });
    socket.dispatchEvent(event);
    socket.onmessage?.(event);
  };

  /** Records the request, and returns how the server puts it off. */
  function heard(name: string) {
    const earlier = requests.filter((r) => r.name === name).length;
    requests.push({ name, at: Date.now() - start });
    return delay(name, earlier);
  }

  function refuse(delay: Delay, requestId: number, subId = 0) {
    deliver(encodeMessage({
      kind: "refusal",
      seq: ++seq,
      subId,
      requestId,
      ...(delay === "refused"
        ? { reason: "refused" }
        : { reason: "busy", retryAfterMs: 250 }),
    }));
  }

  function receive(sent: Bytes) {
    const kind = sent[5];
    if (kind >= 13 && kind <= 19) return welcome(sent);
    if (kind === 20) {
      const request = decodeResolution(sent);
      if (request.kind !== "resolve") throw new Error("Expected a resolution");
      const { requestId, address } = request;
      const reserved = address.endsWith("/~space");
      const put = heard("resolve " + address.slice(address.indexOf("~")));
      if (put === "busy" || put === "refused") return refuse(put, requestId);
      const lineage = reserved ? "11".repeat(32) : homeRoot;
      deliver(encodeResolution({
        kind: "resolved",
        seq: ++seq,
        requestId,
        result: put
          ? { kind: "unavailable", retryAfterMs: 250 }
          : (reserved ? created : rooted)
          ? {
            kind: "found",
            target: { kind: "instance", lineage, plan },
            space,
            entity: instance,
            canonical: address,
          }
          : { kind: "notFound" },
      }));
      return;
    }
    if (kind === 22) {
      const { requestId } = decodeDescription(sent);
      const put = heard("describe");
      if (put) return refuse(put, requestId);
      deliver(encodeDescription({
        kind: "described",
        seq: ++seq,
        requestId,
        lineage: "11".repeat(32),
        planHash: plan,
        exports,
      }));
      return;
    }
    if (kind === 41) {
      const event = decodeSigned(sent);
      if (event.kind !== "event") throw new Error("Expected an event");
      const clientEventId = event.clientEventId.toHex();
      const { handler } = event.target;
      const put = heard("event " + handler);
      const args = readSpaceArguments(event.arguments);
      events.push({ handler, id: clientEventId, args });
      if (!put) {
        if (handler === 27) installed = true;
        if (handler === spaceVerbs.instantiate) rooted = true;
      }
      deliver(encodeMessage({
        kind: "frame",
        seq: ++seq,
        plans: none,
        identifiers: none,
        labels: none,
        deltas: [],
        outcomes: [
          put === "refused"
            ? {
              kind: "refused",
              clientEventId,
              generation: 1n,
              reason: { class: "policy" },
            }
            : put
            ? { kind: "busy", clientEventId, retryAfterMs: 250 }
            : {
              kind: "committed",
              clientEventId,
              generation: 1n,
              positions: { space: 1n, user: 0n },
              result: { kind: "value", value: bytes(follow) },
              minted: [],
            },
        ],
      }));
      return;
    }
    if (kind === 0 || kind === 2 || kind === 9) {
      const request = decodeClientMessage(sent);
      if (request.kind === "unsubscribe") return;
      if (request.kind === "source") {
        const put = heard("source");
        if (put) return refuse(put, request.requestId);
        const lock = {
          lineage: homeRoot,
          exports: { active: { "input:entry#Home.owner": 1 } },
        };
        deliver(encodeMessage({
          kind: "bundle",
          seq: ++seq,
          requestId: request.requestId,
          result: {
            kind: "found",
            planHash: homePlan,
            bundleHash: "12".repeat(32),
            entry: "main.tsx",
            modules: new Map([["main.tsx", Uint8Array.of(1)]]),
            lock: new TextEncoder().encode(JSON.stringify(lock)),
            compilerVersion: "1",
          },
        }));
        return;
      }
      if (request.kind !== "subscribe") throw new Error("Unexpected request");
      const { subId, requestId } = request;
      const put = heard("view " + request.view);
      if (put && put !== "unavailable") return refuse(put, requestId, subId);
      const binding = new FrameWriter("payload");
      binding.u32(subId);
      binding.bytes(Uint8Array.fromHex(instance));
      binding.bytes(Uint8Array.fromHex(plan));
      binding.u32(request.view);
      binding.bool(false);
      const row = request.view === 2
        ? metadata
        : request.view === 8
        ? installed ? catalog : undefined
        : put
        ? { ...staged, 17: text("unavailable") }
        : staged;
      deliver(encodeMessage({
        kind: "first",
        seq: ++seq,
        subId,
        requestId,
        positions: { generation: 1n, space: 1n },
        rows: baseline(request.view, row),
        plans: none,
        identifiers: binding.finish(),
        supportRows: none,
        labels: none,
      }));
      // The space moves, which ends the subscription it has just answered.
      if (put) queueMicrotask(() => refuse("busy", requestId, subId));
      return;
    }
    const request = decodeSpaceMessage(sent);
    if (request.kind !== "create") throw new Error("Expected a creation");
    const put = heard("create");
    if (put && createDelayMs) {
      setTimeout(() => refuse(put, request.requestId), createDelayMs);
      createDelayMs = 0;
      return;
    }
    if (put) return refuse(put, request.requestId);
    created = true;
    deliver(encodeSpaceMessage({
      kind: "created",
      seq: ++seq,
      requestId: request.requestId,
      result: {
        kind: "created",
        space,
        generation: 1n,
        spaceInstance: instance,
      },
    }));
  }

  const nonce = new Uint8Array(16);
  function welcome(sent: Bytes) {
    const open = decodeControl(sent);
    if (open.kind !== "open") throw new Error("Expected an open");
    if (refuseSession) {
      deliver(encodeControl({
        kind: "refused",
        reason: "authentication",
        features: [],
      }));
      return;
    }
    deliver(boundWelcomeBytes(
      {
        kind: "welcome",
        offers: ["base", "d52-compact"],
        principal: person.did,
        expires: 600_000n,
        renewalNonce: nonce,
        retryWindowMs: 1n,
        limits: { message: 65536, window: 1024, eventsPerSecond: 100 },
        token: new Uint8Array(32),
        serverKey: server.publicKey,
        serverSignature: server.signCoseSign1(
          welcomeStatement(open.clientNonce, person.did),
        ),
      },
      server.did,
      nonce,
      open,
    ));
  }

  return {
    requests,
    events,
    socket,
    /** Counts the requests with this name. */
    count: (name: string) => requests.filter((r) => r.name === name).length,
    register: () =>
      registerHome({
        base,
        identity: server.did,
        channels: {
          inUse: false,
          open() {
            // The server speaks first, once the client listens.
            setTimeout(() =>
              deliver(encodeControl({
                kind: "challenge",
                identity: server.did,
                nonce,
                time: 0n,
                offers: ["base", "d52-compact"],
                requires: [],
              }))
            );
            return Promise.resolve({
              socket: socket as unknown as WebSocket,
              homeRoot,
              defaultRoots: defaults
                ? {
                  home: { space: person.did, publisher: server.did },
                  profile: { space: server.did, publisher: server.did },
                }
                : undefined,
            });
          },
          refresh: () => Promise.resolve(),
          disconnect: () => {},
          close: () => {},
        },
      }, person),
  };
}

/** Advances the clock from one wait to the next until `result` is there. */
async function elapse<T>(time: FakeTime, result: Promise<T>): Promise<T> {
  let waiting = true;
  const done = result.finally(() => waiting = false);
  // The caller awaits `done` only after the loop.
  done.catch(() => {});
  while (waiting) {
    if (!await time.nextAsync() && waiting) {
      throw new Error("The client waits for an answer that never comes");
    }
  }
  return done;
}

/** Makes the monotonic clock, which `FakeTime` leaves alone, follow it. */
function followTime() {
  return stub(performance, "now", () => Date.now());
}

describe("registerHome()", () => {
  const install = [
    "resolve ~space",
    "resolve ~root",
    "create",
    "view 2",
    "describe",
    "view 8",
    "event 25",
    "view 17",
    "event 27",
    "source",
    "event " + spaceVerbs.instantiate,
  ];

  for (const reason of ["busy", "unavailable"] as const) {
    it(`waits for a parked Home whose addresses are \`${reason}\``, async () => {
      using time = new FakeTime();
      const home = personalSpace({
        exists: true,
        delay: () => Date.now() - time.start < 11_000 ? reason : undefined,
      });
      await elapse(time, home.register());
      for (const name of ["resolve ~space", "resolve ~root"]) {
        expect(home.count(name)).toBeGreaterThan(2);
      }
      expect(home.requests.at(-1)!.at).toBeGreaterThanOrEqual(11_000);
      // Home exists, so nothing is created or installed.
      expect(new Set(home.requests.map((r) => r.name)).size).toBe(2);
      expect(home.socket.readyState).toBe(WebSocket.CLOSED);
    });
  }

  it("installs Home although each request is `busy` twice", async () => {
    using time = new FakeTime();
    const home = personalSpace({
      delay: (_name, earlier) => earlier < 2 ? "busy" : undefined,
    });
    await elapse(time, home.register());
    for (const name of install) {
      expect([name, home.count(name) > 2]).toEqual([name, true]);
    }
    // Every repeat of an event carries its ID, so it commits once.
    const root = spaceVerbs.instantiate;
    expect(home.events.map((e) => e.handler)).toEqual(
      [25, 25, 25, 27, 27, 27, 25, root, root, root],
    );
    expect(new Set(home.events.map((e) => e.id)).size).toBe(4);
  });

  for (const applied of [false, true]) {
    it(`asks the server to bind the declared Home on ${applied ? "resume" : "install"}`, async () => {
      using time = new FakeTime();
      const home = personalSpace({ applied, defaults: true });
      await elapse(time, home.register());
      expect(home.count("source")).toBe(0);
      expect(home.events.map((e) => e.handler)).toEqual([
        ...(applied ? [] : [25, 27, 25]),
        spaceVerbs.instantiate,
      ]);
      expect(home.events.at(-1)?.args).toEqual(
        new Map<number, ResultValue>([
          [1, bytes(homeRoot)],
          [2, { kind: "record", fields: new Map() }],
          [3, { kind: "bool", value: true }],
          [5, { kind: "enum", value: 0 }],
        ]),
      );
    });
  }

  it("lets the server install later releases after the setup", async () => {
    using time = new FakeTime();
    const home = personalSpace({});
    await elapse(time, home.register());
    const follows = home.events.filter((e) => e.handler === 25);
    const [review, auto] = follows.map((e) => new Map(e.args));
    expect(review.get(4)).toEqual({ kind: "enum", value: 1 });
    expect(auto.get(4)).toEqual({ kind: "enum", value: 0 });
    review.delete(4);
    auto.delete(4);
    expect(auto).toEqual(review);
  });

  it("preserves the follow of an installed Home without a root", async () => {
    using time = new FakeTime();
    const home = personalSpace({ applied: true });
    await elapse(time, home.register());
    expect(home.events.map((e) => e.handler)).toEqual([
      spaceVerbs.instantiate,
    ]);
  });

  it("follows the release again when Home moves meanwhile", async () => {
    using time = new FakeTime();
    const home = personalSpace({
      delay: (name, earlier) =>
        name === "view 17" && !earlier ? "unavailable" : undefined,
    });
    await elapse(time, home.register());
    expect(home.count("view 17")).toBe(2);
    expect(home.count("event 27")).toBe(1);
  });

  for (const reason of ["busy", "unavailable"] as const) {
    it(`throws \`DirectoryBusy\` if Home stays \`${reason}\``, async () => {
      using time = new FakeTime();
      const home = personalSpace({ exists: true, delay: () => reason });
      const failed = await elapse(time, home.register().catch((e) => e));
      expect(failed).toBeInstanceOf(DirectoryBusy);
      const last = home.requests.at(-1)!.at;
      expect(last).toBeGreaterThan(20_000);
      expect(last).toBeLessThanOrEqual(30_000);
      expect(home.socket.readyState).toBe(WebSocket.CLOSED);
    });
  }

  it("throws `DirectoryBusy` if creating Home stays `busy`", async () => {
    using time = new FakeTime();
    using _clock = followTime();
    const home = personalSpace({
      delay: (name) => name === "create" ? "busy" : undefined,
    });
    const failed = await elapse(time, home.register().catch((e) => e));
    expect(failed).toBeInstanceOf(DirectoryBusy);
    const last = home.requests.at(-1)!;
    expect(last.name).toBe("create");
    expect(last.at).toBeGreaterThan(20_000);
    expect(last.at).toBeLessThanOrEqual(30_000);
  });

  it("creates Home when a slow first reply is `busy`", async () => {
    using time = new FakeTime();
    using _clock = followTime();
    const home = personalSpace({
      createDelayMs: 25_000,
      delay: (name, earlier) =>
        name === "create" && earlier < 40 ? "busy" : undefined,
    });
    await elapse(time, home.register());
    // The retries alone take longer than what the first reply left over.
    const creations = home.requests.filter((r) => r.name === "create");
    expect(creations.at(-1)!.at - creations[1].at).toBeGreaterThan(5_000);
  });

  const refusals: [string, string][] = [
    ["resolve ~space", "Request refused"],
    ["view 2", "This page does not exist, or you cannot open it."],
    ["event 25", "Home setup refused 25 refused policy"],
    ["source", "Request refused"],
  ];
  for (const [refused, message] of refusals) {
    it(`fails after one attempt when \`${refused}\` is refused`, async () => {
      using time = new FakeTime();
      const home = personalSpace({
        delay: (name) => name === refused ? "refused" : undefined,
      });
      const failed = await elapse(time, home.register().catch((e) => e));
      expect(failed.message).toBe(message);
      expect(home.count(refused)).toBe(1);
      expect(home.requests.at(-1)!.at).toBe(0);
    });
  }

  it("fails without a request when the server refuses the session", async () => {
    using time = new FakeTime();
    const home = personalSpace({ refuseSession: true });
    await expect(elapse(time, home.register())).rejects.toThrow(
      "authentication",
    );
    expect(home.requests).toEqual([]);
  });
});

describe("stagedFollowRelease()", () => {
  const lineage = "1a".repeat(32);
  const source = "1b".repeat(32);
  const publisher = "1c".repeat(32);
  const follows: Row = {
    3: { kind: "bool", value: true },
    4: bytes(lineage),
    5: bytes(source),
    6: bytes(publisher),
    17: text("unavailable"),
    22: bytes(release),
  };
  const byId = { kind: "id", follow } as const;
  const bySource = { kind: "match", lineage, source, publisher } as const;

  /** Gives the first of `rows` as the baseline and each other as a change. */
  function driver(...rows: (Row | undefined)[]) {
    const read: number[] = [];
    const binding = new FrameWriter("payload");
    binding.u32(1);
    binding.bytes(Uint8Array.fromHex(instance));
    binding.bytes(Uint8Array.fromHex(plan));
    binding.u32(17);
    binding.bool(false);
    const identifiers = binding.finish();
    const positions = { generation: 1n, space: 1n };
    const shared = { plans: none, identifiers, labels: none };
    return {
      read,
      describe: () =>
        Promise.resolve({
          kind: "described" as const,
          seq: 1n,
          requestId: 1,
          lineage,
          planHash: plan,
          exports: [view(17, follows)],
        }),
      async *follow() {
        const [first, ...changes] = rows;
        read.push(0);
        yield await Promise.resolve({
          subId: 1,
          message: {
            kind: "first" as const,
            seq: 2n,
            subId: 1,
            requestId: 1,
            positions,
            rows: baseline(17, first),
            supportRows: none,
            ...shared,
          },
        });
        for (const [i, row] of changes.entries()) {
          read.push(i + 1);
          yield {
            subId: 1,
            message: {
              kind: "frame" as const,
              seq: BigInt(i + 3),
              deltas: [{ subId: 1, positions, delta: change(17, row) }],
              outcomes: [],
              ...shared,
            },
          };
        }
      },
    };
  }

  for (const [name, target] of Object.entries({ byId, bySource })) {
    it(`returns the number once the release is staged, for a follow found ${name === "byId" ? "by its ID" : "by its source"}`, async () => {
      // A change carries only the columns that changed.
      const server = driver(
        follows,
        { 17: text("staged"), 22: bytes(release) },
        { 3: { kind: "bool", value: false } },
      );
      expect(await stagedFollowRelease(server, instance, target))
        .toEqual(bytes(release));
      expect(server.read).toEqual([0, 1]);
    });
  }

  const failures: [string, string, (Row | undefined)[]][] = [
    ["the follow is withdrawn while it waits", "Follow withdrawn", [
      follows,
      { 3: { kind: "bool", value: false } },
    ]],
    ["the release failed", "Release unavailable", [
      { ...follows, 17: text("refused") },
    ]],
    ["there is no such follow", "Missing follow", [undefined]],
    ["the view ends before a release is staged", "Follows unavailable", [
      follows,
    ]],
  ];
  for (const [reason, message, rows] of failures) {
    for (const target of [byId, bySource]) {
      it(`fails when ${reason}, for a follow found by its ${target.kind}`, async () => {
        await expect(stagedFollowRelease(driver(...rows), instance, target))
          .rejects.toThrow(message);
      });
    }
  }

  for (
    const [field, value] of [[4, "lineage"], [5, "source"], [6, "publisher"]]
  ) {
    it(`does not take a follow of another ${value}`, async () => {
      const other = { ...follows, [field]: bytes("1d".repeat(32)) };
      await expect(stagedFollowRelease(driver(other), instance, bySource))
        .rejects.toThrow("Missing follow");
    });
  }
});
