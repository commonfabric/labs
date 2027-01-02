import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";

import { binaryRecords, recordBytes } from "@commonfabric/client/host";
import {
  type Bytes,
  decodeControl,
  encodeControl,
  encodeMessage,
  type FirstMessage,
  type Open,
} from "@commonfabric/client/protocol";
import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import {
  encodeDelegation,
  issueDelegation,
  SigningKey,
  welcomeStatement,
} from "../../client/src/identity/mod.ts";
import { writePlanTable } from "../../client/src/protocol/plan-table.ts";
import {
  decodeResolution,
  encodeResolution,
} from "../../client/src/protocol/resolve.ts";
import {
  connectDevice,
  DeviceIdentity,
  mountAddress,
  ServerUnavailable,
} from "../src/row/mod.ts";
import { deviceScope, spaceDigest } from "../src/row/device-identity.ts";
import { boundWelcome, deviceKeys, savedDevice } from "./device.fixture.ts";

const [seedKey, heldKey] = deviceKeys;
const offers = ["base", "held-plans"];
const plan = Uint8Array.of(1, 2, 3);
const hash = sha256(plan).toHex();
const whole = writePlanTable(new Map([[hash, plan]]));
const named = writePlanTable(new Map([[hash, new Uint8Array()]]));

/**
 * Waits one turn of the event loop. Without IndexedDB, the storage completes
 * within one.
 */
function turn() {
  return new Promise((resolve) => setTimeout(resolve));
}

/** A browser with a linked device, and the deployment that it opens. */
class Browser {
  /** The browser's storage, with nothing in the legacy text store. */
  readonly storage = { getItem: () => null, removeItem() {} };

  /** Every `open` that the deployment's server received. */
  readonly sent: Bytes[] = [];

  readonly #server = new SigningKey();

  /** Links a new device key to `person`, as signing in does. */
  link(person: SigningKey, lifetimeMs = 60_000) {
    return DeviceIdentity.link(
      this.storage,
      () => Promise.resolve(person),
      this.#server.did,
      BigInt(Date.now() + lifetimeMs),
      () => Promise.resolve(),
    );
  }

  /** Returns the record of a device with a seed, as an older build stores it. */
  seeded(person: SigningKey) {
    const deviceSeed = crypto.getRandomValues(new Uint8Array(32));
    const now = BigInt(Date.now());
    return {
      principal: person.did,
      deviceSeed,
      chain: [encodeDelegation(issueDelegation(person, {
        kind: "represents",
        delegate: new SigningKey(deviceSeed.slice()).did,
        scope: deviceScope,
        notBefore: now,
        expires: now + 60_000n,
        server: this.#server.did,
      }))],
    };
  }

  /** Links the key of a request to `person`, as a host does. */
  async accept(person: SigningKey) {
    const request = await DeviceIdentity.request(this.storage);
    const now = BigInt(Date.now());
    return await request.accept(
      encodeDelegation(issueDelegation(person, {
        kind: "represents",
        delegate: request.did,
        scope: deviceScope,
        notBefore: now,
        expires: now + 60_000n,
        server: this.#server.did,
      })),
      person.did,
    );
  }

  /**
   * Returns a deployment whose server offers `offered` to one session of
   * `device`, and finds no address.
   */
  #serve(device: DeviceIdentity, offered: string[]) {
    const nonce = new Uint8Array(16);
    const now = BigInt(Date.now());
    const listening = Promise.withResolvers<void>();
    const opened = Promise.withResolvers<Open>();
    const key = this.#server;
    const { sent } = this;
    const deliver = (bytes: Bytes) => {
      socket.dispatchEvent(new MessageEvent("message", { data: bytes.buffer }));
    };
    class Peer extends EventTarget {
      set onmessage(listener: (event: Event) => void) {
        this.addEventListener("message", listener);
      }

