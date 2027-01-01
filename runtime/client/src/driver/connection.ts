/** Routes the ordered WebSocket stream to independently authenticated leases. */

import {
  rememberServerKey,
  welcomeServerKey,
} from "../host/session-sockets.ts";
import type { EngineSession } from "./engine.ts";
import {
  deviceInvitation,
  interactionSession,
  socketAuthority,
} from "../host/transport.ts";
import { decodePresence, type PresenceMessage } from "../protocol/presence.ts";
import {
  type Delegation,
  encodeDetachedDelegation,
  encodeScope,
  holdsOn,
  keyThumbprint,
  proveOpen,
  proveRenewal,
  type Scope,
  type SigningKey,
  verifyChain,
  verifyReadsFor,
  verifyWelcome,
} from "../identity/mod.ts";
import {
  type Bytes,
  type Challenge,
  decodeControl,
  decodeDescription,
  decodeResolution,
  decodeServerMessage,
  decodeSettled,
  decodeSpaceMessage,
  type Described,
  encodeControl,
  invitesBack,
  type KnownServerMessage,
  openKeys,
  type ResolvedMessage,
  SETTLED,
  type Settled,
  type SpaceReply,
  type Welcome,
} from "../protocol/mod.ts";
import {
  checkedWelcome,
  decodeFailure,
  type Failure,
  interactionFeatures,
  type Session,
  sessionAnchor,
} from "../trusted/interaction.ts";

/** A lost transport leaves in-flight invocations eligible for receipt lookup. */
export class RowDisconnected extends Error {}

/** The server cannot open a session now, and may say how long to wait. */
export class ServerUnavailable extends Error {
  /** Constructs an instance with the wait in milliseconds, where one is given. */
  constructor(readonly retryAfterMs?: number) {
    super("Server unavailable");
  }
}

/** Proofs for a single principal, checked against the challenge clock. */
export interface SessionOptions {
  /** Ordered acting and representation delegations ending at the signer. */
  readonly chain?: readonly Delegation[];

  /** Optional narrowing of the acting authority. */
  readonly scope?: Scope;

  /** Separate read grant to the acting principal. */
  readonly readsFor?: Delegation;

  /** The channel can release its own session on a shared socket. */
  readonly releaseSession?: boolean;

  /** Deployment authority bound to the handshake and resolutions (defaults to socket host). */
  readonly authority?: string;
}

/** Deliveries recorded in one authenticated session transcript. */
export type Delivery =
  | KnownServerMessage
  | (Failure & { readonly kind: "interaction-failure" })
  | Settled
  | ResolvedMessage
  | Described
  | SpaceReply;

/** Dispatches extension envelopes that have their own codecs. */
function decodeDelivery(bytes: Bytes) {
  switch (bytes[5]) {
    case SETTLED:
      return decodeSettled(bytes);
    case 21:
      return decodeResolution(bytes);
    case 23:
      return decodeDescription(bytes);
    case 27:
    case 29:
      return decodeSpaceMessage(bytes);
    case 43:
      return { kind: "interaction-failure" as const, ...decodeFailure(bytes) };
    default:
      return decodeServerMessage(bytes);
  }
}

/** A challenge has one outstanding proof until the server assigns a number. */
class Opening {
  readonly ready = Promise.withResolvers<Welcome>();
  readonly nonce = crypto.getRandomValues(new Uint8Array(16));
  principal?: string;
  bound?: bigint;
  clock = 0;
  anchor?: Bytes;
  interaction?: Session;
  /** Identifiers of the keys this `open` presents to the server. */
  presents: string[] = [];

  /** Constructs an instance for the initial or a further handshake. */
  constructor(
    readonly key: SigningKey,
    readonly options: SessionOptions,
    readonly further: boolean,
  ) {}

