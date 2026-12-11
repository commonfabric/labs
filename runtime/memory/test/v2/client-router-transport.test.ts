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
import { MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES } from "../../v2/message-compression.ts";
import { ROUTED_PART_BYTES } from "../../v2/routed-limits.ts";
import { ROUTER_BODY_LIMIT } from "../../v2/router-protocol.ts";

const MiB = 1024 * 1024;

/** The request bounds a router that advertises none leaves a client. */
const DEFAULT_BOUNDS = { raw: 4 * MiB, expanded: 4 * MiB };

/**
 * Constructs a streaming-capable peer whose hello advertises one transport,
 * and the request bounds in `advertised`. It answers every request after the
 * hello with an empty `ok`, and keeps the requests in `requests`.
 */
async function peer(
  routerTransport: unknown,
  routerUploadWindow = 262_144,
  {
    compression = false,
    offered = false,
    flags = {},
  }: {
    compression?: boolean;
    offered?: boolean;
    /** Capabilities the server advertises beyond this build's own. */
    flags?: Record<string, boolean>;
  } = {},
  advertised: Record<string, unknown> = {},
) {
  const identity = await Identity.fromRaw(new Uint8Array(32).fill(152));
  const selections: Parameters<
    NonNullable<Transport["setRoutedMessagesEnabled"]>
  >[] = [];
  const requests: string[] = [];
  let receiver = (_: string) => {};
  const transport: Transport = {
    supportsRouterStreaming: true,
    supportsMessageCompression: compression,
    setReceiver: (callback) => receiver = callback,
    setRoutedMessagesEnabled: (...args) => selections.push(args),
    reset: () => {},
    close: () => Promise.resolve(),
    send: (payload) => {
      const message = decodeMemoryBoundary(payload);
      if (!isFabricPlainObject(message)) throw new Error("Expected a request");
      if (message.type !== "hello") {
        requests.push(payload);
        receiver(encodeMemoryBoundary({
          type: "response",
          requestId: message.requestId,
          ok: {},
        }));
        return Promise.resolve();
      }
      receiver(`fvj1:${
        JSON.stringify({
          type: "hello.ok",
          protocol: "memory",
          flags: {
            ...getMemoryProtocolFlags(),
            routedAuthV1: true,
            connectionAuth: true,
            routedCompressionV1: offered,
            ...flags,
          },
          sessionOpen: {
            audience: identity.did(),
            deployment: "sdk-unit",
            challenge: {
              value: "11".repeat(32),
              expiresAt: Math.floor(Date.now() / 1000) + 60,
            },
          },
          ...(routerTransport === undefined ? {} : { routerTransport }),
          routerUploadWindow,
          ...advertised,
        })
      }`);
      return Promise.resolve();
    },
  };
  return { transport, selections, requests };
}

/** A request whose encoding takes `bytes` UTF-8 bytes. */
const requestOf = (bytes: number): string => {
  const base = encodeMemoryBoundary({ type: "transact", value: "" });
  return encodeMemoryBoundary({
    type: "transact",
    value: "x".repeat(bytes - base.length),
  });
};