      override addEventListener(
        ...args: Parameters<EventTarget["addEventListener"]>
      ) {
        super.addEventListener(...args);
        if (args[0] === "message") listening.resolve();
      }
    }
    const socket = Object.assign(new Peer(), {
      readyState: Number(WebSocket.OPEN),
      url: "wss://server.invalid/socket",
      close() {
        socket.readyState = WebSocket.CLOSED;
        socket.dispatchEvent(new CloseEvent("close"));
      },
      send(bytes: Bytes) {
        if (bytes[5] === 20) {
          const { requestId } = decodeResolution(bytes);
          const result = { kind: "notFound" } as const;
          deliver(
            encodeResolution({ kind: "resolved", requestId, seq: 1n, result }),
          );
        }
        // The other messages are subscriptions, which `page()` answers.
        if (bytes[5] !== 14) return;
        const open = decodeControl(bytes);
        sent.push(bytes);
        if (open.kind !== "open") throw new Error("Expected open");
        opened.resolve(open);
        deliver(encodeControl(boundWelcome(
          {
            kind: "welcome",
            principal: device.principal,
            expires: now + 30_000n,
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
        )));
      },
    });
    const deployment = {
      base: new URL("https://server.invalid/"),
      identity: key.did,
      channels: {
        inUse: false,
        open: () => Promise.resolve({ socket: socket as unknown as WebSocket }),
        refresh: () => Promise.resolve(),
        disconnect: () => socket.close(),
        close: () => socket.close(),
      },
    };
    const challenge = async () => {
      await listening.promise;
      // Here the connection takes longer than the read.
      await turn();
      deliver(encodeControl({
        kind: "challenge",
        identity: key.did,
        nonce,
        time: now,
        offers: offered,
        requires: [],
      }));
    };
    return {
      deployment,
      listening: listening.promise,
      challenge,
      opened: opened.promise,
      deliver,
    };
  }

  /** Opens a session that the server refuses for `reason`. */
  async refuse(
    device: DeviceIdentity,
    reason: "unavailable" | "authentication",
  ) {
    const { deployment, listening, deliver } = this.#serve(device, offers);
    const pending = connectDevice(
      deployment,
      device,
      device.principal,
      () => Promise.resolve(),
    );
    await listening;
    await turn();
    deliver(encodeControl({ kind: "refused", reason, features: [] }));
    await pending;
  }

  /**
   * Opens a session for the personal space of `device`'s principal, with a
   * server that offers `offered`.
   *
   * @returns The connection, the `open` that the server received, and a
   *   function that delivers a message.
   */
  async open(device: DeviceIdentity, offered = offers) {
    const { deployment, challenge, opened, deliver } = this.#serve(
      device,
      offered,
    );
    const pending = connectDevice(
      deployment,
      device,
      device.principal,
      () => Promise.resolve(),
    );
    await challenge();
    return { connection: await pending, open: await opened, deliver };
  }

  /** Mounts the address of `device`'s space, which the server does not find. */
  async visit(device: DeviceIdentity) {
    const { deployment, challenge } = this.#serve(device, offers);
    const element = { isConnected: true, replaceChildren() {} };
    const mounted = mountAddress(
      element as unknown as HTMLElement,
      "cf://server.invalid/" + device.principal,
      {
        deployment,
        device,
        assets: { worker: "/worker.js", wasm: "/core.wasm" },
      },
    );
    await challenge();
    await mounted;
  }

  /**
   * Opens a page whose plans the server sends as `table`, with its drawing of
   * the page as `drawing`.
   */
  async page(
    device: DeviceIdentity,
    table: Bytes,
    offered = offers,
    drawing = Uint8Array.of(8),
  ) {
    const { connection, open, deliver } = await this.open(device, offered);
    const space = spaceDigest(device.principal);
    const view = connection.engine.mount();
    const screen = view.open({
      space,
      instance: "33".repeat(32),
      view: 0,
      subId: 1,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 1 },
      includeChanges: true,
    });
    deliver(encodeMessage({
      kind: "first",
      seq: 1n,
      subId: view.subId,
      requestId: 1,
      generation: 7n,
      positions: { space: 5n, user: 6n },
      plans: table,
      identifiers: Uint8Array.of(4),
      labels: Uint8Array.of(5),
      rows: Uint8Array.of(6),
      supportRows: Uint8Array.of(7),
      changes: drawing,
    } as FirstMessage));
    const { plans, changes } = await screen;
    connection.keepPlans(space, plans);
    await turn();
    connection.socket.close();
    return { open, plans, changes };
  }

  /** Returns the keys and values of the records with plans. */
  async records() {
    const store = binaryRecords(this.storage);
    const list = await store.read("cf.row.plans");
    if (list === undefined) return [];
    if (!Array.isArray(list)) throw new Error("Expected a list");
    return await Promise.all(
      list.map(async (key) => [String(key), await store.read(key)] as const),
    );
  }
}

/** Returns the hashes that an `open` names. */
function claim(open: Open) {
  return open.heldPlans?.map((bytes) => bytes.toHex());
}

