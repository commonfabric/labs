/** The byte transport for an authenticated compiled-row session. */

import {
  didFromDigest,
  didFromPublicKey,
  type SigningKey,
  verifyPrincipalSignature,
} from "../identity/mod.ts";
import {
  checkedWelcome,
  decodeFailure,
  type Session,
  sessionAnchor,
  signInvocation,
  signSave,
} from "../trusted/interaction.ts";
import { baselineMode } from "../protocol/binary.ts";
import {
  type Bytes,
  type CoreSupport,
  decodeClientMessage,
  decodeControl,
  decodeServerMessage,
  decodeSettled,
  decodeSpaceMessage,
  encodeControl,
  encodeMessage,
  type EndSession,
  type Positions,
  SETTLED,
  type SubscribeMessage,
  type Welcome,
} from "../protocol/mod.ts";

/** A nonce advances the same delivery sequence as subscribed frames. */
export function decodeRowDelivery(bytes: Bytes) {
  if (bytes[5] === 43) {
    const failure = decodeFailure(bytes);
    if (failure.reason !== "stale-render") throw new Error(failure.reason);
    return {
      kind: "frame" as const,
      seq: failure.seq,
      plans: new Uint8Array(),
      identifiers: new Uint8Array(),
      labels: new Uint8Array(),
      deltas: [],
      outcomes: [{
        clientEventId: failure.clientEventId.toHex(),
        kind: "rejected" as const,
        reason: { class: "stale-render" as const },
      }],
    };
  }
  if (bytes[5] === SETTLED) return decodeSettled(bytes);
  const message = decodeServerMessage(bytes);
  if (message.kind !== "unknown" || message.tag !== 29) return message;
  const reply = decodeSpaceMessage(bytes);
  if (reply.kind !== "nonce") throw new TypeError("Expected a review nonce");
  return reply;
}

/** Credentials and capabilities fixed for the lifetime of a socket. */
export interface SessionOptions {
  key: SigningKey;
  /** SPACE-1 public keys retained by the trusted host for shared spaces. */
  spaceKeys?: readonly Bytes[];
  identity: string;
  /** Requested authority and signed links in issuer order. */
  scope?: Bytes;
  chain?: readonly Bytes[];
  core?: CoreSupport;
  understands?: readonly string[];
  requires?: readonly string[];
  client?: { name: string; build: string };
  onEnd?: (message: EndSession) => void;
}

const signers = new WeakMap<
  WebSocket,
  (bytes: Bytes, createdAtMs?: bigint) => Bytes
>();
const bindings = new WeakMap<WebSocket, Session>();

/** Returns the signing context for this socket until the lease ends. */
export function interactionSession(socket: WebSocket) {
  return bindings.get(socket);
}

const welcomes = new WeakMap<WebSocket, Welcome>();
const utf8 = new TextEncoder();

/** Fetches a fresh description without credentials and verifies the pinned
 * deployment before following its same-authority socket location. */
export async function sessionSocket(base: string, identity: string) {
  const origin = new URL(base);
  const response = await fetch(new URL("/.well-known/cf-server", origin), {
    credentials: "omit",
    redirect: "error",
    cache: "no-store",
  });
  if (!response.ok) throw new Error("Server description unavailable");
  const { signature, ...description } = await response.json();
  const bytes = utf8.encode(
    "cf-row/description\0" + origin.host + "\0" + JSON.stringify(description),
  );
  if (
    description.identity !== identity || typeof signature !== "string" ||
    !verifyPrincipalSignature(identity, bytes, Uint8Array.fromHex(signature))
  ) {
    throw new Error("Invalid server description signature");
  }
  const socket = new URL(description.socket, origin);
  if (
    socket.origin !== origin.origin || socket.username || socket.password ||
    socket.search || socket.hash
  ) {
    throw new Error("Unexpected deployment socket");
  }
  socket.protocol = origin.protocol === "https:" ? "wss:" : "ws:";
  return new WebSocket(socket, "cf-row-v1");
}

