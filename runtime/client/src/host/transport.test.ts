import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  DeviceKey,
  openStatement,
  parseDid,
  type SessionKey,
  SigningKey,
  verifyCose,
  verifySignature,
  welcomeStatement,
} from "../identity/mod.ts";
import { deliveryFragment } from "../protocol/binary.ts";
import {
  type Bytes,
  coseToBeSigned,
  decodeClientMessage,
  decodeControl,
  decodeMessage,
  decodeServerMessage,
  encodeControl,
  encodeMessage,
  type Positions,
  readCoseSign1,
  type SubscribeMessage,
} from "../protocol/mod.ts";
import {
  attachSession,
  decodeSigned,
  sessionAnchor,
} from "../trusted/interaction.ts";
import {
  authenticateSocket,
  discontinuity,
  WebSocketRowTransport,
} from "./transport.ts";

const empty = new Uint8Array();
const utf8 = new TextEncoder();

function subscribe(positions?: Positions): SubscribeMessage {
  return {
    kind: "subscribe",
    space: "01",
    subId: 1,
    requestId: 1,
    view: 1,
    parameters: empty,
    window: { cursor: empty, count: 1 },
    heldPlanHashes: [],
    positions,
    includeChanges: false,
  };
}

function baseline(seq: bigint, requestId: number, positions: Positions) {
  return encodeMessage({
    kind: "first",
    seq,
    subId: 1,
    requestId,
    positions,
    plans: empty,
    labels: empty,
    identifiers: empty,
    rows: Uint8Array.of(9),
    supportRows: empty,
  });
}

/** Supplies real WebSocket ordering, close events and binary frames. */
async function pair(
  run: (client: WebSocket, server: WebSocket) => Promise<void>,
) {
  const opened = Promise.withResolvers<WebSocket>();
  const http = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    (request) => {
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.binaryType = "arraybuffer";
      socket.onopen = () => opened.resolve(socket);
      return response;
    },
  );
  const client = new WebSocket("ws://127.0.0.1:" + http.addr.port + "/ws");
  client.binaryType = "arraybuffer";
  const closed = Promise.withResolvers<void>();
  client.addEventListener("close", () => closed.resolve(), { once: true });
  const [server] = await Promise.all([
    opened.promise,
    new Promise<void>((resolve) => client.onopen = () => resolve()),
  ]);
  try {
    await run(client, server);
  } finally {
    client.close();
    server.close();
    await closed.promise;
    await http.shutdown();
  }
}

function next(socket: WebSocket) {
  return new Promise<Bytes>((resolve, reject) => {
    socket.onmessage = (e) => resolve(new Uint8Array(e.data));
    socket.onclose = () => reject(new Error("Socket closed"));
  });
}

async function challenge(
  client: WebSocket,
  server: WebSocket,
  fault?: "signature" | "binding" | "offer",
  key: SessionKey = new SigningKey(),
  expires = 1000n,
) {
  const deployment = new SigningKey();
  const ready = authenticateSocket(client, { key, identity: deployment.did });
  const response = next(server);
  const nonce = new Uint8Array(16);
  server.send(
    encodeControl({
      kind: "challenge",
      nonce,
      time: 1n,
      identity: deployment.did,
      offers: ["base", "d52-compact"],
      requires: ["base"],
    }),
  );
  const open = decodeControl(await response);
  if (open.kind !== "open") throw new Error("Missing open");
  const authority = new URL(client.url).host;
  expect(open.signingKey).toEqual(key.publicKey);
  expect(
    verifySignature(
      key.publicKey,
      coseToBeSigned(openStatement(nonce, deployment.did, authority)),
      readCoseSign1(open.signature),
    ),
  ).toBe(key.did);
  const renewalNonce = crypto.getRandomValues(new Uint8Array(16));
  const serverSignature =
    (fault === "signature" ? new SigningKey() : deployment).signCoseSign1(
      welcomeStatement(open.clientNonce, key.did),
    );
  const welcome = encodeControl({
    kind: "welcome",
    offers: fault === "offer" ? ["base"] : ["base", "d52-compact"],
    principal: key.did,
    expires,
    renewalNonce,
    retryWindowMs: 100n,
    limits: { message: 100000, window: 100, eventsPerSecond: 10 },
    token: new Uint8Array(32),
    serverKey: deployment.publicKey,
    serverSignature,
  });
  server.send(
    fault === "binding" ? welcome : attachSession(welcome, {
      sessionSlot: 0,
      sessionAnchor: sessionAnchor(
        deployment.did,
        nonce,
        open.clientNonce,
        key.publicKey,
      ),
      welcome: {
        microMacKey: new Uint8Array(32),
        sealAgeMs: 500,
        maxUnsealedFrames: 32,
        maxUnsealedBytes: 65536,
        sealDeadlineMs: 1000,
        renderValidityMs: 60000n,
      },
    }),
  );
  return { ready, key, renewalNonce };
}