describe("held plans", () => {
  it("are named by the next page, which gets them from its storage", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());

    const first = await browser.page(device, whole);
    const second = await browser.page(device, named);

    expect(claim(first.open)).toBeUndefined();
    expect(first.open.understands).not.toContain("held-plans");
    expect(claim(second.open)).toEqual([hash]);
    expect(second.open.understands).toContain("held-plans");
    expect(second.plans).toEqual(whole);
  });

  it("leave each opening the drawing that the server sent with it", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);

    for (const drawing of [Uint8Array.of(9), Uint8Array.of(10, 11)]) {
      const page = await browser.page(device, named, offers, drawing);

      expect(claim(page.open)).toEqual([hash]);
      expect(page.open.understands).toContain("first-drawing");
      expect(page.plans).toEqual(whole);
      expect(page.changes).toEqual(drawing);
    }
    // The storage has the plans alone, so no page can show an earlier drawing.
    expect((await browser.records()).map(([, record]) => record)).toEqual([
      whole,
    ]);
  });

  it("are read before the page knows its deployment", async () => {
    const browser = new Browser();
    const person = new SigningKey();
    const device = await browser.link(person);
    const own = spaceDigest(person.did);
    await browser.page(device, whole);

    for (const [space, count] of [[undefined, 1], [own, 1], ["44", 0]]) {
      await DeviceIdentity.prepareKeptPlans(browser.storage, space as string);

      // Nothing awaits between the two.
      expect(device.keptPlans(own)?.hashes()).toHaveLength(Number(count));
    }
  });

  it("are named again after a server was unavailable, and not after it refused the device", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);

    await expect(browser.refuse(device, "unavailable")).rejects.toThrow(
      ServerUnavailable,
    );
    await turn();
    const { open, plans } = await browser.page(device, named);
    expect(claim(open)).toEqual([hash]);
    expect(plans).toEqual(whole);

    await expect(browser.refuse(device, "authentication")).rejects.toThrow(
      "Session ended (authentication)",
    );
    await turn();
    expect(claim((await browser.open(device)).open)).toBeUndefined();
    expect(await browser.records()).toEqual([]);
  });

  it("are not named to a server that does not offer the feature", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);

    const { open, plans } = await browser.page(device, whole, ["base"]);

    expect(claim(open)).toBeUndefined();
    expect(open.understands).not.toContain("held-plans");
    expect(plans).toEqual(whole);
  });

  it("are not named to another deployment than the one that sent them", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);
    const other = new Browser();

    await expect(other.open(device)).rejects.toThrow("for another server");

    expect(other.sent).toEqual([]);
  });

  it("are not named when they are damaged, and the page opens", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);
    const [[key]] = await browser.records();
    await binaryRecords(browser.storage).update(key, (record) => {
      if (!recordBytes(record)) throw new Error("Expected a table");
      record[record.length - 1] ^= 1;
      return record;
    });

    const { open, plans } = await browser.page(device, whole);

    expect(claim(open)).toBeUndefined();
    expect(plans).toEqual(whole);
    // That page repaired the entry.
    expect(claim((await browser.page(device, named)).open)).toEqual([hash]);
  });

  it("are not stored when the link cannot be read, and the page stays open", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await binaryRecords(browser.storage).write(heldKey, {
      chain: [Uint8Array.of(1)],
    });
    using warn = stub(console, "warn");

    const { plans } = await browser.page(device, whole);

    expect(plans).toEqual(whole);
    expect(await browser.records()).toEqual([]);
    expect(warn.calls.map(({ args }) => args[0])).toEqual([
      "Cannot keep the plans",
    ]);
  });

  it("are not stored when the saved record has no link", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await binaryRecords(browser.storage).write(heldKey, {
      chain: [],
    });

    const { plans } = await browser.page(device, whole);

    expect(plans).toEqual(whole);
    expect(await browser.records()).toEqual([]);
  });

  it("are not stored for a page of another space than the session's", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    const { connection } = await browser.open(device);

    connection.keepPlans("44".repeat(32), whole);
    await turn();

    expect(await browser.records()).toEqual([]);
  });

  it("stay when a key that the browser holds replaces the saved seed", async () => {
    const browser = new Browser();
    const person = new SigningKey();
    const seeded = browser.seeded(person);
    const records = binaryRecords(browser.storage);
    await records.write(seedKey, structuredClone(seeded));
    const device = await DeviceIdentity.restore(browser.storage);
    await browser.page(device!, whole);
    await records.updateAll(deviceKeys, () => [seeded, undefined]);

    const again = await DeviceIdentity.restore(browser.storage);

    // `savedDevice()` refuses a record that still has a seed.
    expect((await savedDevice(browser.storage)).principal).toBe(person.did);
    expect(claim((await browser.page(again!, named)).open)).toEqual([hash]);
  });

  it("stay when the link is renewed", async () => {
    const browser = new Browser();
    const person = new SigningKey();
    const device = await browser.link(person);
    await browser.page(device, whole);

    await device.accept(encodeDelegation(issueDelegation(person, {
      kind: "represents",
      delegate: device.did,
      scope: deviceScope,
      // The device's clock follows the server's, which can be behind.
      notBefore: BigInt(Date.now() - 10_000),
      expires: device.expires + 60_000n,
      server: device.server,
    })));

    const restored = await DeviceIdentity.restore(browser.storage);
    expect(restored?.expires).toBe(device.expires);
    expect(claim((await browser.page(restored!, named)).open)).toEqual([hash]);
  });

  for (const act of ["out", "in"] as const) {
    it(`are removed after an older build signed a person ${act}`, async () => {
      const browser = new Browser();
      const before = await browser.link(new SigningKey());
      await browser.page(before, whole);
      const person = new SigningKey();
      // That build knows one record, and no plans.
      await binaryRecords(browser.storage).write(
        seedKey,
        act === "in" ? browser.seeded(person) : undefined,
      );
      const [[key]] = await browser.records();

      const device = await DeviceIdentity.restore(browser.storage);

      expect(device?.principal).toBe(act === "in" ? person.did : undefined);
      expect(await binaryRecords(browser.storage).read(key)).toBeUndefined();
      // A tab of the earlier person is still open.
      await browser.page(before, whole);
      expect(await browser.records()).toEqual([]);
    });
  }

  it("are removed when the link is removed", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);
    const [[key]] = await browser.records();

    await DeviceIdentity.unlink(browser.storage);

    expect(await browser.records()).toEqual([]);
    expect(await binaryRecords(browser.storage).read(key)).toBeUndefined();
    // A tab that is still open cannot bring them back.
    await browser.page(device, whole);
    expect(await browser.records()).toEqual([]);
  });

  for (const way of ["link", "accept"] as const) {
    it(`are removed when \`${way}()\` signs another person in`, async () => {
      const browser = new Browser();
      const before = await browser.link(new SigningKey());
      await browser.page(before, whole);
      const [[key]] = await browser.records();
      const person = new SigningKey();

      const device = await browser[way](person);

      expect((await savedDevice(browser.storage)).principal).toBe(person.did);
      expect(await binaryRecords(browser.storage).read(key)).toBeUndefined();
      await browser.page(before, whole);
      expect(await browser.records()).toEqual([]);
      const { open } = await browser.page(device, whole);
      expect(claim(open)).toBeUndefined();
    });
  }

  it("are removed when the saved link has expired", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);

    const restored = await DeviceIdentity.restore(
      browser.storage,
      () => device.expires,
    );

    expect(restored).toBeUndefined();
    expect(await browser.records()).toEqual([]);
  });

  it("are removed when the server withdraws the session's authority", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);
    const { deliver } = await browser.open(device);

    deliver(encodeControl({ kind: "closing", reason: "authority" }));
    await turn();

    expect(await browser.records()).toEqual([]);
  });

  it("are removed when the server refuses a view, and an earlier tab adds none", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);
    const space = spaceDigest(device.principal);
    const earlier = await browser.open(device);
    const { connection, deliver } = await browser.open(device);
    const { subId } = connection.engine.mount();

    deliver(encodeMessage({
      kind: "refusal",
      seq: 1n,
      subId,
      requestId: 1,
      reason: "refused",
      code: "not-found",
    }));
    await turn();
    connection.keepPlans(space, whole);
    earlier.connection.keepPlans(space, whole);
    await turn();

    expect(await browser.records()).toEqual([]);
    // A person who has access again starts from nothing.
    expect(claim((await browser.page(device, whole)).open)).toBeUndefined();
    expect(await browser.records()).toHaveLength(1);
  });

  it("removes only the inline space's plans on a refusal after reconnect", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    const space = "44".repeat(32);
    await device.keptPlans(space)!.keep(whole);
    await browser.page(device, whole);
    expect(await browser.records()).toHaveLength(2);
    const { connection, deliver } = await browser.open(device);
    const view = connection.engine.mount();
    view.adopt({
      kind: "subscribe",
      requestId: 1,
      space,
      view: 0,
      subId: view.subId,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 1 },
      heldPlanHashes: [],
      includeChanges: true,
    });

    deliver(encodeMessage({
      kind: "refusal",
      seq: 1n,
      subId: view.subId,
      requestId: 1,
      reason: "refused",
      code: "not-found",
    }));
    await turn();

    expect(await browser.records()).toHaveLength(1);
    expect(claim((await browser.page(device, named)).open)).toEqual([hash]);
  });

  it("are removed when the server does not find the page's address", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);

    await expect(browser.visit(device)).rejects.toThrow(
      "This page does not exist, or you cannot open it.",
    );
    await turn();

    expect(await browser.records()).toEqual([]);
  });

  it("stay when the server closes the session for another reason", async () => {
    const browser = new Browser();
    const device = await browser.link(new SigningKey());
    await browser.page(device, whole);
    const { deliver } = await browser.open(device);

    deliver(encodeControl({ kind: "closing", reason: "features" }));
    await turn();

    expect(await browser.records()).toHaveLength(1);
  });
});
