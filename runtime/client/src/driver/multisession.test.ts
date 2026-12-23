import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  encodeDetachedDelegation,
  fullScope,
  issueDelegation,
  keyThumbprint,
  openStatement,
  parseDid,
  SigningKey,
  verifyCose,
  verifySignature,
  welcomeStatement,
} from "../identity/mod.ts";
import {
  type Bytes,
  coseToBeSigned,
  decodeClientMessage,
  decodeControl,
  encodeControl,
  encodeMessage,
  readCoseSign1,
} from "../protocol/mod.ts";
import {
  attachSession,
  decodeSigned,
  sessionAnchor,
} from "../trusted/interaction.ts";
import { RowDriver } from "./mod.ts";

const empty = new Uint8Array();
const instance = "02".repeat(32);
const session = 0x8102;

/** Runs a single WebSocket peer with a FIFO of incoming binary messages. */
async function loopback(
  run: (
    socket: WebSocket,
    peer: WebSocket,
    read: () => Promise<Bytes>,
  ) => Promise<void>,
) {
  const ready = Promise.withResolvers<WebSocket>();
  const stream = new ReadableStream<Bytes>({
    start(controller) {
      void ready.promise.then((socket) => {
        socket.onmessage = ({ data }) =>
          controller.enqueue(new Uint8Array(data));
        socket.onclose = () => controller.close();
      });
    },
  });
  const reader = stream.getReader();
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    (request) => {
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.binaryType = "arraybuffer";
      socket.onopen = () => ready.resolve(socket);
      return response;
    },
  );
  const socket = new WebSocket("ws://127.0.0.1:" + server.addr.port);
  try {
    await run(socket, await ready.promise, async () => {
      const next = await reader.read();
      if (next.done) throw new Error("Connection ended");
      return next.value;
    });
  } finally {
    socket.close();
    await server.shutdown();
  }
}