function signed(domain: string, nonce: Bytes, suffix = "") {
  return Uint8Array.of(
    ...utf8.encode("cf-row/" + domain + "\0"),
    ...nonce,
    ...utf8.encode(suffix),
  );
}

/** Authenticates a socket before exposing any row deliveries. Control messages
 * stay on this listener through renewal and termination. */
export function authenticateSocket(
  socket: WebSocket,
  options: SessionOptions,
): Promise<Welcome> {
  const { identity, key } = options;
  const authority = new URL(socket.url).host;
  const ready = Promise.withResolvers<Welcome>();
  let nonce: Bytes | undefined;
  let anchor: Bytes | undefined;
  let serverTime = 0n;
  let started = 0;
  let active = false;
  let renewing = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function schedule(expires: bigint, renewalNonce: Bytes) {
    const remaining = Number(expires - serverTime) -
      (performance.now() - started);
    if (!Number.isSafeInteger(Number(expires)) || remaining <= 0) {
      throw new Error("Invalid session expiry");
    }
    clearTimeout(timer);
    timer = setTimeout(() => {
      if (socket.readyState !== WebSocket.OPEN) return;
      renewing = true;
      socket.send(
        encodeControl({
          kind: "renew",
          signature: key.sign(signed("renew", renewalNonce)),
        }),
      );
    }, Math.floor(remaining / 2));
  }

  function receive(event: MessageEvent) {
    try {
      if (!(event.data instanceof ArrayBuffer)) {
        throw new TypeError("Expected binary session message");
      }
      const bytes = new Uint8Array(event.data);
      if (bytes[5] < 13 || bytes[5] > 19) {
        if (active) return;
        if (decodeServerMessage(bytes).kind === "unknown") return;
        throw new Error("Missing authenticated welcome");
      }
      event.stopImmediatePropagation();
      const message = decodeControl(bytes);
      if (message.kind === "refused" || message.kind === "closing") {
        options.onEnd?.(message);
        const details = message.kind === "refused"
          ? message.features.join(", ")
          : "";
        throw new Error([message.reason, details].filter(Boolean).join(" "));
      }
      if (
        !nonce && message.kind === "challenge" && message.identity === identity
      ) {
        started = performance.now();
        serverTime = message.time;
        nonce = crypto.getRandomValues(new Uint8Array(16));
        const signature = key.sign(
          signed("open", message.nonce, identity + authority),
        );
        anchor = sessionAnchor(
          identity,
          message.nonce,
          nonce,
          signature.subarray(0, 1952),
        );
        socket.send(encodeControl({
          kind: "open",
          clientNonce: nonce,
          signingKey: key.did,
          signature,
          understands: [
            ...new Set([
              ...(options.understands ?? ["base", "presence"]),
              "d52",
            ]),
          ],
          requires: options.requires ?? ["base"],
          scope: options.scope,
          chain: options.chain ? [...options.chain] : [],
          client: options.client,
          ...(options.core
            ? { clientKind: "engine" as const, core: options.core }
            : { clientKind: "row" as const }),
        }));
        return;
      }
      if (nonce && !active && message.kind === "welcome") {
        if (
          message.principal !== key.did ||
          !verifyPrincipalSignature(
            identity,
            signed("welcome", nonce, message.principal),
            message.serverSignature,
          )
        ) {
          throw new Error("Invalid deployment signature");
        }
        schedule(message.expires, message.renewalNonce);
        if (message.interaction && anchor) {
          const binding = checkedWelcome(bytes, 0, anchor);
          bindings.set(socket, binding);
          const spaces = new Map([[key.did, key.publicKey]]);
          for (const publicKey of options.spaceKeys ?? []) {
            spaces.set(didFromPublicKey(publicKey), publicKey.slice());
          }
          let seq = 0n;
          signers.set(socket, (bytes, createdAtMs) => {
            const event = decodeClientMessage(bytes);
            if (event.kind !== "event" && event.kind !== "save") {
              throw new Error("Expected invocation");
            }
            const space = spaces.get(
              didFromDigest(Uint8Array.fromHex(event.space)),
            );
            if (!space) throw new Error("Missing space public key");
            return event.kind === "event"
              ? signInvocation(event, space, binding, key, ++seq, 0)
              : signSave(event, space, binding, key, ++seq, createdAtMs);
          });
        }
        active = true;
        welcomes.set(socket, message);
        ready.resolve(message);
        return;
      }
      if (renewing && message.kind === "renewed") {
        renewing = false;
        schedule(message.expires, message.renewalNonce);
        return;
      }
      throw new Error("Unexpected session control");
    } catch (error) {
      event.stopImmediatePropagation();
      clearTimeout(timer);
      socket.close();
      ready.reject(error);
    }
  }
  socket.binaryType = "arraybuffer";
  socket.addEventListener("message", receive);
  socket.addEventListener("close", () => {
    clearTimeout(timer);
    bindings.delete(socket);
    signers.delete(socket);
    socket.removeEventListener("message", receive);
    ready.reject(new Error("Session closed before welcome"));
  }, { once: true });
  return ready.promise;
}

