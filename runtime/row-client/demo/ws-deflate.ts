/** Binary WebSocket transport for the shell, with independent DEFLATE messages. */

// deno-lint-ignore no-external-import -- Node streams and zlib share byte buffers.
import { Buffer } from "node:buffer";
// deno-lint-ignore no-external-import -- RFC 6455 fixes the handshake digest to SHA-1.
import { createHash } from "node:crypto";
// deno-lint-ignore no-external-import -- The HTTP upgrade hands off a duplex stream.
import type { Duplex } from "node:stream";
// deno-lint-ignore no-external-import -- RFC 7692 needs raw DEFLATE with sync flush.
import { constants, deflateRawSync, inflateRawSync } from "node:zlib";

import { MAX_FRAME_BYTES } from "../src/protocol/binary.ts";

const trailer = Buffer.from([0, 0, 255, 255]);
const extension =
  "permessage-deflate; server_no_context_takeover; client_no_context_takeover";

/** Selects offers compatible with a full server window and fresh dictionaries. */
function acceptsDeflate(offer: string) {
  const [name, ...parameters] = offer.split(";").map((s) => s.trim());
  if (name !== "permessage-deflate") return false;
  const seen = new Set<string>();
  for (const parameter of parameters) {
    const [key, value, extra] = parameter.split(/\s*=\s*/);
    if (extra !== undefined) return false;
    if (seen.has(key)) return false;
    seen.add(key);
    switch (key) {
      case "server_no_context_takeover":
      case "client_no_context_takeover":
        if (value !== undefined) return false;
        break;
      case "client_max_window_bits":
        if (value !== undefined && !/^(?:[89]|1[0-5])$/.test(value)) {
          return false;
        }
        break;
      default:
        return false;
    }
  }
  return true;
}

/** Returns the negotiated response for a version 13 upgrade, if supported. */
export function handshake(headers: Headers) {
  const key = headers.get("sec-websocket-key");
  const protocols = headers.get("sec-websocket-protocol");
  if (
    headers.get("upgrade")?.toLowerCase() !== "websocket" ||
    !headers.get("connection")?.toLowerCase().split(/\s*,\s*/).includes(
      "upgrade",
    ) ||
    headers.get("sec-websocket-version") !== "13" ||
    !key || !/^[a-zA-Z0-9+/]{21}[AQgw]==$/.test(key) ||
    (protocols !== null && !protocols.split(/\s*,\s*/).includes("cf-row-v1"))
  ) return;
  const accept = createHash("sha1").update(
    key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11",
  ).digest("base64");
  const compress = headers.get("sec-websocket-extensions")?.split(",")
    .some(acceptsDeflate) ?? false;
  let response = "HTTP/1.1 101 Switching Protocols\r\n" +
    "Upgrade: websocket\r\nConnection: Upgrade\r\n" +
    "Sec-WebSocket-Accept: " + accept + "\r\n";
  if (protocols) response += "Sec-WebSocket-Protocol: cf-row-v1\r\n";
  if (compress) response += "Sec-WebSocket-Extensions: " + extension + "\r\n";
  return { response: response + "\r\n", compress };
}

/** Encodes a complete, unmasked server frame. */
function frame(flags: number, bytes: Uint8Array) {
  const length = bytes.length;
  const offset = length < 126 ? 2 : length <= 65535 ? 4 : 10;
  const result = Buffer.allocUnsafe(offset + length);
  result[0] = 0x80 | flags;
  result[1] = offset === 2 ? length : offset === 4 ? 126 : 127;
  if (offset === 4) result.writeUInt16BE(length, 2);
  if (offset === 10) result.writeBigUInt64BE(BigInt(length), 2);
  result.set(bytes, offset);
  return result;
}

/** Compresses each eligible message with a new RFC 7692 context. */
function binary(bytes: Uint8Array, compress: boolean) {
  if (!compress || bytes.length < 128) return frame(2, bytes);
  const flushed = deflateRawSync(bytes, {
    level: 6,
    finishFlush: constants.Z_SYNC_FLUSH,
  });
  return frame(0x42, flushed.subarray(0, -trailer.length));
}

/** Checks the status code and the optional UTF-8 explanation. */
function closeReply(body: Buffer) {
  if (!body.length) return body;
  if (body.length === 1) return status(1002);
  const code = body.readUInt16BE();
  if (
    code < 1000 || [1004, 1005, 1006].includes(code) ||
    (code > 1014 && code < 3000) || code >= 5000
  ) return status(1002);
  try {
    new TextDecoder("utf-8", { fatal: true }).decode(body.subarray(2));
    return body;
  } catch {
    return status(1007);
  }
}

function status(code: number) {
  return Buffer.from([code >> 8, code & 255]);
}

