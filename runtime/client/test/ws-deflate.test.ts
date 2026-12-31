// deno-lint-ignore no-external-import -- The stream exchanges binary WebSocket frames.
import { Buffer } from "node:buffer";
// deno-lint-ignore no-external-import -- Exercise the upgrade stream without networking.
import { Duplex } from "node:stream";
// deno-lint-ignore no-external-import -- Check raw DEFLATE independently of framing.
import { constants, deflateRawSync, inflateRawSync } from "node:zlib";

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type { HistorySession } from "../demo/history.ts";
import { relay } from "../demo/serve.ts";
import { binarySocket, handshake } from "../demo/ws-deflate.ts";
import {
  type Bytes,
  encodeMessage,
  encodePresence,
  MAX_FRAME_BYTES,
} from "../src/protocol/mod.ts";

/** Uses the example nonce from RFC 6455 section 1.3. */
function offer(extension?: string) {
  const headers = new Headers({
    "Connection": "keep-alive, Upgrade",
    "Upgrade": "websocket",
    "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ==",
    "Sec-WebSocket-Version": "13",
  });
  if (extension) headers.set("Sec-WebSocket-Extensions", extension);
  return headers;
}

/** Generates a masked client frame with a fixed test key. */
function masked(flags: number, payload: Buffer) {
  const size = payload.length;
  const header = Buffer.alloc(size < 126 ? 2 : size <= 65535 ? 4 : 10);
  header[0] = flags;
  header[1] = 128 | (size < 126 ? size : size <= 65535 ? 126 : 127);
  if (header.length === 4) header.writeUInt16BE(size, 2);
  if (header.length === 10) header.writeBigUInt64BE(BigInt(size), 2);
  const key = Buffer.from([3, 15, 26, 44]);
  return Buffer.concat([header, key, payload.map((b, i) => b ^ key[i % 4])]);
}

/** Feeds each chunk through the stream's readable event. */
function connection(compress = true) {
  const replies: Buffer[] = [];
  const messages: Uint8Array[] = [];
  const socket = new Duplex({
    read() {},
    write(bytes, _, done) {
      replies.push(bytes);
      done();
    },
  });
  const peer = binarySocket(socket, compress, (message) => {
    messages.push(message);
    return true;
  });
  return {
    peer,
    messages,
    replies,
    async push(bytes: Buffer) {
      const read = Promise.withResolvers<void>();
      socket.once("readable", read.resolve);
      socket.push(bytes);
      await read.promise;
    },
  };
}

