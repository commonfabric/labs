/** Carries independently authenticated browser sessions over shared WebSockets. */

import {
  type Bytes,
  FrameReader,
  MAX_FRAME_BYTES,
} from "../protocol/binary.ts";
import { hasRoute, isEditorMessage, routeFrame } from "../protocol/codec.ts";
import {
  decodeControl,
  encodeControl,
  encodeRelease,
  type Welcome,
} from "../protocol/session.ts";
import { decodeFailure, encodeFailure } from "../trusted/interaction.ts";
import { signingQueue } from "./signing-queue.ts";

const deflateProtocol = "cf-row-v1.deflate";

/** Offers independent compression when the browser can expand a delivery. */
function connectSocket(url: string) {
  return new WebSocket(
    url,
    typeof DecompressionStream === "undefined"
      ? "cf-row-v1"
      : [deflateProtocol, "cf-row-v1"],
  );
}

/** Expands one zlib stream into exactly one bounded CRAB delivery. */
async function expand(bytes: Bytes): Promise<Bytes> {
  const size = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
    .getUint32(1, true);
  if (size > MAX_FRAME_BYTES || size <= bytes.length) {
    throw new RangeError("Invalid delivery size");
  }
  const frame = new Uint8Array(size);
  const chunks = new Blob([bytes.subarray(5)]).stream().pipeThrough(
    new DecompressionStream("deflate"),
  );
  let offset = 0;
  await chunks.pipeTo(
    new WritableStream({
      write(chunk) {
        frame.set(chunk, offset);
        offset += chunk.length;
      },
    }),
  );
  const tag = new FrameReader(frame).u8();
  if (offset !== size || (tag !== 4 && tag !== 5)) {
    throw new TypeError("Invalid compressed delivery");
  }
  return frame;
}

/**
 * The deployment's key that a connection's first `welcome` carried, once a
 * session has verified that `welcome`. A session socket is filed under the
 * connection that carries it, and any other socket under itself.
 */
const serverKeys = new WeakMap<object, Bytes>();

/** Returns what stands for the connection that carries `socket`. */
function connectionOf(socket: WebSocket): object {
  return socket instanceof Channel ? socket.connection ?? socket : socket;
}

/**
 * Returns the deployment's key for a `welcome` that `socket` received. A
 * server sends its key in the first `welcome` of a connection and in no
 * later one (CONN-9), so the sessions that share a connection share the key
 * that the first of them verified.
 */
export function welcomeServerKey(
  socket: WebSocket | undefined,
  welcome: Welcome,
): Bytes | undefined {
  return welcome.serverKey ??
    (socket && serverKeys.get(connectionOf(socket)));
}

/**
 * Keeps the key of a verified `welcome` for the later sessions of the
 * connection that carries `socket`.
 */
export function rememberServerKey(
  socket: WebSocket | undefined,
  welcome: Welcome,
) {
  if (socket && welcome.serverKey) {
    serverKeys.set(connectionOf(socket), welcome.serverKey);
  }
}

/**
 * Returns when the message that `socket` is delivering arrived, on the page's
 * clock. A prepared connection or a compressed reply can delay delivery.
 */
export function arrivedAt(socket: WebSocket) {
  return socket instanceof Channel && socket.arrived !== undefined
    ? socket.arrived
    : performance.now();
}

/**
 * How long a prepared connection waits for its session. The server gives a
 * proof 30 seconds and bounds the handshakes that wait for one.
 */
const PREPARED_LIMIT_MS = 10_000;

/** Shares a deployment's ordered connections between independently proved
 * sessions (CONN-24). Each caller receives a binary socket with its own
 * challenge, renewal, close event and single-session row stream.
 */
export class SessionSockets {
  readonly #wires = new Set<Wire>();
  readonly #waiting = new Set<Channel>();
  readonly #connect: (url: string) => WebSocket;
  #prepared?: { channel: Channel; limit: ReturnType<typeof setTimeout> };
  #closed = false;

  /** Constructs an instance scoped to one deployment identity. */
  constructor(connect = connectSocket) {
    this.#connect = connect;
  }

