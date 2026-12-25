import { boundWelcome, savedDevice } from "./device.fixture.ts";
import type { PendingEvents } from "../../client/src/host/pending-events.ts";
import { changedReview } from "@commonfabric/client";
import { holderLocation, refusalMessage } from "../src/row/mount.ts";
import { binaryRecords } from "@commonfabric/client/host";
import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { sha256 } from "@commonfabric/content-hash";
import {
  type Bytes,
  coseToBeSigned,
  decodeClientMessage,
  decodeControl,
  decodeSpaceMessage,
  type Described,
  encodeControl,
  encodeMessage,
  type EndSession,
  type EventMessage,
  type EventOutcome,
  type FirstMessage,
  joseToBeSigned,
  jws,
  readCoseSign1,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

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
  browserDeployment,
  connectDevice,
  createRoom,
  deviceChannel,
  DeviceHandshakeInterrupted,
  DeviceIdentity,
  DirectoryBusy,
  exchangeGenesis,
  guestChannel,
  hostChannel,
  interfaceView,
  mountAddress,
  type RecoveryPeer,
  RowSession,
  signGenesis,
  type UnconfirmedAction,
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
      if (open.kind !== "open" || open.clientKind !== "engine") {
        throw new Error("Expected engine proof");
      }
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

/** Ends of a session that a newer build does not repair. */
const endings = [
  { kind: "refused", reason: "unavailable", features: [], retryAfterMs: 5 },
  { kind: "refused", reason: "authentication", features: [] },
  { kind: "refused", reason: "features", features: ["next"] },
  { kind: "closing", reason: "authority" },
  { kind: "closing", reason: "expired" },
] satisfies EndSession[];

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
  const open = (principal = "actor") =>
    new RowSession(server, principal, "tab", peer, storage);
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

describe("Compiled-row shell", () => {
  it("explains a changed page and keeps server guard details private", () => {
    expect(refusalMessage(changedReview)).toBe(
      "The page changed before this action arrived. Check the page and try again.",
    );
    expect(refusalMessage({ class: "guard", detail: "private" })).toBe(
      "The action could not be completed (guard).",
    );
    expect(refusalMessage({ class: "handler", detail: "Choose a room" })).toBe(
      "Choose a room",
    );
    expect(refusalMessage({ class: "policy" })).toBe(
      "This action is not allowed by the space’s policy.",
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
      const { socket: old } = await deviceChannel(server);
      let attempts = 0;
      globalThis.fetch = (input) =>
        ++attempts === 1
          ? Promise.reject(new TypeError("Offline"))
          : original.request(input);
      const refresh = channels.refresh();
      expect(channels.refresh()).toBe(refresh);
      expect(old.readyState).toBe(WebSocket.CLOSED);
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
    expect(data.deviceSeed).not.toEqual(seed);
    const device = new SigningKey(data.deviceSeed);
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
    const handshake = restored.open(origin, server.did, {
      kind: "challenge",
      identity: server.did,
      nonce,
      time: link.notBefore + 1000n,
      offers: ["base"],
      requires: [],
    }, browserSupport);
    const open = decodeControl(encodeControl(handshake.message));
    if (open.kind !== "open") throw new Error("Expected open");
    expect(open.chain).toEqual(
      records.map((record) => detachDelegation(record).statement),
    );
    expect(open.keys).toEqual([root.publicKey]);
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
        restored.renew(nonce).signature,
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
    storage.setItem(
      key,
      JSON.stringify({
        ...data,
        deviceSeed: data.deviceSeed.toHex(),
        chain: [records[0].toBase64()],
      }),
    );
    expect((await DeviceIdentity.restore(storage))?.principal).toBe(root.did);
    expect(storage.getItem(key)).toBeNull();
    expect(await savedDevice(storage)).toEqual(data);
    await binaryRecords(storage).write(key, { ...data, deviceSeed: seed });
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
        expect(test.prompts[0].actions).toEqual(
          test.events.map(({ clientEventId, space, instance }, i) => ({
            clientEventId,
            space,
            instance,
            label: "Action " + i,
          })),
        );
        test.prompts[0].proceed();
        test.prompts[0].proceed();
        expect(test.snapshots).toHaveLength(1);
      },
    );
  }

  for (const ending of endings) {
    const name = ending.kind + " " + ending.reason;
    it(
      "saves three actions and asks for each outcome before it sends one after `" +
        name + "` (T-CONN-10)",
      async () => {
        const storage = disk();
        const test = run(storage);
        await test.original.boot();
        test.submit();
        const wire = test.events.map(encodeMessage);
        expect(await test.original.end(ending)).toBe(false);
        expect([...storage.queues.values()].map((q) => q.map((r) => r.bytes)))
          .toEqual([wire]);
        expect(test.original.kept).toBe(3);
        expect(() => test.submit()).toThrow("paused");
        // The session has ended, so a later notice installs no build.
        expect(await test.original.end(updates[0])).toBe(false);
        expect(test.snapshots).toEqual([]);
        expect(test.prompts).toEqual([]);

        // Another principal in the same tab neither sees nor sends them.
        test.sent.length = 0;
        const stranger = test.open("stranger");
        await stranger.boot();
        expect(stranger.pending).toEqual([]);
        expect(test.sent).toEqual([]);

        // The server refuses the next session of the same principal too.
        const refused = test.open();
        await refused.end({
          kind: "refused",
          reason: "authentication",
          features: [],
        });
        expect([...storage.queues.values()].map((q) => q.map((r) => r.bytes)))
          .toEqual([wire]);

        // The server ran the first action, and its receipt was lost.
        test.peer.queryOutcome = ({ clientEventId, createdAtMs }) => {
          test.order.push("ask " + clientEventId);
          return Promise.resolve(
            clientEventId === "e1"
              ? {
                kind: "found",
                outcome: { kind: "undisclosed", generation: 1n, clientEventId },
              }
              : {
                kind: "not-recorded",
                generation: 1n,
                trimmedBeforeMs: BigInt(createdAtMs) - 1n,
              },
          );
        };
        test.order.length = 0;
        const next = test.open();
        await next.boot();
        expect(test.order).toEqual([
          "connect actor",
          "fresh all",
          "ask e1",
          "ask e2",
          "ask e3",
          "e2",
          "e3",
        ]);
        expect(test.sent).toEqual(wire.slice(1));
        for (const receipt of test.receipts.values()) {
          await next.settle(receipt);
        }
        expect(next.pending).toEqual([]);
        expect(storage.queues.size).toBe(0);
      },
    );

    it(
      "names three actions that cannot be saved and waits after `" + name +
        "` (T-CONN-10)",
      async () => {
        const storage = disk();
        storage.write = () => {
          throw new Error("quota");
        };
        const test = run(storage);
        const prompted = Promise.withResolvers<void>();
        const { warn } = test.peer;
        test.peer.warn = (actions, proceed) => {
          warn(actions, proceed);
          prompted.resolve();
        };
        await test.original.boot();
        test.submit();
        let ended: boolean | undefined;
        const settled = test.original.end(ending).then((replacing) => {
          ended = replacing;
        });
        await Promise.race([prompted.promise, settled]);
        expect(test.prompts.map((p) => p.actions.map((a) => a.label))).toEqual([
          ["Action 0", "Action 1", "Action 2"],
        ]);
        expect(ended).toBeUndefined();
        test.prompts[0].proceed();
        await settled;
        expect(ended).toBe(false);
        expect(test.original.kept).toBe(0);
      },
    );
  }

  it("ends without a prompt when storage fails and no action waits", async () => {
    const storage = disk();
    storage.write = () => {
      throw new Error("quota");
    };
    const test = run(storage);
    await test.original.boot();
    expect(await test.original.end(endings[0])).toBe(false);
    expect(test.prompts).toEqual([]);
  });

  it("saves the actions and installs nothing when the verified manifest names a tampered file (CONN-20)", async () => {
    const storage = disk();
    const test = run(storage, true);
    test.submit();
    expect(test.original.kept).toBe(0);
    await expect(test.original.end(updates[0])).rejects.toThrow(
      "digest mismatch",
    );
    expect(test.original.pending).toHaveLength(3);
    expect(test.original.kept).toBe(3);
    expect([...storage.queues.values()].map((queue) => queue.length))
      .toEqual([3]);
    expect(test.snapshots).toEqual([]);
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

  it("settles the actions, positions and refusals that a frame carries", async () => {
    const { original, submit, order } = run(disk());
    for (const subId of [1, 2, 3]) {
      await original.receive("aa", first(1n, subId));
    }
    submit();
    const frame = (space: bigint) => ({
      ...first(1n),
      kind: "frame" as const,
      deltas: [{
        subId: 1,
        positions: { generation: 1n, space },
        delta: Uint8Array.of(5),
      }],
      refusals: [{
        subId: 2,
        requestId: 1,
        code: "not-found" as const,
      }],
      outcomes: [{
        kind: "committed" as const,
        clientEventId: "e1",
        generation: 1n,
        positions: { space },
        result: { kind: "withheld" as const },
        minted: [],
      }],
    });
    expect(await original.receive("aa", frame(50n))).toBe(true);
    expect(original.pending.map((action) => action.clientEventId))
      .toEqual(["e2", "e3"]);
    expect(original.baseline("aa", 1)).toEqual(Uint8Array.of(77));
    expect(original.baseline("aa", 2)).toBeUndefined();
    original.releaseBaseline("aa", 3);
    expect(original.baseline("aa", 3)).toBeUndefined();

    // The position of the frame counts from now on.
    order.length = 0;
    expect(await original.receive("aa", frame(49n))).toBe(false);
    expect(order.slice(0, 2)).toEqual(["regression aa", "fresh aa"]);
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
      ).rejects.toThrow("Space operation refused");
      expect(attempts).toBe(1);
    }

    // 2. Persistent busy refusals stop once maxWaitMs expires.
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
            seq: BigInt(attempts),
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
          { maxWaitMs: 35 },
        ),
      ).rejects.toThrow(DirectoryBusy);
      expect(attempts).toBeGreaterThanOrEqual(2);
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
      ).rejects.toThrow("Space operation refused");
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
      ).rejects.toThrow("Space operation refused");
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
      ).rejects.toThrow("Space operation refused");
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