describe("WebSocketRowTransport", {
  ignore: Deno.permissions.querySync({ name: "net" }).state !== "granted",
}, () => {
  it("T-CONN-4 ends the connection when another deployment signs the welcome", () =>
    pair(async (client, server) => {
      const { ready } = await challenge(client, server, "signature");
      await expect(ready).rejects.toThrow("Invalid deployment signature");
      expect(client.readyState).not.toBe(WebSocket.OPEN);
    }));
  it("rejects a signed welcome without the interaction binding", () =>
    pair(async (client, server) => {
      const { ready } = await challenge(client, server, "binding");
      await expect(ready).rejects.toThrow("Missing session binding");
      expect(client.readyState).not.toBe(WebSocket.OPEN);
    }));
  it("rejects a signed welcome without the compact offer", () =>
    pair(async (client, server) => {
      const { ready } = await challenge(client, server, "offer");
      await expect(ready).rejects.toThrow("d52-compact");
      expect(client.readyState).not.toBe(WebSocket.OPEN);
    }));
  it("T-CONN-7 signs the renewal nonce and consumes renewed outside delivery order", () =>
    pair(async (client, server) => {
      const { ready, key, renewalNonce } = await challenge(client, server);
      const renewal = next(server);
      await ready;
      const renew = decodeControl(await renewal);
      if (renew.kind !== "renew") throw new Error("Missing renewal");
      expect(
        verifyCose(
          key.publicKey,
          Uint8Array.of(...utf8.encode("cf-row/renew-v2\0"), ...renewalNonce),
          renew.signature,
        ),
      ).toBe(key.did);
      const delivery = next(client);
      server.send(
        encodeControl({
          kind: "renewed",
          expires: 5000n,
          renewalNonce: new Uint8Array(16),
        }),
      );
      server.send(baseline(1n, 1, { space: 0n }));
      expect(decodeServerMessage(await delivery).kind).toBe("first");
    }));
  it("sends what a device key signs in order, before it closes the socket", () =>
    pair(async (client, server) => {
      const key = (await DeviceKey.generate())!;
      const { ready } = await challenge(
        client,
        server,
        undefined,
        key,
        60_000n,
      );
      await ready;
      const received: (bigint | string)[] = [];
      const closed = Promise.withResolvers<void>();
      server.onclose = () => closed.resolve();
      server.onmessage = ({ data }) => {
        const bytes = new Uint8Array(data);
        if (bytes[5] >= 13 && bytes[5] <= 19) return;
        if (bytes[5] < 39) {
          received.push(decodeClientMessage(bytes).kind);
          return;
        }
        const event = decodeSigned(bytes);
        if (event.kind !== "event") throw new Error("Expected an event");
        received.push(event.eventSeq, event.clientEventId.toHex());
      };
      const ids = ["01", "02", "03"].map((byte) => byte.repeat(32));
      const transport = new WebSocketRowTransport(client);

      for (const clientEventId of ids) {
        transport.send(encodeMessage({
          kind: "event",
          space: parseDid(key.did)!.toHex(),
          instance: "04".repeat(32),
          planHash: "05".repeat(32),
          handler: 1,
          arguments: empty,
          sessionValues: empty,
          dependencies: [],
          createdAtMs: 1,
          clientEventId,
        }));
      }
      transport.send(encodeMessage({ kind: "unsubscribe", subId: 1 }));
      transport.close();
      await closed.promise;

      expect(received).toEqual([
        ...ids.flatMap((id, index) => [BigInt(index + 1), id]),
        "unsubscribe",
      ]);
    }));
  it("T-CONN-11 installs an unsolicited First without reopening or replaying", () =>
    pair(async (client, server) => {
      const transport = new WebSocketRowTransport(client);
      const states: boolean[] = [];
      const replacement = Promise.withResolvers<Bytes>();
      const first = next(server);
      transport.listen({
        connected: (v) => states.push(v),
        receive(bytes) {
          const m = decodeServerMessage(bytes);
          if (
            m.kind === "frame" && m.deltas[0]?.positions.space === 9n
          ) replacement.resolve(bytes);
        },
        fail: replacement.reject,
      });
      transport.send(encodeMessage(subscribe()));
      await first;
      server.send(baseline(1n, 1, { space: 0n, generation: 0n }));
      server.send(baseline(2n, 2, { space: 9n, generation: 0n }));
      const bytes = await replacement.promise;
      expect(decodeMessage(bytes)).toMatchObject({
        kind: "first",
        requestId: 1,
        seq: 2n,
        rows: Uint8Array.of(9),
      });
      expect(deliveryFragment(bytes, 0, 2n)[5]).toBe(4);
      expect(states).toEqual([true]);
      expect(client.readyState).toBe(WebSocket.OPEN);
      transport.close();
    }));
  it("CLIENT-14 takes nothing from the earlier connection after a reconnect", () =>
    pair((earlier, server) =>
      pair(async (client, current) => {
        const transport = new WebSocketRowTransport(earlier);
        const delivered: bigint[] = [];
        let arrived = Promise.withResolvers<void>();
        transport.listen({
          connected(open) {
            if (open) transport.send(encodeMessage(subscribe()));
          },
          receive(bytes) {
            const message = decodeServerMessage(bytes);
            if (message.kind === "first") delivered.push(message.seq);
            arrived.resolve();
          },
          fail: (error) => arrived.reject(error),
        });
        const positions = { space: 0n, generation: 1n };
        await next(server);
        server.send(baseline(5n, 1, positions));
        await arrived.promise;
        arrived = Promise.withResolvers();
        const subscribed = next(current);
        transport.connect(client);
        await subscribed;
        const late = baseline(6n, 1, positions);
        earlier.dispatchEvent(
          new MessageEvent("message", { data: late.buffer }),
        );
        current.send(baseline(1n, 1, positions));
        await arrived.promise;
        expect(delivered).toEqual([5n, 1n]);
        transport.close();
      })
    ));
  it("keeps what it holds when the position is another number", () => {
    const held = { space: 7n, user: 3n, generation: 1n };
    for (const space of [0n, 7n, 9n]) {
      expect(discontinuity(held, { space, generation: 1n })).toBe(false);
    }
  });

  it("T-CONN-6 discards positions on a new generation", () =>
    pair(async (client, server) => {
      const held = { space: 0n, generation: 1n };
      const restored = { space: 0n, generation: 2n };
      const transport = new WebSocketRowTransport(client);
      const first = next(server);
      const delivered = Promise.withResolvers<Bytes>();
      expect(discontinuity(held, restored)).toBe(true);
      let requestId = 0;
      const openings: (string | undefined)[] = [];
      transport.listen({
        connected(v, reason) {
          if (v) {
            openings.push(reason);
            transport.send(
              encodeMessage({ ...subscribe(held), requestId: ++requestId }),
            );
          }
        },
        receive: delivered.resolve,
        fail: delivered.reject,
      });
      await first;
      const retry = next(server);
      server.send(baseline(1n, 1, restored));
      const message = decodeClientMessage(await retry);
      expect(openings).toEqual([undefined, "positionReset"]);
      if (message.kind !== "subscribe") {
        throw new Error("Expected fresh subscription");
      }
      expect(message.positions).toBeUndefined();
      server.send(baseline(2n, message.requestId, restored));
      const bytes = await delivered.promise;
      expect(decodeServerMessage(bytes)).toMatchObject({
        kind: "first",
        positions: restored,
        seq: 1n,
      });
      expect(deliveryFragment(bytes, 0, 2n)[5]).toBe(0x44);
      transport.close();
    }));
});
