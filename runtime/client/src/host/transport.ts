/** The byte transport for an authenticated compiled-row session. */

import type { EngineView } from "../driver/engine.ts";
import { parseAddressStrict } from "../address/mod.ts";
import {
  deploymentDescription,
  type SignedDescription,
} from "../boot/reload.ts";
import {
  detachDelegation,
  didFromDigest,
  didFromPublicKey,
  parseDid,
  proveOpen,
  proveRenewal,
  type SessionKey,
  verifyWelcome,
} from "../identity/mod.ts";
import {
  checkedWelcome,
  decodeFailure,
  type Feature,
  interactionFeatures,
  type Session,
  sessionAnchor,
  signInvocation,
  signSave,
} from "../trusted/interaction.ts";
import { rememberServerKey, welcomeServerKey } from "./session-sockets.ts";
import {
  bindSigningQueue,
  closeInOrder,
  SigningQueue,
  signingQueue,
} from "./signing-queue.ts";
import { baselineMode } from "../protocol/binary.ts";
import {
  type Bytes,
  type CoreSupport,
  decodeClientMessage,
  decodeControl,
  decodeDescription,
  decodeResolution,
  decodeServerMessage,
  decodeSettled,
  decodeSpaceMessage,
  encodeControl,
  encodeMessage,
  encodeOutcomeQuery,
  encodeResolution,
  type EndSession,
  type EventMessage,
  eventProvenance,
  invitesBack,
  openKeys,
  outcomeQuery,
  type Positions,
  type SavePattern,
  SETTLED,
  type SettledState,
  spaceVerbs,
  type SubscribeMessage,
  type Welcome,
} from "../protocol/mod.ts";