/** Bounds the backlog while the browser's TCP stream is full. */
function writer(socket: Duplex) {
  let closed = false;
  let blocked = false;
  const pending: Buffer[] = [];
  let queuedBytes = 0;

  function close(body?: Buffer) {
    if (closed) return;
    closed = true;
    // Finish accepted writes on a normal upstream shutdown. Peer closes and
    // protocol errors take priority over queued data.
    if (!body) {
      for (const packet of pending) socket.write(packet);
    }
    pending.length = 0;
    socket.end(frame(8, body ?? status(1000)), () => socket.destroy());
  }

  // The native WebSocket has no pause operation. Cap both bytes and count.
  function write(packet: Buffer) {
    if (closed) return;
    if (!blocked) {
      blocked = !socket.write(packet);
    } else if (
      pending.length >= 256 ||
      queuedBytes + packet.length > MAX_FRAME_BYTES + 10
    ) {
      close(status(1013));
    } else {
      pending.push(packet);
      queuedBytes += packet.length;
    }
  }

  socket.on("drain", () => {
    blocked = false;
    while (!closed && !blocked && pending.length) {
      const packet = pending.shift()!;
      queuedBytes -= packet.length;
      write(packet);
    }
  });

  socket.on("end", () => {
    closed = true;
    socket.end();
  });
  socket.on("close", () => {
    closed = true;
  });
  return {
    write,
    close,
    get closed() {
      return closed;
    },
  };
}

/**
 * Reads masked frames from the upgraded stream and delivers whole messages.
 * Returning false from the receiver closes an overloaded upstream.
 */
export function binarySocket(
  socket: Duplex,
  compress: boolean,
  receive: (bytes: Uint8Array) => boolean,
  controlMessage?: (message: string) => boolean,
  canRead: () => boolean = () => true,
) {
  const output = writer(socket);
  const { write, close } = output;
  let prefix: Buffer | null = null;
  let length: number | undefined;
  let text = false;
  let fragmented = false;
  let deflated = false;
  let message = Buffer.alloc(0);
  let used = 0;

  // read(n) retains partial headers and payloads across TCP reads. The mask
  // belongs to each frame, while RSV1 belongs to the whole data message.
  function read() {
    while (!output.closed && canRead()) {
      prefix ??= socket.read(2);
      if (!prefix || prefix.length !== 2) return;
      const flags = prefix[0];
      const fin = (flags & 0x80) !== 0;
      const opcode = flags & 15;
      const rsv1 = (flags & 0x40) !== 0;
      const control = opcode >= 8;
      const data = opcode === 2 || (opcode === 1 && !!controlMessage);
      const size = prefix[1] & 127;
      if (
        !(prefix[1] & 128) || (flags & 0x30) ||
        (rsv1 && (!compress || !data)) ||
        (control && (!fin || size > 125 || opcode > 10)) ||
        (!control && (fragmented ? opcode !== 0 : !data))
      ) return close(status(opcode === 1 ? 1003 : 1002));

      if (length === undefined) {
        if (size < 126) length = size;
        else {
          const width = size === 126 ? 2 : 8;
          const extra: Buffer | null = socket.read(width);
          if (!extra || extra.length !== width) return;
          if (width === 8 && (extra[0] & 128)) return close(status(1002));
          length = width === 2
            ? extra.readUInt16BE()
            : Number(extra.readBigUInt64BE());
          if (length < (width === 2 ? 126 : 65536)) return close(status(1002));
        }
        if (!control && length + used > MAX_FRAME_BYTES) {
          return close(status(1009));
        }
      }
      const masked: Buffer | null = socket.read(length + 4);
      if (!masked || masked.length !== length + 4) return;
      prefix = null;
      length = undefined;
      let body = masked.subarray(4);
      for (let i = 0; i < body.length; i++) body[i] ^= masked[i & 3];
      if (control) {
        if (opcode === 8) return close(closeReply(body));
        if (opcode === 9) write(frame(10, body));
        continue;
      }
      if (!fragmented) {
        text = opcode === 1;
        deflated = rsv1;
      }
      if (fragmented || !fin) {
        const end = used + body.length;
        if (end > message.length) {
          const capacity = Math.min(
            MAX_FRAME_BYTES,
            Math.max(end, message.length * 2),
          );
          const next = Buffer.allocUnsafe(capacity);
          message.copy(next, 0, 0, used);
          message = next;
        }
        message.set(body, used);
        used = end;
        fragmented = !fin;
        if (!fin) continue;
        body = message.subarray(0, used);
        message = Buffer.alloc(0);
        used = 0;
      }
      if (deflated) {
        try {
          body = inflateRawSync(Buffer.concat([body, trailer]), {
            finishFlush: constants.Z_SYNC_FLUSH,
            maxOutputLength: text ? 128 : MAX_FRAME_BYTES,
          });
        } catch (error) {
          return close(status(error instanceof RangeError ? 1009 : 1002));
        }
      }
      if (text) {
        if (body.length > 128 || body.some((b) => b > 127)) {
          return close(status(1007));
        }
        if (!controlMessage?.(body.toString())) return close(status(1008));
      } else if (!receive(body)) return close(status(1013));
    }
  }
  socket.on("readable", read);
  return {
    // Leaving bytes in the stream applies TCP backpressure at its high water mark.
    resume: read,
    control(message: object) {
      const bytes = Buffer.from(
        JSON.stringify(
          message,
          (_, value) => typeof value === "bigint" ? String(value) : value,
        ),
      );
      if (bytes.length > MAX_FRAME_BYTES) return close(status(1009));
      if (!output.closed) write(frame(1, bytes));
    },
    send(bytes: Uint8Array) {
      if (!output.closed) write(binary(bytes, compress));
    },
    close: () => close(),
  };
}
