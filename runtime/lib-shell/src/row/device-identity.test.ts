import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { SigningKey } from "../../../row-client/src/identity/mod.ts";
import { DeviceIdentity } from "./device-identity.ts";

describe("DeviceIdentity", () => {
  it("applies server time to renewal and review deadlines only after welcome verification", async () => {
    const root = new SigningKey();
    const server = new SigningKey();
    const start = BigInt(Date.now());
    const expires = start + 86_400_000n;
    const time = expires - 60_000n;
    let stored = "";
    const device = await DeviceIdentity.link(
      {
        getItem: () => stored,
        setItem: (_, value) => {
          stored = value;
        },
      },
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
      serverSignature: server.sign(Uint8Array.of(
        ...encode.encode("cf-row/welcome\0"),
        ...handshake.message.clientNonce,
        ...encode.encode(root.did),
      )),
    };
    expect(() => handshake.accept({ ...welcome, principal: server.did }))
      .toThrow();
    expect(device.needsRenewal).toBe(false);
    handshake.accept(welcome);
    expect(device.needsRenewal).toBe(true);
    await expect(device.reviewSpace(
      {
        space: "12".repeat(32),
        verbId: 2,
        arguments: new Uint8Array(),
        requestId: 1,
      },
      () => "Withdraw access",
      () =>
        Promise.resolve({
          kind: "nonce",
          requestId: 1,
          seq: 1n,
          nonce: "ab".repeat(32),
          expiresAtMs: time,
        }),
    )).rejects.toThrow("Invalid review challenge");
  });
});
