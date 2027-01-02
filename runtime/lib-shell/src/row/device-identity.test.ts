import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";

import { describe, it } from "@commonfabric/test-support/test";

import { binaryRecords } from "@commonfabric/client/host";
import {
  type Bytes,
  coseToBeSigned,
  decodeControl,
  decodeSpaceMessage,
  encodeControl,
  genesisSigningBytes,
  readCoseSign1,
} from "@commonfabric/client/protocol";

import { browserSupport } from "../../../client/src/boot/manifest.ts";
import { RowDriver } from "../../../client/src/driver/mod.ts";
import { SessionSockets } from "../../../client/src/host/session-sockets.ts";
import { authenticateSocket } from "../../../client/src/host/transport.ts";
import {
  decodeDelegation,
  decodeDetachedDelegation,
  delegationBytes,
  detachDelegation,
  DeviceKey,
  didFromPublicKey,
  encodeDelegation,
  fullScope,
  issueDelegation,
  type Scope,
  SigningKey,
  verifyCose,
  welcomeStatement,
} from "../../../client/src/identity/mod.ts";
import {
  boundWelcome,
  boundWelcomeBytes,
  deviceKeys,
  savedDevice,
} from "../../test/device.fixture.ts";
import { reviewedAction } from "./confirmation.ts";
import {
  DeviceIdentity,
  deviceScope,
  newSpace,
  spaceDigest,
} from "./device-identity.ts";

const hour = 3_600_000n;

/** The deployment that every device here is linked to. */
const server = new SigningKey();

/** A storage port with nothing in the legacy text store. */
function storage() {
  return { getItem: () => null, removeItem: () => {} };
}

/** Signs a statement for `delegate` with `issuer`, overriding any part. */
function statement(
  issuer: SigningKey,
  delegate: string,
  start: bigint,
  parts: {
    kind?: "represents" | "acts-for";
    scope?: Scope;
    notBefore?: bigint;
    expires?: bigint | undefined;
    server?: string | undefined;
  } = {},
) {
  return encodeDelegation(issueDelegation(issuer, {
    kind: "represents",
    delegate,
    scope: deviceScope,
    notBefore: start,
    expires: start + hour,
    server: "expires" in parts && parts.expires === undefined
      ? undefined
      : server.did,
    ...parts,
  }));
}

/** Signs an expiring statement that names no server, as builds once did. */
function unboundStatement(
  issuer: SigningKey,
  delegate: string,
  start: bigint,
) {
  const link = {
    ...decodeDelegation(statement(issuer, delegate, start)),
    server: undefined,
  };
  const signature = issuer.sign(coseToBeSigned(delegationBytes(link)));
  return encodeDelegation({ ...link, signature });
}

