/** Verifies the browser's session routing and connection lifetime. */

import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import {
  arrivedAt,
  rememberServerKey,
  SessionSockets,
  welcomeServerKey,
} from "../../src/host/session-sockets.ts";
import {
  bindSigningQueue,
  SigningQueue,
} from "../../src/host/signing-queue.ts";
import { PresenceBridge } from "../../src/presence/bridge.ts";
import {
  type Bytes,
  coseSign1,
  decodeClientMessage,
  decodeControl,
  decodePresence,
  encodeControl,
  encodeMessage,
  encodePresence,
  FrameReader,
  FrameWriter,
  MAX_FRAME_BYTES,
  type Welcome,
} from "../../src/protocol/mod.ts";
import { encodeMicro } from "../../src/trusted/interaction.ts";

const url = new URL("wss://example.test/session");
const principal = "a".repeat(57);
const nonce = new Uint8Array(16);
const signature = new Uint8Array(3309);
const challenge = encodeControl({
  kind: "challenge",
  nonce,
  identity: principal,
  time: 1n,
  offers: ["base"],
  requires: ["base"],
});
const proof = encodeControl({
  kind: "open",
  clientKind: "row",
  understands: ["base", "release-session"],
  requires: ["base"],
  clientNonce: nonce,
  signingKey: new Uint8Array(1952),
  signature: coseSign1(signature),
  chain: [],
});
const welcome: Welcome = {
  kind: "welcome",
  offers: ["base", "release-session"],
  maxSessions: 3,
  principal,
  expires: 100n,
  renewalNonce: nonce,
  retryWindowMs: 100n,
  limits: { message: 65536, window: 50, eventsPerSecond: 1 },
  token: new Uint8Array(32),
  serverSignature: coseSign1(signature),
};

/** Records real envelopes and supplies each handshake message separately. */
function peer(url: string) {
  const sent: Bytes[] = [];
  const socket = Object.assign(new EventTarget(), {
    url,
    protocol: "cf-row-v1",
    readyState: Number(WebSocket.OPEN),
    send(bytes: Bytes) {
      sent.push(bytes);
    },
    close() {
      if (socket.readyState === WebSocket.CLOSED) return;
      socket.readyState = WebSocket.CLOSED;
      socket.dispatchEvent(new CloseEvent("close"));
    },
  });
  const deliver = (bytes: Bytes) =>
    socket.dispatchEvent(new MessageEvent("message", { data: bytes.buffer }));
  return {
    socket,
    sent,
    deliver,
    authenticate(session: number, options: Partial<Welcome> = {}) {
      deliver(challenge);
      expect(sent.at(-1)).toEqual(proof);
      deliver(encodeControl({ ...welcome, session, ...options }));
    },
    acknowledge(session: number) {
      deliver(encodeControl({ kind: "closing", reason: "restart", session }));
    },
  };
}

/** Creates a deployment and a driver that answers each challenge. */
function fixture() {
  const peers: ReturnType<typeof peer>[] = [];
  const pool = new SessionSockets((url) => {
    const remote = peer(url);
    peers.push(remote);
    return remote.socket as WebSocket;
  });
  function open(login = false) {
    const channel = pool.open(url, login);
    const received: Bytes[] = [];
    channel.onmessage = ({ data }) => {
      const bytes = new Uint8Array(data);
      if (bytes[5] === 13) channel.send(proof);
      else received.push(bytes);
    };
    return { channel, received };
  }
  return { open, peers, pool };
}

/** Opens a session whose messages have an order, as a signing session's do. */
function signing() {
  const { open, ...rest } = fixture();
  const { channel } = open();
  rest.peers[0].authenticate(0);
  const queue = new SigningQueue();
  bindSigningQueue(channel, queue);
  return { ...rest, open, channel, queue };
}

/** The key a server sends in the first `welcome` of a connection. */
const serverKey = new Uint8Array(1952).fill(7);

/**
 * Opens a login and then a device on one connection, as the shell does. With
 * `keep`, the login keeps the key of its `welcome` while it is in session, as
 * a session does once it has verified that `welcome`.
 */