describe("ws-deflate", () => {
  describe("handshake()", () => {
    it("selects a compatible extension and the offered row protocol", () => {
      const headers = offer(
        "other, permessage-deflate; client_max_window_bits",
      );
      headers.set("sec-websocket-protocol", "other, cf-row-v1");
      expect(handshake(headers)?.response).toBe(
        "HTTP/1.1 101 Switching Protocols\r\n" +
          "Upgrade: websocket\r\nConnection: Upgrade\r\n" +
          "Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n" +
          "Sec-WebSocket-Protocol: cf-row-v1\r\n" +
          "Sec-WebSocket-Extensions: permessage-deflate; server_no_context_takeover; client_no_context_takeover\r\n\r\n",
      );
    });

    it("omits unoffered and incompatible extensions", () => {
      for (
        const extension of [
          undefined,
          "x-permessage-deflate",
          "permessage-deflate; unknown",
          "permessage-deflate; server_max_window_bits=9",
          "permessage-deflate; client_max_window_bits; client_max_window_bits",
        ]
      ) {
        const result = handshake(offer(extension));
        expect(result?.compress).toBe(false);
        expect(result?.response).not.toContain("Sec-WebSocket-Extensions");
        expect(result?.response).not.toContain("Sec-WebSocket-Protocol");
      }
    });

    it("declines incomplete upgrades and unsupported subprotocols", () => {
      for (
        const [name, value] of [
          ["connection", "keep-alive"],
          ["upgrade", "other"],
          ["sec-websocket-version", "12"],
          ["sec-websocket-key", "bad"],
          ["sec-websocket-protocol", "other"],
        ]
      ) {
        const headers = offer();
        headers.set(name, value);
        expect(handshake(headers)).toBeUndefined();
      }
    });
  });

  /** Lets each test open the replacement and observe both requests. */
  function relayConnection(history?: HistorySession) {
    const requests = [1, 2].map((subId) =>
      encodeMessage({ kind: "unsubscribe", subId })
    );
    const sent: Bytes[] = [];
    const flushed = Promise.withResolvers<void>();
    const replacement = Promise.withResolvers<WebSocket>();
    function engine() {
      const socket = Object.assign(new EventTarget(), {
        readyState: WebSocket.OPEN,
        bufferedAmount: 0,
        close() {
          Object.assign(socket, { readyState: WebSocket.CLOSED });
        },
        send(bytes: Bytes) {
          socket.bufferedAmount += bytes.length;
          sent.push(bytes);
          if (sent.length === requests.length) flushed.resolve();
        },
      });
      return socket as WebSocket;
    }
    const original = engine();
    const session = relay(
      original,
      () => {},
      () => replacement.promise,
      history,
    );
    const replies: Buffer[] = [];
    const browser = new Duplex({
      read() {},
      write(packet, _, done) {
        replies.push(packet);
        done();
      },
    });
    const headers = offer();
    headers.set("cookie", session.cookie);
    session.connect(new Request("http://localhost", { headers }), browser);
    return {
      original,
      browser,
      replies,
      requests,
      sent,
      async reconnect() {
        replacement.resolve(engine());
        await flushed.promise;
      },
    };
  }

  it("holds browser traffic until the replacement engine can receive it in order", async () => {
    const { original, browser, replies, requests, sent, reconnect } =
      relayConnection();
    try {
      original.close();
      original.onclose!(new CloseEvent("close"));
      const readable = Promise.withResolvers<void>();
      browser.once("readable", readable.resolve);
      const presence = encodePresence({
        kind: "present",
        subId: 3,
        label: new Uint8Array(),
        room: {
          space: "01".repeat(32),
          ownerKind: "instance",
          owner: "02".repeat(32),
          field: 1,
          channel: "caret",
        },
      });
      browser.push(Buffer.concat(
        [...requests, presence].map((b) => masked(0x82, Buffer.from(b))),
      ));
      await readable.promise;
      expect(browser.writableEnded).toBe(false);
      expect(sent).toEqual([]);
      await reconnect();
      expect(JSON.parse(replies[1].subarray(2).toString())).toEqual({
        reset: true,
        mountReuse: false,
      });
      expect(sent).toEqual(requests);
      expect(browser.writableEnded).toBe(false);
    } finally {
      browser.destroy();
    }
  });

  for (const action of ["confirm", "cancel"]) {
    it(`holds binary frames sent with a recovery \`${action}\` until the engine reconnects`, async () => {
      const decision = Promise.withResolvers<boolean>();
      const review = Promise.withResolvers<void>();
      let reviewing = false;
      const { original, browser, requests, sent, reconnect } = relayConnection({
        activeId: 1n,
        get reviewing() {
          return reviewing;
        },
        confirm: decision.resolve,
        close: () => Promise.resolve(),
        route: (bytes) => bytes,
        async command(message, send) {
          if (message !== "recover") throw new Error("Expected recovery");
          reviewing = true;
          send({ review: { space: "bakery", position: 1n } });
          review.resolve();
          await decision.promise;
          reviewing = false;
          return {
            ticks: [],
            active: undefined,
            branches: [],
            outcomes: undefined,
          };
        },
      });
      try {
        browser.push(masked(0x81, Buffer.from("recover")));
        await review.promise;
        expect(original.readyState).toBe(WebSocket.CLOSED);
        const readable = Promise.withResolvers<void>();
        browser.once("readable", readable.resolve);
        const frames = requests.map((bytes) =>
          masked(0x82, Buffer.from(bytes))
        );
        const reply = masked(0x81, Buffer.from(action));
        if (action === "confirm") frames.unshift(reply);
        else frames.splice(1, 0, reply);
        browser.push(Buffer.concat(frames));
        await readable.promise;
        expect(browser.writableEnded).toBe(false);
        expect(await decision.promise).toBe(action === "confirm");
        expect(sent).toEqual([]);
        await reconnect();
        expect(sent).toEqual(requests);
        expect(browser.writableEnded).toBe(false);
      } finally {
        browser.destroy();
      }
    });
  }

  describe("binarySocket()", () => {
    it("leaves small frames plain and resets compression at each message boundary", () => {
      const { peer, replies } = connection();
      peer.send(Buffer.alloc(127, 1));
      expect(replies[0].subarray(0, 4)).toEqual(
        Buffer.from([130, 126, 0, 127]),
      );
      const large = Buffer.alloc(128, 1);
      peer.send(large);
      peer.send(large);
      expect(replies[1]).toEqual(replies[2]);
      expect(replies[1][0]).toBe(0xc2);
      const flushed = Buffer.concat([
        replies[1].subarray(2),
        Buffer.from([0, 0, 255, 255]),
      ]);
      expect(flushed).toEqual(
        deflateRawSync(large, {
          level: 6,
          finishFlush: constants.Z_SYNC_FLUSH,
        }),
      );
      expect(inflateRawSync(flushed, { finishFlush: constants.Z_SYNC_FLUSH }))
        .toEqual(large);
    });

    it("forwards plain data with extended lengths when compression is absent", async () => {
      const { peer, messages, replies, push } = connection(false);
      const bytes = Buffer.alloc(65536, 42);
      peer.send(bytes);
      expect(replies[0].subarray(0, 10)).toEqual(
        Buffer.from([130, 127, 0, 0, 0, 0, 0, 1, 0, 0]),
      );
      expect(replies[0].subarray(10)).toEqual(bytes);
      const packet = masked(0x82, bytes);
      await push(packet.subarray(0, 4));
      await push(packet.subarray(4, 32));
      expect(messages).toHaveLength(0);
      await push(packet.subarray(32));
      expect(messages).toEqual([bytes]);
    });

    it("reassembles the RFC 7692 Hello example across a ping and TCP splits", async () => {
      const { messages, replies, push } = connection();
      const first = masked(0x42, Buffer.from([0xf2, 0x48, 0xcd]));
      await push(first.subarray(0, 1));
      await push(first.subarray(1));
      await push(masked(0x89, Buffer.from("ping")));
      expect(messages).toHaveLength(0);
      expect(replies).toEqual([Buffer.from([0x8a, 4, 112, 105, 110, 103])]);
      await push(Buffer.concat([
        masked(0x8a, Buffer.from("pong")),
        masked(0x80, Buffer.from([0xc9, 0xc9, 0x07, 0x00])),
        masked(0x02, Buffer.from("pl")),
        masked(0x80, Buffer.from("ain")),
      ]));
      expect(messages).toEqual([Buffer.from("Hello"), Buffer.from("plain")]);
      expect(replies).toHaveLength(1);
    });

    it("resumes queued frames in order when a slow browser drains", async () => {
      const replies: Buffer[] = [];
      const drained = Promise.withResolvers<void>();
      let release = () => {};
      const socket = new Duplex({
        writableHighWaterMark: 1,
        read() {},
        write(packet, _, done) {
          replies.push(packet);
          if (replies.length === 1) release = done;
          else {
            done();
            drained.resolve();
          }
        },
      });
      const peer = binarySocket(socket, true, () => true);
      peer.send(Buffer.from([1]));
      peer.send(Buffer.from([2]));
      expect(socket.writableLength).toBe(3);
      release();
      await drained.promise;
      expect(replies).toEqual([
        Buffer.from([0x82, 1, 1]),
        Buffer.from([0x82, 1, 2]),
      ]);
      socket.destroy();
    });

    it("echoes close once and stops forwarding data", async () => {
      const { peer, messages, replies, push } = connection();
      await push(
        Buffer.concat([
          masked(0x88, Buffer.from([3, 232])),
          masked(0x82, Buffer.alloc(1)),
        ]),
      );
      peer.send(Buffer.alloc(2));
      peer.close();
      expect(messages).toHaveLength(0);
      expect(replies).toEqual([Buffer.from([0x88, 2, 3, 232])]);
    });

    it("rejects invalid masking, fragmentation, control frames and reserved bits", async () => {
      for (
        const packet of [
          Buffer.from([0x82, 0]),
          Buffer.from([0x82, 0xfe, 0, 1]),
          masked(0x80, Buffer.alloc(0)),
          masked(0x09, Buffer.alloc(0)),
          masked(0xc9, Buffer.alloc(0)),
          masked(0xa2, Buffer.alloc(0)),
          masked(0x88, Buffer.alloc(1)),
          masked(0xc2, Buffer.alloc(0)),
        ]
      ) {
        const { messages, replies, push } = connection(false);
        await push(packet);
        expect(messages).toHaveLength(0);
        expect(replies).toEqual([Buffer.from([0x88, 2, 3, 234])]);
      }
    });

    it("rejects oversized wire and inflated messages with code 1009", async () => {
      const oversized = Buffer.alloc(10);
      oversized.set([0x82, 0xff]);
      oversized.writeBigUInt64BE(BigInt(MAX_FRAME_BYTES + 1), 2);
      const bomb = deflateRawSync(Buffer.alloc(MAX_FRAME_BYTES + 1), {
        finishFlush: constants.Z_SYNC_FLUSH,
      });
      for (const packet of [oversized, masked(0xc2, bomb.subarray(0, -4))]) {
        const { messages, replies, push } = connection();
        await push(packet);
        expect(messages).toHaveLength(0);
        expect(replies).toEqual([Buffer.from([0x88, 2, 3, 241])]);
      }
    });
  });
});
