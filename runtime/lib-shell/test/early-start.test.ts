import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";
import {
  type Bytes,
  decodeControl,
  encodeControl,
} from "@commonfabric/client/protocol";

import {
  descriptionStatement,
  SigningKey,
} from "../../client/src/identity/mod.ts";
import { joseToBeSigned, jws } from "../../client/src/protocol/jose.ts";
import { writePlanTable } from "../../client/src/protocol/plan-table.ts";
import { browserDeployment } from "../src/row/reload.ts";
import { connectDevice } from "../src/row/connection.ts";
import { DeviceIdentity, spaceDigest } from "../src/row/device-identity.ts";
import { startEarly } from "../src/row/early-start.ts";

const origin = new URL("https://server.invalid/");
const assets = { worker: "/worker.js", wasm: "/core.wasm" };

/** A server's description of `socket`, signed by `key` in the name of `did`. */
function description(key: SigningKey, did = key.did, socket = "/ws") {
  const body = {
    socket,
    requires: ["base"],
    builds: [],
    identity: did,
    validFor: 60_000,
  };
  const signature = key.sign(
    joseToBeSigned(descriptionStatement(origin.host, body)),
  );
  return {
    origin: origin.origin,
    received: performance.now(),
    date: Date.now(),
    body: JSON.stringify({ ...body, ...jws(signature, key.publicKey) }),
  };
}

/** Replaces the page's sockets and workers by ones that record their use. */
function page() {
  const { WebSocket: Socket, Worker: PageWorker } = globalThis;
  const sockets: ReturnType<typeof open>[] = [];
  const workers: ReturnType<typeof start>[] = [];
  const start = (url: string) => ({
    url,
    onerror: undefined as ((error: Event) => void) | undefined,
    postMessage() {},
    terminate() {},
  });
  function open(url: string) {
    const socket = Object.assign(new EventTarget(), {
      url,
      readyState: Number(Socket.OPEN),
      sent: [] as Bytes[],
      send(bytes: Bytes) {
        socket.sent.push(bytes);
        socket.dispatchEvent(new Event("sent"));
      },
      close() {
        if (socket.readyState === Socket.CLOSED) return;
        socket.readyState = Socket.CLOSED;
        socket.dispatchEvent(new CloseEvent("close"));
      },
    });
    return socket;
  }
  globalThis.WebSocket = new Proxy(Socket, {
    construct(_, [url]) {
      const socket = open(String(url));
      sockets.push(socket);
      return socket;
    },
  });
  globalThis.Worker = new Proxy(PageWorker, {
    construct(_, [url]) {
      const worker = start(String(url));
      workers.push(worker);
      return worker;
    },
  });
  return {
    sockets,
    workers,
    /** Sends the challenge of the server that `identity` names. */
    challenge(identity: string) {
      const message = encodeControl({
        kind: "challenge",
        identity,
        nonce: new Uint8Array(16),
        time: BigInt(Date.now()),
        offers: ["base"],
        requires: [],
      });
      sockets[0].dispatchEvent(
        new MessageEvent("message", { data: message.buffer }),
      );
    },
    [Symbol.dispose]() {
      globalThis.WebSocket = Socket;
      globalThis.Worker = PageWorker;
    },
  };
}

/** Links a device of a new person to the deployment `did`. */
function link(did: string) {
  const root = new SigningKey();
  const saved = new Map<string, string>();
  return DeviceIdentity.link(
    {
      getItem: (key: string) => saved.get(key) ?? null,
      removeItem: (key: string) => void saved.delete(key),
    },
    () => Promise.resolve(root),
    did,
    BigInt(Date.now() + 60_000),
    () => Promise.resolve(),
  );
}

