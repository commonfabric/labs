import { boundWelcome, savedDevice } from "./device.fixture.ts";
import {
  EVENT_WINDOW,
  type PendingEvents,
  PendingEventsStore,
} from "../../client/src/host/pending-events.ts";
import { changedReview, type UnseenReview } from "@commonfabric/client";
import {
  filesForView,
  holderLocation,
  mountPattern,
  refusalMessage,
} from "../src/row/mount.ts";
import { binaryRecords } from "@commonfabric/client/host";
import { expect } from "@std/expect";
import { spy, stub } from "@std/testing/mock";
import { FakeTime } from "@std/testing/time";

import { sha256 } from "@commonfabric/content-hash";
import {
  type Bytes,
  type Control,
  coseToBeSigned,
  decodeClientMessage,
  decodeControl,
  decodeSpaceMessage,
  type Described,
  encodeControl,
  encodeMessage,
  type EventMessage,
  type EventOutcome,
  type FirstMessage,
  FrameWriter,
  joseToBeSigned,
  jws,
  readCoseSign1,
} from "@commonfabric/client/protocol";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  assetPath,
  browserSupport,
  buildManifest,
} from "../../client/src/boot/manifest.ts";
import { RowDisconnected } from "../../client/src/driver/connection.ts";
import {
  decodeDelegation,
  decodeRevocation,
  descriptionStatement,
  detachDelegation,
  DeviceKey,
  encodeDelegation,
  fullScope,
  issueDelegation,
  openStatement,
  SigningKey,
  verifyChain,
  verifyCose,
  verifyRevocation,
  verifySignature,
  welcomeStatement,
} from "../../client/src/identity/mod.ts";
import {
  AnotherVersionNeeded,
  browserDeployment,
  claimUpdate,
  connectDevice,
  createRoom,
  deviceChannel,
  DeviceHandshakeInterrupted,
  DeviceIdentity,
  DirectoryBusy,
  drawingFor,
  exchangeGenesis,
  guestChannel,
  hostChannel,
  interfaceView,
  mintPersona,
  mountAddress,
  type RecoveryPeer,
  registerHome,
  RowSession,
  ServerUnavailable,
  signGenesis,
  type UnconfirmedAction,
  whenAvailable,
} from "../src/row/mod.ts";

const origin = new URL("https://server.invalid/");
const encoder = new TextEncoder();

/** Records every byte written, including overwritten entries. */
type Queue = ReturnType<PendingEvents["snapshot"]>;
function disk() {
  const queues = new Map<string, Queue>();
  const data = new Map<string, string>();
  const writes: string[] = [];
  return {
    data,
    writes,
    queues,
    read: (key: string) => queues.get(key),
    write(key: string, records: Queue | undefined) {
      if (records === undefined) queues.delete(key);
      else queues.set(key, records);
    },
    update(key: string, change: (records?: Queue) => Queue | undefined) {
      return this.write(key, change(this.read(key)));
    },
    getItem: (key: string) => data.get(key) ?? null,
    setItem(key: string, value: string) {
      writes.push(key, value);
      data.set(key, value);
    },
    removeItem: (key: string) => data.delete(key),
  };
}

/** Serves a signed two-build description and the newest build's exact assets. */
function deployment(tamper = false) {
  const key = new SigningKey();
  const files = {
    "index.html": encoder.encode("<main></main>"),
    "main.js": encoder.encode("export {}"),
    "map.js": encoder.encode("export const lazy = true"),
    "worker.js": encoder.encode("postMessage(1)"),
    "commonfabric_core_wasm.wasm": Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0),
  };
  const manifest = buildManifest(files);
  const bytes = encoder.encode(JSON.stringify(manifest));
  const path = assetPath("build-manifest.json", sha256(bytes).toHex());
  const body = {
    socket: "/socket",
    requires: ["base"],
    builds: [{ manifest: path }, { manifest: "old" }],
    identity: key.did,
  };
  const signature = key.sign(
    joseToBeSigned(descriptionStatement(origin.host, body)),
  );
  const data = new Map<string, Bytes>([[path, bytes], [
    "/.well-known/cf-server",
    encoder.encode(
      JSON.stringify({ ...body, ...jws(signature, key.publicKey) }),
    ),
  ]]);
  for (const file of manifest.files) data.set(file.path, files[file.name]);
  if (tamper) files["worker.js"][0] ^= 1;
  const request: typeof fetch = (input) => {
    const url = new URL(
      input instanceof Request ? input.url : input.toString(),
    );
    const bytes = data.get(url.pathname);
    return Promise.resolve(new Response(bytes, { status: bytes ? 200 : 404 }));
  };
  return { base: origin, identity: key.did, request, manifest };
}

/** Controls each side of a device handshake while routing is in progress. */
async function handshake(root = new SigningKey(), lifetimeMs = 30_000n) {
  const key = new SigningKey();
  const device = await DeviceIdentity.link(
    disk(),
    () => Promise.resolve(root),
    key.did,
    BigInt(Date.now() + 60_000),
    () => Promise.resolve(),
  );
  const listening = Promise.withResolvers<void>();
  const genesis = Promise.withResolvers<Bytes | undefined>();
  const closed = Promise.withResolvers<void>();
  const renewed = Promise.withResolvers<string | undefined>();
  let signingKey: Bytes | undefined;
  class Handshake extends EventTarget {
    override addEventListener(
      ...args: Parameters<EventTarget["addEventListener"]>
    ) {
      super.addEventListener(...args);
      if (args[0] === "message") listening.resolve();
    }
  }
  const nonce = new Uint8Array(16);
  const now = BigInt(Date.now());
  const socket = Object.assign(new Handshake(), {
    readyState: Number(WebSocket.OPEN),
    close() {
      socket.readyState = WebSocket.CLOSED;
      socket.dispatchEvent(new CloseEvent("close"));
      closed.resolve();
    },
    send(bytes: Bytes) {
      const open = decodeControl(bytes);
      if (open.kind === "renew" && signingKey) {
        const statement = encoder.encode("cf-row/renew-v2\0");
        renewed.resolve(verifyCose(
          signingKey,
          Uint8Array.of(...statement, ...nonce),
          open.signature,
        ));
        return;
      }
      if (open.kind !== "open" || open.clientKind !== "engine") {
        throw new Error("Expected engine proof");
      }
      signingKey = open.signingKey;
      genesis.resolve(open.home);
      deliver(boundWelcome(
        {
          kind: "welcome",
          principal: device.principal,
          expires: now + lifetimeMs,
          renewalNonce: nonce,
          retryWindowMs: 1n,
          limits: { message: 65536, window: 1, eventsPerSecond: 1 },
          token: new Uint8Array(32),
          serverKey: key.publicKey,
          serverSignature: key.signCoseSign1(
            welcomeStatement(open.clientNonce, device.principal),
          ),
        },
        key.did,
        nonce,
        open,
      ));
    },
  });
  function deliver(message: Parameters<typeof encodeControl>[0]) {
    socket.dispatchEvent(
      new MessageEvent("message", { data: encodeControl(message).buffer }),
    );
  }
  return {
    socket,
    listening: listening.promise,
    genesis: genesis.promise,
    closed: closed.promise,
    /** The key that signed the renewal, as an identifier. */
    renewed: renewed.promise,
    device,
    deliver,
    welcome: () =>
      deliver({
        kind: "challenge",
        identity: key.did,
        nonce,
        time: now,
        offers: ["base"],
        requires: [],
      }),
    server: {
      base: origin,
      identity: key.did,
      channels: {
        inUse: false,
        open: () => Promise.resolve({ socket: socket as WebSocket }),
        refresh: () => Promise.resolve(),
        close: () => socket.close(),
      },
    },
  };
}

const updates = [
  { kind: "refused", reason: "update-required", features: ["next"] },
  { kind: "closing", reason: "features" },
] as const;

/** Models a peer that commits before the acknowledgement reaches the client. */
function run(
  storage: ReturnType<typeof disk>,
  tamper = false,
  failConnect = false,
) {
  const server = deployment(tamper);
  const order: string[] = [];
  const sent: Bytes[] = [];
  const receipts = new Map<string, EventOutcome>();
  const commits: string[] = [];
  const prompts: {
    actions: readonly UnconfirmedAction[];
    proceed: () => void;
  }[] = [];
  const snapshots: Queue[][] = [];
  const peer: RecoveryPeer = {
    connect(principal) {
      order.push("connect " + principal);
      if (failConnect) return Promise.reject(new Error("Offline"));
      return Promise.resolve();
    },
    subscribeFresh(space) {
      order.push("fresh " + (space ?? "all"));
      return Promise.resolve();
    },
    discard(space, reason) {
      order.push(reason + " " + space);
    },
    send(bytes) {
      const event = decodeClientMessage(bytes);
      if (event.kind !== "event") throw new Error("Expected event");
      const { clientEventId } = event;
      order.push(clientEventId);
      sent.push(bytes.slice());
      const key = JSON.stringify([
        "actor",
        event.space,
        event.instance,
        event.handler,
        clientEventId,
      ]);
      if (!receipts.has(key)) {
        commits.push(clientEventId);
        receipts.set(key, {
          kind: "committed",
          clientEventId,
          generation: 1n,
          positions: { space: BigInt(commits.length) },
          result: { kind: "withheld" },
          minted: [],
        });
      }
      return true;
    },
    replace(build) {
      expect(build.manifest).toEqual(server.manifest);
      expect(build.file("map.js").ok).toBe(true);
      snapshots.push([...storage.queues.values()]);
    },
    warn(actions, proceed) {
      prompts.push({ actions, proceed });
    },
  };
  const open = () => new RowSession(server, "actor", "tab", peer, storage);
  const events: EventMessage[] = ["e1", "e2", "e3"].map((clientEventId, i) => ({
    kind: "event",
    clientEventId,
    space: "aa",
    instance: "bb",
    handler: i + 1,
    createdAtMs: 100 + i,
    planHash: "10".repeat(32),
    arguments: Uint8Array.of(42, i),
    sessionValues: Uint8Array.of(7),
    dependencies: i === 1 ? ["e1"] : [],
  }));
  const original = open();
  const submit = () =>
    events.forEach((event, i) => original.submit(event, "Action " + i));
  return {
    server,
    open,
    peer,
    original,
    submit,
    events,
    sent,
    commits,
    receipts,
    order,
    prompts,
    snapshots,
  };
}

/** Supplies one subscription with a baseline from the specified store. */
function first(generation: bigint, subId = 1): FirstMessage {
  const empty = new Uint8Array();
  return {
    kind: "first",
    seq: 1n,
    subId,
    requestId: 1,
    positions: { generation, space: 2n },
    rows: Uint8Array.of(77),
    supportRows: empty,
    plans: empty,
    identifiers: empty,
    labels: empty,
  };
}

const unseen = (unseen: UnseenReview["unseen"], value?: string) =>
  ({ class: "evidence", unseen, value }) satisfies UnseenReview;

describe("filesForView()", () => {
  it("reads from each instance with the welcome of the current connection", async () => {
    const base = new URL("https://shell.invalid/page");
    let welcome = {
      token: new Uint8Array([1]),
      offers: undefined as string[] | undefined,
    };
    const current = () => welcome;
    const page = filesForView(base, current, {
      space: "page",
      instance: "one",
    });
    const part = filesForView(base, current, {
      space: "other",
      instance: "two",
    });
    const requests: unknown[] = [];
    using _fetch = stub(globalThis, "fetch", (url, init) => {
      const headers = new Headers(init?.headers);
      requests.push([
        String(url),
        headers.get("Authorization"),
        headers.get("X-CF-Space"),
        JSON.parse(String(init?.body)),
      ]);
      return Promise.resolve(new Response("picture"));
    });
    const location = { view: 3, row: "row", column: 4 };
    const file = { space: "page", hash: "hash", mediaType: "image/png" };
    const { signal } = new AbortController();
    await page!.read({ ...location, file }, signal);
    welcome = { token: new Uint8Array([2]), offers: ["computed-files"] };
    await part!.read({ ...location, file }, signal);
    expect(requests).toEqual([
      ["https://shell.invalid/api/fetch", "Bearer 01", "page", {
        space: "page",
        instance: "one",
        ...location,
      }],
      ["https://shell.invalid/api/fetch", "Bearer 02", "other", {
        space: "other",
        instance: "two",
        ...location,
        file,
      }],
    ]);
  });

  it("offers no file session for a branch or a view without an instance", () => {
    const base = new URL("https://shell.invalid/");
    const current = () => ({ token: new Uint8Array() });
    expect(
      filesForView(base, current, {
        space: "page",
        instance: "one",
        branch: 0n,
      }),
    ).toBeUndefined();
    expect(filesForView(base, current, { space: "page" })).toBeUndefined();
  });
});