describe("RowDriver", () => {
  it(
    "isolates subscriptions, events and leases across a refused further open",
    {
      ignore: Deno.permissions.querySync({ name: "net" }).state !== "granted",
    },
    async () => {
      await loopback(async (socket, peer, read) => {
        const server = new SigningKey();
        const person = new SigningKey();
        const space = parseDid(person.did)!.toHex();
        const profile = new SigningKey();
        const device = new SigningKey();
        const identity = server.did;
        const utf8 = (s: string) => new TextEncoder().encode(s);
        const nonce = (n: number) => new Uint8Array(16).fill(n);
        // Identifiers of the keys a welcomed `open` has presented.
        const presented = new Set<string>();
        const challenge = async (n: number, key: SigningKey) => {
          peer.send(
            encodeControl({
              kind: "challenge",
              nonce: nonce(n),
              identity,
              time: 0n,
              offers: ["base", "d52-compact"],
              requires: [],
            }),
          );
          const open = decodeControl(await read());
          if (open.kind !== "open") throw new Error("Expected open");
          expect(open.signingKey).toEqual(
            presented.has(key.did)
              ? keyThumbprint(key.publicKey)
              : key.publicKey,
          );
          expect(verifySignature(
            key.publicKey,
            coseToBeSigned(
              openStatement(nonce(n), identity, new URL(socket.url).host),
            ),
            readCoseSign1(open.signature),
          )).toBe(key.did);
          return {
            ...open,
            signer: key.did,
            anchor: sessionAnchor(
              identity,
              nonce(n),
              open.clientNonce,
              key.publicKey,
            ),
          };
        };
        const welcome = (
          id: number,
          principal: string,
          { clientNonce, anchor, signer }: Awaited<
            ReturnType<typeof challenge>
          >,
        ) => {
          presented.add(signer);
          peer.send(attachSession(
            encodeControl({
              kind: "welcome",
              offers: ["base", "d52-compact"],
              session: id,
              maxSessions: 3,
              principal,
              expires: id ? 4000n : 60000n,
              renewalNonce: nonce(id ? 9 : 8),
              retryWindowMs: 100n,
              token: new Uint8Array(32),
              limits: { message: 65536, window: 50, eventsPerSecond: 1 },
              serverKey: server.publicKey,
              serverSignature: server.signCoseSign1(
                welcomeStatement(clientNonce, principal),
              ),
            }),
            {
              sessionSlot: id,
              sessionAnchor: anchor,
              welcome: {
                microMacKey: new Uint8Array(32),
                sealAgeMs: 500,
                maxUnsealedFrames: 2,
                maxUnsealedBytes: 1024,
                sealDeadlineMs: 1000,
                renderValidityMs: 100n,
              },
            },
          ));
        };
        const first = RowDriver.authenticate(socket, space, person, identity);
        welcome(0, person.did, await challenge(1, person));
        const a = await first;
        expect(a.session).toBe(0);
        expect(a.maxSessions).toBe(3);
        const chain = [
          issueDelegation(profile, {
            kind: "represents",
            delegate: device.did,
            server: identity,
            scope: fullScope,
            notBefore: 0n,
            expires: 120000n,
          }),
        ];
        const readsFor = issueDelegation(person, {
          kind: "reads-for",
          delegate: profile.did,
          server: identity,
          scope: { ...fullScope, role: "reader" },
          notBefore: 0n,
          expires: 120000n,
        });
        const elsewhere = issueDelegation(profile, {
          kind: "represents",
          delegate: device.did,
          server: profile.did,
          scope: fullScope,
          notBefore: 0n,
          expires: 120000n,
        });
        // Nothing is sent, so the next message is the request that follows.
        await expect(a.openFurtherSession(device, { chain: [elsewhere] }))
          .rejects.toThrow("not for this server");
        const next = a.openFurtherSession(device, { chain, readsFor });
        expect(decodeControl(await read())).toEqual({ kind: "further" });
        const proof = await challenge(2, device);
        expect(proof.chain).toEqual(chain.map(encodeDetachedDelegation));
        expect(proof.readsFor).toEqual(encodeDetachedDelegation(readsFor));
        // The first session presented the person's key, which signed the
        // read grant, so this `open` carries the profile's key alone.
        expect(proof.keys).toEqual([profile.publicKey]);
        welcome(session, profile.did, proof);
        const b = await next;
        expect(b.session).toBe(session);
        expect(b.principal).toBe(profile.did);
        const rejected = b.openFurtherSession(person);
        expect(decodeControl(await read())).toEqual({ kind: "further" });
        await challenge(3, person);
        peer.send(
          encodeControl({
            kind: "refused",
            reason: "authentication",
            features: [],
          }),
        );
        await expect(rejected).rejects.toThrow("authentication");

        const extra = b.openFurtherSession(person);
        expect(decodeControl(await read())).toEqual({ kind: "further" });
        welcome(8, person.did, await challenge(4, person));
        const c = await extra;
        await expect(a.openFurtherSession(person)).rejects.toThrow(
          "Session limit",
        );
        const closed = c.receive();
        peer.send(
          encodeControl({ kind: "closing", session: 8, reason: "expired" }),
        );
        await expect(closed).rejects.toThrow("expired");

        const positions = { space: 1n, generation: 1n };
        const subscribe = (driver: RowDriver) =>
          driver.subscribe(7, positions, { instance, view: 2 });
        const left = subscribe(a), right = subscribe(b);
        for (const id of [undefined, session]) {
          const request = decodeClientMessage(await read());
          if (request.kind !== "subscribe") {
            throw new Error("Expected subscribe");
          }
          expect(request.session).toBe(id);
          expect(request.requestId).toBe(1);
        }
        const frame = {
          kind: "frame" as const,
          identifiers: empty,
          plans: empty,
          labels: empty,
        };
        for (const id of [session, 0]) {
          peer.send(encodeMessage({
            ...frame,
            session: id,
            seq: 1n,
            deltas: [{
              subId: 7,
              requestId: 1,
              positions,
              delta: Uint8Array.of(id ? 2 : 1),
            }],
            outcomes: [],
          }));
        }
        expect(await left).toMatchObject({
          deltas: [{ delta: Uint8Array.of(1) }],
        });
        expect(await right).toMatchObject({
          deltas: [{ delta: Uint8Array.of(2) }],
        });

        b.bindSpaceKey(person.publicKey);
        const event = a.event(1, empty, "ab".repeat(32), {
          instance,
          planHash: "03".repeat(32),
        });
        const results = Promise.all([a.invoke(event), b.invoke(event)]);
        // If a wire assertion fails, teardown closes both pending calls.
        results.catch(() => {});
        for (const id of [0, session]) {
          const request = decodeSigned(await read());
          if (request.kind !== "event") throw new Error("Expected event");
          expect(request.sessionSlot).toBe(id);
          expect(request.clientEventId.toHex()).toBe(event.clientEventId);
          peer.send(
            encodeMessage({
              ...frame,
              session: id,
              seq: 2n,
              deltas: [],
              outcomes: [{
                clientEventId: event.clientEventId,
                kind: "busy",
                retryAfterMs: id ? 2 : 1,
              }],
            }),
          );
        }
        expect(await results).toMatchObject([{ retryAfterMs: 1 }, {
          retryAfterMs: 2,
        }]);
        const ended = a.receive();
        peer.send(encodeControl({ kind: "closing", reason: "expired" }));
        await expect(ended).rejects.toThrow("expired");
        expect(() => a.unsubscribe(7)).toThrow("expired");
        const renew = decodeControl(await read());
        if (renew.kind !== "renew") throw new Error("Expected renewal");
        expect(renew.session).toBe(session);
        expect(
          verifyCose(
            device.publicKey,
            Uint8Array.of(...utf8("cf-row/renew-v2\0"), ...nonce(9)),
            renew.signature,
          ),
        ).toBe(device.did);
        peer.send(
          encodeControl({
            kind: "renewed",
            session,
            expires: 60000n,
            renewalNonce: nonce(10),
          }),
        );
        peer.send(
          encodeMessage({
            ...frame,
            session,
            seq: 3n,
            deltas: [],
            outcomes: [],
          }),
        );
        expect((await b.receive(2)).seq).toBe(3n);
        b.unsubscribe(7);
        expect(decodeClientMessage(await read())).toEqual({
          kind: "unsubscribe",
          subId: 7,
          session,
        });
        await b.close();
      });
    },
  );
});
