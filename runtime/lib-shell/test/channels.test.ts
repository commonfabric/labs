import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import {
  type DeviceIdentity,
  hostChannel,
  type RecordStatement,
  type RootPrompt,
} from "../src/mod.ts";

const origin = "https://host.invalid";
const space = "did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL";
const address = "cf://server.invalid/" + space + "/~space";

/** A host channel whose device records each delegation it is asked for. */
function host(fail = false) {
  const visits: string[] = [];
  const requests: Parameters<DeviceIdentity["delegate"]>[] = [];
  const statement = Uint8Array.of(9, 8, 7);
  const device: Pick<DeviceIdentity, "delegate"> = {
    delegate(...args) {
      requests.push(args);
      return fail
        ? Promise.reject(new Error("private diagnostics"))
        : Promise.resolve(statement);
    },
  };
  const prompt: RootPrompt = () => Promise.reject(new Error("Not prompted"));
  const record: RecordStatement = () => Promise.resolve();
  const bindings = {
    navigate: (address: string) => visits.push(address),
    device: device as DeviceIdentity,
    prompt,
    record,
    lifetimeMs: 10_000n,
  };
  const channel = hostChannel(origin, bindings);
  const request = {
    kind: "delegate",
    space,
    key: Uint8Array.of(1, 2, 3),
    signature: Uint8Array.of(4, 5, 6),
  };
  return {
    bindings,
    channel,
    visits,
    requests,
    statement,
    prompt,
    record,
    request,
  };
}

describe("channels", () => {
  describe("hostChannel()", () => {
    it("throws for an embedding origin that is not exactly an origin", () => {
      for (
        const value of [
          origin + "/",
          origin + "/path",
          "https://HOST.invalid",
          "https://host.invalid:443",
        ]
      ) {
        expect(() => hostChannel(value, {} as never)).toThrow(
          "Invalid embedding origin",
        );
      }
      expect(() => host()).not.toThrow();
    });

    it("gives each channel a challenge of its own", () => {
      expect(host().channel.challenge).not.toBe(host().channel.challenge);
    });

    it("passes a canonical address to the host's navigation each time it is sent", async () => {
      const { channel, visits } = host();
      const navigate = { kind: "navigate", address };
      expect(await channel.receive(navigate)).toEqual({ kind: "accepted" });
      expect(await channel.receive(navigate)).toEqual({ kind: "accepted" });
      expect(visits).toEqual([address, address]);
    });

    it("refuses a navigation that is malformed or names a non-canonical address, and navigates nowhere", async () => {
      const { channel, visits } = host();
      for (
        const message of [
          { kind: "navigate" },
          { kind: "navigate", address: 1 },
          { kind: "navigate", address, evidence: "fake" },
          { kind: "navigate", address: address + "#secret" },
          { kind: "navigate", address: " " + address },
          { kind: "navigate", address: "https://example.org/" },
        ]
      ) expect(await channel.receive(message)).toEqual({ kind: "refused" });
      expect(visits).toEqual([]);
    });

    it("returns a refusal when the host's navigation throws", async () => {
      const channel = hostChannel(origin, {
        ...host().bindings,
        navigate() {
          throw new Error("private diagnostics");
        },
      });
      expect(await channel.receive({ kind: "navigate", address })).toEqual({
        kind: "refused",
      });
    });

    it("returns the statement of the one delegation it asks the device for, bound to its origin and challenge", async () => {
      const { channel, requests, statement, prompt, record, request } = host();
      const reply = channel.receive(request);
      request.key.fill(0);
      request.signature.fill(0);
      expect(await reply).toEqual({ kind: "delegation", statement });
      expect(requests).toEqual([[
        {
          origin,
          challenge: channel.challenge,
          space,
          key: Uint8Array.of(1, 2, 3),
          signature: Uint8Array.of(4, 5, 6),
          lifetimeMs: 10_000n,
        },
        prompt,
        record,
      ]]);
    });

    it("refuses a second delegation request without asking the device, and still navigates", async () => {
      const { channel, requests, visits, request } = host();
      await channel.receive(request);
      expect(await channel.receive(request)).toEqual({ kind: "refused" });
      expect(requests).toHaveLength(1);
      expect(await channel.receive({ kind: "navigate", address })).toEqual({
        kind: "accepted",
      });
      expect(visits).toEqual([address]);
    });

    it("returns a refusal when the device fails, and asks for no further delegation", async () => {
      const { channel, requests, request } = host(true);
      expect(await channel.receive(request)).toEqual({ kind: "refused" });
      expect(await channel.receive(request)).toEqual({ kind: "refused" });
      expect(requests).toHaveLength(1);
    });

    it("refuses a malformed delegation request without spending the one request", async () => {
      const { channel, requests, statement, request } = host();
      const { signature: _, ...unsigned } = request;
      for (
        const message of [
          unsigned,
          { ...request, confirmed: true },
          { ...request, space: 1 },
          { ...request, key: [1, 2, 3] },
          { ...request, signature: request.signature.buffer },
          { kind: "read", field: "deviceSeed" },
          { kind: "event", verb: "edit", value: "x" },
          null,
          [request],
        ]
      ) expect(await channel.receive(message)).toEqual({ kind: "refused" });
      expect(requests).toEqual([]);
      expect(await channel.receive(request)).toEqual({
        kind: "delegation",
        statement,
      });
    });
  });
});