/** Returns why a retained image must be discarded before applying a delivery. */
export function discontinuity(held: Positions | undefined, next: Positions) {
  if (!held) return;
  if (held.generation !== next.generation) return "generation";
  if (
    held.space > next.space ||
    (held.user !== undefined &&
      (next.user === undefined || held.user > next.user))
  ) {
    return "regression";
  }
}

/** Connection and message notifications in transport order. */
export interface RowTransportListener {
  connected(connected: boolean): void;
  receive(bytes: Bytes): void;
  fail(error: Error): void;
}

/** A reconnectable, binary, ordered connection owned by one host. */
export interface RowTransport {
  /** Authenticated limits for this connection. */
  readonly welcome?: Welcome;

  /** Maps a host sequence back to the signed session delivery. */
  deliverySequence?(seq: bigint): bigint;

  /** Registers the listener and reports the initial connection state inline. */
  listen(listener: RowTransportListener): () => void;

  /** Sends one message if connected and returns whether it was accepted. */
  send(bytes: Bytes, createdAtMs?: bigint): boolean;

  /** Releases the connection permanently. */
  close(): void;
}

/**
 * Carries binary messages over a browser WebSocket. The session opener supplies
 * a socket after any application-level authentication, and supplies its
 * replacement on reconnect.
 */
export class WebSocketRowTransport implements RowTransport {
  #listener: RowTransportListener | undefined;
  #socket: WebSocket | undefined;
  #removeSocketListeners: (() => void) | undefined;
  #closed = false;
  #connected = false;
  readonly #positions = new Map<number, Positions>();
  readonly #requests = new Map<number, number>();
  readonly #reset = new Set<number>();
  #opening?: WebSocket;
  readonly #subscriptions = new Map<number, SubscribeMessage>();
  readonly #lastRequest = new Map<number, number>();
  #offset = 0n;
  #last = 0n;
  #sessionKey?: string;
  #deployment?: string;
  #retry?: ReturnType<typeof setTimeout>;
  #attempt = 0;

  /** @inheritDoc */
  get welcome() {
    return this.#socket && welcomes.get(this.#socket);
  }

  /** Constructs an instance with an optional authenticated session socket. */
  constructor(socket?: WebSocket) {
    if (socket) this.connect(socket);
  }