describe("client-router-transport", () => {
  it("selects streaming for private transport version 1", async () => {
    const p = await peer(1);
    const client = await connect({ transport: p.transport });
    try {
      expect(p.selections).toEqual([
        [false],
        [true, 1, 262_144, undefined, false, DEFAULT_BOUNDS],
      ]);
    } finally {
      await client.close();
    }
  });

  // End-to-end compression needs this client's compression and the router's
  // offer of `routedCompressionV1`; either alone selects text bodies.
  for (
    const [compression, offered, expected] of [
      [true, true, true],
      [true, false, false],
      [false, true, false],
    ] as const
  ) {
    it(`selects compressed bodies \`${expected}\` for compression \`${compression}\` and an offer \`${offered}\``, async () => {
      const p = await peer(1, 262_144, { compression, offered });
      const client = await connect({ transport: p.transport });
      try {
        expect(p.selections).toEqual([
          [false],
          [true, 1, 262_144, undefined, expected, DEFAULT_BOUNDS],
        ]);
      } finally {
        await client.close();
      }
    });
  }

  // A router may offer a version this build predates. That is no streaming
  // for this client, not a failed handshake: routed framing stays legacy.
  for (const routerTransport of [2, 0, "1", true, {}]) {
    it(
      `keeps legacy routed framing for routerTransport ${
        JSON.stringify(routerTransport)
      }`,
      async () => {
        const p = await peer(routerTransport);
        const client = await connect({ transport: p.transport });
        try {
          expect(client.isConnected()).toBe(true);
          expect(p.selections).toEqual([
            [false],
            [true, undefined, 262_144, undefined, false],
          ]);
        } finally {
          await client.close();
        }
      },
    );
  }

  // The wire bound is the router's, clamped to the largest body a header
  // may declare; the expanded bound the router's, clamped to the most a
  // compressed memory message expands to, and never below the wire bound.
  for (
    const [name, advertised, raw, expanded] of [
      ["nothing", {}, 4 * MiB, 4 * MiB],
      ["a wire bound alone", { routerRequestBytes: 6 * MiB }, 6 * MiB, 6 * MiB],
      ["a smaller wire bound", { routerRequestBytes: MiB }, MiB, MiB],
      [
        "both bounds",
        { routerRequestBytes: 6 * MiB, routerRequestExpandedBytes: 16 * MiB },
        6 * MiB,
        16 * MiB,
      ],
      [
        "an expanded bound below the wire bound",
        { routerRequestBytes: 6 * MiB, routerRequestExpandedBytes: MiB },
        6 * MiB,
        6 * MiB,
      ],
      [
        "bounds past this client's ceilings",
        {
          routerRequestBytes: 2 * ROUTER_BODY_LIMIT,
          routerRequestExpandedBytes: 2 * MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES,
        },
        ROUTER_BODY_LIMIT,
        MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES,
      ],
    ] as const
  ) {
    it(`takes its streamed request bounds from a router advertising ${name}`, async () => {
      const p = await peer(1, 262_144, {}, advertised);
      const client = await connect({ transport: p.transport });
      try {
        expect(p.selections.at(-1)?.[5]).toEqual({ raw, expanded });
        // Sent as text, a request is held to the wire bound.
        expect(client.requestBytesLimit).toBe(raw);
        expect(client.fitsOneRequest(requestOf(raw))).toBe(true);
        expect(client.fitsOneRequest(requestOf(raw + 1))).toBe(false);
      } finally {
        await client.close();
      }
    });
  }

  it("holds a request it compresses to the expanded bound", async () => {
    const p = await peer(1, 262_144, { compression: true, offered: true }, {
      routerRequestBytes: 6 * MiB,
      routerRequestExpandedBytes: 16 * MiB,
    });
    const client = await connect({ transport: p.transport });
    try {
      expect(p.selections.at(-1)).toEqual([
        true,
        1,
        262_144,
        undefined,
        true,
        { raw: 6 * MiB, expanded: 16 * MiB },
      ]);
      expect(client.requestBytesLimit).toBe(16 * MiB);
      expect(client.fitsOneRequest(requestOf(16 * MiB))).toBe(true);
      expect(client.fitsOneRequest(requestOf(16 * MiB + 1))).toBe(false);
    } finally {
      await client.close();
    }
  });

  it("keeps 4 MiB for legacy routed framing, whatever the router advertises", async () => {
    const p = await peer(undefined, 262_144, { compression: true }, {
      routerRequestBytes: 6 * MiB,
      routerRequestExpandedBytes: 16 * MiB,
    });
    const client = await connect({ transport: p.transport });
    try {
      expect(p.selections.at(-1)).toEqual([
        true,
        undefined,
        262_144,
        undefined,
        false,
      ]);
      expect(client.requestBytesLimit).toBe(4 * MiB);
      expect(client.fitsOneRequest(requestOf(4 * MiB))).toBe(true);
      expect(client.fitsOneRequest(requestOf(4 * MiB + 1))).toBe(false);
    } finally {
      await client.close();
    }
  });

  for (const field of ["routerRequestBytes", "routerRequestExpandedBytes"]) {
    for (const value of [0, -1, 1.5, 2 ** 53, "6291456", null, true, {}, []]) {
      it(`fails the handshake on \`${field}\` ${JSON.stringify(value)}`, async () => {
        const p = await peer(1, 262_144, {}, { [field]: value });
        await expect(connect({ transport: p.transport })).rejects.toThrow(
          "memory handshake expected hello.ok",
        );
      });
    }
  }

  it("stages a watch set past 4 MiB in parts, however large a request the router takes", async () => {
    const p = await peer(1, 262_144, {}, { routerRequestBytes: 64 * MiB });
    const client = await connect({ transport: p.transport });
    try {
      // The router reads a control message whole within its own 4 MiB.
      await client.requestWatchSet({
        type: "session.watch.set",
        requestId: "large-set",
        space: "did:key:z6Mk-large-set",
        sessionId: "s",
        watches: Array.from({ length: 1200 }, (_, i) => ({
          id: `watch-${i}`,
          kind: "graph" as const,
          query: {
            roots: [{
              id: `of:${i}-${"x".repeat(4096)}`,
              selector: { path: [], schema: false },
            }],
          },
        })),
      });
      expect(p.requests.length).toBeGreaterThan(1);
      for (const request of p.requests) {
        expect(request.length).toBeLessThanOrEqual(ROUTED_PART_BYTES);
      }
      // A commit is still held to the router's bound.
      expect(client.requestBytesLimit).toBe(64 * MiB);
    } finally {
      await client.close();
    }
  });

  it("refuses unsent a watch set past 4 MiB that a server without staged sets would take whole", async () => {
    const p = await peer(1, 262_144, { flags: { watchSetPartsV1: false } }, {
      routerRequestBytes: 64 * MiB,
    });
    const client = await connect({ transport: p.transport });
    const watchSet = (requestId: string, length: number) => ({
      type: "session.watch.set" as const,
      requestId,
      space: "did:key:z6Mk-whole-set",
      sessionId: "s",
      watches: Array.from({ length }, (_, i) => ({
        id: `watch-${i}`,
        kind: "graph" as const,
        query: {
          roots: [{
            id: `of:${i}-${"x".repeat(4096)}`,
            selector: { path: [], schema: false },
          }],
        },
      })),
    });
    try {
      // The router reads a control message whole within its own 4 MiB, so
      // it would refuse this set; the client refuses it first.
      await expect(client.requestWatchSet(watchSet("large-set", 1200)))
        .rejects.toMatchObject({ name: "MessageTooLargeError" });
      expect(p.requests).toEqual([]);
      // A set within 4 MiB goes whole.
      await client.requestWatchSet(watchSet("small-set", 10));
      expect(p.requests).toHaveLength(1);
    } finally {
      await client.close();
    }
  });
});
