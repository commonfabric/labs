import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { binaryRecords } from "@commonfabric/client/host";
import {
  type Bytes,
  decodeControl,
  decodeSpaceMessage,
  encodeControl,
  genesisSigningBytes,
} from "@commonfabric/client/protocol";

import { RowDriver } from "../../../client/src/driver/mod.ts";
import {
  decodeDelegation,
  encodeDelegation,
  fullScope,
  issueDelegation,
  type Scope,
  SigningKey,
  verifyPrincipalSignature,
} from "../../../client/src/identity/mod.ts";
import { boundWelcome, savedDevice } from "../../test/device.fixture.ts";
import { reviewedAction } from "./confirmation.ts";
import { DeviceIdentity, spaceDigest } from "./device-identity.ts";

const hour = 3_600_000n;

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
  } = {},
) {
  return encodeDelegation(issueDelegation(issuer, {
    kind: "represents",
    delegate,
    scope: fullScope,
    notBefore: start,
    expires: start + hour,
    ...parts,
  }));
}

describe("DeviceIdentity", () => {
  it("presents signed personal genesis only when enrolling a device", async () => {
    const root = new SigningKey();
    const server = new SigningKey();
    const port = storage();
    const start = BigInt(Date.now());
    const month = 30n * 24n * hour;
    const homeRoot = "ab".repeat(32);
    const open = (device: DeviceIdentity) =>
      device.open(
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
      ).message;
    const device = await DeviceIdentity.link(
      port,
      () => Promise.resolve(root),
      { lifetimeMs: month },
      () => Promise.resolve(),
      () => start,
      {
        async open(candidate) {
          expect(await DeviceIdentity.restore(port)).toBeUndefined();
          const sent = decodeControl(encodeControl(open(candidate)));
          if (sent.kind !== "open" || !sent.home) {
            throw new Error("Missing Home");
          }
          expect(sent.chain).toHaveLength(1);
          const link = decodeDelegation(sent.chain[0]);
          expect([link.kind, link.issuer, link.delegate, link.expires])
            .toEqual(["represents", root.did, sent.signingKey, start + month]);
          const create = decodeSpaceMessage(sent.home);
          if (create.kind !== "create") throw new Error("Missing genesis");
          const g = create.genesis;
          expect([g.space, g.firstOwner, g.root])
            .toEqual([spaceDigest(root.did), spaceDigest(root.did), homeRoot]);
          expect(verifyPrincipalSignature(
            root.did,
            genesisSigningBytes(g),
            Uint8Array.fromHex(g.signature),
          )).toBe(true);
        },
      },
    );
    expect(open(device).home).toBeUndefined();
    expect((await DeviceIdentity.restore(port))?.did).toBe(device.did);
  });

  it("keeps the previous device when enrollment is rejected", async () => {
    const port = storage();
    const expires = BigInt(Date.now()) + hour;
    const prompt = () => Promise.resolve(new SigningKey());
    const current = await DeviceIdentity.link(
      port,
      prompt,
      expires,
      () => Promise.resolve(),
    );
    await expect(DeviceIdentity.link(
      port,
      prompt,
      expires,
      () => Promise.reject(new Error("Recorded a rejected device")),
      undefined,
      { open: () => Promise.reject(new Error("Refused")) },
    )).rejects.toThrow("Refused");
    expect((await DeviceIdentity.restore(port))?.did).toBe(current.did);
  });

  it("applies server time to renewal deadlines only after welcome verification", async () => {
    const root = new SigningKey();
    const server = new SigningKey();
    const start = BigInt(Date.now());
    const expires = start + 86_400_000n;
    const time = expires - 60_000n;
    const device = await DeviceIdentity.link(
      { getItem: () => null, removeItem: () => {} },
      () => Promise.resolve(root),
      expires,
      () => Promise.resolve(),
      () => start,
    );
    const handshake = device.open(new URL("https://example.org"), server.did, {
      kind: "challenge",
      nonce: new Uint8Array(16),
      identity: server.did,
      time,
      offers: ["base"],
      requires: [],
    });
    const encode = new TextEncoder();
    const welcome = {
      kind: "welcome" as const,
      principal: root.did,
      expires,
      renewalNonce: new Uint8Array(16),
      retryWindowMs: 1n,
      limits: { message: 1, window: 1, eventsPerSecond: 1 },
      token: new Uint8Array(32),
      serverSignature: server.sign(
        new Uint8Array([
          ...encode.encode("cf-row/welcome\0"),
          ...handshake.message.clientNonce,
          ...encode.encode(root.did),
        ]),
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

  describe("statements a host signs elsewhere", () => {
    it("makes a key, accepts a statement for it, and restores the device after a reload", async () => {
      const person = new SigningKey();
      const port = storage();
      const start = BigInt(Date.now());
      const request = DeviceIdentity.request(port);
      expect(request.did).toMatch(/^did:/);
      expect(request.did).not.toBe(person.did);
      expect(await binaryRecords(port).read("cf.row.device.v1"))
        .toBeUndefined();
      const signed = statement(person, request.did, start);
      const device = await request.accept(signed, person.did, {
        now: () => start,
      });
      expect([device.principal, device.did, device.expires])
        .toEqual([person.did, request.did, start + hour]);
      expect((await savedDevice(port)).chain).toEqual([signed]);
      // The handshake presents the host's statement as the chain.
      const server = new SigningKey();
      const handshake = device.open(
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
      expect(handshake.message.chain).toEqual([signed]);
      expect(handshake.message.signingKey).toBe(request.did);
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

    it("refuses a statement whose kind, delegate, issuer, scope, times or signature differ", async () => {
      const person = new SigningKey();
      const other = new SigningKey();
      const start = BigInt(Date.now());
      const port = storage();
      const request = DeviceIdentity.request(port);
      const narrow: Scope = { ...fullScope, role: "reader" };
      const tampered = statement(person, request.did, start);
      tampered[tampered.length - 1] ^= 1;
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
          statement(person, request.did, start, { expires: undefined }),
          person.did,
          "does not expire",
        ],
        [tampered, person.did, "has an invalid signature"],
      ];
      for (const [bytes, principal, problem] of cases) {
        await expect(
          request.accept(bytes, principal, { now: () => start }),
        ).rejects.toThrow("The device delegation " + problem);
      }
      expect(await binaryRecords(port).read("cf.row.device.v1"))
        .toBeUndefined();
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
      const request = DeviceIdentity.request(port);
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
      const server = new SigningKey();
      expect(
        device.open(new URL("https://example.org"), server.did, {
          kind: "challenge",
          nonce: new Uint8Array(16),
          identity: server.did,
          time,
          offers: ["base"],
          requires: [],
        }).message.chain,
      ).toEqual([newer]);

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
              scope: { ...fullScope, further: false },
            }),
            "has another scope",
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
      const request = DeviceIdentity.request(port);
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
      const server = new SigningKey();
      const port = storage();
      const start = BigInt(Date.now());
      const request = DeviceIdentity.request(port);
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
      const handshake = acting.open(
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
      expect(handshake.message.chain?.[0]).toEqual(control);
      expect(handshake.message.readsFor).toEqual(readsFor);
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
      const reopened = acting.open(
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
      expect(reopened.message.chain?.[1]).toEqual(longer);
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