function loginThenDevice(keep = false) {
  const { open, peers } = fixture();
  const login = open(true);
  const [remote] = peers;
  remote.authenticate(0, { serverKey });
  const first = decodeControl(login.received[0]);
  if (first.kind !== "welcome") throw new Error("Expected a welcome");
  if (keep) rememberServerKey(login.channel, first);
  login.channel.close();
  remote.acknowledge(0);
  const device = open();
  remote.authenticate(1);
  const later = decodeControl(device.received[0]);
  if (later.kind !== "welcome") throw new Error("Expected a welcome");
  return { login: login.channel, device: device.channel, first, later, open };
}

describe("welcomeServerKey()", () => {
  it("returns the key that a welcome carries", () => {
    const { login, first } = loginThenDevice();

    expect(welcomeServerKey(login, first)).toEqual(serverKey);
  });

  it("returns undefined for a later welcome where no session kept the key", () => {
    const { device, later } = loginThenDevice();

    expect(later.serverKey).toBeUndefined();
    expect(welcomeServerKey(device, later)).toBeUndefined();
  });

  it("returns the key that the connection's first session kept, for a later session", () => {
    const { device, later } = loginThenDevice(true);

    expect(welcomeServerKey(device, later)).toEqual(serverKey);
  });

  it("returns undefined for a session on another connection", () => {
    const { later, open } = loginThenDevice(true);
    const other = open(true).channel;

    expect(welcomeServerKey(other, later)).toBeUndefined();
  });

  it("returns the key kept for a socket that carries one session", () => {
    const socket = new EventTarget() as WebSocket;
    const { first, later } = loginThenDevice();
    rememberServerKey(socket, first);

    expect(welcomeServerKey(socket, later)).toEqual(serverKey);
  });

  it("returns undefined for a welcome with no key and no socket", () => {
    const { later } = loginThenDevice();

    expect(welcomeServerKey(undefined, later)).toBeUndefined();
  });
});

describe("rememberServerKey()", () => {
  it("keeps no key from a welcome that carries none", () => {
    const { device, later, open } = loginThenDevice();
    rememberServerKey(device, later);
    const third = open().channel;

    expect(welcomeServerKey(third, later)).toBeUndefined();
  });
});

const largeFrame = {
  kind: "frame",
  seq: 1n,
  plans: new Uint8Array(),
  identifiers: new Uint8Array(65536),
  labels: new Uint8Array(),
  deltas: [],
  outcomes: [],
} as const;

/** Compresses a routed delivery, with its decoded length before the stream. */
async function compress(bytes: Bytes) {
  const stream = new Blob([bytes]).stream().pipeThrough(
    new CompressionStream("deflate"),
  );
  const data = new Uint8Array(await new Response(stream).arrayBuffer());
  const packet = new Uint8Array(5 + data.length);
  new DataView(packet.buffer).setUint32(1, bytes.length, true);
  packet.set(data, 5);
  return packet;
}