describe("startEarly()", () => {
  it("requests the socket and the worker before a description arrives", () => {
    using started = page();
    const { sockets } = startEarly(origin, assets);

    expect(started.sockets.map(({ url }) => url)).toEqual([
      "wss://server.invalid/ws",
    ]);
    expect(started.workers.map(({ url }) => url)).toEqual([
      "https://server.invalid/worker.js",
    ]);
    sockets.close();
  });

  it("starts the worker alone for a page that opens no device session", () => {
    using started = page();
    const { sockets } = startEarly(origin, assets, false);

    expect(started.sockets).toEqual([]);
    expect(started.workers).toHaveLength(1);
    sockets.close();
  });

  it("loads the core beside the worker's script where its path names the content", () => {
    using _ = page();
    const { fetch } = globalThis;
    const loaded: string[] = [];
    globalThis.fetch = (url) => {
      loaded.push(String(url));
      return Promise.resolve(new Response());
    };
    const wasm = `/assets/${"0".repeat(64)}/commonfabric_core_wasm.wasm`;
    try {
      startEarly(origin, assets).sockets.close();
      startEarly(origin, { ...assets, wasm }).sockets.close();
    } finally {
      globalThis.fetch = fetch;
    }

    expect(loaded).toEqual([new URL(wasm, origin).href]);
  });

  it("starts where the browser blocks storage", () => {
    using started = page();
    const storage = Object.getOwnPropertyDescriptor(
      globalThis,
      "localStorage",
    )!;
    Object.defineProperty(globalThis, "localStorage", {
      configurable: true,
      get() {
        throw new DOMException("Blocked", "SecurityError");
      },
    });
    try {
      startEarly(origin, assets).sockets.close();
    } finally {
      Object.defineProperty(globalThis, "localStorage", storage);
    }

    expect(started.workers).toHaveLength(1);
  });

  it("reads the plans that the device kept for the page's space", async () => {
    using _ = page();
    const { did } = new SigningKey();
    const space = new SigningKey().did;
    const root = new SigningKey();
    const device = await DeviceIdentity.link(
      localStorage,
      () => Promise.resolve(root),
      did,
      BigInt(Date.now() + 60_000),
      () => Promise.resolve(),
    );
    try {
      const plan = Uint8Array.of(1, 2, 3);
      const plans = new Map([[sha256(plan).toHex(), plan]]);
      for (const kept of [space, root.did]) {
        await device.keptPlans(spaceDigest(kept))?.keep(writePlanTable(plans));
      }

      for (const [opened, named] of [[space, space], [undefined, root.did]]) {
        startEarly(origin, assets, true, opened).sockets.close();
        await new Promise((resolve) => setTimeout(resolve));

        // A challenge that the prepared connection holds arrives at once.
        const kept = device.keptPlans(spaceDigest(named!));
        expect(kept?.hashes()).toHaveLength(1);
      }
    } finally {
      await DeviceIdentity.unlink(localStorage);
    }
  });

  it("opens the key storage at once", () => {
    using _ = page();
    const opened: string[] = [];
    const storage = Object.getOwnPropertyDescriptor(globalThis, "indexedDB");
    Object.defineProperty(globalThis, "indexedDB", {
      configurable: true,
      value: {
        open(name: string) {
          opened.push(name);
          return {};
        },
      },
    });
    try {
      startEarly(origin, assets).sockets.close();
    } finally {
      if (storage) Object.defineProperty(globalThis, "indexedDB", storage);
      else Reflect.deleteProperty(globalThis, "indexedDB");
    }

    expect(opened).toEqual(["cf.row"]);
  });

  it("leaves a refused socket and worker to the session and the view", () => {
    using _ = page();
    const refuse = {
      construct() {
        throw new DOMException("Refused", "SecurityError");
      },
    };
    globalThis.WebSocket = new Proxy(WebSocket, refuse);
    globalThis.Worker = new Proxy(Worker, refuse);
    const early = startEarly(origin, assets);

    expect(early.assets.startedWorker?.()).toBeUndefined();
    expect(() => early.sockets.open(new URL("wss://server.invalid/ws")))
      .toThrow("Refused");
    early.sockets.close();
  });

  it("hands the worker to one view", () => {
    using _ = page();
    const early = startEarly(origin, assets);

    expect(early.assets.startedWorker?.()).toBeDefined();
    expect(early.assets.startedWorker?.()).toBeUndefined();
    early.sockets.close();
  });

  it("hands over no worker that failed to load", () => {
    using started = page();
    const early = startEarly(origin, assets);
    started.workers[0].onerror!(new Event("error"));

    expect(early.assets.startedWorker?.()).toBeUndefined();
    early.sockets.close();
  });

  it("sends the proof on the early socket once the description is verified", async () => {
    using started = page();
    const key = new SigningKey();
    const device = await link(key.did);
    const { sockets } = startEarly(origin, assets);
    const before = performance.now();
    started.challenge(key.did);
    const after = performance.now();
    const [socket] = started.sockets;
    const server = await browserDeployment(
      origin,
      undefined,
      description(key),
      sockets,
    );
    expect(socket.sent).toEqual([]);

    // The device's clock counts from the arrival of the challenge.
    const open = device.open.bind(device);
    let arrived: number | undefined;
    device.open = (...args) => {
      arrived = args[6];
      return open(...args);
    };

    const sent = new Promise((resolve) =>
      socket.addEventListener("sent", resolve, { once: true })
    );
    const opening = connectDevice(
      server,
      device,
      device.principal,
      () => Promise.resolve(),
    );
    const failed = expect(opening).rejects.toThrow("Connection closed");
    await Promise.race([sent, opening]);
    expect(socket.sent.map((bytes) => decodeControl(bytes).kind)).toEqual([
      "open",
    ]);
    expect(started.sockets).toHaveLength(1);
    expect(arrived).toBeGreaterThanOrEqual(before);
    expect(arrived).toBeLessThanOrEqual(after);
    server.channels!.close();
    await failed;
  });

  it("gives no proof to a server whose description has a wrong signature", async () => {
    const pinned = new SigningKey();
    const other = new SigningKey();
    for (
      const [signed, pin] of [
        // Another key signs in the name of the pinned one.
        [description(other, pinned.did), undefined],
        // Another deployment answers at the pinned one's address.
        [description(other), pinned.did],
      ] as const
    ) {
      using started = page();
      const { sockets } = startEarly(origin, assets);
      started.challenge(pinned.did);

      await expect(browserDeployment(origin, pin, signed, sockets)).rejects
        .toThrow("Invalid server description signature");
      const [socket] = started.sockets;
      expect(socket.sent).toEqual([]);
      expect(socket.readyState).toBe(WebSocket.CLOSED);
    }
  });

  it("closes the early socket where the description states another address", async () => {
    using started = page();
    const key = new SigningKey();
    const { sockets } = startEarly(origin, assets);
    started.challenge(key.did);
    const server = await browserDeployment(
      origin,
      undefined,
      description(key, key.did, "/elsewhere"),
      sockets,
    );
    await server.channels!.open();

    const [early, stated] = started.sockets;
    expect(early.sent).toEqual([]);
    expect(early.readyState).toBe(WebSocket.CLOSED);
    expect(stated.url).toBe("wss://server.invalid/elsewhere");
    server.channels!.close();
  });
});