  /** Follows restart, expiry and temporary unavailability through discovery.
   * The attached host owns subscription positions and unsettled event bytes. */
  async open(base: string, options: SessionOptions): Promise<void> {
    const attempt = ++this.#attempt;
    clearTimeout(this.#retry);
    if (this.#closed) throw new Error("Row transport is closed");
    const retry = (ms: number) => {
      if (this.#closed || this.#attempt !== attempt) return;
      this.#retry = setTimeout(() => {
        this.open(base, options).catch((error) => this.#listener?.fail(error));
      }, ms);
    };
    const socket = await sessionSocket(base, options.identity);
    if (attempt !== this.#attempt || this.#closed) {
      socket.close();
      return;
    }
    let terminal: EndSession | undefined;
    try {
      await this.connectSession(socket, {
        ...options,
        onEnd: (message) => {
          terminal = message;
          options.onEnd?.(message);
          if (
            message.reason === "unavailable" || message.reason === "restart" ||
            message.reason === "expired"
          ) {
            retry(message.retryAfterMs ?? 0);
          } else if (message.kind === "closing") {
            this.#listener?.fail(
              new Error("Session closed for " + message.reason),
            );
          }
        },
      });
    } catch (error) {
      if (
        terminal?.reason !== "unavailable" && !this.#closed &&
        attempt === this.#attempt
      ) throw error;
      return;
    }
    socket.addEventListener("close", () => {
      if (!terminal) retry(1000);
    }, { once: true });
  }

  /** Opens or replaces the connection, retaining only the same principal's image. */
  async connectSession(socket: WebSocket, options: SessionOptions) {
    this.#dropSocket();
    if (
      this.#closed ||
      this.#sessionKey && this.#sessionKey !== options.key.did ||
      this.#deployment && this.#deployment !== options.identity
    ) {
      socket.close();
      throw new Error(
        "Cannot reuse a host for another principal or deployment",
      );
    }
    this.#sessionKey = options.key.did;
    this.#deployment = options.identity;
    this.#opening = socket;
    let welcome: Welcome;
    try {
      welcome = await authenticateSocket(socket, options);
    } catch (error) {
      if (this.#opening === socket) this.#opening = undefined;
      throw error;
    }
    if (this.#closed || this.#opening !== socket) {
      socket.close();
      throw new Error("Row transport is closed");
    }
    this.#opening = undefined;
    this.connect(socket);
    return welcome;
  }

  /** @inheritDoc */
  deliverySequence(seq: bigint) {
    return seq + this.#offset;
  }

  /** Attaches the socket for the next connection. */
  connect(socket: WebSocket): void {
    if (this.#closed) throw new Error("Row transport is closed");
    if (this.#socket === socket) return;
    this.#dropSocket();
    this.#socket = socket;
    this.#offset = 0n;
    this.#last = 0n;
    this.#requests.clear();
    socket.binaryType = "arraybuffer";
    const open = () => this.#setConnected(true);
    const close = () => this.#dropSocket();
    const receive = (event: MessageEvent) => {
      if (event.data instanceof ArrayBuffer) {
        try {
          this.#receive(new Uint8Array(event.data));
        } catch (error) {
          this.#listener?.fail(
            new Error("Invalid row delivery", { cause: error }),
          );
          this.#dropSocket();
        }
      } else {
        this.#listener?.fail(new TypeError("Expected binary WebSocket data"));
      }
    };
    socket.addEventListener("open", open);
    socket.addEventListener("close", close);
    socket.addEventListener("message", receive);
    this.#removeSocketListeners = () => {
      socket.removeEventListener("open", open);
      socket.removeEventListener("close", close);
      bindings.delete(socket);
      signers.delete(socket);
      socket.removeEventListener("message", receive);
    };
    this.#setConnected(socket.readyState === WebSocket.OPEN);
  }

  /** @inheritDoc */
  listen(listener: RowTransportListener): () => void {
    if (this.#closed || this.#listener) {
      throw new Error("Row transport cannot attach a listener");
    }
    this.#listener = listener;
    listener.connected(this.#connected);
    return () => {
      if (this.#listener === listener) this.#listener = undefined;
    };
  }

  /** @inheritDoc */
  send(bytes: Bytes, createdAtMs?: bigint): boolean {
    const socket = this.#socket;
    if (socket?.readyState !== WebSocket.OPEN) return false;
    if (bytes[5] === 37 && socket.bufferedAmount > 0) return false;
    if (bytes[5] <= 2) {
      const request = decodeClientMessage(bytes);
      if (request.kind === "subscribe") {
        this.#subscriptions.set(request.subId, request);
        this.#lastRequest.set(request.subId, request.requestId);
        this.#requests.set(request.subId, request.requestId);
        if (this.#reset.has(request.subId)) {
          bytes = encodeMessage({
            ...request,
            positions: undefined,
            heldPlanHashes: [],
          });
        } else if (request.positions) {
          this.#positions.set(request.subId, request.positions);
        }
      } else if (request.kind === "window") {
        const previous = this.#subscriptions.get(request.subId);
        if (previous) {
          this.#subscriptions.set(request.subId, {
            ...previous,
            window: request.window,
          });
        }
      } else if (request.kind === "unsubscribe") {
        this.#subscriptions.delete(request.subId);
        this.#lastRequest.delete(request.subId);
        this.#positions.delete(request.subId);
        this.#requests.delete(request.subId);
        this.#reset.delete(request.subId);
      }
    }
    if (bytes[5] === 3 || bytes[5] === 8) {
      const invocation = decodeClientMessage(bytes);
      if (
        invocation.kind === "event" ||
        invocation.kind === "save" && !invocation.check
      ) {
        const sign = signers.get(socket);
        if (!sign) throw new Error("Missing signing session");
        bytes = sign(bytes, createdAtMs);
      }
    }
    socket.send(bytes);
    return true;
  }

  /** @inheritDoc */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    clearTimeout(this.#retry);
    this.#attempt++;
    this.#dropSocket();
    this.#listener = undefined;
  }

  #receive(bytes: Bytes) {
    if (bytes[5] === 38) return this.#listener?.receive(bytes);
    const m = decodeRowDelivery(bytes);
    if (m.kind === "unknown" || m.seq <= this.#last) return;
    this.#last = m.seq;
    const updates = m.kind === "first"
      ? [m]
      : m.kind === "frame"
      ? m.deltas
      : [];
    for (const { subId, positions } of updates) {
      const reason = discontinuity(this.#positions.get(subId), positions);
      if (!reason || this.#reset.has(subId)) continue;
      if (reason === "regression") {
        console.error("Server position regressed within one generation");
      }
      const space = this.#subscriptions.get(subId)?.space;
      for (const [id, sub] of this.#subscriptions) {
        if (sub.space !== space) continue;
        this.#reset.add(id);
        this.#positions.delete(id);
      }
      // Reusing the host's reconnect path fences pending events until each
      // view has a new baseline. The socket and its lease stay live.
      this.#offset = m.seq;
      this.#setConnected(false);
      this.#setConnected(true);
      return;
    }
    if (m.kind === "first") {
      if (this.#requests.get(m.subId) !== m.requestId) {
        // The replacement advances no client request counter.
        const requestId = this.#lastRequest.get(m.subId) ?? 1;
        bytes = encodeMessage({ ...m, requestId });
        baselineMode.set(bytes, "live");
      } else if (this.#reset.delete(m.subId)) {
        baselineMode.set(bytes, "discard");
      }
    }
    for (const d of updates) {
      this.#positions.set(d.subId, d.positions);
      if (d.requestId !== undefined && m.kind !== "first") {
        this.#lastRequest.set(d.subId, d.requestId);
      }
      if (this.#requests.get(d.subId) === d.requestId) {
        this.#requests.delete(d.subId);
      }
    }
    if (this.#offset) {
      new DataView(bytes.buffer, bytes.byteOffset).setBigUint64(
        10,
        m.seq - this.#offset,
        true,
      );
    }
    this.#listener?.receive(bytes);
  }

  #dropSocket(): void {
    const socket = this.#socket;
    this.#socket = undefined;
    this.#opening?.close();
    this.#opening = undefined;
    this.#removeSocketListeners?.();
    this.#removeSocketListeners = undefined;
    socket?.close();
    this.#setConnected(false);
  }

  #setConnected(connected: boolean): void {
    if (this.#connected === connected) return;
    this.#connected = connected;
    this.#listener?.connected(connected);
  }
}
