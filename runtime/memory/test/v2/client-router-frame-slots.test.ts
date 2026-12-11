import { expect } from "@std/expect";

import { isFabricPlainObject } from "@commonfabric/data-model";
import { Identity } from "@commonfabric/identity";
import { describe, it } from "@commonfabric/test-support/test";

import {
  decodeMemoryBoundary,
  encodeMemoryBoundary,
  getMemoryProtocolFlags,
} from "../../v2.ts";
import { connect, type Transport } from "../../v2/client.ts";

/** Constructs a peer that advertises one slot limit per handshake. */
async function peer(limits: unknown[], routed = true) {
  const identity = await Identity.fromRaw(new Uint8Array(32).fill(151));
  const selections: Parameters<
    NonNullable<Transport["setRoutedMessagesEnabled"]>
  >[] = [];
  let receiver = (_: string) => {};
  let hellos = 0;
  const transport: Transport = {
    setReceiver: (callback) => receiver = callback,
    setRoutedMessagesEnabled: (...args) => selections.push(args),
    reset: () => {},
    close: () => Promise.resolve(),
    send: () => {
      const routerFrameSlots = limits[hellos++];
      receiver(`fvj1:${
        JSON.stringify({
          type: "hello.ok",
          protocol: "memory",
          flags: {
            ...getMemoryProtocolFlags(),
            routedAuthV1: routed,
            connectionAuth: true,
          },
          sessionOpen: {
            audience: identity.did(),
            ...(routed ? { deployment: "sdk-unit" } : {}),
            challenge: {
              value: "11".repeat(32),
              expiresAt: Math.floor(Date.now() / 1000) + 60,
            },
          },
          ...(routerFrameSlots === undefined ? {} : { routerFrameSlots }),
        })
      }`);
      return Promise.resolve();
    },
  };
  return { transport, selections };
}

describe("client-router-frame-slots", () => {
  for (const limit of [undefined, null, 1, 9876, Number.MAX_SAFE_INTEGER]) {
    it(`forwards the routed slot limit ${String(limit)} without collapsing absence and null`, async () => {
      const p = await peer([limit]);
      const client = await connect({ transport: p.transport });
      try {
        expect(p.selections).toEqual([
          [false],
          [true, undefined, undefined, limit, false, undefined, false],
        ]);
      } finally {
        await client.close();
      }
    });
  }

  for (
    const limit of [false, true, 0, -1, 1.5, 2 ** 53, "150000", {}, []]
  ) {
    it(`rejects the invalid advertised slot limit ${JSON.stringify(limit)}`, async () => {
      const p = await peer([limit]);
      await expect(connect({ transport: p.transport })).rejects.toThrow(
        "memory handshake expected hello.ok",
      );
      expect(p.selections).toEqual([[false]]);
    });
  }

  it("sends grouped reads that fit the router when the endpoint's slot limit is unknown", async () => {
    const p = await peer([150_000]);
    const sendHello = p.transport.send;
    let receive = (_payload: string) => {};
    const client = await connect({
      transport: {
        ...p.transport,
        setReceiver(callback) {
          receive = callback;
          p.transport.setReceiver(callback);
        },
        async send(payload) {
          const frame = decodeMemoryBoundary(payload);
          if (!isFabricPlainObject(frame) || frame.type !== "transact") {
            return await sendHello(payload);
          }
          expect(frame.groupedReads).toBe(true);
          receive(encodeMemoryBoundary({
            type: "response",
            requestId: frame.requestId,
            ok: "received",
          }));
        },
      },
    });
    try {
      const prefix = Array<string>(62_500).fill("x");
      const confirmed = Array.from({ length: 16 }, (_, i) => ({
        id: "of:doc",
        seq: 0,
        path: [...prefix, String(i)],
      }));
      expect(
        await client.request({
          type: "transact",
          requestId: "submit",
          space: "space",
          sessionId: "session",
          commit: {
            localSeq: 1,
            operations: [],
            reads: { confirmed, pending: [] },
          },
        }, { checkNewCommitSlots: true }),
      ).toBe("received");
    } finally {
      await client.close();
    }
  });

  it("omits the advertised slot limit for a direct deployment", async () => {
    const p = await peer([null], false);
    const client = await connect({ transport: p.transport });
    try {
      expect(p.selections).toEqual([
        [false],
        [false, undefined, undefined, undefined, false, undefined, false],
      ]);
    } finally {
      await client.close();
    }
  });

  it("replaces a null slot limit with an old server's omitted limit after reconnect", async () => {
    const p = await peer([null, undefined, 97]);
    const client = await connect({ transport: p.transport });
    try {
      client.restartConnection(new Error("replace null-limit connection"));
      await client.restoreConnection();
      client.restartConnection(new Error("replace old-server connection"));
      await client.restoreConnection();
      expect(p.selections).toEqual([
        [false],
        [true, undefined, undefined, null, false, undefined, false],
        [false],
        [true, undefined, undefined, undefined, false, undefined, false],
        [false],
        [true, undefined, undefined, 97, false, undefined, false],
      ]);
    } finally {
      await client.close();
    }
  });
});
