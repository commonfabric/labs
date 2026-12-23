import { expect } from "@std/expect";
import { beforeEach, describe, it } from "@commonfabric/test-support/test";

import { type HostBindings, hostChannel } from "../src/row/channels.ts";

const origin = "https://host.invalid";
const space = "did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL";
const address = `cf://server.invalid/${space}/~space`;
const refused = { kind: "refused" };

describe("hostChannel()", () => {
  /** Addresses the shell was asked to open. */
  let visits: string[];
  /** Proofs the device was asked to answer with a delegation. */
  let proofs: Parameters<HostBindings["device"]["delegate"]>[0][];
  let bindings: HostBindings;

  beforeEach(() => {
    visits = [];
    proofs = [];
    const device = {
      delegate: (proof: typeof proofs[number]) => {
        proofs.push(proof);
        return Promise.resolve(new Uint8Array([7]));
      },
    };
    bindings = {
      navigate: (address) => void visits.push(address),
      device: device as unknown as HostBindings["device"],
      prompt: () => Promise.reject(new Error("The device asks, not the port")),
      record: () => Promise.resolve(),
      lifetimeMs: 10_000n,
    };
  });

  /** Asks for a delegation to a key, as an embedding page does. */
  function request() {
    return {
      kind: "delegate",
      space,
      key: new Uint8Array([1, 2]),
      signature: new Uint8Array([3, 4]),
    };
  }

  it("throws given more than an origin", () => {
    expect(() => hostChannel(origin + "/page", bindings))
      .toThrow("Invalid embedding origin");
  });

  it("gives each channel its own challenge", () => {
    expect(hostChannel(origin, bindings).challenge)
      .not.toBe(hostChannel(origin, bindings).challenge);
  });

  it("opens an address the host names", async () => {
    const host = hostChannel(origin, bindings);
    expect(await host.receive({ kind: "navigate", address }))
      .toEqual({ kind: "accepted" });
    expect(visits).toEqual([address]);
  });

  for (
    const [name, message] of [
      ["a message that is no object", null],
      ["an unknown kind", { kind: "read", field: "deviceSeed" }],
      ["an address that is no text", { kind: "navigate", address: 1 }],
      ["an address with a fragment", {
        kind: "navigate",
        address: address + "#secret",
      }],
      ["an extra field", { kind: "navigate", address, evidence: "fake" }],
      ["a request with an extra field", { ...request(), confirmed: true }],
      ["a request whose key is no bytes", { ...request(), key: "0102" }],
    ] as const
  ) {
    it(`refuses ${name}`, async () => {
      const host = hostChannel(origin, bindings);
      expect(await host.receive(message)).toEqual(refused);
      expect(visits).toEqual([]);
      expect(proofs).toEqual([]);
      // A malformed request does not use up the one the host may make.
      expect(await host.receive(request())).toMatchObject({
        kind: "delegation",
      });
    });
  }

  it("asks the device once, with the origin and challenge it knows", async () => {
    const host = hostChannel(origin, bindings);
    expect(await host.receive(request())).toEqual({
      kind: "delegation",
      statement: new Uint8Array([7]),
    });
    const { kind: _, ...sent } = request();
    expect(proofs).toEqual([
      { ...sent, origin, challenge: host.challenge, lifetimeMs: 10_000n },
    ]);
    expect(await host.receive(request())).toEqual(refused);
    expect(proofs).toHaveLength(1);
  });

  it("answers a failure of the device as it answers a refusal", async () => {
    bindings.device.delegate = () => Promise.reject(new Error("No passkey"));
    const host = hostChannel(origin, bindings);
    expect(await host.receive(request())).toEqual(refused);
  });
});