  /**
   * Verifies local grants before presenting them on the pinned socket.
   * `presented` holds the identifiers of the keys the server already has for
   * this connection: the `open` names those and sends the others.
   */
  prove(challenge: Challenge, authority: string, presented: Set<string>) {
    const { chain = [], scope, readsFor } = this.options;
    const { nonce, identity, time } = challenge;
    this.clock = performance.now() - Number(time);
    const actor = verifyChain(chain, this.key.did, scope, time, () => false);
    this.principal = actor.principal;
    this.bound = readsFor
      ? verifyReadsFor(actor, readsFor, time, () => false).expires
      : actor.expires;
    const proof = proveOpen(this.key, challenge, authority);
    const publicKey = this.key.publicKey;
    this.anchor = sessionAnchor(identity, nonce, this.nonce, publicKey);
    const issued = (readsFor ? [...chain, readsFor] : chain).filter((link) =>
      link.issuer !== this.key.did && !presented.has(link.issuer)
    );
    this.presents = [this.key.did, ...issued.map((link) => link.issuer)];
    const keys = openKeys(issued.map((link) => link.issuerKey));
    return encodeControl({
      kind: "open",
      clientKind: "row",
      clientNonce: this.nonce,
      signingKey: presented.has(this.key.did)
        ? keyThumbprint(publicKey)
        : publicKey,
      signature: proof,
      ...interactionFeatures(
        this.options.releaseSession
          ? ["base", "presence", "release-session"]
          : ["base", "presence"],
      ),
      chain: chain.map(encodeDetachedDelegation),
      ...(keys.length > 0 && { keys }),
      scope: scope && encodeScope(scope),
      readsFor: readsFor && encodeDetachedDelegation(readsFor),
    });
  }
}

/** One transcript's callbacks and renewal deadline. */
interface Lease {
  /** Authentication state for driver-owned sessions. */
  proof?: Opening;

  /** Pending expiry or half-life deadline. */
  timer?: ReturnType<typeof setTimeout>;

  /** Expiry advertised by the most recent welcome or renewal. */
  expires?: bigint;

  /** Whether a signed renewal is outstanding. */
  renewing?: boolean;

  /** Accepts the next sequenced reply. */
  receive?: (message: Delivery) => void;
  presence?: (message: PresenceMessage) => void;

  /** Rejects pending readers on this session. */
  end?: (error: Error) => void;
}

/** Owns the socket and serializes handshakes without pausing deliveries. */
export class Connection {
  readonly #socket: WebSocket;
  readonly #engine?: EngineSession;
  readonly #identity?: string;
  readonly #authority?: string;
  readonly #leases = new Map<number, Lease>();
  readonly #closed = Promise.withResolvers<void>();
  #opening?: Opening;
  #maxSessions?: number;
  #failure?: Error;
  /** Identifiers of the keys the server holds for this connection. */
  readonly #presented = new Set<string>();

  /** Constructs an instance on a new or externally authenticated socket. */
  constructor(
    socket: WebSocket,
    identity?: string,
    engine?: EngineSession,
    authority?: string,
  ) {
    this.#engine = engine;
    this.#socket = socket;
    this.#identity = identity;
    this.#authority = authority;
    if (!identity) this.#leases.set(0, {});
    socket.binaryType = "arraybuffer";
    socket.onclose = () => {
      this.#fail(new RowDisconnected("Row session closed"));
      this.#closed.resolve();
    };
    socket.onmessage = ({ data }) => {
      try {
        if (!(data instanceof ArrayBuffer)) {
          throw new TypeError("Expected binary reply");
        }
        const bytes = new Uint8Array(data);
        if (bytes[5] >= 13 && bytes[5] <= 19) {
          this.#control(bytes);
          return;
        }
        if (bytes[5] === 38) {
          try {
            const delta = decodePresence(bytes);
            if (delta.kind === "presence") {
              engine?.presence(bytes);
              this.#leases.get(delta.session ?? 0)?.presence?.(delta);
            }
          } catch { /* A transient room cannot interrupt event delivery. */ }
          return;
        }
        const delivery = decodeDelivery(bytes);
        if (!("seq" in delivery)) return;
        const message = engine ? engine.receive(delivery, bytes) : delivery;
        if (!message) return;
        const session = message.session ?? 0;
        const lease = this.#leases.get(session);
        // A delivery already in flight can arrive after local expiry.
        if (!lease) {
          if (!this.#leases.size && !this.#opening?.further) {
            throw new Error("Missing authenticated welcome");
          }
          return;
        }
        if (!lease.receive) throw new Error("Missing session transcript");
        try {
          lease.receive(message);
        } catch (cause) {
          this.#end(session, new Error("Invalid row delivery", { cause }));
        }
      } catch (cause) {
        this.#fail(new Error("Invalid row delivery", { cause }));
        socket.close();
      }
    };
  }