describe("Compiled-row shell", () => {
  it("explains a changed page and keeps server guard details private", () => {
    expect(refusalMessage(changedReview)).toBe(
      "The page changed while you pressed. Look again and press once more.",
    );
    expect(refusalMessage(unseen("covered"))).toBe(
      "Nothing happened, because a part of this control is hidden or hard to read. Your press would confirm it.",
    );
    expect(refusalMessage(unseen("covered", " 20 euros\n to Ana "))).toBe(
      "Nothing happened, because “20 euros to Ana” is hidden or hard to read. Your press would confirm it.",
    );
    expect(refusalMessage(unseen("away", "a".repeat(80)))).toBe(
      `Nothing happened, because “${
        "a".repeat(59)
      }…” was out of view. Look at it and press once more.`,
    );
    expect(refusalMessage({ class: "evidence" })).toBe(
      "The page changed before this action arrived. Check the page and try again.",
    );
    expect(refusalMessage({ class: "guard", detail: "private" })).toBe(
      "Something changed at the same time. Look again and try once more.",
    );
    expect(refusalMessage({ class: "handler", detail: "Choose a room" })).toBe(
      "The pattern says: Choose a room",
    );
    expect(refusalMessage({ class: "handler" })).toBe(
      "The pattern refused this action.",
    );
    expect(refusalMessage({ class: "policy" })).toBe(
      "This action is not allowed by the space’s policy.",
    );
  });

  it("keeps the details of earlier or invalid actions out of the notice", () => {
    expect(refusalMessage({ class: "dependency", detail: "private" })).toBe(
      "An earlier action did not succeed, so this one was not done.",
    );
    expect(refusalMessage({ class: "invalid", detail: 123 })).toBe(
      "This action does not accept what the page sent.",
    );
  });

  it("suggests no retry after a refusal with an unknown reason (CONN-28)", () => {
    expect(refusalMessage({ class: "unknown" })).toBe(
      "The server refused this action for a reason that this version of the page does not know.",
    );
  });

  it("suggests a retry for a late action or a temporary outage", () => {
    expect(refusalMessage({ class: "expired", detail: 123n })).toBe(
      "This action arrived too late. Try it again.",
    );
    expect(refusalMessage({ class: "unavailable" })).toBe(
      "Something that this action needs cannot be reached now. Try it again later.",
    );
    expect(refusalMessage({ class: "not-found" })).toBe(
      "What this action needs does not exist, or you cannot open it.",
    );
  });

  it("names a server limit only when the reason supplies one", () => {
    expect(refusalMessage({ class: "budget" })).toBe(
      "This action reached a limit of the server.",
    );
    expect(refusalMessage({
      class: "budget",
      detail: { limit: "rows", value: 65_536n },
    })).toBe("This action reached the limit “rows” (65536).");
  });

  it("says who may act, and tells a missing sign-in from a missing right", () => {
    expect(refusalMessage({ class: "role", case: "owner" })).toBe(
      "Only an owner of this space can do this.",
    );
    expect(refusalMessage({ class: "role", case: "writer" })).toBe(
      "Only people who can edit this space can do this.",
    );
    expect(refusalMessage({ class: "session", case: "ended" })).toBe(
      "You were signed out. Sign in to continue.",
    );
    expect(refusalMessage({ class: "session", case: "scope" })).toBe(
      "The access that this session was given does not cover this action.",
    );
    expect(refusalMessage({ class: "unsupported", case: "branch" })).toBe(
      "This action is not supported yet.",
    );
    // A later server can state something that this page does not know.
    expect(refusalMessage({ class: "role" })).toBe(
      "Your role in this space does not allow this.",
    );
    expect(refusalMessage({ class: "session" })).toBe(
      "This session cannot do this.",
    );
  });

  it("selects each presentation independently of data exports and declaration order", () => {
    const page = {
      kind: "found",
      target: { kind: "instance", lineage: "line", plan: "hash" },
      space: "space",
      entity: "page",
      canonical: "page",
    } as const;
    const view = {
      kind: "view",
      name: "[UI.terminal]",
      id: 2,
      parameters: [],
      effects: [],
      requirements: [],
      work: {
        rowsReturned: true,
        changesSinceRead: false,
        relationsScanned: [],
        referenceHops: 0,
        otherSpaces: 0,
        firstResultRoundTrips: 1,
      },
      rows: { kind: "record", fields: [] },
    } as const;
    const api: Described = {
      kind: "described",
      requestId: 1,
      seq: 1n,
      lineage: "line",
      planHash: "hash",
      exports: [
        view,
        { ...view, id: 3, name: "[UI.swiftUI]" },
        { ...view, id: 4, name: "terminal", kind: "output" },
        { ...view, id: 5, name: "[UI]", kind: "query" },
      ],
    };
    expect(interfaceView(page, api)?.view).toBe(5);
    // The page draws the server's changes before its worker is ready.
    const drawn = interfaceView(page, api)!;
    expect(drawn.includeChanges).toBe(true);
    expect(drawingFor(drawn, ["first-view", "first-drawing"])).toEqual(drawn);
    const plain = { ...drawn, includeChanges: false };
    expect(drawingFor(drawn, ["first-view"])).toEqual(plain);
    expect(drawingFor(drawn)).toEqual(plain);
    expect(drawingFor(plain, ["first-drawing"])).toEqual(plain);
    const wrapped: Described = {
      ...api,
      delegated: true,
      exports: [view, {
        ...view,
        name: "[UI]",
        kind: "query",
        origin: { instance: "provider", lineage: "line", planHash: "owner" },
      }],
    };
    expect(interfaceView(page, wrapped)?.instance).toBe("provider");
    expect(interfaceView(page, wrapped, "terminal")?.instance).toBe("page");
    expect(interfaceView(page, api, "web")?.view).toBe(5);
    const web = { ...view, id: 6, name: "[UI.web]" };
    const both = { ...api, exports: [...api.exports, web] };
    const projected = {
      ...wrapped,
      exports: [...wrapped.exports, {
        ...web,
        origin: { instance: "provider", lineage: "line", planHash: "owner" },
      }],
    };
    expect(interfaceView(page, projected)?.view).toBe(6);
    expect(interfaceView(page, projected)?.instance).toBe("provider");
    expect(interfaceView({
      ...page,
      target: { kind: "export", export: 6, what: "view" },
    }, projected)).toBeUndefined();
    expect(interfaceView(page, both)?.view).toBe(6);
    expect(interfaceView(page, both, "web")?.view).toBe(6);
    expect(interfaceView(page, { ...api, exports: [web] })?.view).toBe(6);
    expect(
      interfaceView({
        ...page,
        target: { kind: "row", instance: "page" },
      }, both)?.view,
    ).toBe(6);
    expect(
      interfaceView({
        ...page,
        target: { kind: "export", export: 5, what: "query" },
      }, both)?.view,
    ).toBe(5);
    expect(interfaceView(page, api, "terminal")?.view).toBe(2);
    expect(interfaceView(page, api, "swiftUI")?.view).toBe(3);
    expect(interfaceView(page, api, "unknown")).toBeUndefined();
    expect(interfaceView(page, { ...api, exports: [view] })).toBeUndefined();
    expect(
      interfaceView({
        ...page,
        target: { kind: "export", export: 2, what: "view" },
      }, api)?.view,
    ).toBe(2);
  });

  for (const admitted of [false, true]) {
    it(
      "settles a live event without resending after " +
        (admitted ? "admission" : "a found receipt"),
      async () => {
        const { original, peer, events, sent } = run(disk());
        let lookups = 0;
        peer.queryOutcome = ({ clientEventId }) => {
          lookups++;
          return Promise.resolve(
            admitted && lookups === 1 ? { kind: "admitted" as const } : {
              kind: "found" as const,
              outcome: {
                kind: "undisclosed" as const,
                generation: 1n,
                clientEventId,
              },
            },
          );
        };
        try {
          await original.boot();
          const receipt = original.invoke(events[0], "Add");
          await original.boot();
          let woke = false;
          expect(original.hasPendingReplay(() => woke = true)).toBe(admitted);
          expect(await receipt).toMatchObject({
            kind: "undisclosed",
            clientEventId: "e1",
          });
          expect(woke).toBe(admitted);
          expect(lookups).toBe(admitted ? 2 : 1);
          expect(original.pending).toEqual([]);
          expect(sent).toHaveLength(1);
        } finally {
          original.close();
        }
      },
    );
  }

  for (const found of [true, false]) {
    it(
      "keeps the projected action caller through disconnect and " +
        (found ? "receipt lookup" : "replay"),
      async () => {
        const { original, peer, events } = run(disk());
        const event = events[0];
        const committed = {
          kind: "committed",
          clientEventId: event.clientEventId,
          generation: 1n,
          positions: { space: 7n },
          result: { kind: "withheld" },
          minted: [],
        } as const;
        const attempt = Promise.withResolvers<EventOutcome>();
        const sends: string[] = [];
        peer.send = (bytes) => {
          const message = decodeClientMessage(bytes);
          if (message.kind !== "event") throw new Error("Expected event");
          sends.push(message.clientEventId);
          return sends.length === 1
            ? attempt.promise
            : Promise.resolve(committed);
        };
        peer.queryOutcome = () =>
          Promise.resolve(
            found
              ? { kind: "found", outcome: committed }
              : { kind: "not-recorded", trimmedBeforeMs: 0n, generation: 1n },
          );
        try {
          await original.boot();
          const receipt = original.invoke(event, "Edit");
          attempt.reject(new RowDisconnected("Row session closed"));
          await attempt.promise.catch(() => {});
          await original.boot();
          expect(await receipt).toEqual(committed);
          expect(sends).toEqual(found ? ["e1"] : ["e1", "e1"]);
          expect(original.pending).toEqual([]);
        } finally {
          original.close();
        }
      },
    );
  }

  it("shares a discovery retry and retires the unproved device session on close", async () => {
    const original = deployment();
    const request = globalThis.fetch;
    const transport = globalThis.WebSocket;
    const endpoints: string[] = [];
    try {
      globalThis.WebSocket = new Proxy(transport, {
        construct(_target, [url]) {
          endpoints.push(url);
          return Object.assign(new EventTarget(), {
            url,
            close() {},
          });
        },
      });
      globalThis.fetch = original.request;
      const server = await browserDeployment(origin);
      const channels = server.channels!;
      expect(channels.inUse).toBe(false);
      const { socket: old } = await deviceChannel(server);
      expect(channels.inUse).toBe(true);
      let attempts = 0;
      globalThis.fetch = (input) =>
        ++attempts === 1
          ? Promise.reject(new TypeError("Offline"))
          : original.request(input);
      const refresh = channels.refresh();
      expect(channels.refresh()).toBe(refresh);
      expect(old.readyState).toBe(WebSocket.CLOSED);
      expect(channels.inUse).toBe(false);
      const { socket: replacement } = await deviceChannel(server);
      expect(attempts).toBe(2);
      expect(endpoints).toEqual([
        "wss://server.invalid/socket",
        "wss://server.invalid/socket",
      ]);
      expect(replacement.readyState).toBe(WebSocket.CONNECTING);
      channels.close();
      expect(replacement.readyState).toBe(WebSocket.CLOSED);
      await expect(deviceChannel(server)).rejects.toThrow("Deployment closed");
    } finally {
      globalThis.fetch = request;
      globalThis.WebSocket = transport;
    }
  });

  it("signs and installs the personal lineage from the opened channel", async () => {
    const root = new SigningKey();
    const { server, socket, listening, genesis, welcome } = await handshake(
      root,
    );
    const homeRoot = "ab".repeat(32);
    const profileRoot = "cd".repeat(32);
    const channel = { socket: socket as WebSocket, homeRoot, profileRoot };
    const refreshing = Promise.withResolvers<typeof channel>();
    const deployment = {
      ...server,
      channels: { ...server.channels, open: () => refreshing.promise },
    };
    const linked = DeviceIdentity.link(
      disk(),
      () => Promise.resolve(root),
      server.identity,
      BigInt(Date.now() + 60_000),
      () => Promise.resolve(),
      undefined,
      {
        async open(device) {
          const conn = await connectDevice(
            deployment,
            device,
            root.did,
            () => Promise.resolve(),
          );
          expect([conn.homeRoot, conn.profileRoot]).toEqual([
            homeRoot,
            profileRoot,
          ]);
        },
      },
    );
    try {
      refreshing.resolve(channel);
      await listening;
      channel.homeRoot = "ef".repeat(32);
      channel.profileRoot = "12".repeat(32);
      welcome();
      await linked;
      const create = decodeSpaceMessage((await genesis)!);
      if (create.kind !== "create") throw new Error("Missing genesis");
      expect(create.genesis.root).toBe(homeRoot);
    } finally {
      socket.close();
    }
  });

  it("rejects a lost device handshake before a driver is ready", async () => {
    const { server, device, socket, listening } = await handshake();
    const pending = connectDevice(
      server,
      device,
      device.principal,
      () => Promise.resolve(),
    );
    await listening;
    socket.close();
    await expect(pending).rejects.toThrow(DeviceHandshakeInterrupted);
  });

  it("sends no proof on a socket that closed while the device signed it", async () => {
    const { server, device, socket, listening, welcome } = await handshake();
    using opened = spy(device, "open");
    using sent = spy(socket, "send");
    const pending = connectDevice(
      server,
      device,
      device.principal,
      () => Promise.resolve(),
    );
    await listening;
    welcome();
    socket.close();

    await expect(pending).rejects.toThrow(DeviceHandshakeInterrupted);
    await opened.calls[0].returned;
    expect(sent.calls).toHaveLength(0);
  });

  it("renews a device session with the device's key halfway to its end", async () => {
    const { server, device, socket, listening, renewed, welcome } =
      await handshake();
    using time = new FakeTime();
    const opening = connectDevice(
      server,
      device,
      device.principal,
      () => Promise.resolve(),
    );
    await listening;
    welcome();
    await opening;

    time.tick(15_000);

    expect(await renewed).toBe(device.did);
    socket.close();
  });

  for (const removed of [true, false]) {
    const name = removed
      ? "unsubscribes a view that left before its first screen arrived"
      : "unsubscribes a view whose first screen names another instance";
    it(name, async () => {
      const { server, device, socket, listening, welcome } = await handshake();
      const pending = connectDevice(
        server,
        device,
        device.principal,
        () => Promise.resolve(),
      );
      await listening;
      welcome();
      const connection = await pending;
      const { original } = run(disk());
      try {
        using sent = stub(socket, "send", () => {});
        const root = { isConnected: true };
        const opening = mountPattern(
          root as HTMLElement,
          {
            space: "aa".repeat(32),
            instance: "bb".repeat(32),
            view: 1,
            subId: 1,
            includeChanges: false,
            parameters: new Uint8Array(),
            window: { cursor: new Uint8Array(), count: 10 },
          },
          { worker: "/worker.js", wasm: "/core.wasm" },
          server,
          device,
          original,
          connection,
          reportError,
        );
        const request = decodeClientMessage(sent.calls[0].args[0]);
        if (request.kind !== "subscribe" || !request.instance) {
          throw new Error("Expected a view of an instance");
        }
        root.isConnected = !removed;
        const ids = new FrameWriter("payload");
        ids.identifier("cc");
        ids.text(device.principal);
        ids.identifier(request.space);
        ids.identifier(removed ? request.instance : "dd".repeat(32));
        const screen = {
          ...first(1n, request.subId),
          requestId: request.requestId,
          identifiers: ids.finish(),
        };
        connection.engine.receive(screen, encodeMessage(screen));

        if (removed) {
          expect(await opening).toBeUndefined();
        } else {
          await expect(opening).rejects.toThrow(
            "Unexpected pattern subscription target",
          );
        }
        expect(sent.calls).toHaveLength(2);
        expect(decodeClientMessage(sent.calls[1].args[0])).toEqual({
          kind: "unsubscribe",
          subId: request.subId,
        });
        expect(socket.readyState).toBe(WebSocket.OPEN);
      } finally {
        original.close();
        socket.close();
      }
    });
  }

  it("rejects a mount that cannot open, and does not call that a lost connection", async () => {
    const { server, device, socket, listening } = await handshake();
    const connections: boolean[] = [];
    const drawn = ["Loading"];
    const element = (isConnected: boolean) =>
      ({
        isConnected,
        replaceChildren: () => drawn.splice(0),
      }) as unknown as HTMLElement;
    const options = {
      deployment: server,
      device,
      assets: { worker: "/worker.js", wasm: "/core.wasm" },
      onConnectionChange: (connected: boolean) => connections.push(connected),
    };
    const address = "cf://" + origin.host + "/" + device.principal;
    await expect(
      mountAddress(
        element(true),
        "cf://other.invalid/" + device.principal,
        options,
      ),
    ).rejects.toThrow("The address is not on this deployment");
    await expect(mountAddress(element(false), address, options)).rejects
      .toThrow("The element is not in a page");
    expect(drawn).toEqual(["Loading"]);
    const opening = mountAddress(element(true), address, options);
    await listening;
    socket.close();
    await expect(opening).rejects.toThrow(DeviceHandshakeInterrupted);
    expect(drawn).toEqual([]);
    expect(connections).toEqual([]);
  });

  it("waits before each further attempt of a mount's first session as long as the server asks (CONN-11)", async () => {
    const { server, device } = await handshake();
    using time = new FakeTime();
    const start = Date.now();
    const attempts: number[] = [];
    const connections: boolean[] = [];
    const element = { isConnected: true, replaceChildren() {} };
    const opening = mountAddress(
      element as unknown as HTMLElement,
      "cf://" + origin.host + "/" + device.principal,
      {
        deployment: {
          ...server,
          channels: {
            ...server.channels,
            open() {
              attempts.push(Date.now() - start);
              const socket = Object.assign(new EventTarget(), {
                readyState: Number(WebSocket.OPEN),
                close() {
                  socket.readyState = WebSocket.CLOSED;
                },
              });
              setTimeout(() =>
                socket.dispatchEvent(
                  new MessageEvent("message", {
                    data: encodeControl({
                      kind: "refused",
                      reason: "unavailable",
                      features: [],
                      retryAfterMs: 3000,
                    }).slice().buffer,
                  }),
                )
              );
              return Promise.resolve({
                socket: socket as unknown as WebSocket,
              });
            },
          },
        },
        device,
        assets: { worker: "/worker.js", wasm: "/core.wasm" },
        onConnectionChange: (connected) => connections.push(connected),
      },
    );
    let over = false;
    const failed = expect(opening).rejects.toThrow("The element left the page")
      .finally(() => over = true);
    while (attempts.length < 3) await time.nextAsync();
    for (const [i, attempt] of attempts.slice(1).entries()) {
      expect(attempt - attempts[i]).toBeGreaterThanOrEqual(3000);
      expect(attempt - attempts[i]).toBeLessThanOrEqual(6000);
    }
    element.isConnected = false;
    while (!over) await time.nextAsync();
    await failed;
    expect(attempts).toHaveLength(3);
    expect(connections).toEqual([]);
  });

  it("says which socket ended when no connection is ready", async () => {
    const { server, device, socket, listening, deliver } = await handshake();
    const ended: unknown[] = [];
    const pending = connectDevice(
      server,
      device,
      device.principal,
      (message, of) => {
        ended.push(message.reason, of === socket);
        return Promise.resolve();
      },
    );
    await listening;
    deliver({ kind: "closing", reason: "protocol" });
    await expect(pending).rejects.toThrow("Session ended (protocol)");
    expect(ended).toEqual(["protocol", true]);
  });

  it("rejects a device welcome that arrives before the challenge", async () => {
    const { server, device, socket, listening, deliver } = await handshake();
    const pending = connectDevice(
      server,
      device,
      device.principal,
      () => Promise.resolve(),
    );
    await listening;
    const other = new SigningKey();
    deliver({
      kind: "welcome",
      principal: device.principal,
      expires: BigInt(Date.now() + 30_000),
      renewalNonce: new Uint8Array(16),
      retryWindowMs: 1n,
      limits: { message: 65536, window: 1, eventsPerSecond: 1 },
      token: new Uint8Array(32),
      serverKey: other.publicKey,
      serverSignature: other.signCoseSign1(
        welcomeStatement(new Uint8Array(16), device.principal),
      ),
    });
    await expect(pending).rejects.toThrow("Unexpected session message");
    expect(socket.readyState).toBe(WebSocket.CLOSED);
  });

  it("rejects a device session that has expired when it opens", async () => {
    const { server, device, socket, listening, welcome } = await handshake(
      undefined,
      0n,
    );
    const pending = connectDevice(
      server,
      device,
      device.principal,
      () => Promise.resolve(),
    );
    await listening;
    welcome();
    await expect(pending).rejects.toThrow("Session expired");
    expect(socket.readyState).toBe(WebSocket.CLOSED);
  });

  it("refuses a host port's message that is no canonical navigation or proof", async () => {
    const device = await DeviceIdentity.link(
      disk(),
      () => Promise.resolve(new SigningKey()),
      new SigningKey().did,
      BigInt(Date.now() + 60_000),
      () => Promise.resolve(),
    );
    const went: string[] = [];
    const bindings = {
      navigate: (address: string) => void went.push(address),
      device,
      prompt: () => Promise.reject(new Error("no prompt")),
      record: () => Promise.resolve(),
      lifetimeMs: 1000n,
    };
    // An origin is exact: a path or a trailing slash names something else.
    expect(() => hostChannel("https://host.invalid/embed", bindings)).toThrow(
      "Invalid embedding origin",
    );
    const port = hostChannel("https://host.invalid", bindings);
    expect(port.challenge).not.toBe(
      hostChannel("https://host.invalid", bindings).challenge,
    );
    for (
      const message of [
        undefined,
        "navigate",
        { kind: "open" },
        { kind: "navigate" },
        { kind: "navigate", address: 7 },
        { kind: "navigate", address: "not an address" },
        { kind: "navigate", address: "not an address", extra: true },
        { kind: "delegate", space: "did:key:z6MkSpace" },
      ]
    ) expect(await port.receive(message)).toEqual({ kind: "refused" });
    expect(went).toEqual([]);
  });

  it("asks the device for one delegation and hides why it fails", async () => {
    const statement = { payload: Uint8Array.of(7) };
    const asked: unknown[] = [];
    let fails = false;
    const bindings = {
      navigate() {},
      device: {
        delegate(...input: unknown[]) {
          asked.push(input);
          return fails
            ? Promise.reject(new Error("sensitive diagnostics"))
            : Promise.resolve(statement);
        },
      } as unknown as DeviceIdentity,
      prompt: () => Promise.reject(new Error("Unexpected prompt")),
      record: () => Promise.reject(new Error("Unexpected record")),
      lifetimeMs: 1000n,
    };
    const request = {
      kind: "delegate",
      space: "did:key:z6MkSpace",
      key: Uint8Array.of(1),
      signature: Uint8Array.of(2),
    };
    const { kind: _, ...input } = request;
    const port = hostChannel("https://host.invalid", bindings);
    expect(await port.receive(request)).toEqual({
      kind: "delegation",
      statement,
    });
    expect(asked).toEqual([[
      {
        ...input,
        origin: "https://host.invalid",
        challenge: port.challenge,
        lifetimeMs: 1000n,
      },
      bindings.prompt,
      bindings.record,
    ]]);
    expect(await port.receive(request)).toEqual({ kind: "refused" });
    expect(asked).toHaveLength(1);

    fails = true;
    const other = hostChannel("https://host.invalid", bindings);
    expect(await other.receive(request)).toEqual({ kind: "refused" });
    expect(asked).toHaveLength(2);
  });

  it("locates a guest holder on the page's origin only where one is named", () => {
    const assets = { worker: "/worker.js", wasm: "/core.wasm" };
    const original = Object.getOwnPropertyDescriptor(globalThis, "location");
    Object.defineProperty(globalThis, "location", {
      configurable: true,
      value: { origin: "https://page.invalid" },
    });
    try {
      expect(holderLocation(assets)).toBeUndefined();
      expect(holderLocation({ ...assets, guestHolder: "/.guest" })?.href)
        .toBe("https://page.invalid/.guest");
    } finally {
      if (original) Object.defineProperty(globalThis, "location", original);
      else Reflect.deleteProperty(globalThis, "location");
    }
  });

  it("negotiates one device engine and reports its terminal message once", async () => {
    const { server, device, socket, listening, deliver, welcome } =
      await handshake();
    const ended: string[] = [];
    const opening = connectDevice(
      server,
      device,
      device.principal,
      (message) => {
        ended.push(message.reason);
        return Promise.resolve();
      },
    );
    await listening;
    welcome();
    const connection = await opening;
    expect(connection.socket).toBe(socket);
    expect(connection.welcome.principal).toBe(device.principal);
    deliver({ kind: "closing", reason: "authority" });
    expect(ended).toEqual(["authority"]);
    expect(socket.readyState).toBe(WebSocket.CLOSED);
  });

  it("leaves a refusal of an unavailable server to the caller (CONN-11)", async () => {
    const { server, device, socket, listening, deliver } = await handshake();
    const ended: string[] = [];
    const opening = connectDevice(
      server,
      device,
      device.principal,
      (message) => {
        ended.push(message.reason);
        return Promise.resolve();
      },
    );
    await listening;
    deliver({
      kind: "refused",
      reason: "unavailable",
      features: [],
      retryAfterMs: 1000,
    });
    const error = await opening.catch((error) => error);
    expect(error).toBeInstanceOf(ServerUnavailable);
    expect(error.retryAfterMs).toBe(1000);
    expect(ended).toEqual([]);
    expect(socket.readyState).toBe(WebSocket.CLOSED);
  });

  for (const retryAfterMs of [undefined, 1000]) {
    const stated = retryAfterMs === undefined ? "no time" : "a time";
    it(
      "handles a refusal with an unknown reason that states " + stated +
        " (T-CONN-18)",
      async () => {
        const { server, device, listening, deliver } = await handshake();
        const ended: string[] = [];
        const opening = connectDevice(
          server,
          device,
          device.principal,
          (message) => {
            ended.push(message.reason);
            return Promise.resolve();
          },
        ).catch((error) => error);
        await listening;
        deliver({
          kind: "refused",
          reason: "unknown",
          features: [],
          ...(retryAfterMs !== undefined && { retryAfterMs }),
        });
        const error = await opening;
        if (retryAfterMs === undefined) {
          expect(error).not.toBeInstanceOf(ServerUnavailable);
          expect(error.message).toBe("Session ended (unknown)");
          expect(ended).toEqual(["unknown"]);
        } else {
          expect(error).toBeInstanceOf(ServerUnavailable);
          expect(error.retryAfterMs).toBe(retryAfterMs);
          expect(ended).toEqual([]);
        }
      },
    );
  }

  it("rejects with the stated time when the owner's session is unavailable (CONN-11)", async () => {
    const listening = Promise.withResolvers<(event: MessageEvent) => void>();
    const socket = {
      readyState: Number(WebSocket.OPEN),
      onclose: () => {},
      set onmessage(listener: (event: MessageEvent) => void) {
        listening.resolve(listener);
      },
      close() {
        socket.readyState = WebSocket.CLOSED;
        socket.onclose();
      },
    };
    const registering = registerHome({
      base: origin,
      identity: new SigningKey().did,
      channels: {
        inUse: false,
        open: () => Promise.resolve({ socket: socket as unknown as WebSocket }),
        refresh: () => Promise.resolve(),
        close() {},
      },
    }, new SigningKey()).catch((error) => error);
    const receive = await listening.promise;
    receive(
      new MessageEvent("message", {
        data: encodeControl({
          kind: "refused",
          reason: "unavailable",
          features: [],
          retryAfterMs: 1000,
        }).buffer,
      }),
    );
    const error = await registering;
    expect(error).toBeInstanceOf(ServerUnavailable);
    expect(error.retryAfterMs).toBe(1000);
    expect(socket.readyState).toBe(WebSocket.CLOSED);
  });

  it("reports a refused engine before exposing the driver", async () => {
    const { server, device, listening, deliver } = await handshake();
    const ended: string[] = [];
    const opening = connectDevice(
      server,
      device,
      device.principal,
      (message) => {
        ended.push(message.reason);
        return Promise.resolve();
      },
    );
    await listening;
    deliver({ kind: "refused", reason: "authentication", features: [] });
    await expect(opening).rejects.toThrow("Session ended (authentication)");
    expect(ended).toEqual(["authentication"]);
  });

  it("waits to create a persona while the server refuses sessions as unavailable (T-CONN-5)", async () => {
    using time = new FakeTime();
    const { fetch: request, WebSocket: transport } = globalThis;
    const original = deployment();
    const refusals: Control[] = [
      {
        kind: "refused",
        reason: "unavailable",
        features: [],
        retryAfterMs: 5000,
      },
      {
        kind: "refused",
        reason: "unavailable",
        features: [],
        retryAfterMs: 700,
      },
      { kind: "refused", reason: "authentication", features: [] },
    ];
    const opened: number[] = [];
    let closed = 0;
    try {
      globalThis.fetch = original.request;
      globalThis.WebSocket = new Proxy(transport, {
        construct() {
          const refusal = encodeControl(refusals[opened.length]);
          opened.push(Date.now());
          const socket = {
            readyState: Number(WebSocket.OPEN),
            onmessage(_event: MessageEvent) {},
            onclose() {},
            send() {},
            close() {
              closed++;
              socket.readyState = WebSocket.CLOSED;
              socket.onclose();
            },
          };
          setTimeout(() =>
            socket.onmessage(
              new MessageEvent("message", { data: refusal.slice().buffer }),
            )
          );
          return socket;
        },
      });
      const { did: rootPrincipal } = new SigningKey();
      let waiting = true;
      const minted = mintPersona(
        original,
        { rootPrincipal } as DeviceIdentity,
        () => Promise.reject(new Error("Not asked")),
        "Work",
        whenAvailable,
      ).finally(() => waiting = false);
      const refused = expect(minted).rejects.toThrow("authentication");
      while (waiting) {
        if (!await time.nextAsync() && waiting) {
          throw new Error("The setup waits for an answer that never comes");
        }
      }
      await refused;
      expect(opened).toHaveLength(3);
      expect(opened[1] - opened[0]).toBeGreaterThanOrEqual(5000);
      expect(opened[2] - opened[1]).toBeGreaterThanOrEqual(700);
      expect(closed).toBeGreaterThanOrEqual(3);
    } finally {
      globalThis.fetch = request;
      globalThis.WebSocket = transport;
    }
  });

  it("releases waiting devices immediately when closed during backoff", async () => {
    const request = globalThis.fetch;
    try {
      globalThis.fetch = deployment().request;
      const server = await browserDeployment(origin);
      using time = new FakeTime();
      let attempts = 0;
      globalThis.fetch = () => {
        attempts++;
        return Promise.resolve(new Response(null, { status: 503 }));
      };
      const channels = server.channels!;
      const refresh = channels.refresh();
      const open = deviceChannel(server);
      await time.runMicrotasks();
      channels.close();
      const settled = Promise.all([
        refresh,
        expect(open).rejects.toThrow("Deployment closed"),
      ]);
      expect(
        await Promise.race([
          settled.then(() => true),
          time.runMicrotasks().then(() => false),
        ]),
      ).toBe(true);
      time.tick(10_000);
      expect(attempts).toBe(1);
    } finally {
      globalThis.fetch = request;
    }
  });

  it("holds device opens until the replacement endpoint verifies", async () => {
    const original = deployment();
    const other = deployment();
    const request = globalThis.fetch;
    try {
      globalThis.fetch = original.request;
      const server = await browserDeployment(origin, original.identity);
      const response = Promise.withResolvers<Response>();
      globalThis.fetch = () => response.promise;
      const refresh = server.channels!.refresh();
      const open = deviceChannel(server);
      response.resolve(
        other.request(new URL("/.well-known/cf-server", origin)),
      );
      await Promise.all([
        expect(refresh).rejects.toThrow("Invalid server description signature"),
        expect(open).rejects.toThrow("Invalid server description signature"),
      ]);
    } finally {
      globalThis.fetch = request;
    }
  });

  it("retires a projected action on a terminal send failure", async () => {
    const { original, peer, events } = run(disk());
    peer.report = () => {};
    peer.send = () => Promise.reject(new Error("Invalid action"));
    await original.boot();
    await expect(original.invoke(events[0], "Edit")).rejects.toThrow(
      "Invalid action",
    );
    expect(original.pending).toEqual([]);
    original.close();
  });

  it("sends an action again when the server cannot open its space yet", async () => {
    using time = new FakeTime();
    const { original, peer, events } = run(disk());
    let attempts = 0;
    peer.send = (bytes) => {
      const event = decodeClientMessage(bytes);
      if (event.kind !== "event") throw new Error("Expected event");
      return ++attempts === 1
        ? Promise.reject(new DirectoryBusy(250))
        : Promise.resolve({
          kind: "undisclosed",
          generation: 1n,
          clientEventId: event.clientEventId,
        });
    };
    await original.boot();
    const receipt = original.invoke(events[0], "Edit");
    await time.tickAsync(249);
    expect([attempts, original.pending.length]).toEqual([1, 1]);
    await time.tickAsync(1);
    expect((await receipt).kind).toBe("undisclosed");
    expect(attempts).toBe(2);
    original.close();
  });

  it("answers a call whose action goes with an earlier one", async () => {
    const { original, peer, events } = run(disk());
    peer.send = () => true;
    await original.boot();
    const first = original.invoke(events[0], "Edit");
    const later = original.invoke(events[1], "Edit");
    expect(original.discard("e1")).toBe(2);
    expect((await first).kind).toBe("rejected");
    expect(await later).toEqual({
      kind: "rejected",
      clientEventId: "e2",
      reason: { class: "dependency" },
    });
    original.close();
  });

  it("answers a call whose action goes with an earlier one after a reconnection", async () => {
    const { original, peer, events } = run(disk());
    peer.report = () => {};
    peer.send = () => true;
    peer.queryOutcome = ({ clientEventId }) =>
      Promise.resolve({
        kind: "found",
        outcome: {
          kind: "refused",
          clientEventId,
          generation: 1n,
          reason: { class: "handler", detail: "No" },
        },
      });
    await original.boot();
    const first = original.invoke(events[0], "Edit");
    const later = original.invoke(events[1], "Edit");
    await original.reconnected();
    expect((await first).kind).toBe("refused");
    expect(original.pending).toEqual([]);
    await new Promise((resolve) => setTimeout(resolve));
    expect(await Promise.race([later, undefined])).toEqual({
      kind: "rejected",
      clientEventId: "e2",
      reason: { class: "dependency" },
    });
    original.close();
  });

  it("reports the saved actions before there is a connection", async () => {
    const storage = disk();
    const { original, peer, events, server } = run(storage);
    const saved = new PendingEventsStore(
      server.identity,
      "actor",
      "tab",
      storage,
    );
    saved.track(events[0], "Edit");
    await saved.persist();

    peer.connect = () => new Promise(() => {});
    const seen: number[] = [];
    original.watch(() => seen.push(original.waiting.length));
    original.boot();
    await new Promise((resolve) => setTimeout(resolve));
    expect(seen).toEqual([1]);
    original.close();
  });

  it("gives up one waiting action with those that depend on it, and sends the others", async () => {
    using time = new FakeTime(1000);
    const { original, peer, events } = run(disk());
    const sent: string[] = [];
    peer.send = (bytes) => {
      const event = decodeClientMessage(bytes);
      if (event.kind === "event") sent.push(event.clientEventId);
      return true;
    };
    const shown: EventOutcome[] = [];
    const detach = original.attach((outcome) => shown.push(outcome));
    let changes = 0;
    original.watch(() => changes++);
    await original.boot();
    expect(original.waiting).toEqual([]);
    // The second action depends on the first.
    for (const event of events) original.submit(event, "Edit");
    original.submit(
      { ...events[2], clientEventId: "e4", space: "cc" },
      "Elsewhere",
    );
    await original.settle({
      kind: "busy",
      clientEventId: "e1",
      retryAfterMs: 30_000,
    });
    time.tick(500);
    // The first one waits after its answer, and the third one behind it.
    expect(original.hasUnsent).toBe(true);
    const [here, elsewhere] = original.waiting;
    expect([here.space, here.first.clientEventId, here.count, here.since])
      .toEqual(["aa", "e1", 3, 1000]);
    expect([elsewhere.space, elsewhere.count]).toEqual(["cc", 1]);
    expect(changes).toBeGreaterThan(0);

    sent.length = 0;
    changes = 0;
    expect(original.discard("e1")).toBe(2);
    expect(sent).toEqual(["e3"]);
    expect(shown.map(({ kind, clientEventId }) => [kind, clientEventId]))
      .toEqual([["rejected", "e1"]]);
    expect([original.discarded("e1"), original.discarded("e3")]).toEqual([
      true,
      false,
    ]);
    expect(original.waiting.map(({ count }) => count)).toEqual([1, 1]);
    // Both are on their way.
    expect(original.hasUnsent).toBe(false);
    expect(changes).toBeGreaterThan(0);

    detach();
    expect(original.discard("e1")).toBe(0);
    expect(shown).toHaveLength(1);
    original.close();
  });

  it("T-CLIENT-38: works off a long burst in order across a reconnection", async () => {
    const { original, peer, events } = run(disk());
    const burst = Array.from({ length: 45 }, (_, i) => ({
      ...events[0],
      clientEventId: i.toString(16).padStart(2, "0"),
    }));
    const ids = burst.map((event) => event.clientEventId);
    let mailbox: string[] = [];
    const ran: string[] = [];
    peer.queryOutcome = (event) =>
      Promise.resolve({
        kind: "not-recorded",
        generation: 1n,
        trimmedBeforeMs: BigInt(event.createdAtMs) - 1n,
      });
    peer.send = (bytes) => {
      const event = decodeClientMessage(bytes);
      if (event.kind !== "event") throw new Error("Expected event");
      mailbox.push(event.clientEventId);
      expect(mailbox.length).toBeLessThanOrEqual(16);
      return true;
    };
    const answer = async () => {
      const clientEventId = mailbox.shift()!;
      ran.push(clientEventId);
      await original.settle({
        kind: "committed",
        clientEventId,
        generation: 1n,
        positions: { space: BigInt(ran.length) },
        result: { kind: "withheld" },
        minted: [],
      });
    };
    try {
      await original.boot();
      for (const event of burst) original.submit(event, "Step");
      expect(original.pending).toHaveLength(45);
      for (let i = 0; i < 5; i++) await answer();
      mailbox = [];
      await original.reconnected();
      while (mailbox.length) await answer();
      expect(ran).toEqual(ids);
      expect(original.pending).toEqual([]);
    } finally {
      original.close();
    }
  });

  it("sends waiting events before the tab closes its connection", async () => {
    const { original, events, sent } = run(disk());
    await original.boot();
    const burst = Array.from({ length: 20 }, (_, i) => ({
      ...events[0],
      clientEventId: i.toString(16).padStart(2, "0"),
    }));
    for (const event of burst) original.submit(event, "Step");
    expect(sent).toHaveLength(16);
    original.close();
    expect(sent).toEqual(burst.map(encodeMessage));
  });

  it("leaves room to unsubscribe the page and both parts at close", async () => {
    const { original, events, sent } = run(disk());
    await original.boot();
    const burst = Array.from({ length: 30 }, (_, i) => ({
      ...events[0],
      clientEventId: i.toString(16).padStart(2, "0"),
    }));
    for (const event of burst) original.submit(event, "Step");
    expect(sent).toHaveLength(16);
    original.close(3);
    expect(sent).toEqual(burst.slice(0, 27).map(encodeMessage));
  });

  it("reports a failure to send the waiting events of a closing tab", async () => {
    const { original, peer, events } = run(disk());
    const reported: unknown[] = [];
    peer.report = (error) => reported.push(error);
    const closed = new Error("The socket is closed");
    let sent = 0;
    peer.send = () => {
      if (++sent > 16) throw closed;
      return true;
    };
    await original.boot();
    for (let i = 0; i < 20; i++) {
      const clientEventId = i.toString(16).padStart(2, "0");
      original.submit({ ...events[0], clientEventId }, "Step");
    }
    expect(reported).toEqual([]);
    original.close();
    expect(reported).toEqual([closed]);
  });

  it("sends an action that names an earlier one again only with all its values", async () => {
    const { original, peer, events } = run(disk());
    const sent: EventMessage[] = [];
    peer.send = (bytes) => {
      const event = decodeClientMessage(bytes);
      if (event.kind === "event") sent.push(event);
      return true;
    };
    const [first, , named] = events;
    const { clientEventId } = named;
    const stated = { ...named, sessionValues: Uint8Array.of(9) };
    try {
      await original.boot();
      original.submit(first, "Edit");
      original.submit(named, "Send", [], true);
      expect(sent).toEqual([first, named]);
      await original.settle({
        kind: "busy",
        clientEventId: first.clientEventId,
        retryAfterMs: 0,
      });
      expect(sent).toEqual([first, named, first]);
      await original.settle({
        kind: "busy",
        clientEventId,
        retryAfterMs: Infinity,
      });
      original.flush();
      expect(sent).toHaveLength(3);
      original.restate(stated);
      expect(sent.slice(3)).toEqual([stated]);
      expect(original.pending).toHaveLength(2);
    } finally {
      original.close();
    }
  });

  it("requires a fresh gesture for a review queued behind a busy write", async () => {
    const { original, peer, events, sent } = run(disk());
    const queries: string[] = [];
    peer.report = () => {};
    peer.queryOutcome = ({ clientEventId }) => {
      queries.push(clientEventId);
      return Promise.resolve({
        kind: "found",
        outcome: { kind: "undisclosed", generation: 1n, clientEventId },
      });
    };
    try {
      await original.boot();
      original.submit(events[0], "Edit");
      await original.settle({
        kind: "busy",
        clientEventId: "e1",
        retryAfterMs: 60000,
      });
      const receipt = original.invoke({
        ...events[2],
        evidence: Uint8Array.of(1),
      }, "Review");
      expect(sent).toHaveLength(1);
      await original.reconnected();
      await expect(receipt).rejects.toThrow("fresh-gesture-required");
      expect(queries).toEqual(["e1"]);
      expect(sent).toHaveLength(1);
      expect(original.pending).toEqual([]);
    } finally {
      original.close();
    }
  });

  it("reports a saved action with an unknown answer after a page load, and does not wait for it (T-CONN-19)", async () => {
    const storage = disk();
    const { original, open, peer, events, sent } = run(storage);
    const reported: string[] = [];
    let lookups = 0;
    peer.report = (error) => reported.push(String(error));
    peer.queryOutcome = () => {
      lookups++;
      return Promise.resolve({ kind: "unknown" });
    };
    await original.boot();
    original.submit(events[0], "Edit");
    await original.reload();
    original.close();

    const next = open();
    try {
      await next.boot();
      expect(reported).toEqual([
        "Error: The server’s answer is one that this version of the page " +
        "does not know. The action may or may not have been saved.",
      ]);
      expect(next.waiting).toEqual([]);
      expect(next.hasPendingReplay(() => {})).toBe(false);
      expect(next.pending).toHaveLength(1);

      // The session goes on after a gap, so the action is left alone.
      await next.reconnected();
      expect(lookups).toBe(1);
      expect(sent).toHaveLength(1);
      expect(reported).toHaveLength(1);

      // Views that move to one new session ask about it once in all.
      const heard: string[] = [];
      const socket = new EventTarget() as WebSocket;
      const view = ({ kind }: EventOutcome) => void heard.push(kind);
      await next.reconnected(view, socket);
      await next.reconnected(view, socket);
      expect(lookups).toBe(2);
      expect(heard).toEqual(["unknown"]);
      // No view of this page made it, so the session tells the person again.
      expect(reported).toHaveLength(2);
      expect(sent).toHaveLength(1);
    } finally {
      next.close();
    }
  });

  it("reports a saved action whose answer becomes unknown while a view is open (T-CONN-19)", async () => {
    const { original, open, peer, events } = run(disk());
    const reported: string[] = [];
    let state: "busy" | "unknown" = "busy";
    peer.report = (error) => reported.push(String(error));
    peer.queryOutcome = () =>
      Promise.resolve(
        state === "busy"
          ? { kind: state, retryAfterMs: 60_000 }
          : { kind: state },
      );
    await original.boot();
    original.submit(events[0], "Edit");
    await original.reload();
    original.close();

    const next = open();
    try {
      await next.boot();
      // The busy space does not hold back an action in another one.
      next.submit({ ...events[2], space: "cc" }, "Edit");
      expect(reported).toEqual([]);
      state = "unknown";
      const heard: string[] = [];
      await next.reconnected(
        ({ clientEventId }) => void heard.push(clientEventId),
        new EventTarget() as WebSocket,
      );
      // The view that made the second action says so itself.
      expect(heard).toEqual(["e1", "e3"]);
      expect(reported).toHaveLength(1);
      expect(reported[0]).toContain("may or may not have been saved");
    } finally {
      next.close();
    }
  });

  it("reports an unknown answer to an action that is sent without a view (T-CONN-19)", async () => {
    const { original, peer, events } = run(disk());
    const reported: string[] = [];
    peer.report = (error) => reported.push(String(error));
    peer.send = (bytes) => {
      const event = decodeClientMessage(bytes);
      if (event.kind !== "event") throw new Error("Expected event");
      const { clientEventId } = event;
      return Promise.resolve({ kind: "unknown", clientEventId });
    };
    try {
      await original.boot();
      // The caller gets this answer, and says what became of its action.
      expect((await original.invoke(events[0], "Edit")).kind).toBe("unknown");
      expect(reported).toEqual([]);
      original.submit(events[2], "Edit");
      await new Promise((resolve) => setTimeout(resolve));
      expect(reported).toHaveLength(1);
      expect(original.waiting).toEqual([]);
    } finally {
      original.close();
    }
  });

  it("stops waiting for an action when its answer is unknown (T-CONN-19)", async () => {
    const { original, events } = run(disk());
    try {
      await original.boot();
      original.submit(events[0], "Edit");
      let woke = false;
      expect(original.hasPendingReplay(() => woke = true)).toBe(true);
      await original.settle({ kind: "unknown", clientEventId: "e1" });
      expect(woke).toBe(true);
      expect(original.pending).toHaveLength(1);
    } finally {
      original.close();
    }
  });

  it("gives a recovered result to every view that moved at the same time", async () => {
    const { original, peer, events } = run(disk());
    peer.queryOutcome = ({ clientEventId }) =>
      Promise.resolve({
        kind: "found",
        outcome: { kind: "undisclosed", generation: 1n, clientEventId },
      });
    try {
      await original.boot();
      const recovered: string[] = [];
      const view = (name: string) => (outcome: { clientEventId: string }) =>
        void recovered.push(name + " " + outcome.clientEventId);
      const [first, second] = [view("first"), view("second")];
      original.submit(events[0], "Edit");
      await Promise.all([
        original.reconnected(first),
        original.reconnected(second),
      ]);
      expect(recovered).toEqual(["first e1", "second e1"]);

      original.releaseRecovered(first);
      original.submit(events[1], "Edit");
      await original.reconnected(second);
      expect(recovered.slice(2)).toEqual(["second e2"]);
    } finally {
      original.close();
    }
  });

  for (const close of [false, true]) {
    const what = close
      ? "stops looking up actions if the session closes while a view joins"
      : "gives a view that joins during recovery the earlier receipts too";
    it(what, async () => {
      const { original, peer, events } = run(disk());
      const second = Promise.withResolvers<void>();
      const reply = Promise.withResolvers<void>();
      const subscribed = Promise.withResolvers<void>();
      const settled = Promise.withResolvers<void>();
      let ready = false;
      const asked: string[] = [];
      peer.queryOutcome = async ({ clientEventId }) => {
        if (clientEventId === "e3") expect(ready).toBe(true);
        asked.push(clientEventId);
        if (clientEventId === "e2") {
          second.resolve();
          await reply.promise;
        }
        return {
          kind: "found",
          outcome: { kind: "undisclosed", generation: 1n, clientEventId },
        };
      };
      try {
        await original.boot();
        original.submit(events[0], "Edit");
        original.submit(events[1], "Edit", ["e1"]);
        original.submit(events[2], "Edit", ["e1", "e2"]);
        const detach = original.watch(() => {
          if (original.pending.length === 1) settled.resolve();
        });
        const early: string[] = [];
        const late: string[] = [];
        const moving = original.reconnected(
          (answer) => {
            early.push(answer.clientEventId);
          },
          undefined,
          Promise.resolve(),
        );
        await second.promise;
        expect(original.awaitingOutcome("e1")).toBe(false);
        expect(original.awaitingOutcome("e2")).toBe(true);
        const joined = original.reconnected(
          (answer) => {
            late.push(answer.clientEventId);
          },
          undefined,
          subscribed.promise,
        );
        expect(joined).toBe(moving);
        reply.resolve();
        await settled.promise;
        detach();
        expect(asked).toEqual(["e1", "e2"]);
        expect(late).toEqual([]);
        if (close) {
          original.close();
        } else {
          ready = true;
          subscribed.resolve();
        }
        await joined;
        expect(asked).toEqual(close ? ["e1", "e2"] : ["e1", "e2", "e3"]);
        expect(early).toEqual(asked);
        expect(late).toEqual(asked);
        expect(original.awaitingOutcome("e2")).toBe(false);
      } finally {
        reply.resolve();
        subscribed.resolve();
        original.close();
      }
    });
  }

  it("can flush after a failed reload interrupts the last subscription", async () => {
    const { original, peer, events, commits } = run(disk(), true);
    const waiting = Promise.withResolvers<void>();
    const joining = Promise.withResolvers<void>();
    peer.queryOutcome = ({ clientEventId }) => {
      original.reconnected(() => {}, undefined, waiting.promise);
      return Promise.resolve({
        kind: "found",
        outcome: { kind: "undisclosed", generation: 1n, clientEventId },
      });
    };
    try {
      await original.boot();
      original.submit(events[0], "Edit");
      const detach = original.watch(() => {
        if (!original.pending.length) joining.resolve();
      });
      const moved = original.reconnected();
      await joining.promise;
      detach();
      await expect(original.reload()).rejects.toThrow("digest mismatch");
      await moved;
      original.submit(events[2], "Edit", ["e1"]);
      expect(commits).toEqual(["e1", "e3"]);
    } finally {
      waiting.resolve();
      original.close();
    }
  });

  it("keeps one waiter per action and releases it when the session closes", async () => {
    const { original, events } = run(disk());
    await original.boot();
    expect(original.paused).toBe(false);
    const seen: number[] = [];
    const detach = original.watch(() => seen.push(original.pending.length));
    const pending = original.invoke(events[0], "Edit");
    await expect(original.invoke(events[0], "Edit")).rejects.toThrow(
      "Duplicate submission",
    );
    detach();
    original.submit(events[1], "Next edit");
    expect(seen).toEqual([1]);
    original.close();
    await expect(pending).rejects.toThrow("Session closed");
    expect(original.paused).toBe(true);
  });

  it("does not restart recovery after the last view closes", async () => {
    const { original, peer, events } = run(disk());
    let asked = 0;
    peer.queryOutcome = ({ clientEventId }) => {
      asked++;
      return Promise.resolve({
        kind: "found",
        outcome: { kind: "undisclosed", generation: 1n, clientEventId },
      });
    };
    await original.boot();
    original.submit(events[0], "Edit");
    const view = Promise.withResolvers<void>();
    const moved = original.reconnected(() => {}, undefined, view.promise);
    original.close();
    view.resolve();
    await moved;
    expect(asked).toBe(0);
  });

  it("releases a subscription that arrives after close", async () => {
    const { original, events } = run(disk());
    await original.boot();
    original.submit(events[0], "Edit");
    original.close();
    const view = Promise.withResolvers<void>();
    try {
      await original.reconnected(() => {}, undefined, view.promise);
      expect(original.pending).toHaveLength(1);
    } finally {
      view.resolve();
    }
  });

  it("gives an existing view the receipt recovered during boot", async () => {
    const { original, peer, events } = run(disk());
    peer.queryOutcome = ({ clientEventId }) =>
      Promise.resolve({
        kind: "found",
        outcome: { kind: "undisclosed", generation: 1n, clientEventId },
      });
    try {
      await original.boot();
      const receipts: string[] = [];
      await original.reconnected((outcome) => {
        receipts.push(outcome.clientEventId);
      });
      original.submit(events[0], "Edit");
      await original.boot();
      expect(receipts).toEqual(["e1"]);
      expect(original.pending).toEqual([]);
    } finally {
      original.close();
    }
  });

  it("reconnects before the view is ready when no action needs an answer", async () => {
    const { original, events, commits } = run(disk());
    const view = Promise.withResolvers<void>();
    try {
      await original.boot();
      original.disconnected();
      await original.reconnected(undefined, undefined, view.promise);
      view.resolve();
      original.submit(events[0], "Edit");
      expect(commits).toEqual(["e1"]);
    } finally {
      view.resolve();
      original.close();
    }
  });

  it("asks for outcomes only after every view that moves has subscribed", async () => {
    const { original, peer, events } = run(disk());
    let asked = 0;
    peer.queryOutcome = ({ clientEventId }) => {
      asked++;
      return Promise.resolve({
        kind: "found",
        outcome: { kind: "undisclosed", generation: 1n, clientEventId },
      });
    };
    const views = [0, 1].map(() => Promise.withResolvers<void>());
    try {
      await original.boot();
      original.submit(events[0], "Edit");
      const moved = Promise.all(
        views.map((view) =>
          original.reconnected(() => {}, undefined, view.promise)
        ),
      );
      views[0].resolve();
      await Promise.all([views[0].promise]);
      expect(asked).toBe(0);
      views[1].resolve();
      await moved;
      expect(asked).toBe(1);
      expect(original.pending).toEqual([]);
    } finally {
      original.close();
    }
  });

  for (const problem of ["fresh-gesture-required", "unknowable"]) {
    it(
      "reports " + problem + " without re-signing a reviewed action",
      async () => {
        const { original, peer, events, sent } = run(disk());
        const reported: string[] = [];
        peer.report = (error) => reported.push(String(error));
        peer.queryOutcome = () =>
          Promise.resolve({
            kind: "not-recorded",
            generation: 1n,
            trimmedBeforeMs: problem === "unknowable" ? 101n : 0n,
          });
        await original.boot();
        original.submit({ ...events[0], evidence: Uint8Array.of(1) }, "Review");
        await original.reconnected();
        expect(reported).toHaveLength(1);
        expect(reported[0]).toContain(problem);
        expect(original.pending).toEqual([]);
        await original.boot();
        expect(sent).toHaveLength(1);
        original.close();
      },
    );
  }

  it("flushes new events after a failed connection", async () => {
    const test = run(disk(), false, true);
    try {
      await expect(test.original.boot()).rejects.toThrow("Offline");
      test.original.submit(test.events[0], "Action");
      expect(test.commits).toEqual(["e1"]);
    } finally {
      test.original.close();
    }
  });

  it("tracks device renewal and expiry against deployment time", async () => {
    const storage = disk();
    const root = new SigningKey();
    let now = 1_000n;
    const expires = now + 86_400_000n;
    const linked = await DeviceIdentity.link(
      storage,
      () => Promise.resolve(root),
      new SigningKey().did,
      expires,
      () => Promise.resolve(),
      () => now,
    );
    expect(linked.needsRenewal).toBe(false);
    now = expires - 3_600_000n;
    expect((await DeviceIdentity.restore(storage, () => now))?.needsRenewal)
      .toBe(true);
    now = expires;
    expect(await DeviceIdentity.restore(storage, () => now)).toBeUndefined();
  });

  it("stores only a device seed and verified public identity after linking (T-IDENT-9)", async () => {
    const storage = disk();
    const seed = new Uint8Array(32).fill(0x98);
    const root = new SigningKey(seed);
    const server = new SigningKey();
    let prompts = 0;
    const prompt = () => {
      prompts++;
      return Promise.resolve(new SigningKey(seed));
    };
    const records: Bytes[] = [];
    await DeviceIdentity.link(
      storage,
      prompt,
      server.did,
      BigInt(Date.now() + 60000),
      (verb, bytes) => {
        expect(verb).toBe("record-delegation");
        records.push(bytes);
        return Promise.resolve();
      },
    );
    expect(storage.data.size).toBe(0);
    expect(storage.writes).toEqual([]);
    const data = await savedDevice(storage);
    expect(data.chain).toEqual(records);
    expect(data.principal).toBe(root.did);
    const device = DeviceKey.restore(data.deviceKey);
    const link = decodeDelegation(records[0]);
    expect(link.kind).toBe("represents");
    expect(
      verifyChain(
        [link],
        device.did,
        undefined,
        BigInt(Date.now()),
        () => false,
      ).principal,
    ).toBe(root.did);
    const restored = (await DeviceIdentity.restore(storage))!;
    const nonce = new Uint8Array(16);
    const handshake = await restored.open(origin, server.did, {
      kind: "challenge",
      identity: server.did,
      nonce,
      time: link.notBefore + 1000n,
      offers: ["base"],
      requires: [],
    }, browserSupport);
    const open = decodeControl(encodeControl(handshake.message));
    if (open.kind !== "open") throw new Error("Expected open");
    expect(open.understands).toContain("removed-rows");
    expect(open.understands).toContain("compact-views");
    expect(open.chain).toEqual(
      records.map((record) => detachDelegation(record).statement),
    );
    expect(open.keys).toEqual([root.publicKey]);
    // Only a session with a browser core can read what a called verb wrote.
    expect(open.understands).toContain("called-values");
    expect(open.understands).toContain("unanswered-events");
    expect(
      verifySignature(
        open.signingKey,
        coseToBeSigned(openStatement(nonce, server.did, origin.host)),
        readCoseSign1(open.signature),
      ),
    ).toBe(device.did);
    const welcome = {
      kind: "welcome" as const,
      principal: root.did,
      expires: 99n,
      renewalNonce: nonce,
      retryWindowMs: 1n,
      limits: { message: 1, window: 1, eventsPerSecond: 1 },
      token: new Uint8Array(32),
      serverKey: server.publicKey,
      serverSignature: server.signCoseSign1(
        welcomeStatement(open.clientNonce, root.did),
      ),
    };
    expect(() => handshake.accept({ ...welcome, principal: device.did }))
      .toThrow();
    const bound = boundWelcome(welcome, server.did, nonce, open);
    handshake.accept(bound);
    expect(() => handshake.accept(bound)).toThrow();
    expect(
      verifyCose(
        device.publicKey,
        Uint8Array.of(...encoder.encode("cf-row/renew-v2\0"), ...nonce),
        (await restored.renew(nonce)).signature,
      ),
    ).toBe(device.did);
    expect(prompts).toBe(1);
    await restored.revoke(link.id, prompt, (verb, bytes) => {
      expect(verb).toBe("revoke-delegation");
      expect(
        verifyRevocation(
          decodeRevocation(bytes),
          [link],
          BigInt(Date.now()),
          () => false,
        ),
      ).toBe(true);
      return Promise.resolve();
    });
    expect(prompts).toBe(2);
    const key = "cf.row.device.v1";
    await DeviceIdentity.unlink(storage);
    const oldSeed = crypto.getRandomValues(new Uint8Array(32));
    const old = new SigningKey(oldSeed);
    const statement = encodeDelegation(issueDelegation(new SigningKey(seed), {
      ...link,
      delegate: old.did,
    }));
    storage.setItem(
      key,
      JSON.stringify({
        principal: root.did,
        deviceSeed: oldSeed.toHex(),
        chain: [statement.toBase64()],
      }),
    );
    expect((await DeviceIdentity.restore(storage))?.did).toBe(old.did);
    expect(storage.getItem(key)).toBeNull();
    const moved = await savedDevice(storage);
    expect(moved.principal).toBe(root.did);
    expect(moved.chain).toEqual([statement]);
    expect(DeviceKey.restore(moved.deviceKey).did).toBe(old.did);
    // A record whose link names another key opens nothing.
    await binaryRecords(storage).write(key, {
      principal: root.did,
      deviceSeed: seed,
      chain: moved.chain,
    });
    await expect(DeviceIdentity.restore(storage)).rejects.toThrow();
    storage.setItem(key, "unreadable");
    await DeviceIdentity.unlink(storage);
    expect(await DeviceIdentity.restore(storage)).toBeUndefined();
  });

  it("T-CLIENT-27 rejects a signed acts-for link before opening a device surface", async () => {
    const storage = disk();
    const owner = new SigningKey();
    const deviceSeed = crypto.getRandomValues(new Uint8Array(32));
    const agent = new SigningKey(deviceSeed);
    const link = issueDelegation(owner, {
      delegate: agent.did,
      server: new SigningKey().did,
      kind: "acts-for",
      scope: fullScope,
      notBefore: 1n,
      expires: 100n,
    });
    expect(verifyChain([link], agent.did, undefined, 2n, () => false).actsFor)
      .toBe(true);
    await binaryRecords(storage).write("cf.row.device.v1", {
      principal: owner.did,
      deviceSeed,
      chain: [encodeDelegation(link)],
    });
    await expect(DeviceIdentity.restore(storage, () => 2n)).rejects.toThrow(
      "Invalid device identity",
    );
  });

  it("projects only declared guest data and sends only unreviewed guest events (T-IDENT-9)", () => {
    const sent: unknown[] = [];
    const target = {
      reviewed: false,
      requires: ["actor"],
      send: (event: unknown) => sent.push(event),
    };
    const receive = guestChannel({
      fields: new Map([["title", { text: "Visible", requires: ["actor"] }]]),
      verbs: new Map([
        ["edit", target],
        ["publish", { ...target, requires: [] }],
        ["grant", { ...target, reviewed: true }],
        ["fail", {
          ...target,
          send() {
            throw new Error("sensitive diagnostics");
          },
        }],
      ]),
    });
    expect(receive({ kind: "read", field: "title" })).toEqual({
      kind: "field",
      value: "Visible",
    });
    const event = { kind: "event", verb: "edit", value: "new" };
    expect(receive(event)).toEqual({ kind: "accepted" });
    for (
      const message of [
        null,
        [],
        { kind: "read", field: "token" },
        { kind: "read", field: "deviceSeed" },
        { ...event, evidence: "fake" },
        { ...event, value: { evidence: "fake" } },
        { ...event, verb: "publish" },
        { ...event, verb: "fail" },
        { ...event, verb: "grant" },
        { ...event, verb: "constructor" },
        ...[
          "delegate",
          "sign",
          "confirm",
          "review",
          "credentials",
          "root",
          "device",
          "session",
        ].map((kind) => ({ kind })),
      ]
    ) expect(receive(message)).toEqual({ kind: "refused" });
    expect(sent).toEqual([{
      integrity: "guest",
      label: ["actor"],
      value: "new",
    }]);
  });

  for (const update of updates) {
    it(
      "replays exact bytes and settles three actions once after `" +
        update.reason + "` (T-CONN-10)",
      async () => {
        const storage = disk();
        const test = run(storage);
        await test.original.boot();
        test.submit();
        const wire = test.events.map(encodeMessage);
        expect(test.sent).toEqual(wire);
        await test.original.end(update);
        expect(test.snapshots).toHaveLength(1);
        expect(
          test.snapshots[0][0].map((r) => r.bytes),
        ).toEqual(wire);
        expect(() => test.submit()).toThrow("paused");
        const replacement = test.open();
        await replacement.boot();
        expect(test.order.slice(5)).toEqual([
          "connect actor",
          "fresh all",
          "e1",
          "e2",
          "e3",
        ]);
        expect(test.sent.slice(3)).toEqual(wire);
        expect(test.commits).toEqual(["e1", "e2", "e3"]);
        for (const receipt of test.receipts.values()) {
          await replacement.settle(receipt);
          await replacement.settle(receipt);
        }
        expect(replacement.pending).toEqual([]);
        expect(storage.queues.size).toBe(0);
        await test.open().boot();
        expect(test.sent).toHaveLength(6);
      },
    );

    it(
      "shows all three actions before allowing a reload on `" + update.reason +
        "` (T-CONN-10)",
      async () => {
        const storage = disk();
        storage.write = () => {
          throw new Error("quota");
        };
        const test = run(storage);
        await test.original.boot();
        test.submit();
        await test.original.end(update);
        expect(test.snapshots).toEqual([]);
        // Nothing is stored, so the page may not go without a question yet.
        expect(test.original.paused).toBe(true);
        expect(test.original.leaving).toBe(false);
        expect(test.prompts[0].actions).toEqual(
          test.events.map(({ clientEventId, space, instance }, i) => ({
            clientEventId,
            space,
            instance,
            label: "Action " + i,
          })),
        );
        // The person can close the list and ask for the page again.
        await test.original.reload();
        expect(test.prompts).toHaveLength(2);
        expect(test.prompts[1].actions).toEqual(test.prompts[0].actions);
        expect(test.snapshots).toEqual([]);
        test.prompts[0].proceed();
        expect(test.original.leaving).toBe(true);
        test.prompts[0].proceed();
        expect(test.snapshots).toHaveLength(1);
      },
    );
  }

  it("stores the actions on a later reload when the storage works again", async () => {
    const storage = disk();
    const { write } = storage;
    storage.write = () => {
      throw new Error("quota");
    };
    const test = run(storage);
    await test.original.boot();
    test.submit();
    await test.original.reload();
    expect(test.prompts).toHaveLength(1);
    expect(() => test.submit()).toThrow("paused");
    storage.write = write;
    expect(await test.original.reload()).toBe(true);
    expect(test.prompts).toHaveLength(1);
    expect(test.original.leaving).toBe(true);
    expect(test.snapshots).toHaveLength(1);
    expect(test.snapshots[0][0].map((r) => r.clientEventId))
      .toEqual(["e1", "e2", "e3"]);
  });

  it("stores the actions of a session that ended without an update, and loads the page once", async () => {
    const test = run(disk());
    await test.original.boot();
    test.submit();
    expect(await test.original.end({ kind: "closing", reason: "authority" }))
      .toBe(false);
    expect(test.snapshots).toEqual([]);
    expect(test.original.leaving).toBe(false);
    expect(await test.original.reload()).toBe(true);
    expect(test.original.leaving).toBe(true);
    expect(test.snapshots).toHaveLength(1);
    expect(test.snapshots[0][0].map((r) => r.bytes)).toEqual(
      test.events.map(encodeMessage),
    );
    // The page is being replaced already, with everything stored.
    expect(await test.original.reload()).toBe(true);
    expect(test.snapshots).toHaveLength(1);
  });

  describe("forget()", () => {
    const stored = (storage: ReturnType<typeof disk>) =>
      [...storage.queues.values()].map((queue) =>
        queue.map((action) => action.clientEventId)
      );

    const ids = ({ pending }: RowSession) =>
      new Set(pending.map((action) => action.clientEventId));

    it("gives up the actions of this page and of the pages before it, for good", async () => {
      const storage = disk();
      const test = run(storage);
      test.submit();
      await test.original.reload();
      const next = test.open();
      await next.boot();
      next.submit({ ...test.events[0], clientEventId: "e4" }, "Later");
      expect(await next.end({ kind: "closing", reason: "protocol" }))
        .toBe(false);
      expect(next.pending).toHaveLength(4);
      expect(stored(storage)).toEqual([["e1", "e2", "e3"]]);
      expect(next.unsaved.map((action) => action.clientEventId))
        .toEqual(["e4"]);

      let changes = 0;
      next.watch(() => changes++);
      await next.forget(ids(next));
      expect(next.pending).toEqual([]);
      expect(changes).toBe(1);
      expect(stored(storage)).toEqual([]);
      const { length } = test.sent;
      next.close();
      await test.open().boot();
      expect(test.sent).toHaveLength(length);
    });

    it("stores what is left before either of two reloads replaces the page", async () => {
      for (const forgetFirst of [true, false]) {
        const storage = disk();
        const test = run(storage);
        await test.original.boot();
        test.submit();
        const reload = () => test.original.reload();
        const forget = () => test.original.forget(new Set(["e3"]));
        const calls = forgetFirst
          ? [forget().then(reload), reload()]
          : [reload(), forget().then(reload)];
        expect(await Promise.all(calls)).toEqual([true, true]);
        expect(stored(storage)).toEqual([["e1", "e2"]]);
        expect(test.snapshots).toHaveLength(1);
      }
    });

    it("does not store again what the person gives up while a reload runs", async () => {
      const storage = disk();
      const test = run(storage);
      test.submit();
      await test.original.reload();
      const next = test.open();
      await next.boot();
      const removed = Promise.withResolvers<void>();
      const { update } = storage;
      storage.update = (key, change) =>
        removed.promise.then(() => update.call(storage, key, change));
      const reloading = next.reload();
      const forgetting = next.forget(new Set(["e1", "e2"]));
      await reloading;
      expect(test.snapshots.at(-1)![0].map((r) => r.clientEventId))
        .toEqual(["e3"]);
      removed.resolve();
      await forgetting;
      expect(stored(storage)).toEqual([["e3"]]);
    });

    it("can reload again after the build could not be verified", async () => {
      const storage = disk();
      const test = run(storage, true);
      test.submit();
      const calls = [test.original.reload(), test.original.reload()];
      for (const { status } of await Promise.allSettled(calls)) {
        expect(status).toBe("rejected");
      }
      expect(test.original.pending).toHaveLength(3);
      await expect(test.original.reload()).rejects.toThrow();
      test.original.close();
      expect(await test.original.reload()).toBe(false);
    });

    it("keeps what another page has stored under the same name", async () => {
      const storage = disk();
      const test = run(storage);
      test.submit();
      await test.original.reload();
      const [one, other] = [test.open(), test.open()];
      await one.boot();
      await other.boot();
      other.submit({ ...test.events[0], clientEventId: "e4" }, "Other");
      await other.reload();
      await one.forget(ids(one));
      expect(stored(storage)).toEqual([["e4"]]);
    });

    it("keeps what another page stores during the removal", async () => {
      const storage = disk();
      const test = run(storage);
      test.submit();
      await test.original.reload();
      const next = test.open();
      await next.boot();
      const [key, [first]] = [...storage.queues][0];
      const { read, update } = storage;
      // The other page writes as soon as this one leaves the record free.
      const other = () => {
        const records = storage.queues.get(key) ?? [];
        storage.queues.set(key, [...records, {
          ...first,
          clientEventId: "e4",
        }]);
      };
      storage.read = (name) => {
        const records = read(name);
        other();
        return records;
      };
      storage.update = (name, change) => {
        update.call({ ...storage, read }, name, change);
        other();
      };
      await next.forget(ids(next));
      expect(stored(storage)).toEqual([["e4"]]);
    });

    it("keeps an action that arrives while the person reads the list", async () => {
      const storage = disk();
      const test = run(storage);
      test.submit();
      await test.original.reload();
      const next = test.open();
      await next.boot();
      const listed = ids(next);
      next.submit({ ...test.events[0], clientEventId: "e4" }, "Late");
      await next.forget(listed);
      expect([...ids(next)]).toEqual(["e4"]);
      expect(stored(storage)).toEqual([]);
      await next.reload();
      expect(stored(storage)).toEqual([["e4"]]);
    });

    it("lists no action once the connection that carried it is lost", async () => {
      const test = run(disk());
      await test.original.boot();
      test.submit();
      expect(test.original.unread).toHaveLength(3);
      test.original.disconnected();
      expect(test.original.unread).toEqual([]);
      expect(test.original.pending).toHaveLength(3);
      expect(test.commits).toEqual(["e1", "e2", "e3"]);
    });

    it("sends an action that the page held back, after the others are given up", async () => {
      const test = run(disk());
      const { original, commits } = test;
      await original.boot();
      const names = Array.from(
        { length: EVENT_WINDOW + 1 },
        (_, i) => "f0" + i.toString(16).padStart(2, "0"),
      );
      for (const clientEventId of names) {
        original.submit({ ...test.events[0], clientEventId }, clientEventId);
      }
      expect(commits).toEqual(names.slice(0, EVENT_WINDOW));

      const listed = original.unread.map((action) => action.clientEventId);
      expect(listed).toEqual(names.slice(0, EVENT_WINDOW));
      await original.forget(new Set(listed));
      expect(commits).toHaveLength(EVENT_WINDOW);
      await original.reload();
      await test.open().boot();
      expect(commits).toEqual(names);
    });

    it("does not need the storage when nothing is stored", async () => {
      const storage = disk();
      const test = run(storage);
      storage.read = () => {
        throw new Error("Blocked");
      };
      await test.original.boot();
      test.submit();
      await test.original.forget(ids(test.original));
      expect(test.original.pending).toEqual([]);
    });

    it("keeps the actions when the storage cannot be changed", async () => {
      const storage = disk();
      const test = run(storage);
      test.submit();
      await test.original.reload();
      const next = test.open();
      await next.boot();
      storage.write = () => {
        throw new Error("Full");
      };
      await expect(next.forget(ids(next))).rejects.toThrow("Full");
      expect(next.pending).toHaveLength(3);
      expect(stored(storage)).toEqual([["e1", "e2", "e3"]]);
    });
  });

  it("keeps a replacement sender's edit while removing its saved copy", async () => {
    const storage = disk();
    const test = run(storage);
    test.submit();
    await test.original.reload();
    const next = test.open();
    await next.boot();
    const removing = next.drop("e3");
    next.submit(test.events[2], "Replacement");
    await removing;
    expect(next.pending.map((action) => action.clientEventId))
      .toEqual(["e1", "e2", "e3"]);
    const records = [...storage.queues.values()].flat();
    expect(records.map((action) => action.clientEventId)).toEqual(["e1", "e2"]);
  });

  it("finishes a journal write before removing an edit handed over during the write", async () => {
    const storage = disk();
    const test = run(storage);
    await test.original.boot();
    test.submit();
    const started = Promise.withResolvers<void>();
    const resume = Promise.withResolvers<void>();
    const write = storage.write;
    storage.write = async (key, records) => {
      started.resolve();
      await resume.promise;
      write(key, records);
    };
    const reload = test.original.reload();
    await started.promise;
    const removed = test.original.drop("e3");
    resume.resolve();
    await Promise.all([reload, removed]);
    expect(test.snapshots[0][0].map((event) => event.clientEventId))
      .toEqual(["e1", "e2"]);
    const records = [...storage.queues.values()].flat();
    expect(records.map((event) => event.clientEventId)).toEqual(["e1", "e2"]);
  });

  it("leaves an event that another sender takes over out of the journal", async () => {
    const test = run(disk());
    await test.original.boot();
    test.submit();
    let settled = false;
    test.original.hasPendingReplay(() => settled = true);
    test.original.beforeReload(() => {
      void test.original.drop("e3");
    });
    await test.original.end(updates[0]);
    expect(test.snapshots[0][0].map((r) => r.clientEventId))
      .toEqual(["e1", "e2"]);
    for (const id of ["e1", "e2"]) {
      expect(settled).toBe(false);
      await test.original.drop(id);
    }
    expect(settled).toBe(true);
    const next = test.open();
    await next.boot();
    expect(next.pending).toEqual([]);
  });

  it("leaves the session intact when the verified manifest names a tampered file (CONN-20)", async () => {
    const test = run(disk(), true);
    test.submit();
    expect(await test.original.end({ kind: "closing", reason: "authority" }))
      .toBe(false);
    await expect(test.original.end(updates[0])).rejects.toThrow(
      "digest mismatch",
    );
    expect(test.original.pending).toHaveLength(3);
    expect(test.snapshots).toEqual([]);
  });

  describe("a server that asks for a newer build again", () => {
    beforeEach(() => sessionStorage.clear());
    afterEach(() => sessionStorage.clear());

    it("loads each build once, and keeps the actions for the person's own reload (CONN-21)", async () => {
      const test = run(disk());
      test.submit();
      expect(await test.original.end(updates[0], claimUpdate)).toBe(true);
      expect(test.snapshots).toHaveLength(1);

      const next = test.open();
      await next.boot();
      for (const update of updates) {
        await expect(next.end(update, claimUpdate)).rejects.toThrow(
          AnotherVersionNeeded,
        );
      }
      expect(test.snapshots).toHaveLength(1);
      expect(next.pending).toHaveLength(3);
      expect(next.leaving).toBe(false);
      expect(await next.reload()).toBe(true);
      expect(test.snapshots).toHaveLength(2);
      expect(test.snapshots[1][0]).toHaveLength(3);
    });

    it("loads a build that the server lists later", async () => {
      await run(disk()).original.end(updates[0], claimUpdate);
      const { manifest } = run(disk()).server;
      const later = { ...manifest, identifier: "later" };
      const build = { manifest: later } as Parameters<typeof claimUpdate>[0];
      expect(() => claimUpdate(build)).not.toThrow();
      expect(() => claimUpdate(build)).toThrow(AnotherVersionNeeded);
    });

    it("stays on the page if the tab cannot record the build", async () => {
      const test = run(disk());
      test.submit();
      using _set = stub(Storage.prototype, "setItem", () => {
        throw new DOMException("Full", "QuotaExceededError");
      });
      await expect(test.original.end(updates[0], claimUpdate)).rejects.toThrow(
        AnotherVersionNeeded,
      );
      expect(test.snapshots).toEqual([]);
      expect(test.original.pending).toHaveLength(3);
    });
  });

  describe("a browser core that cannot read a plan", () => {
    const old = "/assets/old/commonfabric_core_wasm.wasm";
    beforeEach(() => sessionStorage.clear());
    afterEach(() => sessionStorage.clear());

    const unreadable = new Error("Refused", { cause: "invalid_plan" });
    const message = "This page needs another version of Common Fabric";
    /** Hands `error` to a page with the core at `core`, and tells what it does. */
    async function handled(
      session: RowSession,
      core = old,
      error: unknown = unreadable,
      readyState: number | null = WebSocket.OPEN,
    ) {
      const done: string[] = [];
      const connection = {
        socket: { readyState } as unknown as WebSocket,
        update() {
          done.push("update");
          return Promise.resolve();
        },
      };
      await session.errors(
        core,
        () => readyState === null ? undefined : connection,
        (error) => done.push(String(error)),
      )(error);
      return done;
    }

    it("loads a newer build once for each journal", async () => {
      const { original, peer, server } = run(disk());
      expect(await handled(original)).toEqual(["update"]);
      // The build did not help, so the page does not load it again.
      expect(await handled(original)).toEqual([
        expect.stringContaining(message),
      ]);
      const other = new RowSession(server, "actor", "other", peer, disk());
      expect(await handled(other)).toEqual(["update"]);
    });

    it("shows a message if the newest build has the same core", async () => {
      const { original, server } = run(disk());
      const { path } = server.manifest.files.find((f) =>
        f.name === "commonfabric_core_wasm.wasm"
      )!;
      expect(await handled(original, path)).toEqual([
        expect.stringContaining(message),
      ]);
    });

    it("shows a message if the newest build cannot be verified", async () => {
      const { original } = run(disk(), true);
      expect(await handled(original)).toEqual([
        expect.stringContaining(message),
      ]);
    });

    for (
      const [state, connection] of [
        ["has closed", null],
        ["reconnects", WebSocket.CLOSED],
      ] as const
    ) {
      it(`does nothing for a page that ${state}`, async () => {
        const { original } = run(disk());
        expect(await handled(original, old, unreadable, connection))
          .toEqual([]);
        // The page that follows it can still load the build.
        expect(await handled(original)).toEqual(["update"]);
        sessionStorage.clear();
        const { original: unverified } = run(disk(), true);
        expect(await handled(unverified, old, unreadable, connection))
          .toEqual([]);
      });
    }

    it("reports every other error as it is", async () => {
      const { original } = run(disk());
      expect(await handled(original, old, new Error("Other"))).toEqual([
        "Error: Other",
      ]);
    });

    it("ends its session as a server does that needs a newer build", async () => {
      const { server, device, socket, listening, welcome } = await handshake();
      const ended: string[] = [];
      const opening = connectDevice(
        server,
        device,
        device.principal,
        (message) => {
          ended.push(message.kind + " " + message.reason);
          return Promise.resolve();
        },
      );
      await listening;
      welcome();
      await (await opening).update();
      expect(ended).toEqual(["closing features"]);
      expect(socket.readyState).toBe(WebSocket.CLOSED);
    });
  });

  it("retains new actions in memory when private storage throws on read", async () => {
    const storage = disk();
    storage.read = () => {
      throw new TypeError("Storage disabled");
    };
    const test = run(storage);
    await test.original.boot();
    test.submit();
    await test.original.end(updates[0]);
    expect(test.snapshots).toEqual([]);
    expect(test.prompts[0].actions.map((action) => action.clientEventId))
      .toEqual(["e1", "e2", "e3"]);
  });

  it("reports a position regression and resubscribes without the stale image", async () => {
    const { original, order } = run(disk());
    await original.receive("aa", first(1n));
    const moved = await original.receive("aa", {
      ...first(1n),
      positions: { generation: 1n, space: 1n },
    });
    expect(moved).toBe(false);
    expect(order).toEqual(["regression aa", "fresh aa"]);
    expect(original.baseline("aa", 1)).toBeUndefined();
  });

  it("settles an action only after the frame has one generation", async () => {
    const { original, events } = run(disk());
    try {
      await original.boot();
      await original.receive("aa", first(1n));
      original.submit(events[0], "Edit");
      const frame = {
        ...first(1n),
        kind: "frame" as const,
        deltas: [1n, 2n].map((generation, index) => ({
          subId: index + 1,
          positions: { generation, space: 9n },
          delta: Uint8Array.of(5),
        })),
        outcomes: [{
          kind: "undisclosed" as const,
          generation: 1n,
          clientEventId: "e1",
        }],
      };
      await expect(original.receive("aa", frame)).rejects.toThrow(
        "Invalid store generation",
      );
      expect(original.pending).toHaveLength(1);
      await original.receive("aa", {
        ...frame,
        deltas: frame.deltas.slice(0, 1),
      });
      expect(original.pending).toEqual([]);
    } finally {
      original.close();
    }
  });

  it("follows the positions of a frame and drops refused and released baselines", async () => {
    const { original, order } = run(disk());
    for (const subId of [1, 2, 3]) {
      await original.receive("aa", first(1n, subId));
    }
    const moved = { generation: 1n, space: 9n };
    const applied = await original.receive("aa", {
      ...first(1n),
      kind: "frame",
      deltas: [{ subId: 1, positions: moved, delta: Uint8Array.of(5) }],
      refusals: [{ subId: 2, requestId: 7, code: "not-found" }],
      outcomes: [],
    });
    expect(applied).toBe(true);
    original.releaseBaseline("aa", 3);
    expect([1, 2, 3].map((subId) => original.baseline("aa", subId)))
      .toEqual([Uint8Array.of(77), undefined, undefined]);
    // The next image starts below the frame's position, so it is a regression.
    expect(
      await original.receive("aa", {
        ...first(1n),
        positions: { ...moved, space: 8n },
      }),
    ).toBe(false);
    expect(order).toEqual(["regression aa", "fresh aa"]);
  });

  for (const kind of ["first", "frame"]) {
    it(
      "discards all old baselines on a new `" + kind + "` generation (CONN-16)",
      async () => {
        const { original, submit, order } = run(disk());
        await original.receive("aa", first(1n));
        await original.receive("aa", first(1n, 2));
        await original.receive("bb", first(1n));
        submit();
        expect(original.baseline("aa", 1)).toEqual(Uint8Array.of(77));
        const changed = await original.receive(
          "aa",
          kind === "first" ? first(2n) : {
            ...first(2n),
            kind: "frame",
            deltas: [{
              subId: 1,
              positions: { generation: 2n, space: 1n },
              delta: Uint8Array.of(5),
            }],
            outcomes: [],
          },
        );
        expect(changed).toBe(false);
        expect(original.baseline("aa", 1)).toBeUndefined();
        expect(original.baseline("aa", 2)).toBeUndefined();
        expect(original.baseline("bb", 1)).toEqual(Uint8Array.of(77));
        expect(order.slice(-5)).toEqual([
          "generation aa",
          "fresh aa",
          "e1",
          "e2",
          "e3",
        ]);
      },
    );
  }
});