describe("SessionSockets", () => {
  it("is in use while a session opens or is open", () => {
    const { open, peers, pool } = fixture();
    expect(pool.inUse).toBe(false);
    const first = open();
    expect(pool.inUse).toBe(true);
    peers[0].authenticate(0);
    const second = open();
    const third = open();
    first.channel.close();
    expect(pool.inUse).toBe(true);
    peers[0].deliver(encodeControl({
      kind: "refused",
      reason: "unavailable",
      features: [],
    }));
    expect(second.channel.readyState).toBe(WebSocket.CLOSED);
    expect(pool.inUse).toBe(true);
    third.channel.close();
    expect(pool.inUse).toBe(false);
  });

  describe("instance members", () => {
    describe("prepare()", () => {
      it("holds the challenge until a device session listens", async () => {
        const { open, peers, pool } = fixture();
        pool.prepare(url);
        const [remote] = peers;
        remote.deliver(challenge);
        await Promise.resolve();
        expect(remote.sent).toEqual([]);

        const device = open();
        expect(device.channel.readyState).toBe(WebSocket.CONNECTING);
        await Promise.resolve();
        expect(remote.sent).toEqual([proof]);
        remote.deliver(encodeControl({ ...welcome, session: 0 }));
        expect(decodeControl(device.received[0]).kind).toBe("welcome");

        open();
        expect(peers).toHaveLength(1);
        expect(remote.sent.at(-1)).toEqual(encodeControl({ kind: "further" }));
        pool.close();
      });

      it("passes on a challenge that arrives after the session listens", async () => {
        const { open, peers, pool } = fixture();
        pool.prepare(url);
        open();
        await Promise.resolve();
        const [remote] = peers;
        expect(remote.sent).toEqual([]);
        remote.deliver(challenge);
        expect(remote.sent).toEqual([proof]);
        pool.close();
      });

      it("closes for a login or for another address, without a proof", async () => {
        for (
          const [address, login] of [
            [url, true],
            [new URL("wss://example.test/other"), false],
          ] as const
        ) {
          const { peers, pool } = fixture();
          pool.prepare(url);
          const [remote] = peers;
          remote.deliver(challenge);
          pool.open(address, login).onmessage = () => {};
          await Promise.resolve();
          expect(remote.socket.readyState).toBe(WebSocket.CLOSED);
          expect(remote.sent).toEqual([]);
          expect(peers.map(({ socket }) => socket.url)).toEqual([
            url.href,
            address.href,
          ]);
          pool.close();
        }
      });

      it("closes when no session takes the connection within ten seconds", () => {
        using time = new FakeTime();
        const { open, peers, pool } = fixture();
        pool.prepare(url);
        const [remote] = peers;
        remote.deliver(challenge);
        time.tick(9_999);
        expect(remote.socket.readyState).toBe(WebSocket.OPEN);
        time.tick(1);
        expect(remote.socket.readyState).toBe(WebSocket.CLOSED);
        open();
        expect(peers).toHaveLength(2);
        pool.close();
      });

      it("keeps a connection that a session took beyond the ten seconds", () => {
        using time = new FakeTime();
        const { open, peers, pool } = fixture();
        pool.prepare(url);
        open();
        time.tick(10_000);
        expect(peers[0].socket.readyState).toBe(WebSocket.OPEN);
        pool.close();
      });

      it("opens a new connection where the prepared one is closing", () => {
        const { open, peers, pool } = fixture();
        pool.prepare(url);
        const [remote] = peers;
        remote.deliver(challenge);
        remote.socket.readyState = WebSocket.CLOSING;
        open();
        expect(peers).toHaveLength(2);
        expect(remote.sent).toEqual([]);
        pool.close();
      });

      it("tells when a held message arrived", async () => {
        const { peers, pool } = fixture();
        pool.prepare(url);
        const [remote] = peers;
        const before = performance.now();
        remote.deliver(challenge);
        const after = performance.now();
        await new Promise((resolve) => setTimeout(resolve, 5));

        const channel = pool.open(url);
        const arrived: number[] = [];
        channel.onmessage = ({ data }) => {
          arrived.push(arrivedAt(channel));
          if (new Uint8Array(data)[5] === 13) channel.send(proof);
        };
        await Promise.resolve();
        const delivered = performance.now();
        remote.deliver(encodeControl({ ...welcome, session: 0 }));
        expect(arrived[0]).toBeGreaterThanOrEqual(before);
        expect(arrived[0]).toBeLessThanOrEqual(after);
        expect(arrived[1]).toBeGreaterThanOrEqual(delivered);
        pool.close();
      });

      it("leaves nothing behind where the browser refuses the socket", () => {
        let refuse = true;
        const pool = new SessionSockets((url) => {
          if (refuse) throw new DOMException("Refused", "SecurityError");
          return peer(url).socket as WebSocket;
        });
        expect(() => pool.prepare(url)).toThrow("Refused");
        expect(() => pool.open(url)).toThrow("Refused");
        refuse = false;
        expect(pool.open(url).readyState).toBe(WebSocket.CONNECTING);
        pool.close();
      });

      it("opens a new connection where the server ended the prepared one", () => {
        const { open, peers, pool } = fixture();
        pool.prepare(url);
        peers[0].socket.close();
        const { channel } = open();
        expect(peers).toHaveLength(2);
        expect(channel.readyState).toBe(WebSocket.CONNECTING);
        pool.close();
      });
    });

    describe("open()", () => {
      it("waits for the login release before using its connection for a device", () => {
        const { open, peers } = fixture();
        const { channel } = open(true);
        const [remote] = peers;
        remote.authenticate(0);
        let closed = false;
        channel.onclose = () => closed = true;
        channel.close();
        expect(closed).toBe(false);
        expect(remote.sent.at(-1)?.[5]).toBe(44);
        remote.acknowledge(0);
        expect(closed).toBe(true);
        const device = open();
        expect(peers.length).toBe(1);
        expect(remote.sent.at(-1)).toEqual(encodeControl({ kind: "further" }));
        remote.authenticate(1);
        expect(decodeControl(device.received[0]).session).toBe(1);
        open(true);
        expect(peers.length).toBe(2);
      });

      it("delivers compressed and plain frames in order before closing", async () => {
        const { open, peers } = fixture();
        const a = open(), b = open();
        const [remote] = peers;
        remote.socket.protocol = "cf-row-v1.deflate";
        remote.authenticate(0);
        remote.authenticate(1);
        const plain = encodeMessage(largeFrame);
        const packed = await compress(
          encodeMessage({ ...largeFrame, session: 1 }),
        );
        expect(packed.length).toBeLessThan(plain.length / 10);
        const closed = Promise.withResolvers<void>();
        b.channel.onclose = () => closed.resolve();
        const arrivals: number[] = [];
        b.channel.addEventListener(
          "message",
          () => arrivals.push(arrivedAt(b.channel)),
        );
        const before = performance.now();
        remote.deliver(packed);
        remote.deliver(encodeMessage({ ...largeFrame, seq: 2n, session: 1 }));
        const after = performance.now();
        remote.socket.close();
        await closed.promise;
        expect(arrivals[0]).toBeGreaterThanOrEqual(before);
        expect(arrivals[1]).toBeLessThanOrEqual(after);
        expect(a.received).toHaveLength(1);
        expect(b.received.slice(1)).toEqual([
          plain,
          encodeMessage({ ...largeFrame, seq: 2n }),
        ]);
      });

      it("closes on unnegotiated, oversized or damaged compressed data", async () => {
        const frame = encodeMessage(largeFrame);
        const packet = await compress(frame);
        for (
          const size of [
            undefined,
            0,
            MAX_FRAME_BYTES + 1,
            frame.length - 1,
            frame.length + 1,
            frame.length,
          ]
        ) {
          const { open, peers } = fixture();
          const { channel, received } = open();
          const [remote] = peers;
          remote.authenticate(0);
          const closed = Promise.withResolvers<void>();
          channel.onclose = () => closed.resolve();
          const bytes = packet.slice();
          if (size !== undefined) {
            remote.socket.protocol = "cf-row-v1.deflate";
            new DataView(bytes.buffer).setUint32(1, size, true);
            if (size === frame.length) bytes[bytes.length - 1] ^= 1;
          }
          remote.deliver(bytes);
          await closed.promise;
          expect(received).toHaveLength(1);
        }
      });

      it("keeps both sessions open through a burst of editor updates behind a compressed frame", async () => {
        const { open, peers } = fixture();
        const a = open(), b = open();
        const [remote] = peers;
        remote.socket.protocol = "cf-row-v1.deflate";
        remote.authenticate(0);
        remote.authenticate(1);
        const done = Promise.withResolvers<void>();
        a.channel.addEventListener("message", () => {
          if (a.received.length === 3) done.resolve();
        });
        a.channel.onclose = () => done.reject(new Error("Lost the session"));
        remote.deliver(await compress(encodeMessage(largeFrame)));
        for (let seq = 1; seq <= 257; seq++) {
          remote.deliver(encodeMessage({
            kind: "snapshot",
            session: 1,
            seq: BigInt(seq),
            subId: 1,
            view: 2,
            hole: seq,
            version: 1n,
            text: "Milk",
          }));
        }
        remote.deliver(encodeMessage({ ...largeFrame, seq: 2n }));
        await done.promise;
        expect(b.received).toHaveLength(258);
        expect(a.channel.readyState).toBe(WebSocket.OPEN);
        expect(b.channel.readyState).toBe(WebSocket.OPEN);
      });

      it("counts editor updates against the byte limit during expansion", async () => {
        const { open, peers } = fixture();
        const { channel } = open();
        const [remote] = peers;
        remote.socket.protocol = "cf-row-v1.deflate";
        remote.authenticate(0);
        const frame = await compress(encodeMessage(largeFrame));
        remote.deliver(frame);
        const editor = encodeMessage({
          kind: "snapshot",
          seq: 1n,
          subId: 1,
          view: 2,
          hole: 3,
          version: 1n,
          text: "x".repeat(32000),
        });
        const capacity = Math.floor(
          (2 * MAX_FRAME_BYTES - frame.length) / editor.length,
        );
        for (let i = 0; i < capacity; i++) remote.deliver(editor);
        expect(channel.readyState).toBe(WebSocket.OPEN);
        remote.deliver(editor);
        expect(channel.readyState).toBe(WebSocket.CLOSED);
      });

      it("bounds the messages waiting for an expansion", async () => {
        const { open, peers } = fixture();
        const { channel, received } = open();
        const [remote] = peers;
        remote.socket.protocol = "cf-row-v1.deflate";
        remote.authenticate(0);
        const frame = encodeMessage(largeFrame);
        const packet = await compress(frame);
        for (let i = 0; i <= 256; i++) remote.deliver(packet);
        expect(channel.readyState).toBe(WebSocket.CLOSED);
        expect(received).toHaveLength(1);
      });

      it("serializes concurrent opens and isolates sequences, renewals and releases", () => {
        const { open, peers } = fixture();
        const a = open(), b = open(), c = open();
        const [remote] = peers;
        remote.authenticate(0);
        expect(remote.sent.map((x) => x[5])).toEqual([14, 30]);
        remote.authenticate(1);
        expect(remote.sent.map((x) => x[5])).toEqual([14, 30, 14, 30]);
        const frame = {
          kind: "stream",
          seq: 1n,
          subId: 4,
          hole: new Uint8Array([13, 4, 0, 0, 0, 2, 0, 0, 0]),
          text: "data",
        } as const;
        remote.deliver(encodeMessage({ ...frame, session: 1 }));
        remote.deliver(encodeMessage(frame));
        expect(a.received[1]).toEqual(encodeMessage(frame));
        expect(b.received[1]).toEqual(encodeMessage(frame));
        expect(c.received.length).toBe(0);
        remote.authenticate(2);
        expect(peers.length).toBe(1);
        c.channel.send(encodeMessage({ kind: "unsubscribe", subId: 4 }));
        expect(decodeClientMessage(remote.sent.at(-1)!)).toEqual({
          kind: "unsubscribe",
          subId: 4,
          session: 2,
        });
        b.channel.send(encodeControl({ kind: "renew", signature }));
        expect(decodeControl(remote.sent.at(-1)!).session).toBe(1);
        remote.deliver(
          encodeControl({
            kind: "renewed",
            expires: 200n,
            renewalNonce: nonce,
            session: 1,
          }),
        );
        expect(b.received.length).toBe(3);
        b.channel.close();
        const release = new FrameReader(remote.sent.at(-1)!);
        expect(release.u8()).toBe(44);
        expect(new FrameReader(release.blob(), "payload").endMessage()).toEqual(
          { session: 1 },
        );
        remote.acknowledge(1);
        expect(b.channel.readyState).toBe(WebSocket.CLOSED);
        expect(a.channel.readyState).toBe(WebSocket.OPEN);
        expect(c.channel.readyState).toBe(WebSocket.OPEN);
        open();
        remote.authenticate(3);
        expect(peers.length).toBe(1);
      });

      it("routes presence writes and clears once on each channel", () => {
        const { open, peers } = fixture();
        const devices = [open(), open()];
        const [remote] = peers;
        for (const [slot, device] of devices.entries()) {
          remote.authenticate(slot, {
            offers: [...welcome.offers!, "presence"],
            limits: {
              ...welcome.limits,
              presence: {
                maxPresenceBytes: 16,
                maxPresenceRatePerSec: 20,
                maxRoomEntries: 4,
                maxPrincipalRoomEntries: 2,
                presenceFlushIntervalMs: 8,
              },
            },
          });
          const session = decodeControl(device.received[0]);
          if (session.kind !== "welcome") throw new Error("Expected welcome");
          const frames: ((time: number) => void)[] = [];
          const bridge = new PresenceBridge(
            session,
            (bytes) => {
              device.channel.send(bytes);
              return true;
            },
            () => {},
            () => {},
            (frame) => frames.push(frame),
          );
          const publication = {
            kind: "present",
            room: {
              space: "01".repeat(32),
              ownerKind: "instance",
              owner: "02".repeat(32),
              field: 7,
              channel: "field",
            },
            subId: 1,
            label: Uint8Array.of(1),
          } as const;
          const route = slot ? { session: slot } : {};
          const value = Uint8Array.of(slot);
          const before = remote.sent.length;
          bridge.update([{ ...publication, value }]);
          frames.shift()!(0);
          expect(decodePresence(remote.sent.at(-1)!)).toEqual({
            ...publication,
            ...route,
            value,
          });
          bridge.update([publication]);
          frames.shift()!(50);
          expect(decodePresence(remote.sent.at(-1)!)).toEqual({
            ...publication,
            ...route,
          });
          expect(() =>
            device.channel.send(
              encodePresence({ ...publication, session: 1 }),
            )
          ).toThrow();
          expect(remote.sent).toHaveLength(before + 2);
        }
      });

      it("preserves the authenticated interaction bytes and rejects a foreign slot", () => {
        const { open, peers } = fixture();
        const first = open(), next = open();
        const [remote] = peers;
        remote.authenticate(0);
        remote.authenticate(1);
        const micro = encodeMicro({
          sessionSlot: 1,
          burstSlot: 2,
          burstSeq: 2,
          stepBytes: new Uint8Array([1]),
          mac: nonce,
        });
        next.channel.send(micro);
        expect(remote.sent.at(-1)).toEqual(micro);
        expect(() => first.channel.send(micro)).toThrow();
        expect(() =>
          first.channel.send(
            encodeMessage({ kind: "unsubscribe", subId: 3, session: 1 }),
          )
        ).toThrow();
      });

      it("isolates a refused proof and continues with the next queued session", () => {
        const { open, peers } = fixture();
        const a = open(), b = open(), c = open();
        const [remote] = peers;
        remote.authenticate(0);
        remote.deliver(challenge);
        remote.deliver(
          encodeControl({
            kind: "refused",
            reason: "authentication",
            features: [],
          }),
        );
        expect(b.channel.readyState).toBe(WebSocket.CLOSED);
        expect(a.channel.readyState).toBe(WebSocket.OPEN);
        remote.authenticate(1);
        expect(c.channel.readyState).toBe(WebSocket.OPEN);
      });

      it("ends only the session that a `closing` for a protocol error names", () => {
        const { open, peers } = fixture();
        const first = open();
        peers[0].authenticate(0, {
          maxSessions: 2,
          offers: ["release-session"],
        });
        const second = open();
        peers[0].authenticate(1);
        const bytes = encodeControl({ kind: "closing", reason: "protocol" });
        peers[0].deliver(bytes);
        expect(first.received.at(-1)).toEqual(bytes);
        expect(first.channel.readyState).toBe(WebSocket.CLOSED);
        expect(second.channel.readyState).toBe(WebSocket.OPEN);
        expect(peers[0].socket.readyState).toBe(WebSocket.OPEN);
      });

      it("ignores late refusals for a retired slot even during another proof", () => {
        for (const duringProof of [false, true]) {
          const { open, peers } = fixture();
          const a = open(), b = open();
          const [remote] = peers;
          remote.authenticate(0);
          remote.authenticate(1);
          remote.acknowledge(1);
          expect(b.channel.readyState).toBe(WebSocket.CLOSED);
          const pending = duringProof ? open() : undefined;
          if (pending) remote.deliver(challenge);
          remote.deliver(encodeControl({
            kind: "refused",
            reason: "authentication",
            features: [],
            session: 1,
          }));
          expect(a.channel.readyState).toBe(WebSocket.OPEN);
          if (pending) {
            remote.deliver(encodeControl({ ...welcome, session: 2 }));
            expect(pending.channel.readyState).toBe(WebSocket.OPEN);
            expect(decodeControl(pending.received[0]).session).toBe(2);
          }
        }
      });

      it("skips unknown message kinds and preserves extension bytes around a route", () => {
        const { open, peers } = fixture();
        const a = open(), b = open();
        const [remote] = peers;
        remote.authenticate(0);
        remote.authenticate(1);
        const unknown = new FrameWriter();
        unknown.messageKind(238);
        remote.deliver(unknown.finishMessage([], 1));
        const reply = (session: number) => {
          const writer = new FrameWriter();
          writer.messageKind(21);
          writer.u64(2n);
          return writer.finishMessage([[
            101,
            Uint8Array.of(13, 4, 0, 0, 0, 1, 0, 0, 0),
          ]], session);
        };
        remote.deliver(reply(1));
        expect(a.received.length).toBe(1);
        expect(b.received).toHaveLength(2);
        expect(b.received[1]).toEqual(reply(0));
      });

      it("routes the updates of editors to the session that they are for", () => {
        const { open, peers } = fixture();
        const sessions = [open(), open()];
        const [remote] = peers;
        remote.authenticate(0);
        remote.authenticate(1);
        const address = {
          subId: 1,
          view: 2,
          hole: 3,
          at: {
            space: "a1".repeat(32),
            instance: "a2".repeat(32),
            path: [],
            planHash: "a3".repeat(32),
            template: 4,
            mount: 5,
          },
        };
        for (const [session, { received }] of sessions.entries()) {
          const message = {
            kind: "editors",
            seq: 1n,
            updates: [{
              update: {
                kind: "snapshot",
                version: 1n,
                text: `text ${session}`,
              },
              editors: [address],
            }],
          } as const;
          remote.deliver(encodeMessage({ ...message, session }));
          expect(received.slice(1)).toEqual([encodeMessage(message)]);
        }
      });

      it("drains a cancelled proof before granting the next session slot", () => {
        const { open, peers } = fixture();
        const a = open(), b = open();
        const [remote] = peers;
        remote.authenticate(0);
        remote.deliver(challenge);
        b.channel.close();
        expect(b.channel.readyState).toBe(WebSocket.CLOSING);
        remote.deliver(encodeControl({ ...welcome, session: 1 }));
        expect(remote.sent.at(-1)?.[5]).toBe(44);
        remote.acknowledge(1);
        expect(b.channel.readyState).toBe(WebSocket.CLOSED);
        expect(b.received).toHaveLength(0);
        const next = open();
        remote.authenticate(2);
        expect(next.channel.readyState).toBe(WebSocket.OPEN);
        expect(a.channel.readyState).toBe(WebSocket.OPEN);
      });

      it("keeps active siblings on a connection with an abandoned challenge", () => {
        const { open, peers } = fixture();
        const a = open(), b = open();
        const [remote] = peers;
        remote.authenticate(0);
        b.channel.close();
        remote.deliver(challenge);
        const next = open();
        expect(peers.length).toBe(2);
        peers[1].authenticate(0);
        expect(next.channel.readyState).toBe(WebSocket.OPEN);
        expect(b.channel.readyState).toBe(WebSocket.CLOSED);
        a.channel.send(encodeMessage({ kind: "unsubscribe", subId: 4 }));
        expect(remote.sent.at(-1)?.[5]).toBe(2);
      });

      it("uses separate sockets at the limit and without the release feature", () => {
        for (const options of [{ maxSessions: 1 }, { offers: ["base"] }]) {
          const { open, peers } = fixture();
          const a = open(), b = open();
          peers[0].authenticate(0, options);
          expect(peers.length).toBe(2);
          peers[1].authenticate(0, options);
          a.channel.close();
          expect(a.channel.readyState).toBe(WebSocket.CLOSED);
          expect(b.channel.readyState).toBe(WebSocket.OPEN);
        }
      });

      it("ends an outstanding handshake when a disconnect retires the active pool", () => {
        const { open, peers, pool } = fixture();
        const primary = open();
        peers[0].authenticate(0);
        const sibling = open();
        primary.channel.onclose = () => pool.close();
        peers[0].socket.close();
        expect(sibling.channel.readyState).toBe(WebSocket.CLOSED);
        expect(peers.length).toBe(1);
      });

      it("recovers an expired idle connection only before the challenge", () => {
        const { open, peers } = fixture();
        const login = open(true);
        peers[0].authenticate(0);
        login.channel.close();
        peers[0].acknowledge(0);
        const device = open();
        peers[0].socket.close();
        expect(peers.length).toBe(2);
        peers[1].authenticate(0);
        expect(device.channel.readyState).toBe(WebSocket.OPEN);
        const next = open();
        peers[1].deliver(challenge);
        peers[1].socket.close();
        expect(next.channel.readyState).toBe(WebSocket.CLOSED);
        expect(device.channel.readyState).toBe(WebSocket.CLOSED);
        expect(peers.length).toBe(2);
      });
    });
    describe("close()", () => {
      it("ends active and pending sessions together", () => {
        const { pool, open, peers } = fixture();
        const sessions = [open(), open(), open()];
        peers[0].authenticate(0);
        pool.close();
        for (const { channel } of sessions) {
          expect(channel.readyState).toBe(WebSocket.CLOSED);
        }
        expect(() => open()).toThrow();
      });

      it("sends a message that a session is still signing before it closes", async () => {
        const { pool, open, peers: [remote], channel, queue } = signing();
        const signed = Promise.withResolvers<Bytes>();
        const sent = queue.next(
          () => signed.promise,
          (bytes) => channel.send(bytes),
        );
        const before = remote.sent.length;
        const closed = new Promise((resolve) => {
          channel.onclose = resolve;
        });

        pool.close();

        expect(() => open()).toThrow();
        expect(remote.socket.readyState).toBe(WebSocket.OPEN);

        signed.resolve(encodeMessage({ kind: "unsubscribe", subId: 7 }));
        await sent;
        await closed;

        expect(remote.sent.slice(before).map(decodeClientMessage))
          .toMatchObject([{ kind: "unsubscribe", subId: 7 }]);
        expect(channel.readyState).toBe(WebSocket.CLOSED);
        expect(remote.socket.readyState).toBe(WebSocket.CLOSED);
      });

      it("delivers nothing to a session while it waits for a signature", async () => {
        const { pool, peers: [remote], channel, queue } = signing();
        const signed = Promise.withResolvers<Bytes>();
        const sent = queue.next(
          () => signed.promise,
          (bytes) => channel.send(bytes),
        );
        let delivered = 0;
        channel.addEventListener("message", () => delivered++);
        const reply = encodeControl({
          kind: "renewed",
          expires: 200n,
          renewalNonce: nonce,
        });
        remote.deliver(reply);
        expect(delivered).toBe(1);

        pool.close();
        remote.deliver(reply);

        expect(delivered).toBe(1);
        signed.resolve(encodeMessage({ kind: "unsubscribe", subId: 7 }));
        await sent;
      });

      it("closes after a signature that fails", async () => {
        const { pool, peers: [remote], channel, queue } = signing();
        const failed = queue.next(
          () => Promise.reject(new Error("No signature")),
          (bytes) => channel.send(bytes),
        );
        const closed = new Promise((resolve) => {
          channel.onclose = resolve;
        });

        pool.close();

        await expect(failed).rejects.toThrow("No signature");
        await closed;
        expect(remote.socket.readyState).toBe(WebSocket.CLOSED);
      });
    });
  });
});