  /**
   * Connects to `url` before anything has verified the deployment there. The
   * next `open()` of a device session at that address takes the connection,
   * and any other `open()` closes it. Until a session listens, what the
   * server sends is held unread, so the server gets no proof.
   */
  prepare(url: URL) {
    if (this.#closed || this.#prepared) return;
    const channel = new Channel(url.href, false, true);
    this.#start(channel);
    this.#prepared = {
      channel,
      limit: setTimeout(() => this.#takePrepared()?.close(), PREPARED_LIMIT_MS),
    };
  }

  /** Opens a session. A principal login starts on a fresh connection and
   * leaves it available to a linked device after the server releases it.
   */
  open(url: URL, keepAlive = false): WebSocket {
    if (this.#closed) throw new Error("Session sockets closed");
    const prepared = this.#takePrepared();
    if (
      prepared?.usable && !keepAlive && prepared.url === url.href
    ) return prepared;
    prepared?.close();
    const channel = new Channel(url.href, keepAlive);
    this.#start(channel);
    return channel;
  }

  /** Whether a session is open, or waits for its handshake. */
  get inUse(): boolean {
    return [...this.#waiting].some(isLive) ||
      [...this.#wires].some((wire) => wire.inUse);
  }

  /**
   * Ends every session, including pending handshakes. A connection first sends
   * the messages its sessions are still signing: a page that is being left
   * sends its last ones and calls this in the same step.
   */
  close() {
    this.#closed = true;
    this.#takePrepared();
    for (const channel of this.#waiting) channel.finish();
    this.#waiting.clear();
    for (const wire of this.#wires) wire.drain();
  }

  /** Hands over the prepared session, if one waits, and ends its limit. */
  #takePrepared() {
    const prepared = this.#prepared;
    this.#prepared = undefined;
    clearTimeout(prepared?.limit);
    return prepared?.channel;
  }

  #start(channel: Channel) {
    this.#waiting.add(channel);
    this.#schedule();
  }

  /** Serializes further handshakes and falls back to a fresh socket at capacity. */
  #schedule() {
    if (this.#closed) return;
    for (const channel of this.#waiting) {
      if (channel.readyState === WebSocket.CLOSED) {
        this.#waiting.delete(channel);
        continue;
      }
      const candidates = channel.keepAlive ? [] : [...this.#wires].filter(
        (wire) => wire.url === channel.url && wire.available,
      );
      let wire = candidates.find((w) => !w.busy);
      if (!wire && candidates.length) continue;
      this.#waiting.delete(channel);
      if (!wire) {
        wire = new Wire(this.#connect(channel.url), (finished, retry) => {
          if (finished) this.#wires.delete(finished);
          if (retry) this.#waiting.add(retry);
          this.#schedule();
        });
        this.#wires.add(wire);
      }
      wire.open(channel);
    }
  }
}

/** Whether the caller of a session still uses it. */
function isLive(channel: Channel) {
  return channel.readyState < WebSocket.CLOSING;
}

/** A binary event stream with the property listeners used by the row driver. */
class Channel extends EventTarget implements WebSocket {
  /** @inheritDoc */
  readonly CONNECTING = 0;

  /** @inheritDoc */
  readonly OPEN = 1;

  /** @inheritDoc */
  readonly CLOSING = 2;

  /** @inheritDoc */
  readonly CLOSED = 3;

  /** @inheritDoc */
  readonly protocol = "cf-row-v1";

  /** @inheritDoc */
  readonly extensions = "";

  /** @inheritDoc */
  binaryType: BinaryType = "arraybuffer";

  /** @inheritDoc */
  readyState: WebSocket["readyState"] = WebSocket.CONNECTING;

  /** @inheritDoc */
  onopen: WebSocket["onopen"] = null;

  /** @inheritDoc */
  onerror: WebSocket["onerror"] = null;

  /** Slot assigned by the authenticated welcome. */
  slot?: number;

  /** When the held message that is being delivered arrived. */
  arrived?: number;

  #wire?: Wire;
  #held?: { bytes: Bytes; arrived: number }[];
  #message: WebSocket["onmessage"] = null;
  #close: WebSocket["onclose"] = null;

  /**
   * Constructs an instance waiting for a challenge. With `hold`, it keeps
   * what it receives until the first listener for messages is added.
   */
  constructor(
    readonly url: string,
    readonly keepAlive: boolean,
    hold = false,
  ) {
    super();
    if (hold) this.#held = [];
  }

  /** The queued byte count across all sessions on this connection. */
  get bufferedAmount() {
    return this.#wire?.bufferedAmount ?? 0;
  }

  /**
   * What stands for the connection that carries this session, which other
   * sessions on it share. A session that has ended has none.
   */
  get connection(): object | undefined {
    return this.#wire;
  }

  /** @inheritDoc */
  get onmessage() {
    return this.#message;
  }

  /** @inheritDoc */
  set onmessage(fn: WebSocket["onmessage"]) {
    if (this.#message) {
      (this as WebSocket).removeEventListener("message", this.#message);
    }
    this.#message = fn;
    if (fn) (this as WebSocket).addEventListener("message", fn);
  }

  /** @inheritDoc */
  get onclose() {
    return this.#close;
  }

  /** @inheritDoc */
  set onclose(fn: WebSocket["onclose"]) {
    if (this.#close) {
      (this as WebSocket).removeEventListener("close", this.#close);
    }
    this.#close = fn;
    if (fn) (this as WebSocket).addEventListener("close", fn);
  }

  /** @inheritDoc */
  override addEventListener(
    ...args: Parameters<EventTarget["addEventListener"]>
  ) {
    super.addEventListener(...args);
    if (args[0] !== "message" || !this.#held) return;
    // As on a new socket, the caller first adds its other listeners.
    queueMicrotask(() => {
      const held = this.#held ?? [];
      this.#held = undefined;
      for (const { bytes, arrived } of held) {
        this.receive(bytes, arrived);
      }
    });
  }

  /** Whether neither this session nor its physical socket is closing. */
  get usable() {
    return this.readyState < WebSocket.CLOSING && !this.#wire?.closing;
  }

  /** Associates a queued session with its physical transport. */
  attach(wire: Wire) {
    this.#wire = wire;
  }

  /** @inheritDoc */
  send(data: Parameters<WebSocket["send"]>[0]) {
    if (this.readyState !== WebSocket.OPEN || !this.#wire) {
      throw new Error("Session socket closed");
    }
    if (data instanceof ArrayBuffer) data = new Uint8Array(data);
    if (
      !(data instanceof Uint8Array) || !(data.buffer instanceof ArrayBuffer)
    ) {
      throw new TypeError("Expected binary session frame");
    }
    this.#wire.send(
      this,
      new Uint8Array(data.buffer, data.byteOffset, data.byteLength),
    );
  }

  /** @inheritDoc */
  close() {
    if (this.readyState >= WebSocket.CLOSING) return;
    this.readyState = WebSocket.CLOSING;
    if (this.#wire) this.#wire.release(this);
    else this.finish();
  }

  /** Delivers a complete binary frame unless the caller has closed this session. */
  receive(bytes: Bytes, arrived?: number) {
    if (this.#held) {
      this.#held.push({ bytes, arrived: arrived ?? performance.now() });
      return;
    }
    if (this.readyState === WebSocket.CONNECTING) {
      this.readyState = WebSocket.OPEN;
      const event = new Event("open");
      this.dispatchEvent(event);
      this.onopen?.(event);
    }
    if (this.readyState === WebSocket.OPEN) {
      this.arrived = arrived;
      this.dispatchEvent(new MessageEvent("message", { data: bytes.buffer }));
      this.arrived = undefined;
    }
  }

  /** Reports one close, whether requested locally or initiated by the server. */
  finish() {
    if (this.readyState === WebSocket.CLOSED) return;
    this.readyState = WebSocket.CLOSED;
    this.#wire = undefined;
    this.dispatchEvent(new CloseEvent("close"));
  }
}

/** One physical socket, with at most one outstanding challenge. */
class Wire {
  readonly #sessions = new Map<number, Channel>();
  readonly #socket: WebSocket;
  readonly #changed: (finished?: Wire, retry?: Channel) => void;
  #opening?: Channel;
  #challenged = false;
  #proof = false;
  #next = 0;
  #max = 1;
  #draining = false;
  #stopped = false;
  #share = true;
  // A set preserves arrival order and lets a long burst of editor
  // updates drain without shifting the remaining messages each time.
  readonly #incoming = new Set<
    { bytes: Bytes; arrived: number; editor: boolean }
  >();
  #incomingBytes = 0;
  #incomingDeliveries = 0;

  /** Constructs an instance on a new physical socket. */
  constructor(
    socket: WebSocket,
    changed: (finished?: Wire, retry?: Channel) => void,
  ) {
    this.#socket = socket;
    this.#changed = changed;
    socket.binaryType = "arraybuffer";
    socket.addEventListener("close", () => {
      if (!this.#incoming.size) this.stop(true);
    });
    socket.addEventListener("message", ({ data }) => {
      if (this.#stopped || this.#draining) return;
      try {
        if (!(data instanceof ArrayBuffer)) {
          throw new TypeError("Expected binary reply");
        }
        const bytes = new Uint8Array(data);
        if (!this.#incoming.size && bytes[0] !== 0) {
          this.#receive(bytes);
          return;
        }
        // As in RowClientHost, the page can have more open editors
        // than view deliveries. All packets count toward the byte limit.
        const editor = bytes[0] !== 0 && isEditorMessage(bytes[5]);
        this.#incomingBytes += bytes.length;
        if (!editor) this.#incomingDeliveries++;
        if (
          this.#incomingBytes > 2 * MAX_FRAME_BYTES ||
          this.#incomingDeliveries > 256
        ) {
          this.stop();
          return;
        }
        this.#incoming.add({ bytes, arrived: performance.now(), editor });
        if (this.#incoming.size === 1) void this.#deliver();
      } catch {
        this.stop();
      }
    });
  }

  /** Address of the physical socket. */
  get url() {
    return this.#socket.url;
  }

  /** The queued byte count across all sessions on this connection. */
  get bufferedAmount() {
    return this.#socket.bufferedAmount;
  }

  /** Whether the connection has a pending proof exchange. */
  get busy() {
    return !!this.#opening;
  }

  /** Whether this connection carries a session, or opens one. */
  get inUse() {
    return !!this.#opening && isLive(this.#opening) ||
      [...this.#sessions.values()].some(isLive);
  }

  /** Whether the physical socket is closing or closed. */
  get closing() {
    return this.#socket.readyState >= WebSocket.CLOSING;
  }

  /** Whether another session can wait for a slot on this connection. */
  get available() {
    return !this.#stopped && this.#share && this.#next <= 65535 &&
      !this.closing &&
      this.#sessions.size < this.#max && !this.#sessions.get(0)?.keepAlive;
  }

  /** Starts the next handshake without interrupting existing sessions. */
  open(channel: Channel) {
    channel.attach(this);
    this.#opening = channel;
    this.#challenged = this.#proof = false;
    if (this.#next) this.#socket.send(encodeControl({ kind: "further" }));
  }

  /** Applies the assigned route and checks the slot of signed messages. */
  send(channel: Channel, bytes: Bytes) {
    const slot = channel.slot;
    if (slot === undefined) {
      if (
        this.#opening !== channel || !this.#challenged || this.#proof ||
        bytes[5] !== 14
      ) {
        throw new Error("Expected session proof");
      }
      this.#proof = true;
    } else if (this.#sessions.get(slot) !== channel) {
      throw new Error("Unknown session");
    } else if (bytes[5] >= 39 && bytes[5] <= 42) {
      // Signed interactions authenticate the slot in their fixed prefix.
      const view = new DataView(
        bytes.buffer,
        bytes.byteOffset,
        bytes.byteLength,
      );
      if (view.getUint16(bytes[5] === 39 ? 10 : 14, true) !== slot) {
        throw new Error("Wrong interaction session");
      }
    } else bytes = routeFrame(bytes, slot).bytes;
    this.#socket.send(bytes);
  }

  /** Ends just this channel and closes the transport when it is no longer needed. */
  release(channel: Channel) {
    if (channel.slot === undefined) {
      if (this.#opening !== channel) return;
      // A proof in flight needs a release once the server assigns a slot.
      if (this.#proof) {
        if (!this.#sessions.size) this.#socket.close();
        return;
      }
      // A challenge without a proof occupies the server's only pending
      // handshake. Let existing sessions drain on this connection.
      this.#max = 0;
      this.#opening = undefined;
      channel.finish();
      this.#idle();
    } else if (this.#sessions.get(channel.slot) !== channel) return;
    else if (
      !this.#share ||
      (this.#sessions.size === 1 && !this.busy && !channel.keepAlive)
    ) {
      this.#socket.close();
    } else {
      this.#socket.send(encodeRelease(channel.slot));
    }
  }

  /**
   * Stops at once, or after the messages its sessions are still signing. Its
   * sessions receive nothing more, so no reply makes them sign another.
   */
  drain() {
    this.#draining = true;
    const signing = [...this.#sessions.values()].flatMap((channel) =>
      signingQueue(channel)?.pending ?? []
    );
    if (signing.length) Promise.all(signing).then(() => this.stop());
    else this.stop();
  }

  /** Closes all remaining sessions and removes the transport from the pool. */
  stop(disconnected = false) {
    if (this.#stopped) return;
    this.#stopped = true;
    this.#incoming.clear();
    this.#socket.close();
    const opening = this.#opening;
    // An idle connection can expire between selecting it and the server
    // receiving further. Only retry before delivering any challenge.
    const retry =
      disconnected && !this.#sessions.size && this.#next && !this.#challenged &&
        opening?.readyState === WebSocket.CONNECTING
        ? opening
        : undefined;
    if (!retry) opening?.finish();
    for (const channel of this.#sessions.values()) channel.finish();
    this.#sessions.clear();
    this.#changed(this, retry);
  }

  #idle(keepAlive = false) {
    if (!this.#sessions.size && !this.busy && !keepAlive) this.#socket.close();
    this.#changed();
  }

  /** Keeps later messages and the close event behind an expansion. */
  async #deliver() {
    try {
      for (const message of this.#incoming) {
        const { bytes, arrived, editor } = message;
        let frame = bytes;
        if (bytes[0] === 0) {
          if (
            this.#socket.protocol !== deflateProtocol ||
            bytes.length > MAX_FRAME_BYTES
          ) {
            this.stop();
            return;
          }
          frame = await expand(bytes);
        }
        if (this.#stopped || this.#draining) return;
        this.#incomingBytes -= bytes.length;
        if (!editor) this.#incomingDeliveries--;
        this.#receive(frame, arrived);
        this.#incoming.delete(message);
      }
      if (this.#socket.readyState === WebSocket.CLOSED) this.stop(true);
    } catch {
      this.stop();
    }
  }

  #receive(bytes: Bytes, arrived?: number) {
    const tag = bytes[5];
    if (tag >= 13 && tag <= 19) {
      const message = decodeControl(bytes);
      const slot = message.session ?? 0;
      const opening = this.#opening;
      // A routed refusal addresses an assigned session even when a
      // different proof is outstanding. Its closing can arrive first.
      if (
        message.kind === "closing" ||
        (message.kind === "refused" &&
          (message.session !== undefined || !opening))
      ) {
        const channel = this.#sessions.get(slot);
        if (!channel) return;
        this.#sessions.delete(slot);
        const retain = message.kind === "closing" && channel.keepAlive &&
          channel.readyState === WebSocket.CLOSING &&
          message.reason === "restart" && message.retryAfterMs === undefined;
        channel.receive(bytes, arrived);
        channel.finish();
        this.#idle(retain);
      } else if (message.kind === "renewed") {
        this.#sessions.get(slot)?.receive(bytes, arrived);
      } else if (!opening) {
        if (this.#max) throw new Error("Unexpected session control");
      } else if (message.kind === "challenge" && !this.#challenged) {
        this.#challenged = true;
        opening.receive(bytes, arrived);
      } else if (message.kind === "refused") {
        this.#opening = undefined;
        opening.receive(bytes, arrived);
        opening.finish();
        this.#idle();
      } else if (
        message.kind === "welcome" && this.#proof && slot === this.#next
      ) {
        this.#next++;
        this.#opening = undefined;
        this.#max = message.maxSessions ?? 1;
        this.#share = !!message.offers?.includes("release-session");
        this.#sessions.set(slot, opening);
        opening.slot = slot;
        if (opening.readyState === WebSocket.CLOSING) this.release(opening);
        else opening.receive(bytes, arrived);
        this.#changed();
      } else throw new Error("Invalid session handshake");
      return;
    }
    if (tag === 43) {
      const failure = decodeFailure(bytes);
      const { session = 0, ...local } = failure;
      this.#sessions.get(session)?.receive(encodeFailure(local), arrived);
      return;
    }
    // Unsupported message kinds have no known field list (CONN-6).
    if (!hasRoute(tag)) return;
    const frame = routeFrame(bytes);
    this.#sessions.get(frame.session)?.receive(frame.bytes, arrived);
  }
}