/** A nonce advances the same delivery sequence as subscribed frames. */
export function decodeRowDelivery(bytes: Bytes) {
  if (bytes[5] === 43) {
    const failure = decodeFailure(bytes);
    const { reason } = failure;
    if (reason !== "stale-render" && reason !== "unknown") {
      throw new Error(reason);
    }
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
        reason: { class: reason },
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
  key: SessionKey;
  /** SPACE-1 public keys retained by the trusted host for shared spaces. */
  spaceKeys?: readonly Bytes[];
  /** Pinned deployment identity DID. */
  identity: string;
  /** Deployment authority bound to the handshake and resolutions (defaults to socket host). */
  authority?: string;
  /** Requested authority and signed links in issuer order. */
  scope?: Bytes;
  chain?: readonly Bytes[];
  core?: CoreSupport;
  understands?: readonly Feature[];
  requires?: readonly string[];
  client?: { name: string; build: string };
  onEnd?: (message: EndSession) => void;
}

/** A write that the session signs for its space. */
export type Invocation = EventMessage | SavePattern;

interface Write {
  invocation: Invocation;
  createdAtMs?: bigint;
}

interface Lookup {
  space: string;
  ready: PromiseWithResolvers<void>;
}

/** The server cannot open the space of a write now, so its key is not known. */
class SpaceClosed extends Error {
  constructor(readonly retryAfterMs: number) {
    super("The space cannot be opened now");
  }
}

/** Checks a SPACE-1 key against the digest used for routing. */
export function checkedSpaceKey(space: string, key: Bytes) {
  if (didFromPublicKey(key) !== didFromDigest(Uint8Array.fromHex(space))) {
    throw new Error("Wrong space key");
  }
  return key.slice();
}

/** Signing coordinates and sequence numbers belong to one authenticated lease. */
class SocketSigner {
  readonly spaces = new Map<string, Bytes>();
  readonly resolutions = new Map<number, string>();
  readonly descriptions = new Map<number, string>();
  readonly #plans = new Map<string, string>();
  readonly #pending = new Map<number, Lookup>();
  readonly #authority: string;
  #request = 0xffff_ffff;
  readonly queue = new SigningQueue();
  skipped?: (seq: bigint) => void;

  /** The number of events and saves that wait for signing coordinates. */
  held = 0;

  constructor(
    readonly socket: WebSocket,
    readonly binding: Session,
    readonly key: SessionKey,
    keys: readonly Bytes[],
    readonly deployment?: string,
    authority?: string,
  ) {
    this.#authority = authority ?? authorities.get(socket) ??
      new URL(socket.url).host;
    for (const publicKey of [key.publicKey, ...keys]) {
      this.spaces.set(didFromPublicKey(publicKey), publicKey.slice());
    }
  }

  /** Consumes only private lookups. Public replies continue to the requester. */
  receive(bytes: Bytes) {
    if (bytes[5] === 23) {
      const reply = decodeDescription(bytes);
      if (reply.kind !== "described") return;
      const space = this.descriptions.get(reply.requestId);
      this.descriptions.delete(reply.requestId);
      if (space && reply.spaceKey) this.learn(space, reply.spaceKey);
    } else if (bytes[5] === 21) {
      const reply = decodeResolution(bytes);
      if (reply.kind !== "resolved") return;
      const pending = this.#pending.get(reply.requestId);
      const space = pending?.space ?? this.resolutions.get(reply.requestId);
      this.resolutions.delete(reply.requestId);
      if (!space) return;
      if (reply.result.kind === "found" && reply.result.space !== space) {
        throw new Error("Wrong resolved space");
      }
      if (reply.spaceKey) {
        this.learn(space, reply.spaceKey);
        if (reply.reservedPlan) this.#plans.set(space, reply.reservedPlan);
      }
      if (!pending) return;
      const { result } = reply;
      if (!reply.spaceKey && result.kind !== "unavailable") {
        throw new Error("Space signing coordinates unavailable");
      }
      this.#pending.delete(reply.requestId);
      this.skipped?.(reply.seq);
      if (!reply.spaceKey && result.kind === "unavailable") {
        pending.ready.reject(new SpaceClosed(result.retryAfterMs));
      } else pending.ready.resolve();
      return true;
    } else if (bytes[5] === 6) {
      const reply = decodeServerMessage(bytes);
      if (reply.kind === "refusal" && !reply.subId) {
        this.descriptions.delete(reply.requestId);
        this.resolutions.delete(reply.requestId);
        if (this.#pending.has(reply.requestId)) {
          throw new Error("Space lookup refused");
        }
      }
    }
  }

  learn(space: string, key: Bytes) {
    this.spaces.set(
      didFromDigest(Uint8Array.fromHex(space)),
      checkedSpaceKey(space, key),
    );
  }

  /** Coalesces the first writes to a digest-only destination. An invitee
   * can resolve the opaque reserved instance before joining the space. */
  prepare(request: Invocation) {
    const { space } = request;
    const did = didFromDigest(Uint8Array.fromHex(space));
    const reserved = request.kind === "event" && !request.planHash;
    for (const lookup of this.#pending.values()) {
      if (lookup.space === space) return lookup.ready.promise;
    }
    if (this.spaces.has(did) && (!reserved || this.#plans.has(space))) return;
    if (reserved && request.handler === spaceVerbs.redeem && this.deployment) {
      return this.invitation(space, request.instance).then(
        ({ spaceKey, reservedPlan }) => {
          this.learn(space, spaceKey);
          this.#plans.set(space, reservedPlan);
        },
      );
    }
    return this.lookup(space, reserved ? request.instance : undefined);
  }

  lookup(space: string, instance?: string) {
    const did = didFromDigest(Uint8Array.fromHex(space));
    while (
      this.resolutions.has(this.#request) ||
      this.descriptions.has(this.#request)
    ) this.#request--;
    const requestId = this.#request--;
    const ready = Promise.withResolvers<void>();
    const entity = instance ? "cfrow1:" + instance : "~space";
    this.#pending.set(requestId, { space, ready });
    this.socket.send(encodeResolution({
      kind: "resolve",
      requestId,
      coordinates: true,
      address: "cf://" + this.#authority + "/" + did + "/" +
        entity,
    }));
    return ready.promise;
  }

  /** Before membership, the directory supplies public invitation coordinates
   * to the device itself. Redemption stays on the represented session. */
  async invitation(space: string, instance: string) {
    if (!this.deployment) throw new Error("Missing device deployment");
    if (this.socket.readyState !== WebSocket.OPEN) {
      throw new Error("Signing session closed");
    }
    const direct = new WebSocket(this.socket.url, "cf-row-v1");
    const closed = Promise.withResolvers<never>();
    const cancel = () => {
      closed.reject(new Error("Session closed"));
      direct.close();
    };
    this.socket.addEventListener("close", cancel, { once: true });
    try {
      await Promise.race([
        authenticateSocket(direct, {
          identity: this.deployment,
          key: this.key,
          authority: this.#authority,
        }),
        closed.promise,
      ]);
      const signer = signers.get(direct);
      if (!signer) throw new Error("Missing signed device session");
      if (this.socket.readyState !== WebSocket.OPEN) {
        throw new Error("Signing session closed");
      }
      await Promise.race([signer.lookup(space, instance), closed.promise]);
      const spaceKey = signer.spaces.get(
        didFromDigest(Uint8Array.fromHex(space)),
      );
      const reservedPlan = signer.#plans.get(space);
      if (!spaceKey || !reservedPlan) {
        throw new Error("Missing invitation coordinates");
      }
      return { spaceKey, reservedPlan };
    } finally {
      this.socket.removeEventListener("close", cancel);
      if (
        direct.readyState !== WebSocket.CLOSED &&
        direct.readyState !== WebSocket.CLOSING
      ) direct.close();
    }
  }

  /** Signs a request in the session's order and passes its bytes to `send`. */
  sign<T>(
    request: Invocation,
    send: (bytes: Bytes) => T,
    reviewed: boolean | "terminal" = false,
    createdAtMs?: bigint,
  ) {
    const space = this.spaces.get(
      didFromDigest(Uint8Array.fromHex(request.space)),
    );
    if (!space) throw new Error("Space signing coordinates unavailable");
    if (request.kind === "save") {
      return this.queue.next(
        (sequence) =>
          signSave(
            request,
            space,
            this.binding,
            this.key,
            sequence,
            request.createdAtMs ?? createdAtMs,
          ),
        send,
      );
    }
    // A server without the feature computes another signature.
    const states = welcomes.get(this.socket)?.offers?.includes(eventProvenance);
    const event = {
      ...request,
      planHash: request.planHash ?? this.#plans.get(request.space),
      statement: states ? request.statement : undefined,
    };
    return this.queue.next(
      (sequence) =>
        signInvocation(
          event,
          space,
          this.binding,
          this.key,
          sequence,
          0,
          reviewed,
        ),
      send,
    );
  }

  /** Releases every write sharing the expired lookup. A late resolution
   * still advances the direct consumer's sequence as an unmatched reply. */
  cancelLookup(pending: Promise<void>, reason: Error) {
    for (const [id, lookup] of this.#pending) {
      if (lookup.ready.promise !== pending) continue;
      this.#pending.delete(id);
      lookup.ready.reject(reason);
      return;
    }
  }

  end(error: Error) {
    for (const lookup of this.#pending.values()) lookup.ready.reject(error);
    this.#pending.clear();
  }
}

const signers = new WeakMap<WebSocket, SocketSigner>();
const bindings = new WeakMap<WebSocket, Session>();
const authorities = new WeakMap<WebSocket, string>();

/** Returns the deployment authority associated with a socket, if pinned. */
export function socketAuthority(socket: WebSocket) {
  return authorities.get(socket);
}

/**
 * Whether an event or a save that a transport of `socket` has accepted waits for
 * signing coordinates, or a message for its signature. The server does not have
 * it yet.
 */
export function holdsWrites(socket: WebSocket): boolean {
  return !!signers.get(socket)?.held || !!signingQueue(socket)?.pending;
}

/** Sends `bytes` on an open socket after the messages it is still signing. */
export function sendInOrder(socket: WebSocket, bytes: Bytes) {
  const send = () => {
    if (socket.readyState === WebSocket.OPEN) socket.send(bytes);
  };
  const queue = signingQueue(socket);
  if (queue) queue.run(send);
  else send();
}

/** Installs a verified welcome for a principal or a linked device. */
export function bindSigningSocket(
  socket: WebSocket,
  welcome: Welcome,
  binding: Session,
  key: SessionKey,
  keys: readonly Bytes[] = [],
  deployment?: string,
  authority?: string,
) {
  if (authority) authorities.set(socket, authority);
  const signer = new SocketSigner(
    socket,
    binding,
    key,
    keys,
    deployment,
    authority,
  );
  signers.set(socket, signer);
  bindSigningQueue(socket, signer.queue);
  bindings.set(socket, binding);
  welcomes.set(socket, welcome);
  const receive = (event: MessageEvent) => {
    try {
      if (signer.receive(new Uint8Array(event.data))) {
        event.stopImmediatePropagation();
      }
    } catch (error) {
      event.stopImmediatePropagation();
      signer.end(
        error instanceof Error ? error : new Error("Invalid space key"),
      );
      socket.close();
    }
  };
  socket.addEventListener("message", receive);
  socket.addEventListener("close", () => {
    signer.end(new Error("Signing session closed"));
    signers.delete(socket);
    bindings.delete(socket);
    welcomes.delete(socket);
    socket.removeEventListener("message", receive);
  }, { once: true });
}

/** Requests public signing coordinates for the reserved instance in a device invitation. */
export function deviceInvitation(
  socket: WebSocket,
  space: string,
  instance: string,
) {
  const signer = signers.get(socket);
  if (signer?.deployment) return signer.invitation(space, instance);
}

/** Installs a bootstrap key after the socket has supplied the access token. */
export function bindBootstrapKey(
  socket: WebSocket,
  metadata: { spaceId: string; spaceKey?: string },
) {
  if (metadata.spaceKey !== undefined) {
    const signer = signers.get(socket);
    if (!signer) throw new Error("Missing signing session");
    signer.learn(metadata.spaceId, Uint8Array.fromHex(metadata.spaceKey));
  }
}

/** Accounts for private resolutions in a direct socket consumer's transcript. */
export function onSigningLookup(
  socket: WebSocket,
  consumed: (seq: bigint) => void,
) {
  const signer = signers.get(socket);
  if (!signer) throw new Error("Missing signing session");
  signer.skipped = consumed;
}

/** Signs a direct socket invocation on the same sequence as the host. */
export async function signSocketInvocation(
  socket: WebSocket,
  request: Invocation,
  reviewed: boolean | "terminal" = false,
  signal?: AbortSignal,
) {
  signal?.throwIfAborted();
  const signer = signers.get(socket);
  if (!signer) throw new Error("Missing signing session");
  const pending = signer.prepare(request);
  if (pending) {
    const cancel = () => signer.cancelLookup(pending, signal!.reason);
    signal?.addEventListener("abort", cancel);
    try {
      await pending;
    } finally {
      signal?.removeEventListener("abort", cancel);
    }
    signal?.throwIfAborted();
  }
  return await signer.sign(request, (bytes) => bytes, reviewed);
}

/** Checks a restored event while leaving the reply on the host's sequence.
 * A tab queries its saved events one at a time before replay. */
export async function querySocketOutcome(
  socket: WebSocket,
  event: EventMessage,
) {
  if (event.branch !== undefined) {
    throw new Error("Cannot query a branch event on main");
  }
  const query = await outcomeQuery(0xffff_ffff, event);
  const reply = Promise.withResolvers<
    SettledState | { kind: "rejected"; reason: { class: "not-found" } }
  >();
  const stop = new AbortController();
  try {
    if (socket.readyState !== WebSocket.OPEN) throw new Error("Session closed");
    socket.addEventListener(
      "close",
      () => reply.reject(new Error("Session closed")),
      { signal: stop.signal },
    );
    socket.addEventListener("message", ({ data }) => {
      if (!(data instanceof ArrayBuffer)) return;
      const bytes = new Uint8Array(data);
      if (bytes[5] !== SETTLED && bytes[5] !== 6) return;
      try {
        const message = decodeRowDelivery(bytes);
        if (
          message.kind === "refusal" && !message.subId &&
          message.requestId === query.requestId
        ) {
          if (message.reason === "refused" && message.code === "not-found") {
            return reply.resolve({
              kind: "rejected",
              reason: { class: "not-found" },
            });
          }
          if (message.reason === "refused" && message.code === "unknown") {
            return reply.resolve({ kind: "unknown" });
          }
          throw new Error("Outcome query refused");
        }
        if (
          message.kind !== "settled" || message.requestId !== query.requestId
        ) return;
        const { state } = message;
        if (state.kind !== "found") return reply.resolve(state);
        if (state.outcome.clientEventId !== query.clientEventId) {
          throw new Error("Mismatched outcome identifier");
        }
        reply.resolve({
          kind: "found",
          outcome: { ...state.outcome, clientEventId: event.clientEventId },
        });
      } catch (error) {
        reply.reject(error);
      }
    }, { signal: stop.signal });
    socket.send(encodeOutcomeQuery(query));
    return await reply.promise;
  } finally {
    stop.abort();
  }
}

/** Returns the signing context for this socket until the lease ends. */
export function interactionSession(socket: WebSocket) {
  return bindings.get(socket);
}

const welcomes = new WeakMap<WebSocket, Welcome>();

/** Returns the checked server grant for a linked device socket. */
export function socketWelcome(socket: WebSocket) {
  return welcomes.get(socket);
}

/** Publication to follow for a named root. The server binds its inputs. */
export type RootSource = { space: string; publisher: string };
export type DefaultRoots = { home: RootSource; profile: RootSource };

/** Resolves the signed endpoint and system lineages for one deployment. */
export async function directoryEndpoint(
  origin: URL,
  identity?: string,
  initial?: SignedDescription,
) {
  const { description, received, date } = await deploymentDescription(
    origin,
    identity,
    fetch,
    initial,
  );
  if (typeof description.socket !== "string") {
    throw new Error("Missing deployment socket");
  }
  const socket = new URL(description.socket, origin);
  const allowedProtocols = origin.protocol === "https:"
    ? ["https:", "wss:"]
    : ["http:", "https:", "ws:", "wss:"];
  const sameOrSubdomain = socket.hostname === origin.hostname ||
    (origin.hostname.length > 0 && !origin.hostname.startsWith("[") &&
      socket.hostname.endsWith("." + origin.hostname));
  if (
    !allowedProtocols.includes(socket.protocol) ||
    (!identity && !sameOrSubdomain) ||
    socket.username || socket.password ||
    socket.search || socket.hash
  ) {
    throw new Error("Unexpected deployment socket");
  }
  if (socket.protocol === "https:") socket.protocol = "wss:";
  else if (socket.protocol === "http:") socket.protocol = "ws:";
  const listing = description.system_patterns;
  const roots = listing?.default_roots;
  const root = (declaration: typeof roots, fallback: unknown) => {
    const { source, inputs, lineage } = declaration ?? {};
    if (
      roots !== undefined && (
        typeof source?.space !== "string" || !parseDid(source.space) ||
        source.publisher !== description.identity ||
        !inputs || typeof inputs !== "object" || Array.isArray(inputs)
      )
    ) throw new Error("Invalid default root");
    const id: unknown = roots === undefined ? fallback : lineage;
    if (id === undefined && roots === undefined) return;
    if (typeof id !== "string" || !/^[0-9a-f]{64}$/.test(id)) {
      throw new Error("Invalid root lineage");
    }
    return id;
  };
  const homeRoot = root(roots?.home, listing?.home_root);
  const profileRoot = root(roots?.profile, listing?.profile_root);
  const defaultRoots: DefaultRoots | undefined = roots === undefined
    ? undefined
    : {
      home: roots.home.source,
      profile: roots.profile.source,
    };
  return {
    socket,
    identity: description.identity as string,
    homeRoot,
    profileRoot,
    defaultRoots,
    received,
    date,
  };
}

/** Opens a standalone directory socket after checking the pinned deployment. */
export async function directorySocket(base: string, identity: string) {
  const origin = new URL(base);
  const { socket, homeRoot, profileRoot, defaultRoots } =
    await directoryEndpoint(
      origin,
      identity,
    );
  const ws = new WebSocket(socket, "cf-row-v1");
  authorities.set(ws, origin.host);
  return { socket: ws, homeRoot, profileRoot, defaultRoots };
}

/** Opens the session endpoint from a verified deployment description. */
export async function sessionSocket(base: string, identity: string) {
  return (await directorySocket(base, identity)).socket;
}

/** Authenticates a socket before exposing any row deliveries. Control messages
 * stay on this listener through renewal and termination. */
export function authenticateSocket(
  socket: WebSocket,
  options: SessionOptions,
): Promise<Welcome> {
  const { identity, key } = options;
  const understands: readonly Feature[] = options.understands ??
    ["base", "presence"];
  const authority = options.authority ?? authorities.get(socket) ??
    new URL(socket.url).host;
  const ready = Promise.withResolvers<Welcome>();
  let nonce: Bytes | undefined;
  let anchor: Bytes | undefined;
  let serverTime = 0n;
  let started = 0;
  let active = false;
  let renewing = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function fail(error: unknown) {
    clearTimeout(timer);
    socket.close();
    ready.reject(error);
  }

  /** Sends the control message that `signature` completes. */
  function sendSigned(
    signature: Bytes | Promise<Bytes>,
    message: (signature: Bytes) => Parameters<typeof encodeControl>[0],
  ) {
    const send = (made: Bytes) => {
      if (socket.readyState === WebSocket.OPEN) {
        socket.send(encodeControl(message(made)));
      }
    };
    if (signature instanceof Promise) signature.then(send).catch(fail);
    else send(signature);
  }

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
      sendSigned(
        proveRenewal(key, renewalNonce),
        (signature) => ({ kind: "renew", signature }),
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
        const clientNonce = nonce;
        const signingKey = key.publicKey;
        anchor = sessionAnchor(identity, message.nonce, nonce, signingKey);
        const links = (options.chain ?? []).map(detachDelegation);
        sendSigned(proveOpen(key, message, authority), (signature) => ({
          kind: "open",
          clientNonce,
          signingKey,
          signature,
          ...interactionFeatures(
            understands,
            options.requires,
            options.core,
          ),
          scope: options.scope,
          chain: links.map((link) => link.statement),
          ...(links.length > 0 &&
            { keys: openKeys(links.map((link) => link.issuerKey)) }),
          client: options.client,
          ...(options.core
            ? { clientKind: "engine" as const, core: options.core }
            : { clientKind: "row" as const }),
        }));
        return;
      }
      if (nonce && anchor && !active && message.kind === "welcome") {
        if (
          message.principal !== key.did ||
          !verifyWelcome(
            identity,
            nonce,
            message.principal,
            welcomeServerKey(socket, message),
            message.serverSignature,
          )
        ) {
          throw new Error("Invalid deployment signature");
        }
        rememberServerKey(socket, message);
        const binding = checkedWelcome(bytes, 0, anchor, message.offers);
        schedule(message.expires, message.renewalNonce);
        bindSigningSocket(
          socket,
          message,
          binding,
          key,
          options.spaceKeys,
          undefined,
          authority,
        );
        active = true;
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
      fail(error);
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
  /** A position reset reopens subscriptions on the same authenticated socket. */
  connected(connected: boolean, reason?: "positionReset"): void;

  receive(bytes: Bytes): void;
  fail(error: Error): void;

  /**
   * Reports a write that was not sent, because its space cannot be opened now.
   * The host sends it again after `retryAfterMs`, as after a `busy` answer.
   */
  busy?(request: Invocation, retryAfterMs: number): void;
}

/** A reconnectable, binary, ordered connection owned by one host. */
export interface RowTransport {
  /** The transport needs the server's row ID to address a press on an item. */
  readonly requiresStoredOwner?: boolean;

  /** Authenticated limits for this connection. */
  readonly welcome?: Welcome;

  /** Maps a host sequence back to the signed session delivery. */
  deliverySequence?(seq: bigint): bigint;

  /** Registers the listener and reports the initial connection state inline. */
  listen(listener: RowTransportListener): () => void;

  /**
   * Sends one message if connected and returns whether it was accepted. For
   * an event, `independentOf` names the earlier ones that it can run before,
   * and `unanswered` says that the core can still replace the message. A
   * transport that keeps the events itself needs both to order them.
   */
  send(
    bytes: Bytes,
    createdAtMs?: bigint,
    independentOf?: readonly string[],
    unanswered?: boolean,
  ): boolean;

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
  readonly #writes = new Map<string, Write[]>();
  #offset = 0n;
  #view?: EngineView;
  #delivered = 0n;
  #last = 0n;
  #sessionKey?: string;
  #deployment?: string;
  #retry?: ReturnType<typeof setTimeout>;
  #attempt = 0;

  /** @inheritDoc */
  get requiresStoredOwner() {
    return true;
  }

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
        authority: options.authority ?? new URL(base).host,
        onEnd: (message) => {
          terminal = message;
          options.onEnd?.(message);
          if (
            message.reason === "unavailable" || message.reason === "restart" ||
            message.reason === "expired" || invitesBack(message)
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
        terminal?.reason !== "unavailable" &&
        !(terminal && invitesBack(terminal)) && !this.#closed &&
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
  connect(socket: WebSocket, view?: EngineView): void {
    if (this.#closed) throw new Error("Row transport is closed");
    if (this.#socket === socket) return;
    this.#dropSocket();
    this.#socket = socket;
    this.#view = view;
    this.#delivered = 0n;
    this.#offset = 0n;
    const signer = signers.get(socket);
    if (signer && !view) signer.skipped = () => this.#offset++;
    this.#last = 0n;
    this.#requests.clear();
    socket.binaryType = "arraybuffer";
    const open = () => this.#setConnected(true);
    const close = () => this.#dropSocket();
    const deliver = (bytes: Bytes) => {
      try {
        this.#receive(bytes);
      } catch (error) {
        this.#listener?.fail(
          new Error("Invalid row delivery", { cause: error }),
        );
        this.#dropSocket();
      }
    };
    const receive = (event: MessageEvent) => {
      if (event.data instanceof ArrayBuffer) {
        deliver(new Uint8Array(event.data));
      } else {
        this.#listener?.fail(new TypeError("Expected binary WebSocket data"));
      }
    };
    socket.addEventListener("open", open);
    socket.addEventListener("close", close);
    if (view) view.listen(deliver);
    else socket.addEventListener("message", receive);
    this.#removeSocketListeners = () => {
      socket.removeEventListener("open", open);
      socket.removeEventListener("close", close);
      if (view) return;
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
        if (this.#view?.adopt(request)) return true;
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
        this.#view?.forget(request.subId);
        this.#subscriptions.delete(request.subId);
        this.#lastRequest.delete(request.subId);
        this.#positions.delete(request.subId);
        this.#requests.delete(request.subId);
        this.#reset.delete(request.subId);
      }
    }
    if (bytes[5] === 20) {
      const request = decodeResolution(bytes);
      if (request.kind === "resolve") {
        const { space } = parseAddressStrict(request.address);
        if (space) {
          signers.get(socket)?.resolutions.set(
            request.requestId,
            parseDid(space)!.toHex(),
          );
        }
      }
    }
    if (bytes[5] === 22) {
      const request = decodeDescription(bytes);
      if (request.kind === "describe") {
        signers.get(socket)?.descriptions.set(request.requestId, request.space);
      }
    }
    if (bytes[5] === 3 || bytes[5] === 8) {
      const invocation = decodeClientMessage(bytes);
      if (invocation.kind === "save") {
        this.#view?.trackSave(invocation.requestId);
      }
      if (
        invocation.kind === "event" ||
        invocation.kind === "save" && !invocation.check
      ) {
        const signer = signers.get(socket);
        if (!signer) throw new Error("Missing signing session");
        if (invocation.kind === "event") {
          this.#view?.track(invocation.clientEventId);
        }
        const { space } = invocation;
        const queued = this.#writes.get(space);
        if (queued) {
          queued.push({ invocation, createdAtMs });
          signer.held++;
          return true;
        }
        const pending = signer.prepare(invocation);
        if (pending) {
          const writes = [{ invocation, createdAtMs }];
          this.#writes.set(space, writes);
          signer.held++;
          this.#drain(signer, writes, pending).catch((error) => {
            if (socket === this.#socket) this.#listener?.fail(error);
          });
          return true;
        }
        const sent = signer.sign(
          invocation,
          (signed) => this.#sendSigned(socket, signed),
          false,
          createdAtMs,
        );
        if (sent instanceof Promise) {
          sent.catch((error) => {
            if (socket === this.#socket) this.#listener?.fail(error);
          });
        }
        return true;
      }
    }
    sendInOrder(socket, bytes);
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

  /** A description can fill the cache during a private lookup. Keep the
   * space queued until every earlier write has reached this socket. */
  async #drain(signer: SocketSigner, writes: Write[], first: Promise<void>) {
    const { socket } = signer;
    const { space } = writes[0].invocation;
    const view = this.#view;
    let sent = 0;
    try {
      for (const [index, { invocation, createdAtMs }] of writes.entries()) {
        const ready = index === 0 ? first : signer.prepare(invocation);
        if (ready) await ready;
        // A closed view can leave its connection open for the session.
        if (socket.readyState !== WebSocket.OPEN) return;
        const signed = signer.sign(
          invocation,
          (bytes) => this.#sendSigned(socket, bytes),
          false,
          createdAtMs,
        );
        if (signed instanceof Promise) await signed;
        sent = index + 1;
      }
    } catch (error) {
      if (!(error instanceof SpaceClosed)) throw error;
      if (this.#closed && socket.readyState === WebSocket.OPEN) {
        // The view is gone, and its journal sends the events again.
        for (const { invocation } of writes.slice(sent)) {
          if (invocation.kind !== "event") continue;
          const { clientEventId } = invocation;
          const { retryAfterMs } = error;
          view?.settleDetached({ kind: "busy", clientEventId, retryAfterMs });
        }
        return;
      }
      const listener = this.#listener;
      if (!listener?.busy) throw error;
      if (socket !== this.#socket) return;
      // The host can send a write again while it handles the report.
      this.#writes.delete(space);
      for (const { invocation } of writes.slice(sent)) {
        listener.busy(invocation, error.retryAfterMs);
      }
    } finally {
      if (this.#writes.get(space) === writes) this.#writes.delete(space);
      signer.held -= writes.length;
    }
  }

  /**
   * Sends a signed message where its socket is still open. The host retains
   * the event, and sends it again on the next connection.
   */
  #sendSigned(socket: WebSocket, bytes: Bytes) {
    if (socket.readyState === WebSocket.OPEN) socket.send(bytes);
  }

  #receive(bytes: Bytes) {
    if (bytes[5] === 38) return this.#listener?.receive(bytes);
    // Directory replies are visible to their caller but outside the host's
    // row transcript. Private lookups have already stopped propagation.
    if (bytes[5] === 21 || bytes[5] === 23) {
      this.#offset++;
      return;
    }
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
      this.#delivered = 0n;
      this.#setConnected(false);
      this.#setConnected(true, "positionReset");
      return;
    }
    // Baseline modes are keyed by buffer identity. Copy before marking a
    // replacement so the worker sees the mode on the renumbered delivery.
    if (this.#view) {
      this.#offset = m.seq - ++this.#delivered;
      if (this.#offset) bytes = bytes.slice();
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
    // The wire is contiguous across all views. Each worker sees its own
    // contiguous subsequence. Keep the original number for signed controls.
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
    this.#writes.clear();
    this.#socket = undefined;
    this.#opening?.close();
    this.#opening = undefined;
    this.#removeSocketListeners?.();
    this.#removeSocketListeners = undefined;
    if (this.#view) this.#view.close();
    else if (socket) closeInOrder(socket);
    this.#view = undefined;
    this.#setConnected(false);
  }

  #setConnected(connected: boolean, reason?: "positionReset"): void {
    if (this.#connected === connected) return;
    this.#connected = connected;
    this.#listener?.connected(connected, reason);
  }
}