  /** Shared routing for a device that also renders views. */
  get engine() {
    return this.#engine;
  }

  /** Returns the authenticated session binding for signed requests. */
  interaction(session: number) {
    return this.#leases.get(session)?.proof?.interaction ??
      (!this.#identity && session === 0
        ? interactionSession(this.#socket)
        : undefined);
  }

  /** Resolves the public coordinates known to a linked invitee. */
  invitation(space: string, instance: string) {
    if (!this.#identity) return deviceInvitation(this.#socket, space, instance);
  }

  /** Deployment authority bound to every challenge signature and resolution
   * (may differ from the WebSocket host for signed cross-origin endpoints). */
  get authority() {
    return this.#authority ?? socketAuthority(this.#socket) ??
      new URL(this.#socket.url).host;
  }

  /** Deployments without a session limit support only the first handshake. */
  get maxSessions() {
    return this.#maxSessions ?? 1;
  }

  /** Starts one handshake. The server assigns its number in the welcome. */
  async open(key: SigningKey, options: SessionOptions = {}) {
    if (this.#failure) throw this.#failure;
    if (!this.#identity) throw new Error("A pinned deployment is required");
    if (this.#opening) throw new Error("Session opening in progress");
    if (this.#leases.size >= this.maxSessions) {
      throw new Error("Session limit reached");
    }
    // The server waits for an `open` once it is asked for a session, so a
    // delegation it would refuse (IDENT-30) is found before asking.
    const { chain = [], readsFor } = options;
    const server = this.#identity;
    if (
      !(readsFor ? [...chain, readsFor] : chain).every((link) =>
        holdsOn(link, server)
      )
    ) throw new Error("The delegation is not for this server");
    const opening = new Opening(key, options, this.#leases.size > 0);
    if (opening.further) this.#socket.send(encodeControl({ kind: "further" }));
    this.#opening = opening;
    return await opening.ready.promise;
  }

  /** Attaches a transcript after authentication. */
  bind(
    session: number,
    receive: (message: Delivery) => void,
    end: (error: Error) => void,
    presence?: (message: PresenceMessage) => void,
  ) {
    const lease = this.#leases.get(session);
    if (!lease) {
      throw this.#failure ?? new RowDisconnected("Row session closed");
    }
    lease.receive = receive;
    lease.presence = presence;
    lease.end = end;
  }

  /** Checks the full envelope against this lease's limit. */
  send(bytes: Bytes, welcome?: Welcome) {
    if (this.#socket.readyState !== WebSocket.OPEN) {
      throw new RowDisconnected("Row session closed");
    }
    if (welcome && bytes.length > welcome.limits.message) {
      throw new Error("Request exceeds session limit");
    }
    this.#socket.send(bytes);
  }

  /** Settles when the shared transport has closed. */
  get closed() {
    return this.#closed.promise;
  }

  /** Ends the shared transport and waits for the close event. */
  close() {
    this.#socket.close();
    return this.closed;
  }

  #control(bytes: Bytes) {
    const message = decodeControl(bytes);
    const session = message.session ?? 0;
    const opening = this.#opening;
    if (message.kind === "closing") {
      this.#end(session, new Error(message.reason));
      return;
    }
    if (message.kind === "renewed") {
      const lease = this.#leases.get(session);
      if (!lease) return;
      try {
        if (!lease.renewing) throw new Error("Unexpected renewal");
        this.#schedule(session, lease, message.expires, message.renewalNonce);
      } catch (cause) {
        this.#end(session, new Error("Invalid renewal", { cause }));
      }
      return;
    }
    if (message.kind === "refused" && !opening) {
      this.#end(session, new Error(message.reason));
      return;
    }
    if (!opening || !this.#identity) {
      throw new Error("Unexpected session control");
    }
    if (message.kind === "refused") {
      this.#opening = undefined;
      opening.ready.reject(
        message.reason === "unavailable" || invitesBack(message)
          ? new ServerUnavailable(message.retryAfterMs)
          : new Error([message.reason, ...message.features].join(" ")),
      );
      if (!opening.further || !this.#leases.size) this.#socket.close();
      return;
    }
    if (
      message.kind === "challenge" && !opening.principal &&
      message.identity === this.#identity
    ) {
      try {
        this.#socket.send(
          opening.prove(message, this.authority, this.#presented),
        );
      } catch (cause) {
        this.#opening = undefined;
        opening.ready.reject(cause);
        if (!opening.further) this.#socket.close();
      }
      return;
    }
    if (
      message.kind !== "welcome" || message.principal !== opening.principal ||
      opening.further !== (session !== 0) || this.#leases.has(session) ||
      !verifyWelcome(
        this.#identity,
        opening.nonce,
        message.principal,
        welcomeServerKey(this.#socket, message),
        message.serverSignature,
      )
    ) throw new Error("Invalid authenticated welcome");
    // The socket can be one session of a shared connection, whose later
    // sessions need the key and belong to other parts of the client.
    rememberServerKey(this.#socket, message);
    if (!opening.anchor) throw new Error("Missing session challenge");
    for (const id of opening.presents) this.#presented.add(id);
    opening.interaction = checkedWelcome(
      bytes,
      session,
      opening.anchor,
      message.offers,
    );
    this.#maxSessions = message.maxSessions ?? this.#maxSessions;
    const lease = { proof: opening };
    this.#schedule(session, lease, message.expires, message.renewalNonce);
    this.#leases.set(session, lease);
    this.#opening = undefined;
    opening.ready.resolve(message);
  }

  #schedule(session: number, lease: Lease, expires: bigint, nonce: Bytes) {
    const proof = lease.proof;
    if (
      !proof || !Number.isSafeInteger(Number(expires)) ||
      (proof.bound !== undefined && expires > proof.bound)
    ) throw new Error("Invalid lease");
    const remaining = () => Number(expires) + proof.clock - performance.now();
    if (remaining() <= 0) throw new Error("Invalid session expiry");
    clearTimeout(lease.timer);
    lease.renewing = false;
    const extend = lease.expires === undefined || expires > lease.expires;
    lease.expires = expires;
    const renewAt = extend ? remaining() / 2 : 0;
    const tick = () => {
      const left = remaining();
      if (left <= 0) return this.#end(session, new Error("expired"));
      if (!lease.renewing && left <= renewAt) {
        lease.renewing = true;
        this.#socket.send(encodeControl({
          kind: "renew",
          session,
          signature: proveRenewal(proof.key, nonce),
        }));
      }
      const wait = lease.renewing ? left : left - renewAt;
      lease.timer = setTimeout(tick, Math.min(Math.ceil(wait), 0x7fff_ffff));
    };
    tick();
  }

  #end(session: number, error: Error) {
    const lease = this.#leases.get(session);
    if (!lease) return;
    clearTimeout(lease.timer);
    this.#leases.delete(session);
    lease.end?.(error);
    if (!this.#leases.size && !this.#opening) this.#socket.close();
  }

  #fail(error: Error) {
    this.#failure = error;
    this.#opening?.ready.reject(error);
    this.#opening = undefined;
    for (const id of this.#leases.keys()) this.#end(id, error);
  }
}