describe("DeviceIdentity", () => {
  it("presents signed personal genesis only when enrolling a device", async () => {
    const root = new SigningKey();
    const port = storage();
    const start = BigInt(Date.now());
    const month = 30n * 24n * hour;
    const homeRoot = "ab".repeat(32);
    const open = async (device: DeviceIdentity) =>
      (await device.open(
        new URL("https://example.org"),
        server.did,
        {
          kind: "challenge",
          nonce: new Uint8Array(16),
          identity: server.did,
          time: start,
          offers: ["base"],
          requires: [],
        },
        undefined,
        undefined,
        homeRoot,
      )).message;
    const device = await DeviceIdentity.link(
      port,
      () => Promise.resolve(root),
      server.did,
      { lifetimeMs: month },
      () => Promise.resolve(),
      () => start,
      {
        async open(candidate) {
          expect(await DeviceIdentity.restore(port)).toBeUndefined();
          const sent = decodeControl(encodeControl(await open(candidate)));
          if (sent.kind !== "open" || !sent.home) {
            throw new Error("Missing Home");
          }
          expect(sent.chain).toHaveLength(1);
          // The link travels without its issuer's key, which `keys` holds.
          expect(sent.keys).toEqual([root.publicKey]);
          const link = decodeDetachedDelegation(
            sent.chain[0],
            () => root.publicKey,
          );
          expect([link.kind, link.issuer, link.delegate, link.expires])
            .toEqual([
              "represents",
              root.did,
              didFromPublicKey(sent.signingKey),
              start + month,
            ]);
          const create = decodeSpaceMessage(sent.home);
          if (create.kind !== "create") throw new Error("Missing genesis");
          const g = create.genesis;
          expect([g.space, g.firstOwner, g.root])
            .toEqual([spaceDigest(root.did), spaceDigest(root.did), homeRoot]);
          expect(verifyCose(
            Uint8Array.fromHex(g.spaceKey),
            genesisSigningBytes(g),
            readCoseSign1(Uint8Array.fromHex(g.signature)),
          )).toBe(root.did);
        },
      },
    );
    expect((await open(device)).home).toBeUndefined();
    expect((await DeviceIdentity.restore(port))?.did).toBe(device.did);
  });

  describe("the stored key", () => {
    /** Saves a device whose record holds a seed, as builds once stored it. */
    async function saveSeed(expires: bigint) {
      const person = new SigningKey();
      const port = storage();
      const deviceSeed = crypto.getRandomValues(new Uint8Array(32));
      const { did } = new SigningKey(deviceSeed);
      const chain = [
        statement(person, did, expires - hour, { scope: fullScope }),
      ];
      await binaryRecords(port).write("cf.row.device.v1", {
        principal: person.did,
        deviceSeed,
        chain,
      });
      return { chain, did, person, port };
    }

    it("replaces a saved seed with a held key under the same identifier", async () => {
      const start = BigInt(Date.now());
      const { chain, did, port } = await saveSeed(start + hour);

      const first = await DeviceIdentity.restore(port, () => start);
      const saved = await savedDevice(port);
      const second = await DeviceIdentity.restore(port, () => start);

      expect([first?.did, second?.did]).toEqual([did, did]);
      expect(saved.deviceKey.privateKey.extractable).toBe(false);
      expect(saved.chain).toEqual(chain);
    });

    /** Holds back the next key made from a seed until `resume` runs. */
    function pauseMigration() {
      const { importKey } = crypto.subtle;
      const reached = Promise.withResolvers<void>();
      const gate = Promise.withResolvers<void>();
      const stubbed = stub(
        crypto.subtle,
        "importKey",
        (async (...args: Parameters<typeof importKey>) => {
          reached.resolve();
          await gate.promise;
          return await importKey.apply(crypto.subtle, args);
        }) as typeof importKey,
      );
      return {
        reached: reached.promise,
        resume: () => gate.resolve(),
        [Symbol.dispose]: () => stubbed.restore(),
      };
    }

    it("keeps what another tab stored while the seed was read", async () => {
      const start = BigInt(Date.now());
      const { port } = await saveSeed(start + hour);
      using paused = pauseMigration();
      const restoring = DeviceIdentity.restore(port, () => start);
      await paused.reached;

      const linked = await DeviceIdentity.link(
        port,
        () => Promise.resolve(new SigningKey()),
        server.did,
        start + hour,
        () => Promise.resolve(),
        () => start,
      );
      paused.resume();
      await restoring;

      expect((await DeviceIdentity.restore(port, () => start))?.did)
        .toBe(linked.did);
    });

    it("keeps a renewal that another tab stored while the seed was read", async () => {
      const start = BigInt(Date.now());
      const { did, person, port } = await saveSeed(start + hour);
      const newer = statement(person, did, start + hour, { scope: fullScope });
      using paused = pauseMigration();
      const restoring = DeviceIdentity.restore(port, () => start);
      await paused.reached;

      await binaryRecords(port).update("cf.row.device.v1", (current) => ({
        ...current as Record<string, unknown>,
        chain: [newer],
      }));
      paused.resume();
      await restoring;

      expect((await savedDevice(port)).chain).toEqual([newer]);
    });

    it("replaces a seed that two tabs read at once", async () => {
      const start = BigInt(Date.now());
      const { did, port } = await saveSeed(start + hour);

      const devices = await Promise.all(
        [1, 2].map(() => DeviceIdentity.restore(port, () => start)),
      );

      expect(devices.map((device) => device?.did)).toEqual([did, did]);
      expect(DeviceKey.restore((await savedDevice(port)).deviceKey).did)
        .toBe(did);
    });

    /**
     * Opens the stored device as a build does that knows no held key: it reads
     * one key, stops at a record without a seed, and opens no expired link.
     */
    async function olderRestore(port: object, now = BigInt(Date.now())) {
      const data = await binaryRecords(port).read("cf.row.device.v1") as
        | { deviceSeed?: Bytes; chain: [Bytes] }
        | undefined;
      if (!data) return undefined;
      if (data.deviceSeed?.length !== 32) {
        throw new Error("Invalid stored device");
      }
      const { delegate, expires } = decodeDelegation(data.chain[0]);
      if (expires! <= now) return undefined;
      expect(new SigningKey(data.deviceSeed).did).toBe(delegate);
      return delegate;
    }

    /** Puts a held device where the first builds with held keys stored it. */
    async function saveHeldAtOlderKey(expires: bigint) {
      const saved = await saveSeed(expires);
      await DeviceIdentity.restore(saved.port, () => expires - hour);
      const held = await savedDevice(saved.port);
      await binaryRecords(saved.port).updateAll(
        deviceKeys,
        () => [held, undefined],
      );
      await expect(olderRestore(saved.port)).rejects.toThrow(
        "Invalid stored device",
      );
      return { ...saved, held };
    }

    it("leaves no device to an older build after a sign-in", async () => {
      const port = storage();
      const device = await DeviceIdentity.link(
        port,
        () => Promise.resolve(new SigningKey()),
        server.did,
        { lifetimeMs: hour },
        () => Promise.resolve(),
      );

      expect(await olderRestore(port)).toBeUndefined();
      expect((await DeviceIdentity.restore(port))?.did).toBe(device.did);
    });

    it("leaves no device to an older build once a seed is replaced", async () => {
      const start = BigInt(Date.now());
      const { did, port } = await saveSeed(start + hour);
      expect(await olderRestore(port)).toBe(did);

      await DeviceIdentity.restore(port, () => start);

      expect(await olderRestore(port)).toBeUndefined();
    });

    it("moves a held device away from where an older build reads it", async () => {
      const start = BigInt(Date.now());
      const { did, held, port } = await saveHeldAtOlderKey(start + hour);

      const devices = await Promise.all(
        [1, 2].map(() => DeviceIdentity.restore(port, () => start)),
      );

      expect(devices.map((device) => device?.did)).toEqual([did, did]);
      expect((await savedDevice(port)).chain).toEqual(held.chain);
      expect(await olderRestore(port)).toBeUndefined();
    });

    it("moves a held device whose link has expired", async () => {
      const start = BigInt(Date.now());
      const { held, port } = await saveHeldAtOlderKey(start + hour);

      expect(await DeviceIdentity.restore(port, () => start + hour))
        .toBeUndefined();

      expect((await savedDevice(port)).chain).toEqual(held.chain);
      expect(await olderRestore(port)).toBeUndefined();
    });

    it("returns no device where an expired one cannot be moved", async () => {
      const start = BigInt(Date.now());
      const { port } = await saveHeldAtOlderKey(start + hour);
      using reported = stub(console, "error");
      const clone = structuredClone;
      using _ = stub(globalThis, "structuredClone", (value) => {
        if (value && typeof value === "object" && "held" in value) {
          throw new DOMException("", "QuotaExceededError");
        }
        return clone(value);
      });

      expect(await DeviceIdentity.restore(port, () => start + hour))
        .toBeUndefined();

      expect(reported.calls).toHaveLength(1);
    });

    it("keeps a renewal stored while it moves a held device", async () => {
      const start = BigInt(Date.now());
      const { did, held, person, port } = await saveHeldAtOlderKey(
        start + hour,
      );
      const newer = statement(person, did, start + hour, { scope: fullScope });
      const restoring = DeviceIdentity.restore(port, () => start);
      await binaryRecords(port).write("cf.row.device.v1", {
        ...held,
        chain: [newer],
      });
      await restoring;

      expect((await savedDevice(port)).chain).toEqual([newer]);
    });

    it("opens the later device that an older build linked", async () => {
      const start = BigInt(Date.now());
      const port = storage();
      await DeviceIdentity.link(
        port,
        () => Promise.resolve(new SigningKey()),
        server.did,
        start + hour,
        () => Promise.resolve(),
        () => start,
      );
      const { did, port: other } = await saveSeed(start + hour);
      await binaryRecords(port).write(
        "cf.row.device.v1",
        await binaryRecords(other).read("cf.row.device.v1"),
      );

      const device = await DeviceIdentity.restore(port, () => start);

      expect(device?.did).toBe(did);
      expect(DeviceKey.restore((await savedDevice(port)).deviceKey).did)
        .toBe(did);
    });

    it("opens no device after an older build signed out", async () => {
      const start = BigInt(Date.now());
      const { port } = await saveSeed(start + hour);
      expect(await DeviceIdentity.restore(port, () => start)).toBeDefined();

      // An older build removes the only record that it knows.
      await binaryRecords(port).write("cf.row.device.v1", undefined);

      expect(await DeviceIdentity.restore(port, () => start)).toBeUndefined();
      expect(await binaryRecords(port).readAll(deviceKeys))
        .toEqual([undefined, undefined]);
    });

    it("keeps an older build's sign-in stored while the seed was read", async () => {
      const start = BigInt(Date.now());
      const { port } = await saveSeed(start + hour);
      const { did, port: other } = await saveSeed(start + hour);
      using paused = pauseMigration();
      const restoring = DeviceIdentity.restore(port, () => start);
      await paused.reached;

      await binaryRecords(port).write(
        "cf.row.device.v1",
        await binaryRecords(other).read("cf.row.device.v1"),
      );
      paused.resume();
      await restoring;

      expect(await olderRestore(port)).toBe(did);
    });

    it("moves a device that another tab gave a held key while the seed was read", async () => {
      const start = BigInt(Date.now());
      const { did, port } = await saveSeed(start + hour);
      const { deviceSeed } = await binaryRecords(port).read(
        "cf.row.device.v1",
      ) as { deviceSeed: Bytes };
      const deviceKey = (await DeviceKey.fromSeed(deviceSeed))!.record;
      using paused = pauseMigration();
      const restoring = DeviceIdentity.restore(port, () => start);
      await paused.reached;

      // The build of that tab leaves the held key where it found the seed.
      await binaryRecords(port).update("cf.row.device.v1", (current) => {
        const { deviceSeed: _, ...rest } = current as { deviceSeed: Bytes };
        return { ...rest, deviceKey };
      });
      paused.resume();
      await restoring;

      expect(await olderRestore(port)).toBeUndefined();
      expect((await DeviceIdentity.restore(port, () => start))?.did).toBe(did);
    });

    it("renews a device that is stored with its seed", async () => {
      using _ = stub(
        crypto.subtle,
        "importKey",
        () => Promise.reject(new DOMException("", "NotSupportedError")),
      );
      const start = BigInt(Date.now());
      const { did, person, port } = await saveSeed(start + hour);
      const device = (await DeviceIdentity.restore(port, () => start))!;
      const newer = statement(person, did, start, {
        scope: fullScope,
        expires: start + 2n * hour,
      });

      await device.accept(newer);

      expect(await olderRestore(port, start + hour)).toBe(did);
    });

    it("keeps the held device beside an older text copy", async () => {
      const start = BigInt(Date.now());
      const { chain, did, person } = await saveSeed(start + hour);
      const text = JSON.stringify({
        principal: person.did,
        deviceSeed: new Uint8Array(32).toHex(),
        chain: chain.map((bytes) => bytes.toBase64()),
      });
      let copy: string | null = null;
      const port = { getItem: () => copy, removeItem: () => copy = null };
      const device = await DeviceIdentity.link(
        port,
        () => Promise.resolve(new SigningKey()),
        server.did,
        start + hour,
        () => Promise.resolve(),
        () => start,
      );
      copy = text;

      const restored = await DeviceIdentity.restore(port, () => start);

      expect(restored?.did).toBe(device.did);
      expect(restored?.did).not.toBe(did);
      expect(copy).toBeNull();
    });

    it("forgets the device wherever a build stored it", async () => {
      const start = BigInt(Date.now());
      const { held, port } = await saveHeldAtOlderKey(start + hour);
      await binaryRecords(port).write("cf.row.device.v2", held);

      await DeviceIdentity.unlink(port);

      expect(await binaryRecords(port).readAll(deviceKeys))
        .toEqual([undefined, undefined]);
    });

    it("replaces the seed of a device linked to another server", async () => {
      const start = BigInt(Date.now());
      const { did, port } = await saveSeed(start + hour);

      const device = await DeviceIdentity.restore(
        port,
        () => start,
        new SigningKey().did,
      );

      expect(device).toBeUndefined();
      expect(DeviceKey.restore((await savedDevice(port)).deviceKey).did)
        .toBe(did);
    });

    it("opens the device where its held key cannot be stored", async () => {
      const start = BigInt(Date.now());
      const { did, port } = await saveSeed(start + hour);
      using reported = stub(console, "error");
      const clone = structuredClone;
      using _ = stub(globalThis, "structuredClone", (value) => {
        if (value && typeof value === "object" && "deviceKey" in value) {
          throw new DOMException("", "DataCloneError");
        }
        return clone(value);
      });

      const device = await DeviceIdentity.restore(port, () => start);

      expect(device?.did).toBe(did);
      expect(reported.calls).toHaveLength(1);
      expect(await binaryRecords(port).read("cf.row.device.v1"))
        .toMatchObject({ deviceSeed: expect.any(Uint8Array) });
    });

    it("opens the device from its seed where the browser cannot hold a key", async () => {
      using _ = stub(
        crypto.subtle,
        "importKey",
        () => Promise.reject(new DOMException("", "NotSupportedError")),
      );
      const start = BigInt(Date.now());
      const { chain, did, port } = await saveSeed(start + hour);

      const devices = [
        await DeviceIdentity.restore(port, () => start),
        await DeviceIdentity.restore(port, () => start),
      ];

      expect(devices.map((device) => device?.did)).toEqual([did, did]);
      expect(await binaryRecords(port).read("cf.row.device.v1"))
        .toMatchObject({ deviceSeed: expect.any(Uint8Array), chain });
    });

    it("throws for a record whose seed or statement is malformed", async () => {
      const start = BigInt(Date.now());
      for (
        const part of [{ deviceSeed: new Uint8Array(31) }, { chain: [1] }]
      ) {
        const { port } = await saveSeed(start + hour);
        await binaryRecords(port).update("cf.row.device.v1", (current) => ({
          ...current as Record<string, unknown>,
          ...part,
        }));
        await expect(DeviceIdentity.restore(port, () => start))
          .rejects.toThrow("Invalid stored device");
      }
    });

    it("refuses a longer statement than 7 days where the browser cannot hold a key", async () => {
      using _ = stub(
        crypto.subtle,
        "generateKey",
        () => Promise.reject(new DOMException("", "NotSupportedError")),
      );
      const person = new SigningKey();
      const port = storage();
      const start = BigInt(Date.now());
      const week = 7n * 24n * hour;
      const request = await DeviceIdentity.request(port);
      const lasting = (from: bigint, lifetime: bigint) =>
        statement(person, request.did, from, { expires: from + lifetime });
      let time = start;
      const now = () => time;

      expect(request.longestLifetimeMs).toBe(week);
      await expect(
        request.accept(lasting(start, week + 1n), person.did, { now }),
      ).rejects.toThrow("lasts longer than 7 days");
      const device = await request.accept(lasting(start, week), person.did, {
        now,
      });
      time = start + hour;
      await expect(device.accept(lasting(time, week + 1n))).rejects.toThrow(
        "lasts longer than 7 days",
      );
      await device.accept(lasting(time, week));

      expect(device.expires).toBe(time + week);
    });

    it("renews a device that could delegate further with a statement that gives that up", async () => {
      const start = BigInt(Date.now());
      const { did, person, port } = await saveSeed(start + hour);
      const time = start + hour / 2n;
      const device = (await DeviceIdentity.restore(port, () => time))!;

      await device.accept(statement(person, did, time));

      expect(device.expires).toBe(time + hour);
      await expect(
        device.accept(
          statement(person, did, time, {
            scope: fullScope,
            expires: time + 2n * hour,
          }),
        ),
      ).rejects.toThrow("has another scope");
    });

    it("stores a seed for at most 7 days where the browser cannot hold a key", async () => {
      using _ = stub(
        crypto.subtle,
        "generateKey",
        () => Promise.reject(new DOMException("", "NotSupportedError")),
      );
      const port = storage();
      const start = BigInt(Date.now());

      const device = await DeviceIdentity.link(
        port,
        () => Promise.resolve(new SigningKey()),
        server.did,
        { lifetimeMs: 30n * 24n * hour },
        () => Promise.resolve(),
        () => start,
      );

      expect(device.expires).toBe(start + 7n * 24n * hour);
      expect(await binaryRecords(port).read("cf.row.device.v1"))
        .toMatchObject({ deviceSeed: expect.any(Uint8Array) });
    });

    it("links a device that cannot delegate further", async () => {
      const port = storage();
      await DeviceIdentity.link(
        port,
        () => Promise.resolve(new SigningKey()),
        server.did,
        { lifetimeMs: hour },
        () => Promise.resolve(),
      );
      const { chain } = await savedDevice(port);
      expect(decodeDelegation(chain[0]).scope).toEqual(deviceScope);
    });
  });

  it("keeps the previous device when enrollment is rejected", async () => {
    const port = storage();
    const expires = BigInt(Date.now()) + hour;
    const prompt = () => Promise.resolve(new SigningKey());
    const current = await DeviceIdentity.link(
      port,
      prompt,
      server.did,
      expires,
      () => Promise.resolve(),
    );
    await expect(DeviceIdentity.link(
      port,
      prompt,
      server.did,
      expires,
      () => Promise.reject(new Error("Recorded a rejected device")),
      undefined,
      { open: () => Promise.reject(new Error("Refused")) },
    )).rejects.toThrow("Refused");
    expect((await DeviceIdentity.restore(port))?.did).toBe(current.did);
  });

  it("names the same features of the browser core as the client's own session", async () => {
    const root = new SigningKey();
    const time = BigInt(Date.now());
    const challenge = {
      kind: "challenge" as const,
      nonce: new Uint8Array(16),
      identity: server.did,
      time,
      offers: ["base"],
      requires: [],
    };
    const device = await DeviceIdentity.link(
      storage(),
      () => Promise.resolve(root),
      server.did,
      time + hour,
      () => Promise.resolve(),
    );
    const shell = async (core?: typeof browserSupport) =>
      (await device.open(
        new URL("https://example.org"),
        server.did,
        challenge,
        core,
      )).message.understands;
    const client = async (core?: typeof browserSupport) => {
      const sent = Promise.withResolvers<Bytes>();
      const socket = Object.assign(new EventTarget(), {
        url: "wss://example.org/ws",
        readyState: WebSocket.OPEN,
        send: sent.resolve,
      }) as unknown as WebSocket;
      void authenticateSocket(socket, {
        key: root,
        identity: server.did,
        core,
      });
      const data = encodeControl(challenge).slice().buffer;
      socket.dispatchEvent(new MessageEvent("message", { data }));
      const open = decodeControl(await sent.promise);
      if (open.kind !== "open") throw new Error("Expected an open");
      return open.understands;
    };
    const added = async (names: typeof shell | typeof client) => {
      const without = await names();
      return (await names(browserSupport)).filter((name) =>
        !without.includes(name)
      );
    };
    expect(await added(shell)).toContain("mount-reuse");
    expect(await added(shell)).toContain("failed-parts");
    expect(await added(shell)).toContain("tab-list-changes");
    expect(await added(shell)).toContain("computed-views");
    expect(await added(shell)).toContain("computed-links");
    expect(await added(shell)).toContain("looked-up-values");
    expect(await added(shell)).toContain("computed-files");
    expect(await added(shell)).not.toContain("parts");
    expect(await added(shell)).toEqual(await added(client));
  });

  it("applies server time to renewal deadlines only after welcome verification", async () => {
    const root = new SigningKey();
    const start = BigInt(Date.now());
    const expires = start + 86_400_000n;
    const time = expires - 60_000n;
    const device = await DeviceIdentity.link(
      { getItem: () => null, removeItem: () => {} },
      () => Promise.resolve(root),
      server.did,
      expires,
      () => Promise.resolve(),
      () => start,
    );
    const handshake = await device.open(
      new URL("https://example.org"),
      server.did,
      {
        kind: "challenge",
        nonce: new Uint8Array(16),
        identity: server.did,
        time,
        offers: ["base"],
        requires: [],
      },
    );
    const welcome = {
      kind: "welcome" as const,
      principal: root.did,
      expires,
      renewalNonce: new Uint8Array(16),
      retryWindowMs: 1n,
      limits: { message: 1, window: 1, eventsPerSecond: 1 },
      token: new Uint8Array(32),
      serverKey: server.publicKey,
      serverSignature: server.signCoseSign1(
        welcomeStatement(handshake.message.clientNonce, root.did),
      ),
    };
    expect(() => handshake.accept({ ...welcome, principal: server.did }))
      .toThrow();
    expect(device.needsRenewal).toBe(false);
    const bound = boundWelcome(
      welcome,
      server.did,
      new Uint8Array(16),
      handshake.message,
    );
    expect(() => handshake.accept({ ...welcome, offers: bound.offers }))
      .toThrow("Missing session binding");
    expect(() => handshake.accept({ ...bound, offers: ["base"] })).toThrow(
      "d52-compact",
    );
    expect(device.needsRenewal).toBe(false);
    handshake.accept(bound);
    expect(device.needsRenewal).toBe(true);
    await expect(device.reviewBatch([], "Review", "")).rejects.toThrow(
      "Missing review details",
    );
  });

  it("verifies a welcome with no key on the connection that the login opened", async () => {
    const root = new SigningKey();
    const start = BigInt(Date.now());
    const expires = start + 86_400_000n;
    const device = await DeviceIdentity.link(
      { getItem: () => null, removeItem: () => {} },
      () => Promise.resolve(root),
      server.did,
      expires,
      () => Promise.resolve(),
      () => start,
    );
    // One connection, as the shell shares it between sessions.
    const sent: Bytes[] = [];
    const wire = Object.assign(new EventTarget(), {
      url: "wss://example.org/ws",
      readyState: Number(WebSocket.OPEN),
      bufferedAmount: 0,
      binaryType: "arraybuffer",
      send(bytes: Bytes) {
        sent.push(bytes);
      },
      close() {},
    });
    const deliver = (bytes: Bytes) =>
      wire.dispatchEvent(new MessageEvent("message", { data: bytes.buffer }));
    const challenge = {
      kind: "challenge" as const,
      nonce: new Uint8Array(16),
      identity: server.did,
      time: start,
      offers: ["base", "d52-compact", "release-session"],
      requires: ["base"],
    };
    const welcome = {
      kind: "welcome" as const,
      offers: ["base", "d52-compact", "release-session"],
      maxSessions: 3,
      principal: root.did,
      expires,
      renewalNonce: new Uint8Array(16),
      retryWindowMs: 1n,
      limits: { message: 65536, window: 1, eventsPerSecond: 1 },
      token: new Uint8Array(32),
    };
    const pool = new SessionSockets(() => wire as unknown as WebSocket);
    const url = new URL(wire.url);

    // The login, as the shell makes it when a person signs in. The server
    // sends its key in this first welcome of the connection and in no
    // later one.
    const login = pool.open(url, true);
    const driver = RowDriver.authenticate(
      login,
      "a".repeat(64),
      root,
      server.did,
      { releaseSession: true },
    );
    deliver(encodeControl(challenge));
    const opened = decodeControl(sent.at(-1)!);
    if (opened.kind !== "open") throw new Error("Expected an open");
    deliver(boundWelcomeBytes(
      {
        ...welcome,
        session: 0,
        serverKey: server.publicKey,
        serverSignature: server.signCoseSign1(
          welcomeStatement(opened.clientNonce, root.did),
        ),
      },
      server.did,
      challenge.nonce,
      opened,
    ));
    await driver;
    login.close();
    deliver(encodeControl({ kind: "closing", reason: "restart", session: 0 }));

    // The device waits for the login's release and takes its connection.
    const channel = pool.open(url);
    deliver(encodeControl(challenge));
    const handshake = await device.open(
      new URL("https://example.org"),
      server.did,
      challenge,
    );
    channel.send(encodeControl(handshake.message));
    const bytes = boundWelcomeBytes(
      {
        ...welcome,
        session: 1,
        serverSignature: server.signCoseSign1(
          welcomeStatement(handshake.message.clientNonce, root.did),
        ),
      },
      server.did,
      challenge.nonce,
      handshake.message,
    );
    deliver(bytes);
    const later = decodeControl(bytes);
    if (later.kind !== "welcome") throw new Error("Expected a welcome");

    expect(later.serverKey).toBeUndefined();
    expect(() => handshake.accept(later, channel)).not.toThrow();
    pool.close();
  });

  describe("statements a host signs elsewhere", () => {
    it("makes a key, accepts a statement for it, and restores the device after a reload", async () => {
      const person = new SigningKey();
      const port = storage();
      const start = BigInt(Date.now());
      const request = await DeviceIdentity.request(port);
      expect(request.did).toMatch(/^did:/);
      expect(request.did).not.toBe(person.did);
      expect(await binaryRecords(port).readAll(deviceKeys))
        .toEqual([undefined, undefined]);
      const signed = statement(person, request.did, start);
      const device = await request.accept(signed, person.did, {
        now: () => start,
      });
      expect([device.principal, device.did, device.expires])
        .toEqual([person.did, request.did, start + hour]);
      expect((await savedDevice(port)).chain).toEqual([signed]);
      // The handshake presents the host's statement as the chain.
      const handshake = await device.open(
        new URL("https://example.org"),
        server.did,
        {
          kind: "challenge",
          nonce: new Uint8Array(16),
          identity: server.did,
          time: start,
          offers: ["base"],
          requires: [],
        },
      );
      expect(handshake.message.chain)
        .toEqual([detachDelegation(signed).statement]);
      expect(handshake.message.keys).toEqual([person.publicKey]);
      expect(didFromPublicKey(handshake.message.signingKey)).toBe(request.did);
      // The request's only data is the key's identifier, and the device
      // has none.
      expect([JSON.stringify(request), JSON.stringify(device)])
        .toEqual([JSON.stringify({ did: request.did }), "{}"]);
      const restored = await DeviceIdentity.restore(port, () => start);
      expect([restored?.principal, restored?.did, restored?.expires])
        .toEqual([person.did, request.did, start + hour]);
      await expect(request.accept(signed, person.did, { now: () => start }))
        .rejects.toThrow("already accepted");
    });

    it("returns no device for a saved statement that does not decode, and forgets it", async () => {
      const person = new SigningKey();
      const port = storage();
      const start = BigInt(Date.now());
      const request = await DeviceIdentity.request(port);
      const signed = statement(person, request.did, start);
      await request.accept(signed, person.did, { now: () => start });
      const saved = await savedDevice(port);
      // The statement without the head of its `COSE_Sign1`, which is how a
      // build with another statement format would have saved one.
      await binaryRecords(port).write("cf.row.device.v2", {
        ...saved,
        chain: [signed.slice(8)],
      });

      const restored = await DeviceIdentity.restore(port, () => start);

      expect(restored).toBeUndefined();
      expect(await binaryRecords(port).readAll(deviceKeys))
        .toEqual([undefined, undefined]);
    });

    it("returns no device for a saved statement that names no server, and forgets it", async () => {
      const person = new SigningKey();
      const port = storage();
      const start = BigInt(Date.now());
      const request = await DeviceIdentity.request(port);
      const signed = statement(person, request.did, start);
      await request.accept(signed, person.did, { now: () => start });
      const saved = await savedDevice(port);
      await binaryRecords(port).write("cf.row.device.v2", {
        ...saved,
        chain: [unboundStatement(person, request.did, start)],
      });

      const restored = await DeviceIdentity.restore(port, () => start);

      expect(restored).toBeUndefined();
      expect(await binaryRecords(port).readAll(deviceKeys))
        .toEqual([undefined, undefined]);
    });

    it("returns no device for another server than the statement names, and keeps it", async () => {
      const person = new SigningKey();
      const other = new SigningKey();
      const port = storage();
      const start = BigInt(Date.now());
      const request = await DeviceIdentity.request(port);
      const device = await request.accept(
        statement(person, request.did, start),
        person.did,
        { now: () => start },
      );

      expect(await DeviceIdentity.restore(port, () => start, other.did))
        .toBeUndefined();
      const restored = await DeviceIdentity.restore(
        port,
        () => start,
        server.did,
      );
      expect(restored?.did).toBe(device.did);
      await expect(
        device.open(new URL("https://example.org"), other.did, {
          kind: "challenge",
          nonce: new Uint8Array(16),
          identity: other.did,
          time: start,
          offers: ["base"],
          requires: [],
        }),
      ).rejects.toThrow("for another server");
    });

    it("refuses a statement whose kind, delegate, issuer, scope, times or signature differ", async () => {
      const person = new SigningKey();
      const other = new SigningKey();
      const start = BigInt(Date.now());
      const port = storage();
      const request = await DeviceIdentity.request(port);
      const narrow: Scope = { ...fullScope, role: "reader" };
      const tampered = statement(person, request.did, start);
      tampered[tampered.length - 1] ^= 1;
      const unbound = unboundStatement(person, request.did, start);
      const cases: [Bytes, string, string][] = [
        [
          statement(person, request.did, start, { kind: "acts-for" }),
          person.did,
          "is not a `represents` delegation",
        ],
        [
          statement(person, other.did, start),
          person.did,
          "names another device key",
        ],
        [
          statement(other, request.did, start),
          person.did,
          "is not from the expected principal",
        ],
        [
          statement(person, request.did, start),
          other.did,
          "is not from the expected principal",
        ],
        [
          statement(person, request.did, start, { scope: narrow }),
          person.did,
          "has another scope",
        ],
        [
          statement(person, request.did, start, { scope: fullScope }),
          person.did,
          "has another scope",
        ],
        [
          statement(person, request.did, start, { notBefore: start + 1n }),
          person.did,
          "is not valid yet",
        ],
        [
          statement(person, request.did, start - hour, {
            expires: start,
          }),
          person.did,
          "has expired",
        ],
        [
          statement(person, request.did, start, {
            expires: undefined,
            scope: fullScope,
          }),
          person.did,
          "does not expire",
        ],
        [
          statement(person, request.did, start, { server: other.did }),
          person.did,
          "is for another server",
        ],
        [unbound, person.did, "names no server"],
        [tampered, person.did, "has an invalid signature"],
      ];
      for (const [bytes, principal, problem] of cases) {
        await expect(
          request.accept(bytes, principal, {
            server: server.did,
            now: () => start,
          }),
        ).rejects.toThrow("The device delegation " + problem);
      }
      expect(await binaryRecords(port).readAll(deviceKeys))
        .toEqual([undefined, undefined]);
      // A refusal leaves the request usable, and a caller that asked for a
      // narrower scope accepts exactly that scope.
      const device = await request.accept(
        statement(person, request.did, start, { scope: narrow }),
        person.did,
        { scope: narrow, now: () => start },
      );
      expect(device.principal).toBe(person.did);
    });

    it("accepts a newer statement before expiry and tells each listener once", async () => {
      const person = new SigningKey();
      const port = storage();
      const start = BigInt(Date.now());
      let time = start;
      const request = await DeviceIdentity.request(port);
      const device = await request.accept(
        statement(person, request.did, start),
        person.did,
        { now: () => time },
      );
      let renewals = 0;
      const stop = device.onRenewed(() => renewals++);
      const newer = statement(person, request.did, start + hour / 2n);
      time = start + hour / 2n;
      await device.accept(newer);
      expect([device.expires, renewals]).toEqual([start + hour * 3n / 2n, 1]);
      expect((await savedDevice(port)).chain).toEqual([newer]);
      const restored = await DeviceIdentity.restore(port, () => time);
      expect(restored?.expires).toBe(start + hour * 3n / 2n);
      expect(
        (await device.open(new URL("https://example.org"), server.did, {
          kind: "challenge",
          nonce: new Uint8Array(16),
          identity: server.did,
          time,
          offers: ["base"],
          requires: [],
        })).message.chain,
      ).toEqual([detachDelegation(newer).statement]);

      // Neither an earlier statement, another principal's, nor another
      // scope replaces it.
      for (
        const [bytes, problem] of [
          [statement(person, request.did, start), "does not expire later"],
          [
            statement(new SigningKey(), request.did, time),
            "is not from the expected principal",
          ],
          [
            statement(person, request.did, time, {
              scope: fullScope,
            }),
            "has another scope",
          ],
          [
            statement(person, request.did, time, {
              server: new SigningKey().did,
            }),
            "is for another server",
          ],
        ] as const
      ) {
        await expect(device.accept(bytes)).rejects.toThrow(problem);
      }
      expect([device.expires, renewals]).toEqual([start + hour * 3n / 2n, 1]);

      stop();
      await device.accept(
        statement(person, request.did, time, { expires: time + hour + 1n }),
      );
      expect(renewals).toBe(1);

      // A statement that has expired is not renewed: the host starts again
      // with a new key.
      time = device.expires;
      await expect(
        device.accept(statement(person, request.did, time)),
      ).rejects.toThrow("Device access expired");
      expect(await DeviceIdentity.restore(port, () => time)).toBeUndefined();
    });

    it("keeps the later of two renewals that overlap", async () => {
      const person = new SigningKey();
      const port = storage();
      const start = BigInt(Date.now());
      const request = await DeviceIdentity.request(port);
      const device = await request.accept(
        statement(person, request.did, start),
        person.did,
        { now: () => start },
      );
      const later = statement(person, request.did, start, {
        expires: start + 3n * hour,
      });
      const sooner = statement(person, request.did, start, {
        expires: start + 2n * hour,
      });
      await Promise.all([device.accept(later), device.accept(sooner)]);
      expect(device.expires).toBe(start + 3n * hour);
      expect(decodeDelegation((await savedDevice(port)).chain[0]).expires)
        .toBe(start + 3n * hour);
    });

    it("opens sessions as an IDENT-11 persona with IDENT-24 reads-for", async () => {
      const person = new SigningKey();
      const persona = new SigningKey();
      const port = storage();
      const start = BigInt(Date.now());
      const request = await DeviceIdentity.request(port);
      const device = await request.accept(
        statement(person, request.did, start),
        person.did,
        { now: () => start },
      );
      const control = encodeDelegation(issueDelegation(persona, {
        kind: "represents",
        delegate: person.did,
        scope: fullScope,
        notBefore: start,
      }));
      const readsFor = await device.issueReadsFor(
        persona.did,
        () => Promise.resolve(person),
      );
      expect(decodeDelegation(readsFor)).toMatchObject({
        kind: "reads-for",
        issuer: person.did,
        delegate: persona.did,
        server: server.did,
        notBefore: start,
        expires: start + 30n * 86_400_000n,
        scope: {
          spaces: [person.did],
          role: "reader",
          verbs: [],
          further: false,
        },
      });
      const acting = device.asPersona({
        principal: persona.did,
        control,
        readsFor,
      });
      expect(acting.principal).toBe(persona.did);
      expect(acting.rootPrincipal).toBe(person.did);
      const handshake = await acting.open(
        new URL("https://example.org"),
        server.did,
        {
          kind: "challenge",
          nonce: new Uint8Array(16),
          identity: server.did,
          time: start,
          offers: ["base"],
          requires: [],
        },
      );
      expect(handshake.message.chain).toHaveLength(2);
      // Each delegation is sent without its issuer's key, and `keys`
      // carries each issuer's key once.
      expect(handshake.message.chain?.[0])
        .toEqual(detachDelegation(control).statement);
      expect(handshake.message.readsFor)
        .toEqual(detachDelegation(readsFor).statement);
      expect(handshake.message.keys).toHaveLength(2);
      expect(handshake.message.keys).toContainEqual(persona.publicKey);
      expect(handshake.message.keys).toContainEqual(person.publicKey);
      expect(acting.expires).toBe(device.expires);

      // Source renewals propagate to the persona and trigger its renewal hooks.
      let renewed = 0;
      acting.onRenewed(() => {
        renewed++;
      });
      const longer = statement(person, device.did, start, {
        expires: start + 60n * 86_400_000n,
      });
      await device.accept(longer);
      expect(renewed).toBe(1);
      const reopened = await acting.open(
        new URL("https://example.org"),
        server.did,
        {
          kind: "challenge",
          nonce: new Uint8Array(16),
          identity: server.did,
          time: start,
          offers: ["base"],
          requires: [],
        },
      );
      expect(reopened.message.chain?.[1])
        .toEqual(detachDelegation(longer).statement);
      expect(acting.expires).toBe(start + 30n * 86_400_000n);

      // Refuses an expiring statement as a persona control statement.
      expect(() =>
        device.asPersona({
          principal: persona.did,
          control: statement(persona, person.did, start),
        })
      ).toThrow("Invalid persona control statement");
    });
  });
});