describe("T-SHARE-14 room creation", () => {
  it("reviews a grant to everyone and skips review for a private room", async () => {
    for (const subjects of [[], ["everyone"]]) {
      const steps: string[] = [];
      const step = (name: string) => {
        steps.push(name);
        return Promise.resolve();
      };
      await createRoom(
        {
          receipts: () => Promise.resolve(new Set<string>()),
          acknowledge: () => Promise.resolve(),
        },
        "01".repeat(32),
        subjects,
        {
          create: () => step("create"),
          install: () => Promise.resolve("root"),
          remaining() {
            steps.push("members");
            return Promise.resolve(subjects);
          },
          review: () => step("review"),
          grant: (subject) => step("grant/" + subject),
          record: () => step("record"),
          offer: () => step("offer"),
          callback: () => step("callback"),
        },
      );
      expect(steps).toEqual([
        "create",
        ...(subjects.length ? ["members", "review", "grant/everyone"] : []),
        "record",
        "callback",
      ]);
    }
  });

  for (
    const stop of [
      "intent",
      "create",
      "install",
      "grant/A",
      "grant/B",
      "directory",
      "offer/A",
      "offer/B",
      "callback",
    ]
  ) {
    it("resumes on a second device after " + stop, async () => {
      const receipts = new Set<string>();
      const events = new Map<string, string>();
      const granted = new Set<string>();
      const reviews: string[][] = [];
      let interrupted = false;
      const journal = {
        receipts: () => Promise.resolve(new Set(receipts)),
        acknowledge(_run: string, step: string) {
          receipts.add(step);
          return Promise.resolve();
        },
      };
      function send(step: string, id: string) {
        expect(events.get(step) ?? id).toBe(id);
        events.set(step, id);
        if (!interrupted && step === stop) {
          interrupted = true;
          throw new Error("Disconnected");
        }
        return Promise.resolve();
      }
      function client() {
        let approved = new Set<string>();
        return createRoom(journal, "01".repeat(32), ["A", "B"], {
          create: () => send("create", "signed-genesis"),
          async install(id) {
            await send("install", id("install"));
            return "root";
          },
          remaining: () =>
            Promise.resolve(["A", "B"].filter((s) => !granted.has(s))),
          review(subjects) {
            reviews.push([...subjects]);
            approved = new Set(subjects);
            return Promise.resolve();
          },
          grant(subject, event) {
            expect(approved.delete(subject)).toBe(true);
            granted.add(subject);
            return send("grant/" + subject, event);
          },
          record: (event) => send("directory", event),
          offer: (s, root, event) => {
            expect(root).toBe("root");
            return send("offer/" + s, event);
          },
          callback: (_, event) => send("callback", event),
        });
      }
      if (stop !== "intent") {
        await expect(client()).rejects.toThrow("Disconnected");
      }
      await client();
      expect([...events.keys()]).toEqual([
        "create",
        "install",
        "grant/A",
        "grant/B",
        "directory",
        "offer/A",
        "offer/B",
        "callback",
      ]);
      expect(new Set(events.values()).size).toBe(events.size);
      expect(reviews).toEqual(
        stop === "grant/A" ? [["A", "B"], ["B"]] : [["A", "B"]],
      );
      expect(receipts.has("complete")).toBe(true);
    });
  }

  it("retries busy refusals during genesis creation with fresh request IDs", async () => {
    const owner = new SigningKey();
    const sent: number[] = [];
    const messages: unknown[] = [];
    const waiters: Array<() => void> = [];
    const push = (msg: unknown) => {
      messages.push(msg);
      for (const wake of waiters.splice(0)) wake();
    };
    const fakeSocket = {
      readyState: WebSocket.OPEN,
      send(bytes: Bytes) {
        const decoded = decodeSpaceMessage(bytes);
        if (decoded.kind !== "create") {
          throw new Error("Expected create request");
        }
        sent.push(decoded.requestId);
        if (sent.length <= 2) {
          push({
            kind: "refusal",
            seq: BigInt(sent.length),
            subId: 0,
            requestId: decoded.requestId,
            reason: "busy",
            retryAfterMs: 5,
          });
        } else {
          push({
            kind: "created",
            seq: BigInt(sent.length),
            requestId: decoded.requestId,
            result: { kind: "created", spaceInstance: "11".repeat(32) },
          });
        }
      },
      addEventListener() {},
      removeEventListener() {},
    } as unknown as WebSocket;
    const fakeDriver = {
      messages,
      async receive(index: number) {
        while (messages.length <= index) {
          await new Promise<void>((resolve) => waiters.push(resolve));
        }
        return messages[index];
      },
    } as unknown as Parameters<typeof exchangeGenesis>[1];

    let nextId = 0xffff_ffff;
    const reply = await exchangeGenesis(
      fakeSocket,
      fakeDriver,
      {
        kind: "create",
        requestId: nextId--,
        genesis: signGenesis(owner, owner.did),
      },
      () => nextId--,
      { maxWaitMs: 5_000 },
    );
    expect(reply.kind).toBe("created");
    expect(sent).toEqual([0xffff_ffff, 0xffff_fffe, 0xffff_fffd]);
  });

  it("throws immediately on non-busy refusal and stops after busy retry budget", async () => {
    const owner = new SigningKey();
    // 1. Non-busy refusal throws without retrying.
    {
      let attempts = 0;
      const messages: unknown[] = [];
      const fakeSocket = {
        readyState: WebSocket.OPEN,
        send(bytes: Bytes) {
          attempts++;
          const decoded = decodeSpaceMessage(bytes);
          if (decoded.kind !== "create") throw new Error("Expected create");
          messages.push({
            kind: "refusal",
            seq: 1n,
            subId: 0,
            requestId: decoded.requestId,
            reason: "refused",
          });
        },
        addEventListener() {},
        removeEventListener() {},
      } as unknown as WebSocket;
      const fakeDriver = {
        messages,
        receive: (index: number) => Promise.resolve(messages[index]),
      } as unknown as Parameters<typeof exchangeGenesis>[1];
      await expect(
        exchangeGenesis(fakeSocket, fakeDriver, {
          kind: "create",
          requestId: 0xffff_ffff,
          genesis: signGenesis(owner, owner.did),
        }),
      ).rejects.toThrow("declined to create this space");
      expect(attempts).toBe(1);
    }

    // 2. Persistent busy refusals stop once maxWaitMs expires.
    {
      using time = new FakeTime();
      // `FakeTime` leaves the monotonic clock alone.
      using _now = stub(performance, "now", () => Date.now());
      const sent: number[] = [];
      const messages: unknown[] = [];
      const fakeSocket = {
        readyState: WebSocket.OPEN,
        send(bytes: Bytes) {
          sent.push(Date.now() - time.start);
          const decoded = decodeSpaceMessage(bytes);
          if (decoded.kind !== "create") throw new Error("Expected create");
          messages.push({
            kind: "refusal",
            seq: BigInt(sent.length),
            subId: 0,
            requestId: decoded.requestId,
            reason: "busy",
            retryAfterMs: 10,
          });
        },
        addEventListener() {},
        removeEventListener() {},
      } as unknown as WebSocket;
      const fakeDriver = {
        messages,
        receive: (index: number) => Promise.resolve(messages[index]),
      } as unknown as Parameters<typeof exchangeGenesis>[1];
      let waiting = true;
      const ended = expect(
        exchangeGenesis(
          fakeSocket,
          fakeDriver,
          {
            kind: "create",
            requestId: 0xffff_ffff,
            genesis: signGenesis(owner, owner.did),
          },
          undefined,
          { maxWaitMs: 35 },
        ),
      ).rejects.toThrow(DirectoryBusy).finally(() => waiting = false);
      while (waiting) {
        if (!await time.nextAsync() && waiting) {
          throw new Error("The client waits for an answer that never comes");
        }
      }
      await ended;
      expect(sent).toEqual([0, 10, 20, 30]);
      expect(Date.now() - time.start).toBe(35);
    }
  });

  it("retries busy Created results, rejects refused Created results, and bounds silent servers", async () => {
    const owner = new SigningKey();
    // 1. Created { result: { kind: "busy" } } retries until Created { result: { kind: "created" } }.
    {
      const sent: number[] = [];
      const messages: unknown[] = [];
      const waiters: Array<() => void> = [];
      const push = (msg: unknown) => {
        messages.push(msg);
        for (const wake of waiters.splice(0)) wake();
      };
      const fakeSocket = {
        readyState: WebSocket.OPEN,
        send(bytes: Bytes) {
          const decoded = decodeSpaceMessage(bytes);
          if (decoded.kind !== "create") throw new Error("Expected create");
          sent.push(decoded.requestId);
          push({
            kind: "created",
            seq: BigInt(sent.length),
            requestId: decoded.requestId,
            result: sent.length === 1 ? { kind: "busy", retryAfterMs: 5 } : {
              kind: "created",
              space: decoded.genesis.space,
              generation: 1n,
              spaceInstance: "22".repeat(32),
            },
          });
        },
        addEventListener() {},
        removeEventListener() {},
      } as unknown as WebSocket;
      const fakeDriver = {
        messages,
        async receive(index: number) {
          while (messages.length <= index) {
            await new Promise<void>((resolve) => waiters.push(resolve));
          }
          return messages[index];
        },
      } as unknown as Parameters<typeof exchangeGenesis>[1];

      let nextId = 0xffff_ffff;
      const reply = await exchangeGenesis(
        fakeSocket,
        fakeDriver,
        {
          kind: "create",
          requestId: nextId--,
          genesis: signGenesis(owner, owner.did),
        },
        () => nextId--,
        { maxWaitMs: 5_000 },
      );
      expect(reply.kind).toBe("created");
      expect(reply.result.kind).toBe("created");
      expect(sent).toEqual([0xffff_ffff, 0xffff_fffe]);
    }

    // 2. Created { result: { kind: "refused" } } throws immediately without retrying.
    {
      let attempts = 0;
      const messages: unknown[] = [];
      const fakeSocket = {
        readyState: WebSocket.OPEN,
        send(bytes: Bytes) {
          attempts++;
          const decoded = decodeSpaceMessage(bytes);
          if (decoded.kind !== "create") throw new Error("Expected create");
          messages.push({
            kind: "created",
            seq: 1n,
            requestId: decoded.requestId,
            result: { kind: "refused" },
          });
        },
        addEventListener() {},
        removeEventListener() {},
      } as unknown as WebSocket;
      const fakeDriver = {
        messages,
        receive: (index: number) => Promise.resolve(messages[index]),
      } as unknown as Parameters<typeof exchangeGenesis>[1];
      await expect(
        exchangeGenesis(fakeSocket, fakeDriver, {
          kind: "create",
          requestId: 0xffff_ffff,
          genesis: signGenesis(owner, owner.did),
        }),
      ).rejects.toThrow("declined to create this space");
      expect(attempts).toBe(1);
    }

    // 3. Silent server respects maxWaitMs deadline instead of hanging forever.
    {
      const fakeSocket = {
        readyState: WebSocket.OPEN,
        send() {},
        addEventListener() {},
        removeEventListener() {},
      } as unknown as WebSocket;
      const fakeDriver = {
        messages: [],
        receive: () => new Promise<never>(() => {}),
      } as unknown as Parameters<typeof exchangeGenesis>[1];
      await expect(
        exchangeGenesis(
          fakeSocket,
          fakeDriver,
          {
            kind: "create",
            requestId: 0xffff_ffff,
            genesis: signGenesis(owner, owner.did),
          },
          undefined,
          { maxWaitMs: 25 },
        ),
      ).rejects.toThrow("did not answer the space creation request");
    }

    // 4. Ignores unrelated replies, aborts retry backoff on socket close or
    //    already-closing socket, and rejects immediately when maxWaitMs <= 0.
    {
      const messages: unknown[] = [];
      const fakeSocket = {
        readyState: WebSocket.OPEN,
        send(bytes: Bytes) {
          const decoded = decodeSpaceMessage(bytes);
          if (decoded.kind !== "create") throw new Error("Expected create");
          messages.push({ kind: "frame", seq: 1n });
          messages.push({
            kind: "created",
            seq: 2n,
            requestId: decoded.requestId - 1,
            result: { kind: "refused" },
          });
          messages.push({
            kind: "created",
            seq: 3n,
            requestId: decoded.requestId,
            result: {
              kind: "created",
              space: decoded.genesis.space,
              generation: 1n,
              spaceInstance: "33".repeat(32),
            },
          });
        },
        addEventListener() {},
        removeEventListener() {},
      } as unknown as WebSocket;
      const fakeDriver = {
        messages,
        receive: (index: number) => Promise.resolve(messages[index]),
      } as unknown as Parameters<typeof exchangeGenesis>[1];
      const reply = await exchangeGenesis(fakeSocket, fakeDriver, {
        kind: "create",
        requestId: 0xffff_ffff,
        genesis: signGenesis(owner, owner.did),
      });
      expect(reply.result.kind).toBe("created");
    }
    {
      // Immediate zero budget hits receiveWithTimeout's remainingMs <= 0 guard.
      const fakeSocket = {
        readyState: WebSocket.OPEN,
        send() {},
        addEventListener() {},
        removeEventListener() {},
      } as unknown as WebSocket;
      const fakeDriver = {
        messages: [],
        receive: () => new Promise<never>(() => {}),
      } as unknown as Parameters<typeof exchangeGenesis>[1];
      await expect(
        exchangeGenesis(
          fakeSocket,
          fakeDriver,
          {
            kind: "create",
            requestId: 0xffff_ffff,
            genesis: signGenesis(owner, owner.did),
          },
          undefined,
          { maxWaitMs: 0 },
        ),
      ).rejects.toThrow("did not answer the space creation request");
    }
    {
      // Already-closing socket aborts retry backoff immediately.
      const messages: unknown[] = [];
      const fakeSocket = {
        readyState: WebSocket.CLOSED,
        send(bytes: Bytes) {
          const decoded = decodeSpaceMessage(bytes);
          if (decoded.kind !== "create") throw new Error("Expected create");
          messages.push({
            kind: "refusal",
            seq: 1n,
            subId: 0,
            requestId: decoded.requestId,
            reason: "busy",
            retryAfterMs: 1_000,
          });
        },
        addEventListener() {},
        removeEventListener() {},
      } as unknown as WebSocket;
      const fakeDriver = {
        messages,
        receive: (index: number) => Promise.resolve(messages[index]),
      } as unknown as Parameters<typeof exchangeGenesis>[1];
      await expect(
        exchangeGenesis(fakeSocket, fakeDriver, {
          kind: "create",
          requestId: 0xffff_ffff,
          genesis: signGenesis(owner, owner.did),
        }),
      ).rejects.toThrow("Connection closed");
    }
    {
      // Socket closing mid-backoff rejects immediately and clears the timer.
      const messages: unknown[] = [];
      const listeners = new Set<() => void>();
      const fakeSocket = {
        readyState: WebSocket.OPEN,
        send(bytes: Bytes) {
          const decoded = decodeSpaceMessage(bytes);
          if (decoded.kind !== "create") throw new Error("Expected create");
          messages.push({
            kind: "refusal",
            seq: 1n,
            subId: 0,
            requestId: decoded.requestId,
            reason: "busy",
            retryAfterMs: 5_000,
          });
        },
        addEventListener(type: string, fn: () => void) {
          if (type === "close") {
            listeners.add(fn);
            queueMicrotask(() => {
              for (const cb of [...listeners]) cb();
            });
          }
        },
        removeEventListener(type: string, fn: () => void) {
          if (type === "close") listeners.delete(fn);
        },
      } as unknown as WebSocket;
      const fakeDriver = {
        messages,
        receive: (index: number) => Promise.resolve(messages[index]),
      } as unknown as Parameters<typeof exchangeGenesis>[1];
      await expect(
        exchangeGenesis(fakeSocket, fakeDriver, {
          kind: "create",
          requestId: 0xffff_ffff,
          genesis: signGenesis(owner, owner.did),
        }),
      ).rejects.toThrow("Connection closed");
    }
  });
});