describe("reviewed space actions", () => {
  it("wipes the owned buffer and refuses reuse after disposal", () => {
    const bytes = Uint8Array.of(12, 34);
    const action = reviewedAction("00".repeat(32), 5, bytes, 1);
    action.arguments.fill(0);
    expect(action.arguments).toEqual(Uint8Array.of(12, 34));
    action.dispose();
    expect(bytes).toEqual(Uint8Array.of(0, 0));
    expect(() => action.arguments).toThrow("disposed");
  });

  it("disposes a rejected action even before signing", async () => {
    const driver = RowDriver.directory(
      {} as WebSocket,
      "00".repeat(32),
      new SigningKey(),
    );
    const bytes = Uint8Array.of(12, 34);
    const action = reviewedAction("11".repeat(32), 5, bytes, 1);
    await expect(driver.invokeReviewed(action)).rejects.toThrow(
      "Wrong reviewed space",
    );
    expect(bytes).toEqual(Uint8Array.of(0, 0));
  });

  it("clears the frozen arguments when confirmation fails", async () => {
    const root = new SigningKey();
    const device = await DeviceIdentity.link(
      storage(),
      () => Promise.resolve(root),
      server.did,
      hour,
      () => Promise.resolve(),
      () => 1n,
    );
    const snapshot = Uint8Array.of(12, 34);
    const args = Uint8Array.of(12, 34);
    args.slice = () => snapshot;
    await expect(
      device.reviewBatch(
        [{ space: "00".repeat(32), verbId: 5, arguments: args }],
        "Invite",
        "Review",
      ),
    ).rejects.toThrow();
    expect(snapshot).toEqual(Uint8Array.of(0, 0));
  });
});

describe("newSpace()", () => {
  it("returns a genesis naming the principal first owner, signed by the key of a fresh space", () => {
    const owner = new SigningKey(new Uint8Array(32).fill(5));
    const { createdAtMs: _, signature, spaceKey, ...genesis } = newSpace(
      owner.did,
      "ab".repeat(32),
    );
    const key = Uint8Array.fromHex(spaceKey);

    expect(genesis).toEqual({
      root: "ab".repeat(32),
      space: spaceDigest(didFromPublicKey(key)),
      firstOwner: spaceDigest(owner.did),
    });
    expect(Uint8Array.fromHex(signature).length).toBeGreaterThan(3309);
    expect(newSpace(owner.did).spaceKey).not.toBe(spaceKey);
  });
});

describe("spaceDigest()", () => {
  it("returns the hexadecimal digest an identifier names, and throws for a string that names none", () => {
    const key = new SigningKey(new Uint8Array(32).fill(6));
    expect(spaceDigest(key.did)).toHaveLength(64);
    expect(() => spaceDigest("did:key:z6MkExample")).toThrow(
      "Invalid space DID",
    );
  });
});
