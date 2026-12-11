import { debugStr, hashOf } from "@commonfabric/data-model";
import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { delegationCid } from "@commonfabric/identity";
import type { MemorySpace, Signer } from "@commonfabric/memory/interface";
import type { RedeemReceipt } from "@commonfabric/memory/space-invites";
import {
  encodeMemoryBoundary,
  MEMORY_PROTOCOL,
  type MemoryProtocolFlags,
  type SessionDescriptor,
} from "@commonfabric/memory/v2";
import * as MemoryClient from "@commonfabric/memory/v2/client";
import {
  type ClientBuild,
  type ClientInfo,
  createClientInfo,
} from "@commonfabric/memory/v2/client-info";
import {
  decodeCompressedMemoryMessage,
  encodeCompressedMemoryMessage,
  type EncodedMemoryMessage,
  encodeMemoryCompressionControlMessage,
  isMemoryMessageFrame,
  parseMemoryCompressionControlMessage,
} from "@commonfabric/memory/v2/message-compression";
import {
  MAX_ROUTED_LEASE_SECONDS,
  readRoutedHex,
  ROUTED_CHALLENGE_SECONDS,
  routedBase64,
  routedStatementPayload,
} from "@commonfabric/memory/v2/routed-wire";
import {
  compressRoutedPayload,
  decodeRoutedFrame,
  decodeRoutedFrameAsync,
  encodeRoutedFrame,
  ROUTED_FRAME_BOUNDS,
  ROUTED_HOLDINGS_LIMIT,
  ROUTED_LARGE_FRAME_BOUNDS,
  ROUTED_RAW_LIMIT,
  type RoutedRequestBounds,
} from "@commonfabric/memory/v2/routed-parser";
import {
  isRouterControl,
  ROUTER_CHUNK_BYTES,
  ROUTER_UPLOAD_WINDOW,
  routerRecords,
  routerRoute,
} from "@commonfabric/memory/v2/router-protocol";
import { getLogger } from "@commonfabric/logger";
import { utf8ByteLength } from "@commonfabric/text/utf8";
import { namesInstancesByDefault } from "../builder/instance-naming.ts";
import { AsyncSemaphoreQueue } from "../queue.ts";
import { normalizeSpaceHost, SpaceHostValidationError } from "../space-host.ts";
import { DelegationStore } from "./delegation-store.ts";
import type { MemoryConnectionSizes } from "./diagnostics.ts";
import {
  createMemorySocket,
  type MemorySocket,
  type MemorySocketConnection,
  type MemorySocketFactory,
} from "./memory-socket.ts";

const logger = getLogger("storage.v2.remote", {
  enabled: true,
  level: "error",
});

/**
 * Default JSON value count for routed frames when the server omits
 * `routerFrameSlots`. Values count as the router counts them: one per value,
 * keys free. A negotiated positive integer replaces this bound, and `null`
 * disables slot counting while retaining the other routed frame checks.
 */
export const ROUTED_FRAME_SLOTS = 150_000;

/**
 * How long one credited record waits for the router's credit before its send
 * fails. Credit acknowledges receipt of earlier records, so a router that has
 * stopped acknowledging has stopped reading; the failure carries the
 * write-failure tag, which resets the connection rather than retrying the
 * payload on it.
 */
export const ROUTER_CREDIT_WAIT_MS = 60_000;

/**
 * Bound on the native WebSocket send queue while streaming records without
 * peer credit. Credit, when negotiated, is the signal that lets the queue
 * drain, so this check is live only for a streaming selection that has none.
 */
const ROUTER_NATIVE_QUEUE_BYTES = 4 * 1024 * 1024;

/**
 * The bounds on one request a streamed selection sends when its client gives
 * none: `ROUTED_RAW_LIMIT` on the wire and expanded.
 */
const ROUTED_REQUEST_BOUNDS: RoutedRequestBounds = {
  raw: ROUTED_RAW_LIMIT,
  expanded: ROUTED_RAW_LIMIT,
};

/** Credit accounting for one selection on one socket. */
type RouterUploadCredits = {
  /** Maximum bytes sent without an acknowledgement. */
  window: number;

  /** Record bytes sent but not yet acknowledged by the peer. */
  outstanding: number;

  /** Current send's wait for enough credit to write its next record. */
  waiter?: PromiseWithResolvers<void>;
};

/** A raw routed frame, checked as its receiver checks it before it is sent. */
function checkedRoutedText(
  payload: string,
  frameSlots: number | null = ROUTED_FRAME_SLOTS,
): string {
  decodeRoutedFrame(payload, false, frameSlots);
  return payload;
}

/**
 * The connection a session was opened on, as far as the session's holder may
 * use it. A `MemoryClient.Client` holding one session is one, and so is a
 * holder's share of a client that holds several.
 */
export interface SessionConnection {
  /** Flags the server advertised; `null` before the first handshake. */
  readonly serverFlags: MemoryProtocolFlags | null;

  /**
   * The connection's state now. Only while it is `connected` are
   * `serverFlags` the live handshake's; while it is `reconnecting` they are
   * still the last connection's. Optional: a connection without it is read as
   * not connected.
   */
  readonly connectionState?: MemoryClient.ConnectionState;

  /**
   * Resolves once every server frame the connection held at the call has
   * been handed to its client.
   */
  delivered(): Promise<void>;

  /**
   * Ends the holder's session. The connection itself closes with it when
   * nothing else can be using it.
   */
  close(): Promise<void>;

  /**
   * Ends the connection's authentication of `principal`, for a key no later
   * session will use, such as a created space's. Only a share of a
   * connection that outlives the session has one; a connection that closes
   * with its session has nothing to release.
   */
  releasePrincipal?(principal: string): Promise<void>;
}

export interface SessionFactory {
  /** Opt in to StorageManager's ACL genesis handshake. Scripted factories used
   *  by lower-level replica tests omit this because they intentionally model
   *  only the messages under test. */
  readonly supportsAclBootstrap?: boolean;

  /** Opens a session on `space`, authenticated as `signer`. */
  create(
    space: MemorySpace,
    signer: Signer,
    mountOptions?: MemoryClient.MountOptions,
    signal?: AbortSignal,
  ): Promise<{
    client: SessionConnection;
    session: MemoryClient.SpaceSession;
  }>;

  /** Changes compression on live sessions and the default for later ones. */
  setMessageCompressionEnabled?(enabled: boolean): Promise<void>;

  /**
   * Holds the delegation chain `chain` encodes, root first and the
   * delegation granting the opening key last, so that a session opened from
   * here on, on the space it is over and as that key, presents it
   * (04-protocol.md §4.5.1, "Proof chains"). Throws a `DelegationError` for
   * a chain whose delegations do not decode, verify, or link.
   */
  addDelegationChain?(chain: readonly Uint8Array[]): Promise<void>;

  /**
   * The chain a session opened on `space` as `principal` presents now,
   * root first, as copies of the delegations' bytes, or `undefined` where
   * none is held: what `addDelegationChain` was given and still holds.
   */
  delegationChainFor?(
    space: MemorySpace,
    principal: string,
  ): readonly Uint8Array[] | undefined;

  /**
   * The flags the memory server serving `space` advertises, read from a
   * handshake alone. No session is opened on `space`, so nothing a server
   * does when a session opens there, such as starting to serve the space,
   * happens. `null` when the handshake carries none.
   */
  serverFlags?(
    space: MemorySpace,
    signal?: AbortSignal,
  ): Promise<MemoryProtocolFlags | null>;

  /**
   * Redeems `invite` in `space` as `signer`, the factory's default signer
   * when absent, by opening a session there whose open carries the
   * invitation (04-protocol.md §4.1.2), and returns the redemption's
   * receipt. Before this returns, the session sends its close where the
   * server advertises `sessionClose`, waits for the answer, and the
   * connection closes, so a server that ends a closed session's demand keeps
   * the session only as one that may be resumed, not as client demand. An
   * abort of `signal` while it waits for that answer rejects with the abort
   * reason, and the connection closes all the same.
   *
   * @throws `SpaceInviteRefusal`, as the memory client's `mountRedeeming()`
   *   throws it, when the redemption is refused or the server does not
   *   redeem on `session.open`.
   */
  redeemInvite?(
    space: MemorySpace,
    invite: { inviteId: string; code: string },
    signer?: Signer,
    signal?: AbortSignal,
  ): Promise<RedeemReceipt>;

  /**
   * Calls `observer` with each `session/admissible` a connection the factory
   * opened is sent: a space that refused `principal` on that connection and
   * would now admit it. Returns the function that ends the subscription.
   */
  subscribeAdmissible?(
    observer: (space: MemorySpace, principal: string) => void,
  ): () => void;

  /**
   * Calls `observer` each time a connection the factory opened has its
   * connection back after losing it, as `Client.subscribeReconnected()`
   * reports. Returns the function that ends the subscription.
   */
  subscribeReconnected?(observer: () => void): () => void;

  /**
   * Chooses, for the sessions created from here on, between one connection
   * per host and one per space.
   */
  setSharedConnections?(enabled: boolean): void;

  /**
   * Chooses whether the sessions created from here on declare that their
   * runtime names instances (`ConnectOptions.instanceNames` of the memory
   * client). Until it is called, a factory's sessions run this build's
   * default. A factory without the method declares nothing, so its sessions
   * are positional whatever their runtime's mode.
   */
  setInstanceNames?(enabled: boolean): void;

  /**
   * Chooses whether the connections opened from here on take `cid:` schema
   * documents by reference (`ConnectOptions.syncCidReferences` of the
   * memory client). Until it is called, a factory's connections take every
   * body.
   */
  setSyncCidReferences?(enabled: boolean): void;

  /** Closes every connection the factory keeps open between sessions. */
  close?(): Promise<void>;

  /** What the factory's connections have carried, for the sizes read. */
  getSizes?(): MemoryConnectionSizes;
}

export const toWebSocketAddress = (address: URL): URL => {
  const next = new URL(address);
  if (next.protocol === "https:") {
    next.protocol = "wss:";
  } else if (next.protocol === "http:") {
    next.protocol = "ws:";
  }
  return next;
};

export const toSpaceWebSocketAddress = (
  address: URL,
  space: MemorySpace,
): URL => {
  const next = toWebSocketAddress(address);
  next.searchParams.set("space", space);
  return next;
};

/** Path every memory host serves its storage endpoint under. */
export const MEMORY_STORAGE_PATH = "/api/storage/memory";

/**
 * Resolves a shared HTTP or HTTPS space host to the memory storage endpoint.
 * Space hosts also serve compute requests, so WebSocket-only URLs are not
 * valid routes.
 */
export const storageAddressForHost = (host: string | URL): URL => {
  return new URL(MEMORY_STORAGE_PATH, normalizeSpaceHost(host));
};

const storageAddressForMemoryHost = (host: URL): URL => {
  const parsed = new URL(host);
  if (
    parsed.protocol !== "http:" &&
    parsed.protocol !== "https:" &&
    parsed.protocol !== "ws:" &&
    parsed.protocol !== "wss:"
  ) {
    throw new TypeError(
      `Unsupported memory host protocol: ${parsed.protocol}`,
    );
  }
  return new URL(MEMORY_STORAGE_PATH, parsed);
};

/**
 * Validity window stamped onto each signed `session.open`.
 * `session.open` is a live handshake sent when a connection opens, so a few
 * minutes covers clock skew and round-trip time while bounding replay.
 */
export const SESSION_OPEN_TTL_SECONDS = 300;

/**
 * Lease a signed direct `connection.auth` asks for, in seconds: the server
 * caps it at its own limit, and the client renews ahead of whatever it
 * granted. A routed statement asks for MAX_ROUTED_LEASE_SECONDS, the longest
 * a router admits.
 */
export const CONNECTION_AUTH_LEASE_SECONDS = 3600;

/**
 * Builds the per-space storage-endpoint resolver: a space present in
 * `spaceHostMap` resolves against that host's origin, everything else
 * against `defaultHost`. Host selection lives here, next to the
 * websocket address builders, so the storage-endpoint join happens in
 * exactly one place.
 *
 * Map entries are validated eagerly so a malformed host fails at
 * configuration time with the offending space named, not later inside
 * session creation as a bare `Invalid URL`.
 */
export const createStorageAddressResolver = (
  defaultHost: URL,
  spaceHostMap?: Record<string, string>,
  /**
   * Late-bound host hints mapping a space DID to an HTTP or HTTPS origin.
   * Learned at runtime, e.g. from the home-space site table. Consulted AFTER the
   * seed map and BEFORE the default. The caller keeps the first accepted
   * hint stable, including after the space opens.
   */
  dynamicHosts?: ReadonlyMap<string, string>,
): (space: MemorySpace) => URL => {
  const overrides = new Map<string, URL>();
  for (const [space, host] of Object.entries(spaceHostMap ?? {})) {
    let route: URL;
    try {
      route = normalizeSpaceHost(host);
    } catch (cause) {
      if (!(cause instanceof SpaceHostValidationError)) throw cause;
      throw new Error(
        `Invalid spaceHostMap entry for ${space}`,
        { cause },
      );
    }
    overrides.set(space, new URL(MEMORY_STORAGE_PATH, route));
  }
  const fallback = storageAddressForMemoryHost(defaultHost);
  return (space) => {
    const seeded = overrides.get(space);
    if (seeded) return new URL(seeded);
    const dynamic = dynamicHosts?.get(space);
    if (dynamic) return storageAddressForHost(dynamic);
    return new URL(fallback);
  };
};

/** The traffic one transport has carried, counted as `frameSize()` counts. */
export type TransportSizes = {
  /** Frames handed to a socket. */
  messagesSent: number;

  /** The size of every frame handed to a socket. */
  bytesSent: number;

  /** Frames a socket delivered. */
  messagesReceived: number;

  /** The size of every frame a socket delivered. */
  bytesReceived: number;
};

/**
 * The size of a frame on the wire: a text frame its UTF-8 size, counted
 * from its code units without encoding it, a binary frame its bytes.
 * Neither allocates, which is what lets every frame be counted.
 */
function frameSize(frame: unknown): number {
  if (typeof frame === "string") return utf8ByteLength(frame);
  if (frame instanceof Blob) return frame.size;
  if (frame instanceof ArrayBuffer || ArrayBuffer.isView(frame)) {
    return frame.byteLength;
  }
  return 0;
}

/** Closes `socket` unless it is already closing or closed. */
function closeSocket(socket: MemorySocket): void {
  if (
    socket.readyState === WebSocket.CONNECTING ||
    socket.readyState === WebSocket.OPEN
  ) {
    socket.close();
  }
}

/**
 * How many handshakes the connection a session is created on may make before
 * the create fails, when none of them completes. Between them the memory
 * client waits its reconnect backoff, 25, 50, 100 and 200 milliseconds, each
 * up to a fifth longer, so the five span under half a second: long enough to
 * ride out a host refusing a burst of dials or a brief loss of the network,
 * and short enough that a host which is down fails its caller promptly, with
 * an error naming the host, the attempts and the last failure. A host that
 * neither refuses nor answers ends each handshake only at
 * `MEMORY_SOCKET_ABANDON_MS`, so the five then span that many times as long.
 */
export const MEMORY_FIRST_HANDSHAKE_ATTEMPTS = 5;

/**
 * How long a socket the transport has just dialed may stay silent before the
 * transport dials a second one beside it, at each of the two points where
 * nothing else ends the wait: before it opens, and between the first frame
 * written to it and the first frame it delivers. The first frame a memory
 * client writes is its `hello`, which a server answers before anything else.
 * A peer or a network path that has gone silent raises no event, so only a
 * clock can end either wait.
 *
 * The silent socket is kept. A network that delays a packet for longer than
 * this is slow and not broken, and its handshake completes if left alone, so
 * the two sockets race: the transport keeps the first to open, or the first
 * to answer once one has opened, and closes the other. Running out early
 * therefore costs one more socket and discards nothing.
 */
export const MEMORY_SOCKET_SILENCE_MS = 20_000;

/**
 * How long the transport waits, at each of the same two points, before it
 * abandons every socket of the dial as it does one that failed, after which
 * the client dials again following its reconnect backoff. This is what ends a
 * dial whose sockets the platform never finishes and never reports, and what
 * lets a first connection to a host that stays silent fail. Abandoning
 * discards a handshake in progress, so the bound is far longer than a
 * handshake on a slow network takes; one that needs longer still never
 * connects.
 */
export const MEMORY_SOCKET_ABANDON_MS = 5 * 60_000;

/**
 * The wait a dial is under until one of its sockets delivers a frame. It
 * calls `onSilent` when the wait has lasted `MEMORY_SOCKET_SILENCE_MS`, and
 * `onAbandon` once, with what the sockets failed to do, when it has lasted
 * `MEMORY_SOCKET_ABANDON_MS`. Both run from the dial until a socket opens,
 * and again from the first frame written until the first frame delivered.
 */
class SocketSilence {
  #silent: ReturnType<typeof setTimeout> | undefined;
  #abandon: ReturnType<typeof setTimeout> | undefined;
  #waiting = false;
  #written = false;
  #ended = false;
  readonly #onSilent: () => void;
  readonly #onAbandon: (failure: string) => void;

  /** Constructs an instance for a socket dialed now, which waits to open. */
  constructor(onSilent: () => void, onAbandon: (failure: string) => void) {
    this.#onSilent = onSilent;
    this.#onAbandon = onAbandon;
    this.#wait("did not open");
  }

  /** Notes that a socket of the dial opened. */
  opened(): void {
    this.#stop();
  }

  /** Notes that a frame is being written to the dial's open socket. */
  wrote(): void {
    if (this.#written || this.#ended) return;
    this.#written = true;
    this.#wait("did not answer its first frame");
  }

  /**
   * Calls `onSilent` again once the wait in progress, if there is one, has
   * lasted `MEMORY_SOCKET_SILENCE_MS` more. The time left before `onAbandon`
   * is unchanged.
   */
  again(): void {
    if (!this.#waiting) return;
    clearTimeout(this.#silent);
    this.#silent = setTimeout(this.#onSilent, MEMORY_SOCKET_SILENCE_MS);
  }

  /**
   * Ends the wait, as a socket delivered a frame or the transport let go of
   * the dial.
   */
  end(): void {
    this.#ended = true;
    this.#stop();
  }

  /** Helper for the constructor and `wrote()`, which starts one wait. */
  #wait(failure: string): void {
    this.#stop();
    this.#waiting = true;
    this.#silent = setTimeout(this.#onSilent, MEMORY_SOCKET_SILENCE_MS);
    this.#abandon = setTimeout(() => {
      this.end();
      this.#onAbandon(failure);
    }, MEMORY_SOCKET_ABANDON_MS);
  }

  /** Helper for the methods that end a wait, which clears its timers. */
  #stop(): void {
    this.#waiting = false;
    clearTimeout(this.#silent);
    clearTimeout(this.#abandon);
  }
}

/**
 * How many memory sockets to one host may be opening at once. With a
 * connection per space, a runtime would otherwise hand the platform every
 * space's dial together, and a web view handed that many can leave some
 * `CONNECTING` for good. Six is how many connections a browser opens to one
 * host for its own page loads, so the burst stays within what the platform
 * handles routinely. A socket that never opens holds its place for
 * `MEMORY_SOCKET_SILENCE_MS`, so six of them hold up a host's later dials for
 * that long, and the sockets still opening to a host can then number more
 * than six.
 */
export const MEMORY_DIALS_PER_HOST = 6;

/**
 * The dials of a set of transports, queued per host so that no more than
 * a fixed number to one host are opening at once. A dial holds its place until
 * its socket opens, closes or fails, or has been opening for
 * `MEMORY_SOCKET_SILENCE_MS`, and each of those admits the next one waiting
 * for that host.
 */
export class MemoryDialLimiter {
  readonly #perHost: number;
  readonly #queues = new Map<string, AsyncSemaphoreQueue>();

  /**
   * Constructs a limiter admitting `perHost` dials to one host at a time.
   * Throws if `perHost` is not a positive safe integer.
   */
  constructor(perHost = MEMORY_DIALS_PER_HOST) {
    if (!Number.isSafeInteger(perHost) || perHost <= 0) {
      throw new RangeError(debugStr`Invalid dials per host: ${perHost}`);
    }
    this.#perHost = perHost;
  }

  /**
   * Runs `dial` once fewer than the limit of dials to `address`'s host are
   * opening. The dial counts as opening until the promise it returns
   * settles, or until `MEMORY_SOCKET_SILENCE_MS` after it ran; `dial` neither
   * throws nor returns a promise that rejects.
   */
  enqueue(address: URL, dial: () => Promise<void>): void {
    let queue = this.#queues.get(address.host);
    if (queue === undefined) {
      queue = new AsyncSemaphoreQueue({ maxConcurrency: this.#perHost });
      this.#queues.set(address.host, queue);
    }
    void queue.enqueue(() => {
      const place = Promise.withResolvers<void>();
      const silent = setTimeout(place.resolve, MEMORY_SOCKET_SILENCE_MS);
      void dial().then(() => {
        clearTimeout(silent);
        place.resolve();
      });
      return place.promise;
    });
  }
}

export class WebSocketTransport implements MemoryClient.Transport {
  #address: URL;
  #createSocket: MemorySocketFactory;
  #dials: MemoryDialLimiter;

  /** Ends the dial waiting its turn in `#dials`, while one is. */
  #abandonDial: ((error: Error) => void) | null = null;

  #compressionNegotiated = false;
  #compressionPreference: boolean;
  #compressionRequests = new Map<
    string,
    ReturnType<typeof Promise.withResolvers<boolean>>
  >();
  #disposed = false;
  #onDispose: () => void;
  #receiver: (payload: string) => void = () => {};
  #closeReceiver: (error?: Error) => void = () => {};
  #socket: MemorySocket | null = null;

  /**
   * The wait the current dial is under until a socket of it delivers a frame.
   * It stays set once that wait ends, until the transport lets go of the
   * dial, so it also tells the dial's sockets whether the dial is still this
   * transport's.
   */
  #silence: SocketSilence | null = null;

  /**
   * The second socket of the current dial, started beside `#socket` when that
   * one stayed silent, until one of the two is kept.
   */
  #rival: MemorySocketConnection | null = null;

  /**
   * The frames written to `#socket` that it has not answered, in order,
   * while it has delivered no frame; `null` once it has. A rival that opens
   * is sent the same frames.
   */
  #unanswered: EncodedMemoryMessage[] | null = null;

  /** Whether a socket of the current dial has opened. */
  #dialOpened = false;

  /**
   * The sockets closed because their rival was kept. A write still in flight
   * on one fails as it closes, and is no failure of the frame, which the
   * kept socket is sent.
   */
  #replaced = new WeakSet<MemorySocket>();

  /**
   * Resolves once the socket kept in place of one that had opened has been
   * sent `#unanswered`, or the transport has let go of it; `null` otherwise.
   */
  #keptFed: PromiseWithResolvers<void> | null = null;

  /** How many of `#unanswered` have been handed to `#rival`. */
  #rivalFed = 0;

  /** Settles once the frames handed to `#rival` so far are written. */
  #rivalFeeding: Promise<void> = Promise.resolve();

  #connection: MemorySocketConnection | null = null;
  #opening: Promise<MemorySocketConnection> | null = null;
  #receiveCompressionEnabled = false;
  #sendCompressionEnabled = false;
  #routedMessages = false;
  #routedFrameSlots: number | null = ROUTED_FRAME_SLOTS;
  #routerStreaming = false;
  /** Streamed bodies use the routed compression envelope, both ways. */
  #routedCompression = false;
  /** The bounds on one request a streamed selection sends. */
  #routedRequestBounds = ROUTED_REQUEST_BOUNDS;
  /** The bounds on one routed message received. */
  #routedReceiveBounds = ROUTED_FRAME_BOUNDS;
  #uploadCredits: RouterUploadCredits | undefined;
  #sending: Promise<void> = Promise.resolve();
  #receiving: Promise<void> = Promise.resolve();
  #messagesSent = 0;
  #bytesSent = 0;
  #messagesReceived = 0;
  #bytesReceived = 0;

  /**
   * Constructs a transport for one memory WebSocket route, whose dials wait
   * their turn in `dials` among those of the transports sharing it.
   */
  constructor(
    address: URL,
    compressionPreference = true,
    onDispose: () => void = () => {},
    createSocket: MemorySocketFactory = createMemorySocket,
    dials: MemoryDialLimiter = new MemoryDialLimiter(),
  ) {
    this.#address = address;
    this.#createSocket = createSocket;
    this.#dials = dials;
    this.#compressionPreference = compressionPreference;
    this.#onDispose = onDispose;
  }

  /** @inheritDoc */
  get supportsMessageCompression(): boolean {
    return typeof CompressionStream === "function" &&
      typeof DecompressionStream === "function";
  }

  /** The address this transport dials. */
  get address(): URL {
    return this.#address;
  }

  /** Bytes the current socket holds queued for the network, if it says. */
  get bufferedAmount(): number {
    return this.#socket?.bufferedAmount ?? 0;
  }

  /** Whether this transport holds a socket that is open right now. */
  get socketOpen(): boolean {
    return this.#socket?.readyState === WebSocket.OPEN;
  }

  /** How many sockets this transport holds that have yet to open. */
  get socketsConnecting(): number {
    return [this.#socket, this.#rival?.socket].filter((socket) =>
      socket?.readyState === WebSocket.CONNECTING
    ).length;
  }

  /**
   * What this transport has handed to its sockets and received from them.
   * `messagesSent` counts logical messages: a streamed message's records
   * count once, though `bytesSent` counts every record's bytes.
   */
  getSizes(): TransportSizes {
    return {
      messagesSent: this.#messagesSent,
      bytesSent: this.#bytesSent,
      messagesReceived: this.#messagesReceived,
      bytesReceived: this.#bytesReceived,
    };
  }

  /**
   * This transport always supports the separately negotiated router transport
   * records; a transport that cannot send them leaves the property false or
   * absent, and the client then selects legacy routed framing.
   */
  readonly supportsRouterStreaming = true;

  setReceiver(receiver: (payload: string) => void): void {
    this.#receiver = receiver;
  }

  setCloseReceiver(receiver: (error?: Error) => void): void {
    this.#closeReceiver = receiver;
  }

  /**
   * Selects routed framing after a pinned hello. A supported upload window
   * enables peer credit for every logical message after the text selection.
   * `frameSlots` defaults to `ROUTED_FRAME_SLOTS`; `null` disables slot counting.
   * `compressedBodies` selects end-to-end body compression, negotiated as
   * `routedCompressionV1`, on a streamed selection. `requestBounds` bound
   * each request a streamed selection sends, by default
   * `ROUTED_REQUEST_BOUNDS`: its text is checked and compressed up to the
   * expanded bound, and one whose body would exceed the wire bound is
   * rejected unsent with `MemoryClient.oversizedRequestError()`.
   * `largeMessages`, once `routedLargeMessagesV1` was negotiated, decodes each
   * routed message received within `ROUTED_LARGE_FRAME_BOUNDS` rather than
   * `ROUTED_FRAME_BOUNDS`, on either framing.
   * Throws if a supplied slot bound is not a positive safe integer or `null`.
   */
  setRoutedMessagesEnabled(
    enabled: boolean,
    transportVersion?: number,
    uploadWindow?: number,
    frameSlots?: number | null,
    compressedBodies?: boolean,
    requestBounds?: RoutedRequestBounds,
    largeMessages?: boolean,
  ): void {
    if (
      frameSlots !== undefined && frameSlots !== null &&
      (!Number.isSafeInteger(frameSlots) || frameSlots <= 0)
    ) {
      throw new TypeError("Invalid routed frame slot limit");
    }
    this.#clearUploadCredits(new Error("Router transport selection changed"));
    this.#routedMessages = enabled;
    this.#routedFrameSlots = enabled && frameSlots !== undefined
      ? frameSlots
      : ROUTED_FRAME_SLOTS;
    this.#routerStreaming = false;
    this.#routedCompression = false;
    this.#routedRequestBounds = requestBounds ?? ROUTED_REQUEST_BOUNDS;
    this.#routedReceiveBounds = enabled && largeMessages === true
      ? ROUTED_LARGE_FRAME_BOUNDS
      : ROUTED_FRAME_BOUNDS;
    if (enabled && transportVersion === 1) {
      if (
        typeof uploadWindow === "number" &&
        Number.isSafeInteger(uploadWindow) &&
        uploadWindow >= ROUTER_CHUNK_BYTES + 5 &&
        uploadWindow <= ROUTER_UPLOAD_WINDOW
      ) {
        this.#uploadCredits = { window: uploadWindow, outstanding: 0 };
      }
      // Selection shares the send queue so no streamed body can overtake it.
      // It is a text write, independent of the mode selected for later sends.
      const opening = this.#open();
      const selection = this.#uploadCredits === undefined
        ? 'fvj1:{"type":"router.transport","version":1}'
        : 'fvj1:{"type":"router.transport","version":1,"uploadCredits":true}';
      const send = this.#sending.then(async () => {
        const connection = await opening;
        if (this.#socket !== connection.socket) {
          throw MemoryClient.connectionError(
            "Memory websocket changed before transport selection",
          );
        }
        this.#messagesSent++;
        await this.#write(connection, selection);
      });
      // `#write()` reports a failure on the current socket. A stale selection
      // must not report a second loss against its replacement.
      this.#sending = send.catch(() => {});
      this.#routerStreaming = true;
      this.#routedCompression = compressedBodies === true;
    }
  }

  /** @inheritDoc */
  setMessageCompressionEnabled(enabled: boolean): void {
    this.#compressionNegotiated = enabled;
    this.#receiveCompressionEnabled = enabled;
    this.#sendCompressionEnabled = enabled && this.#compressionPreference;
    if (enabled && !this.#compressionPreference) {
      void this.#sendCompressionControl(false).catch(reportError);
    }
  }

  /** Changes compression in both directions without reconnecting. */
  async requestMessageCompression(enabled: boolean): Promise<boolean> {
    this.#compressionPreference = enabled;
    this.#sendCompressionEnabled = enabled && this.#compressionNegotiated;
    if (!this.#compressionNegotiated) return false;
    return await this.#sendCompressionControl(enabled);
  }

  /**
   * Sends in submission order using the compression mode active at submission.
   * Every payload stays on the queue because a later text frame must not
   * overtake earlier asynchronous compression. A payload none of which
   * reached the socket, as its socket closed or was replaced before its turn
   * came, or while its first record waited for router credit, rejects marked
   * unsent (`unsentConnectionError()`, `markUnsent()`): no server holds it.
   * One lost once a frame of it reached the socket (a write that fails, or a
   * socket replaced between a routed payload's records), or one sent on a
   * socket that fails to open, rejects with a plain `ConnectionError`. A
   * streamed payload whose body would exceed the selection's wire bound
   * rejects, unsent, with `MemoryClient.oversizedRequestError()`, which is no
   * `ConnectionError`: the client does not send it again. As
   * `MemoryClient.Transport.send()` says, a response that arrives before the
   * rejection answers the request, whatever the rejection.
   */
  async send(payload: string): Promise<void> {
    const opening = this.#open();
    const compressionEnabled = this.#sendCompressionEnabled;
    const routed = this.#routedMessages;
    const frameSlots = this.#routedFrameSlots;
    const streaming = this.#routerStreaming;
    const routedCompression = this.#routedCompression;
    const bounds = this.#routedRequestBounds;
    const credits = this.#uploadCredits;
    const send = this.#sending.then(async () => {
      const connection = await opening;
      // The text is checked up to the expanded bound, which a body it is
      // compressed to may stand for, and the body sent up to the wire bound.
      const decoded = streaming
        ? decodeRoutedFrame(payload, false, frameSlots, ROUTED_HOLDINGS_LIMIT, {
          raw: bounds.expanded,
          expanded: bounds.expanded,
        })
        : undefined;
      const control = decoded !== undefined &&
        isRouterControl(decoded.body.type);
      // A streamed message travels as the routed compression envelope when
      // compression is on and `routedCompressionV1` was negotiated: the router
      // reads only the controls it answers or counts, and the toolshed expands
      // the rest.
      const frame = decoded !== undefined
        ? compressionEnabled && routedCompression
          ? compressRoutedPayload(
            payload,
            new TextEncoder().encode(payload),
            decoded.space,
            bounds.expanded,
          )
          : payload
        : compressionEnabled
        ? routed
          ? encodeRoutedFrame(payload, frameSlots)
          : await encodeCompressedMemoryMessage(payload)
        : routed
        ? checkedRoutedText(payload, frameSlots)
        : payload;
      if (decoded !== undefined) {
        const bytes = typeof frame === "string"
          ? utf8ByteLength(frame)
          : frame.length;
        if (bytes > bounds.raw) {
          throw MemoryClient.oversizedRequestError(bytes, bounds.raw);
        }
      }
      if (this.#socket !== connection.socket) {
        throw MemoryClient.unsentConnectionError(
          "Memory websocket changed before send",
        );
      }
      // Counted as its first frame is handed to `#write`, which counts that
      // frame's bytes.
      this.#messagesSent++;
      if (decoded !== undefined && (!control || credits !== undefined)) {
        let first = true;
        for (const record of routerRecords(routerRoute(decoded.body), frame)) {
          if (this.#socket !== connection.socket) {
            throw MemoryClient.connectionError(
              "Memory websocket changed during send",
            );
          }
          await this.#write(connection, record, credits, first);
          first = false;
        }
      } else {
        await this.#write(connection, frame, undefined, true);
      }
    });
    this.#sending = send.catch(() => {});
    await send;
  }

  async close(): Promise<void> {
    const socket = this.#detachSocket(new Error("Memory transport closed"));
    if (!this.#disposed) {
      this.#disposed = true;
      this.#onDispose();
    }
    if (!socket || socket.readyState === WebSocket.CLOSED) {
      return;
    }
    const closed = new Promise<void>((resolve) => {
      socket.addEventListener("close", () => resolve(), { once: true });
      socket.addEventListener("error", () => resolve(), { once: true });
    });
    if (
      socket.readyState === WebSocket.CONNECTING ||
      socket.readyState === WebSocket.OPEN
    ) {
      socket.close();
    }
    await closed;
  }

  /** @inheritDoc */
  reset(): void {
    const socket = this.#detachSocket(new Error("Memory connection reset"));
    if (
      socket?.readyState === WebSocket.CONNECTING ||
      socket?.readyState === WebSocket.OPEN
    ) {
      socket.close();
    }
  }

  /** Invalidates this connection before its close event or queued frames run. */
  #detachSocket(error: Error): MemorySocket | null {
    const socket = this.#socket;
    const abandonDial = this.#abandonDial;
    const rival = this.#rival;
    this.#silence?.end();
    this.#silence = null;
    this.#rival = null;
    this.#unanswered = null;
    this.#keptFed?.resolve();
    this.#keptFed = null;
    if (rival !== null) closeSocket(rival.socket);
    this.#socket = null;
    this.#connection = null;
    this.#opening = null;
    this.#abandonDial = null;
    abandonDial?.(error);
    this.#compressionNegotiated = false;
    this.#receiveCompressionEnabled = false;
    this.#sendCompressionEnabled = false;
    this.#routedMessages = false;
    this.#routedFrameSlots = ROUTED_FRAME_SLOTS;
    this.#routerStreaming = false;
    this.#routedCompression = false;
    this.#routedRequestBounds = ROUTED_REQUEST_BOUNDS;
    this.#routedReceiveBounds = ROUTED_FRAME_BOUNDS;
    this.#clearUploadCredits(error);
    this.#rejectCompressionRequests(error);
    return socket;
  }

  async #open(): Promise<MemorySocketConnection> {
    if (this.#disposed) {
      throw MemoryClient.transportClosedError("Memory transport closed");
    }
    if (this.#connection?.socket.readyState === WebSocket.OPEN) {
      return this.#connection;
    }
    if (this.#opening) {
      return await this.#opening;
    }
    const address = toWebSocketAddress(this.#address);
    const dial = Promise.withResolvers<MemorySocketConnection>();
    const opening = dial.promise;
    this.#opening = opening;
    void opening.catch(() => {
      if (this.#opening === opening) this.#opening = null;
    });
    // A detach while the dial waits its turn ends it there, without a socket.
    this.#abandonDial = (error) =>
      dial.reject(MemoryClient.connectionError(error.message, error));
    this.#dials.enqueue(address, () => {
      if (this.#opening !== opening) return Promise.resolve();
      this.#abandonDial = null;
      dial.resolve(this.#dial(address));
      // The host's next dial waits until this one opens, closes or fails.
      return opening.then(() => {}, () => {});
    });
    return await opening;
  }

  /**
   * Helper for `#open()`, which dials `address` and returns the promise that
   * settles as a socket of the dial opens, or as the dial ends without one:
   * its socket closed or failed with no rival beside it, or nothing opened
   * within `MEMORY_SOCKET_ABANDON_MS`.
   */
  #dial(address: URL): Promise<MemorySocketConnection> {
    let connection: MemorySocketConnection;
    try {
      connection = this.#createSocket(address);
    } catch (cause) {
      return Promise.reject(cause);
    }
    const dial = Promise.withResolvers<MemorySocketConnection>();
    this.#compressionNegotiated = false;
    this.#receiveCompressionEnabled = false;
    this.#sendCompressionEnabled = false;
    this.#routedMessages = false;
    this.#routedFrameSlots = ROUTED_FRAME_SLOTS;
    this.#routerStreaming = false;
    this.#routedCompression = false;
    this.#routedRequestBounds = ROUTED_REQUEST_BOUNDS;
    this.#routedReceiveBounds = ROUTED_FRAME_BOUNDS;
    // A detach ends the wait, so the dial is still this transport's when
    // either callback runs.
    const silence = new SocketSilence(() => {
      logger.warn("socket-silent", () => [
        "Memory websocket silent; dialing a second beside it",
        this.#address.href,
      ]);
      this.#dials.enqueue(address, () => {
        if (
          this.#silence !== silence || this.#unanswered === null ||
          this.#rival !== null
        ) {
          return Promise.resolve();
        }
        let rival: MemorySocketConnection;
        try {
          rival = this.#createSocket(address);
        } catch {
          // A socket that cannot be created is a second socket that failed.
          silence.again();
          return Promise.resolve();
        }
        this.#rival = rival;
        this.#rivalFed = 0;
        return this.#attempt(rival, silence, dial);
      });
    }, (failure) => {
      // The dial is rejected here rather than by a socket's `close`, so that
      // ending it does not depend on the platform reporting the close of a
      // socket that never opened, and first, so that the close of a socket
      // the detach closes does not give the dial its reason.
      const error = MemoryClient.connectionError(
        `Memory websocket ${failure} within ${MEMORY_SOCKET_ABANDON_MS} ms`,
      );
      logger.warn(
        "socket-abandoned",
        () => [error.message, this.#address.href],
      );
      dial.reject(error);
      const socket = this.#detachSocket(error);
      this.#closeReceiver(error);
      if (socket !== null) closeSocket(socket);
    });
    this.#silence = silence;
    this.#unanswered = [];
    this.#dialOpened = false;
    this.#socket = connection.socket;
    this.#connection = connection;
    void this.#attempt(connection, silence, dial);
    return dial.promise;
  }

  /**
   * Helper for `#dial()`, which makes `#rival` the transport's socket in
   * place of `#socket`, and closes the socket it replaces. When the replaced
   * socket had opened, the kept one is sent whatever of `#unanswered` it has
   * not been, now or as it opens, and later sends wait until it has.
   */
  #keepRival(): void {
    const kept = this.#rival;
    if (kept === null) return;
    const replaced = this.#socket;
    this.#rival = null;
    this.#socket = kept.socket;
    this.#connection = kept;
    if (this.#dialOpened) {
      // A send that follows waits on the kept socket, not the replaced one.
      this.#opening = Promise.resolve(kept);
      this.#keptFed?.resolve();
      const fed = Promise.withResolvers<void>();
      this.#keptFed = fed;
      this.#sending = Promise.all([this.#sending, fed.promise]).then(() => {});
      if (kept.socket.readyState === WebSocket.OPEN) this.#feedKept(kept);
    }
    if (replaced !== null) {
      this.#replaced.add(replaced);
      closeSocket(replaced);
    }
  }

  /**
   * Helper for `#keepRival()` and `#dial()`, which sends `kept`, the open
   * socket kept in place of one that had opened, the frames of `#unanswered`
   * it has not been handed. A failed write loses the connection.
   */
  #feedKept(kept: MemorySocketConnection): void {
    const rest = this.#unanswered?.slice(this.#rivalFed) ?? [];
    const fed = this.#keptFed;
    this.#keptFed = null;
    this.#rivalFeeding = this.#rivalFeeding.then(async () => {
      for (const frame of rest) {
        if (this.#socket !== kept.socket) return;
        this.#bytesSent += frameSize(frame);
        await kept.send(frame);
      }
    }).catch((cause) => {
      if (this.#socket !== kept.socket) return;
      const error = MemoryClient.connectionError(
        cause instanceof Error
          ? cause.message
          : "Memory websocket write failed",
        cause,
      );
      this.#detachSocket(error);
      this.#closeReceiver(error);
      closeSocket(kept.socket);
    }).then(() => fed?.resolve());
  }

  /**
   * Helper for `#dial()` and `#write()`, which hands `#rival`, once it is
   * open, the frames of `#unanswered` it has not been handed. A rival that
   * fails a write is closed.
   */
  #feedRival(silence: SocketSilence): void {
    const rival = this.#rival;
    if (rival === null || rival.socket.readyState !== WebSocket.OPEN) return;
    this.#rivalFeeding = this.#rivalFeeding.then(async () => {
      while (
        this.#rival === rival && this.#unanswered !== null &&
        this.#rivalFed < this.#unanswered.length
      ) {
        const frame = this.#unanswered[this.#rivalFed++];
        this.#bytesSent += frameSize(frame);
        await rival.send(frame);
      }
    }).catch(() => {
      if (this.#rival !== rival) return;
      this.#rival = null;
      closeSocket(rival.socket);
      silence.again();
    });
  }

  /**
   * Helper for `#dial()`, which listens to one socket of the dial that
   * `silence` times and `dial` reports, as `#socket` or as `#rival`. Returns a
   * promise that resolves as the socket opens, closes or fails.
   */
  #attempt(
    connection: MemorySocketConnection,
    silence: SocketSilence,
    dial: PromiseWithResolvers<MemorySocketConnection>,
  ): Promise<void> {
    return new Promise<void>((settled) => {
      const { socket } = connection;
      let opened = false;
      socket.addEventListener("open", () => {
        opened = true;
        settled();
        if (this.#silence !== silence) {
          // The transport let go of the dial, so a send still waiting on it
          // finds that the socket is not the transport's.
          dial.resolve(connection);
          return;
        }
        if (this.#rival === connection) {
          if (this.#dialOpened) {
            // The first socket opened and has not answered, so this one is
            // asked the same and the first to answer is kept.
            this.#feedRival(silence);
            return;
          }
          this.#keepRival();
        } else if (this.#socket !== socket) {
          return;
        } else if (this.#dialOpened) {
          // Kept, before it opened, in place of a first socket that had
          // opened and was then lost: it is asked what that one was asked.
          this.#feedKept(connection);
          return;
        } else if (this.#rival !== null) {
          const { socket: rival } = this.#rival;
          this.#rival = null;
          closeSocket(rival);
        }
        this.#dialOpened = true;
        silence.opened();
        dial.resolve(connection);
      }, { once: true });
      socket.addEventListener("message", (event) => {
        if (this.#silence === silence && this.#unanswered !== null) {
          // The first frame of the dial. Its socket is the one kept.
          if (this.#rival === connection) {
            this.#keepRival();
          } else if (this.#socket === socket && this.#rival !== null) {
            const { socket: rival } = this.#rival;
            this.#rival = null;
            closeSocket(rival);
          }
          if (this.#socket === socket) {
            silence.end();
            this.#unanswered = null;
          }
        }
        const frame = event.data;
        this.#messagesReceived++;
        this.#bytesReceived += frameSize(frame);
        const receive = this.#receiving.then(async () => {
          if (this.#socket !== socket) return;
          try {
            if (!isMemoryMessageFrame(frame)) {
              throw new Error("Unsupported memory websocket frame type");
            }
            let payload: string;
            // A routed body's type, which its decode has already parsed.
            let routedType: unknown;
            const decodeStart = performance.now();
            if (this.#routedMessages) {
              const routedFrame = typeof frame === "string"
                ? frame
                : frame instanceof Blob
                ? new Uint8Array(await frame.arrayBuffer())
                : frame instanceof ArrayBuffer
                ? new Uint8Array(frame)
                : frame;
              if (this.#socket !== socket) return;
              if (
                this.#uploadCredits !== undefined &&
                typeof routedFrame !== "string" &&
                !(routedFrame.length >= 4 && routedFrame[0] === 0x6d &&
                  routedFrame[1] === 0x63 && routedFrame[2] === 0x6d &&
                  routedFrame[3] === 0x70)
              ) {
                // On a credited connection a binary frame is a compressed body
                // only if it opens with the envelope's `mcmp`, which the router
                // checks before forwarding one; any other is a router credit.
                this.#acceptUploadCredit(routedFrame);
                return;
              }
              // A streamed connection takes compressed bodies only once
              // `routedCompressionV1` was negotiated; a legacy one, from its
              // own negotiated compression.
              const decoded = await decodeRoutedFrameAsync(
                routedFrame,
                this.#routerStreaming
                  ? this.#routedCompression
                  : this.#receiveCompressionEnabled,
                this.#routedFrameSlots,
                ROUTED_HOLDINGS_LIMIT,
                this.#routedReceiveBounds,
              );
              if (decoded.body.type === "router.credit") {
                throw new Error("Unexpected text router credit");
              }
              payload = decoded.payload;
              routedType = decoded.body.type;
            } else if (this.#receiveCompressionEnabled) {
              payload = await decodeCompressedMemoryMessage(frame);
            } else {
              if (typeof frame !== "string") {
                throw new Error(
                  "Memory websocket expects text before compression negotiation",
                );
              }
              payload = frame;
            }
            logger.time(decodeStart, "receive", "decodeFrame");
            if (this.#socket !== socket) return;
            // Only a routed control is parsed again; a legacy frame is parsed
            // to find out whether it is one.
            const control = routedType === undefined
              ? parseMemoryCompressionControlMessage(payload)
              : routedType === "memory.compression"
              ? parseMemoryCompressionControlMessage(payload.slice(5))
              : null;
            if (control) {
              const pending = this.#compressionRequests.get(control.requestId);
              if (pending) {
                this.#compressionRequests.delete(control.requestId);
                const enabled = control.enabled && this.#compressionNegotiated;
                this.#sendCompressionEnabled = enabled;
                pending.resolve(enabled);
              }
              return;
            }
            const receiverStart = performance.now();
            try {
              this.#receiver(payload);
            } catch (cause) {
              reportError(cause);
            }
            logger.time(receiverStart, "receive", "dispatchPayload");
          } catch (cause) {
            if (this.#socket !== socket) return;
            // Error-level records expose decode failures to console capture.
            // Text lengths count UTF-16 code units; binary lengths count bytes.
            // Error names/messages are capped at 50/500 characters, and only
            // the immediate error cause is included.
            try {
              logger.error("receive-decode-failure", () => [
                JSON.stringify({
                  errorName: cause instanceof Error
                    ? debugStr`$short${cause.name}`
                    : typeof cause,
                  errorMessage: cause instanceof Error
                    ? debugStr`$long${cause.message}`
                    : debugStr`$long${cause}`,
                  causeName:
                    cause instanceof Error && cause.cause instanceof Error
                      ? debugStr`$short${cause.cause.name}`
                      : undefined,
                  causeMessage:
                    cause instanceof Error && cause.cause instanceof Error
                      ? debugStr`$long${cause.cause.message}`
                      : undefined,
                  frameType: typeof frame === "string"
                    ? "string"
                    : frame instanceof Blob
                    ? "Blob"
                    : frame instanceof ArrayBuffer
                    ? "ArrayBuffer"
                    : ArrayBuffer.isView(frame)
                    ? "ArrayBufferView"
                    : typeof frame,
                  frameCodeUnits: typeof frame === "string"
                    ? frame.length
                    : undefined,
                  frameBytes: frame instanceof Blob
                    ? frame.size
                    : frame instanceof ArrayBuffer || ArrayBuffer.isView(frame)
                    ? frame.byteLength
                    : undefined,
                  routed: this.#routedMessages,
                  compressionEnabled: this.#receiveCompressionEnabled,
                }),
              ]);
            } catch {
              // Diagnostics cannot prevent detaching and closing this socket.
            }
            // Tagged so the client invalidates every session's delivery: the
            // server may count the frame this transport could not decode as
            // delivered.
            const error = MemoryClient.receiveFailedError(
              "Unable to decode compressed memory websocket message",
              cause,
            );
            this.#detachSocket(error);
            this.#closeReceiver(error);
            if (socket.readyState === WebSocket.OPEN) {
              // Native clients permit only `1000` or application close codes
              // (`3000`–`4999`), so decode failures use application code `4007`.
              socket.close(4007, error.message);
            }
          }
        });
        this.#receiving = receive.catch(reportError);
      });
      // Helper for the `close` and `error` listeners. Returns whether the
      // dial goes on without this socket: as a rival that ended, as a socket
      // already replaced, or as one that had not answered and whose rival
      // now takes its place.
      const dialGoesOn = (): boolean => {
        if (this.#silence !== silence) return false;
        if (this.#rival === connection) {
          this.#rival = null;
          silence.again();
          return true;
        }
        if (this.#socket !== socket) return true;
        if (this.#rival === null) return false;
        this.#keepRival();
        silence.again();
        return true;
      };
      socket.addEventListener("close", () => {
        settled();
        if (dialGoesOn()) return;
        if (this.#socket === socket) {
          this.#detachSocket(
            new Error("Memory websocket transport closed"),
          );
          this.#closeReceiver();
        }
        if (!opened) {
          dial.reject(
            MemoryClient.connectionError(
              "memory websocket transport closed before opening",
            ),
          );
        }
      });
      socket.addEventListener("error", (event) => {
        settled();
        if (dialGoesOn()) return;
        const error = event.error instanceof Error
          ? event.error
          : new Error("memory websocket transport error");
        if (this.#socket === socket) {
          this.#detachSocket(
            new Error("Memory websocket transport failed"),
          );
          this.#closeReceiver(error);
        }
        dial.reject(MemoryClient.connectionError(error.message, error));
      }, { once: true });
    });
  }

  /** Sends a compression control after every earlier application send. */
  async #sendCompressionControl(enabled: boolean): Promise<boolean> {
    const requestId = crypto.randomUUID();
    const response = Promise.withResolvers<boolean>();
    void response.promise.catch(() => {});
    this.#compressionRequests.set(requestId, response);
    try {
      if (this.#uploadCredits !== undefined) {
        await this.send(encodeMemoryBoundary({
          type: "memory.compression",
          requestId,
          enabled,
        }));
      } else {
        const opening = this.#open();
        const send = this.#sending.then(async () => {
          const connection = await opening;
          if (this.#socket !== connection.socket) {
            throw MemoryClient.connectionError(
              "Memory websocket changed before compression control",
            );
          }
          this.#messagesSent++;
          await this.#write(
            connection,
            this.#routedMessages
              ? encodeMemoryBoundary({
                type: "memory.compression",
                requestId,
                enabled,
              })
              : encodeMemoryCompressionControlMessage({ requestId, enabled }),
          );
        });
        this.#sending = send.catch(() => {});
        await send;
      }
      return await response.promise;
    } catch (cause) {
      this.#compressionRequests.delete(requestId);
      throw cause;
    }
  }

  /**
   * Helper for `send()` and `#sendCompressionControl()`, which writes `frame`
   * to `connection`. A failed write rejects with a `ConnectionError` carrying
   * the socket's error as its cause. The transport then abandons the socket and
   * reports the loss to the close receiver itself, without waiting for the
   * socket's own close or error event, so the reconnect that replays the
   * payload always starts.
   *
   * The failure is the payload's own, made with `writeFailedError()`, only
   * when the socket was current and open: a write refused because the socket
   * is closing, or because it was already replaced, says nothing about the
   * payload.
   *
   * With `first`, `frame` is the first its payload sends, and a failure
   * before `frame` reaches the socket, such as a wait for router credit cut
   * off by a socket closed or replaced, or by credit that never came, rejects
   * marked unsent (`markUnsent()`): no server holds any of the payload.
   */
  async #write(
    connection: MemorySocketConnection,
    frame: EncodedMemoryMessage,
    credits?: RouterUploadCredits,
    first = false,
  ): Promise<void> {
    this.#bytesSent += frameSize(frame);
    // Whether `frame` has been handed to the socket.
    let handed = false;
    try {
      if (credits !== undefined) {
        // `frame` is a router record, at most `ROUTER_CHUNK_BYTES + 5` bytes,
        // the smallest window `setRoutedMessagesEnabled()` accepts, so enough
        // credit can always arrive.
        for (;;) {
          if (
            this.#socket !== connection.socket ||
            this.#uploadCredits !== credits
          ) {
            throw MemoryClient.connectionError(
              "Memory websocket changed while waiting for router credit",
            );
          }
          if (credits.outstanding + frame.length <= credits.window) break;
          // The wait ends when credit arrives or when none has for
          // `ROUTER_CREDIT_WAIT_MS`; the latter fails this write on an open
          // socket, so the catch below tags it as the payload's own failure.
          const waiter = credits.waiter ??= Promise.withResolvers<void>();
          const deadline = setTimeout(
            () =>
              waiter.reject(
                new Error(
                  "Router upload credit did not arrive within " +
                    `${ROUTER_CREDIT_WAIT_MS} ms`,
                ),
              ),
            ROUTER_CREDIT_WAIT_MS,
          );
          try {
            await waiter.promise;
          } finally {
            clearTimeout(deadline);
          }
        }
        // Charge before sending: even a synchronous peer reply must be bounded
        // by bytes already submitted on this connection.
        credits.outstanding += frame.length;
      }
      if (this.#routerStreaming) {
        const bytes = typeof frame === "string"
          ? new TextEncoder().encode(frame).length
          : frame.length;
        if (
          (connection.socket.bufferedAmount ?? 0) + bytes >
            ROUTER_NATIVE_QUEUE_BYTES
        ) {
          throw new Error("Router socket output limit");
        }
      }
      handed = true;
      if (this.#socket === connection.socket && this.#silence !== null) {
        this.#silence.wrote();
        if (this.#unanswered !== null) {
          this.#unanswered.push(frame);
          this.#feedRival(this.#silence);
        }
      }
      await connection.send(frame);
    } catch (cause) {
      const { socket } = connection;
      if (handed && this.#replaced.has(socket)) return;
      const ownFailure = this.#socket === socket &&
        socket.readyState === WebSocket.OPEN;
      const failure = () =>
        (ownFailure
          ? MemoryClient.writeFailedError
          : MemoryClient.connectionError)(
            cause instanceof Error
              ? cause.message
              : "Memory websocket write failed",
            cause,
          );
      const error = failure();
      if (this.#socket === socket) {
        this.#detachSocket(error);
        this.#closeReceiver(error);
        if (
          socket.readyState === WebSocket.CONNECTING ||
          socket.readyState === WebSocket.OPEN
        ) {
          socket.close();
        }
      }
      // The close receiver hears of the connection's loss; the payload's
      // sender also learns that none of it was written.
      throw first && !handed ? MemoryClient.markUnsent(failure()) : error;
    }
  }

  /** Accepts additive credit only for outstanding bytes on this selection. */
  #acceptUploadCredit(frame: Uint8Array): void {
    if (
      frame.length !== 8 || frame[0] !== 0x6d || frame[1] !== 0x72 ||
      frame[2] !== 0x63 || frame[3] !== 0x01
    ) {
      throw new Error("Invalid router upload credit");
    }
    const credits = this.#uploadCredits;
    const bytes = new DataView(frame.buffer, frame.byteOffset, frame.byteLength)
      .getUint32(4, false);
    if (
      credits === undefined || bytes === 0 || bytes > credits.outstanding
    ) {
      throw new Error("Invalid router upload credit");
    }
    credits.outstanding -= bytes;
    const waiter = credits.waiter;
    credits.waiter = undefined;
    waiter?.resolve();
  }

  /** Rejects the blocked upload and discards this connection's credit. */
  #clearUploadCredits(error: Error): void {
    const credits = this.#uploadCredits;
    this.#uploadCredits = undefined;
    credits?.waiter?.reject(MemoryClient.connectionError(error.message, error));
  }

  /** Rejects control requests which cannot receive an acknowledgement. */
  #rejectCompressionRequests(error: Error): void {
    for (const pending of this.#compressionRequests.values()) {
      pending.reject(error);
    }
    this.#compressionRequests.clear();
  }
}

/**
 * Build the signed `session.open` auth for a space session — the ONE
 * signing shape every session-open path shares. Extracted from
 * {@link RemoteSessionFactory} so the server-execution loopback plane
 * (serving-loop.md §1 plane (a)) opens its sessions under the SAME
 * production verification as remote clients, rather than a parallel
 * auth scheme.
 */
export async function createSignedSessionOpenAuth(
  signer: Signer,
  space: MemorySpace,
  session: SessionDescriptor,
  context: MemoryClient.SessionOpenAuthContext,
): Promise<MemoryClient.SessionOpenAuth> {
  const iat = Math.floor(Date.now() / 1000);
  const { proofs } = context;
  const prf = proofs === undefined
    ? undefined
    : await Promise.all(proofs.map((proof) => delegationCid(proof)));
  const invocation = {
    iss: signer.did(),
    cmd: "session.open",
    sub: space,
    aud: context.audience,
    args: {
      protocol: MEMORY_PROTOCOL,
      session,
    },
    challenge: context.challenge.value,
    iat,
    exp: iat + SESSION_OPEN_TTL_SECONDS,
    // The chain's CIDs, signed with the rest, bind the chain to this open
    // (04-protocol.md §4.5.1, "Proof chains").
    ...(prf === undefined ? {} : { prf }),
  };
  const signature = await signer.sign(hashOf(invocation).bytes);
  if (signature.error) {
    throw signature.error;
  }
  return {
    invocation,
    authorization: {
      // The signature travels as a `FabricBytes` -- the proper fabric form
      // for a byte sequence, which serializes to a compact `/Bytes@1` wire
      // form and round-trips faithfully. The server's `toByteArray` accepts
      // it.
      signature: new FabricBytes(signature.ok),
      // The proofs travel as issued, each signed by its own issuer.
      ...(proofs === undefined ? {} : {
        proofs: proofs.map((proof) => new FabricBytes(proof)),
      }),
    },
  };
}

/** Builds the signed `connection.auth` for `signer`, as a client sends it. */
export async function createSignedConnectionAuth(
  signer: Signer,
  context: MemoryClient.SessionOpenAuthContext,
): Promise<MemoryClient.ConnectionAuth> {
  const iat = Math.floor(Date.now() / 1000);
  if (context.deployment !== undefined) {
    return {
      statement: routedBase64(
        await routedStatementPayload({
          principal: signer.did(),
          router: context.audience,
          deployment: context.deployment,
          challenge: readRoutedHex(context.challenge.value, 32),
          iat,
          exp: Math.min(
            iat + MAX_ROUTED_LEASE_SECONDS,
            context.challenge.expiresAt - ROUTED_CHALLENGE_SECONDS +
              MAX_ROUTED_LEASE_SECONDS,
          ),
        }).sign(signer),
      ),
    };
  }
  const invocation = {
    iss: signer.did(),
    cmd: "connection.auth",
    aud: context.audience,
    args: { protocol: MEMORY_PROTOCOL },
    challenge: context.challenge.value,
    iat,
    exp: iat + CONNECTION_AUTH_LEASE_SECONDS,
  };
  const signature = await signer.sign(hashOf(invocation).bytes);
  if (signature.error) {
    throw signature.error;
  }
  return {
    invocation,
    authorization: { signature: new FabricBytes(signature.ok) },
  };
}

/** The error an aborted `signal` stands for. */
const abortReason = (signal: AbortSignal): Error =>
  signal.reason instanceof Error
    ? signal.reason
    : new Error("memory replica route replaced");

/**
 * Settles as `work` settles, or rejects with the abort reason as soon as
 * `signal` aborts, whichever comes first. `work` itself is not cancelled.
 */
const abortable = <T>(
  work: Promise<T>,
  signal: AbortSignal | undefined,
): Promise<T> => {
  if (signal === undefined) return work;
  if (signal.aborted) return Promise.reject(abortReason(signal));
  const aborted = Promise.withResolvers<never>();
  const abort = () => aborted.reject(abortReason(signal));
  signal.addEventListener("abort", abort, { once: true });
  return Promise.race([work, aborted.promise]).finally(() =>
    signal.removeEventListener("abort", abort)
  );
};

/** One session's share of a connection that holds several. */
class SharedSessionConnection implements SessionConnection {
  #closed = false;

  readonly #client: MemoryClient.Client;
  readonly #session: MemoryClient.SpaceSession;

  /** Constructs the share `session` has of `client`. */
  constructor(client: MemoryClient.Client, session: MemoryClient.SpaceSession) {
    this.#client = client;
    this.#session = session;
  }

  /** @inheritDoc */
  get serverFlags(): MemoryProtocolFlags | null {
    return this.#client.serverFlags;
  }

  /** @inheritDoc */
  get connectionState(): MemoryClient.ConnectionState {
    return this.#client.connectionState;
  }

  /** @inheritDoc */
  delivered(): Promise<void> {
    // The connection carries other spaces' sessions too; this share waits
    // only for what is held for its own.
    return this.#client.delivered(this.#session);
  }

  /** Ends the session and leaves the connection to its other sessions. */
  async close(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    await this.#session.close();
  }

  /**
   * Ends the shared connection's authentication of `principal`, which a
   * router counts against the connection until it is released.
   */
  async releasePrincipal(principal: string): Promise<void> {
    await this.#client.release(principal);
  }
}

/** A connection that the sessions of one host share. */
type SharedConnection = {
  transport: WebSocketTransport;

  /** Settles once the connection's handshake has completed. */
  client: Promise<MemoryClient.Client>;
};

/**
 * Opens memory sessions over WebSockets: one connection per space, or, with
 * shared connections on, one per host that every session on that host is
 * mounted on. Either way, no more than `MEMORY_DIALS_PER_HOST` of its sockets
 * to one host are opening at once.
 */
export class RemoteSessionFactory implements SessionFactory {
  readonly supportsAclBootstrap = true;
  #compressionEnabled = true;
  readonly #clientInfo: Readonly<ClientInfo>;
  #transports = new Set<WebSocketTransport>();
  #sharedConnections = false;

  /**
   * Whether this factory's sessions declare that their runtime names
   * instances: what `setInstanceNames()` last chose, and until then this
   * build's default.
   */
  #instanceNames = namesInstancesByDefault();

  /**
   * Whether this factory's connections take `cid:` schema documents by
   * reference: what `setSyncCidReferences()` last chose, and until then not.
   */
  #syncCidReferences = false;

  /** Transports closed so far. */
  #closedTransports = 0;

  /** What the closed transports carried, so the totals stay cumulative. */
  #closedTransportSizes: TransportSizes = {
    messagesSent: 0,
    bytesSent: 0,
    messagesReceived: 0,
    bytesReceived: 0,
  };

  /** The shared connection per storage address, while sharing is on. */
  #shared = new Map<string, SharedConnection>();

  /** Where every transport's dial waits its turn among its host's. */
  readonly #dials = new MemoryDialLimiter();

  /** Observers of `session/admissible`, as `subscribeAdmissible()` added. */
  #admissibleObservers = new Set<
    (space: MemorySpace, principal: string) => void
  >();

  /** Observers of restored connections, as `subscribeReconnected()` added. */
  #reconnectedObservers = new Set<() => void>();

  readonly #resolveAddress: (space: MemorySpace) => URL;
  readonly #defaultSigner: Signer;
  readonly #createSocket: MemorySocketFactory;

  /** Whether this factory's sessions are demand (`Options.demand` of the
   * storage manager; the memory client's `ConnectOptions.demand`). */
  readonly #demand: boolean;

  /** The chains held here, one of which a session's open presents. */
  readonly #delegations = new DelegationStore();

  constructor(
    resolveAddress: (space: MemorySpace) => URL,
    defaultSigner: Signer,
    createSocket: MemorySocketFactory = createMemorySocket,
    clientBuild?: ClientBuild,
    demand = true,
  ) {
    this.#resolveAddress = resolveAddress;
    this.#defaultSigner = defaultSigner;
    this.#clientInfo = createClientInfo(clientBuild);
    this.#createSocket = createSocket;
    this.#demand = demand;
  }

  /** @inheritDoc */
  async addDelegationChain(chain: readonly Uint8Array[]): Promise<void> {
    await this.#delegations.add(chain);
  }

  /** @inheritDoc */
  delegationChainFor(
    space: MemorySpace,
    principal: string,
  ): readonly Uint8Array[] | undefined {
    return this.#delegations.chainFor(space, principal)?.map((delegation) =>
      delegation.bytes.slice()
    );
  }

  /** Changes compression on live sessions and the default for later ones. */
  async setMessageCompressionEnabled(enabled: boolean): Promise<void> {
    this.#compressionEnabled = enabled;
    await Promise.all(
      [...this.#transports].map((transport) =>
        transport.requestMessageCompression(enabled)
      ),
    );
  }

  /** @inheritDoc */
  subscribeAdmissible(
    observer: (space: MemorySpace, principal: string) => void,
  ): () => void {
    this.#admissibleObservers.add(observer);
    return () => {
      this.#admissibleObservers.delete(observer);
    };
  }

  /** @inheritDoc */
  subscribeReconnected(observer: () => void): () => void {
    this.#reconnectedObservers.add(observer);
    return () => {
      this.#reconnectedObservers.delete(observer);
    };
  }

  /** @inheritDoc */
  setSharedConnections(enabled: boolean): void {
    this.#sharedConnections = enabled;
  }

  /** @inheritDoc */
  setInstanceNames(enabled: boolean): void {
    this.#instanceNames = enabled;
  }

  /** @inheritDoc */
  setSyncCidReferences(enabled: boolean): void {
    this.#syncCidReferences = enabled;
  }

  /** @inheritDoc */
  getSizes(): MemoryConnectionSizes {
    const sizes = {
      ...this.#closedTransportSizes,
      socketsOpen: 0,
      socketsConnecting: 0,
      bufferedAmount: 0,
    };
    for (const transport of this.#transports) {
      const carried = transport.getSizes();
      sizes.messagesSent += carried.messagesSent;
      sizes.bytesSent += carried.bytesSent;
      sizes.messagesReceived += carried.messagesReceived;
      sizes.bytesReceived += carried.bytesReceived;
      if (transport.socketOpen) sizes.socketsOpen++;
      sizes.socketsConnecting += transport.socketsConnecting;
      sizes.bufferedAmount += transport.bufferedAmount;
    }
    return {
      transports: this.#transports.size,
      transportsClosed: this.#closedTransports,
      ...sizes,
    };
  }

  /** Closes the shared connections, and with them the sessions on them. */
  async close(): Promise<void> {
    const shared = [...this.#shared.values()];
    this.#shared.clear();
    await Promise.all(shared.map(async ({ transport, client }) => {
      // The transport closes first: a dial still in progress ends with it,
      // where waiting for the dial would wait for a peer that may never
      // answer.
      await transport.close().catch(() => {});
      const connected = await client.catch(() => undefined);
      await connected?.close().catch(() => {});
    }));
  }

  /**
   * Helper for the connection paths, which relays the `session/admissible`
   * notices `client` is sent, and each time it has its connection back, to
   * this factory's observers.
   */
  #relayNotices(client: MemoryClient.Client): void {
    client.subscribeAdmissible((space, principal) => {
      for (const observer of [...this.#admissibleObservers]) {
        try {
          observer(space as MemorySpace, principal);
        } catch (cause) {
          console.error("session-admissible subscriber threw:", cause);
        }
      }
    });
    client.subscribeReconnected(() => {
      for (const observer of [...this.#reconnectedObservers]) {
        try {
          observer();
        } catch (cause) {
          console.error("reconnected subscriber threw:", cause);
        }
      }
    });
  }

  /**
   * Mounts a session on `space` as `signer`. A connection lost before its
   * first handshake completes is dialed again after the memory client's
   * reconnect backoff, up to `MEMORY_FIRST_HANDSHAKE_ATTEMPTS` handshakes in
   * all. The create then fails with `firstHandshakeFailedError()`, naming the
   * address, the attempts and the last failure; it fails at once on a
   * permanent failure, a failed mount, or an abort of `signal`.
   */
  create(
    space: MemorySpace,
    signer = this.#defaultSigner,
    mountOptions: MemoryClient.MountOptions = {},
    signal?: AbortSignal,
  ): Promise<{
    client: SessionConnection;
    session: MemoryClient.SpaceSession;
  }> {
    const principal = this.#sessionPrincipal(signer);
    return this.#sharedConnections
      ? this.#createShared(space, principal, mountOptions, signal)
      : this.#createDedicated(space, principal, mountOptions, signal);
  }

  /**
   * Helper for `create()`, which returns both authentication signers for the
   * key, and the chain the store assembles for the key at the moment of an
   * open, which the client hands back to the signer through the open's
   * context, so a reopen presents a delegation added since and leaves out
   * one that has expired. The server's capabilities select authentication
   * independently of whether the factory shares connections.
   */
  #sessionPrincipal(signer: Signer): MemoryClient.SessionPrincipal {
    return {
      did: signer.did(),
      authorizeConnection: (context) =>
        createSignedConnectionAuth(signer, context),
      authorizeSessionOpen: (space, descriptor, context) =>
        createSignedSessionOpenAuth(
          signer,
          space as MemorySpace,
          descriptor,
          context,
        ),
      proofs: (space) =>
        this.#delegations.chainFor(space, signer.did())?.map((delegation) =>
          delegation.bytes
        ),
    };
  }

  /**
   * Helper for `create()`, which mounts the session on the connection its
   * host's sessions share, dialing that connection if there is none or the
   * one there can no longer be used.
   */
  async #createShared(
    space: MemorySpace,
    principal: MemoryClient.SessionPrincipal,
    mountOptions: MemoryClient.MountOptions,
    signal?: AbortSignal,
  ): Promise<{
    client: SessionConnection;
    session: MemoryClient.SpaceSession;
  }> {
    if (signal?.aborted) throw abortReason(signal);
    const client = await this.#sharedClient(
      this.#resolveAddress(space),
      signal,
    );
    try {
      const session = await client.mount(
        space,
        mountOptions,
        principal,
        signal,
      );
      return {
        client: new SharedSessionConnection(client, session),
        session,
      };
    } catch (error) {
      throw signal?.aborted ? abortReason(signal) : error;
    }
  }

  /**
   * Helper for `#createShared()`, which returns the connected client the
   * sessions at `address` share. An abort of `signal` while the dial is in
   * progress stops this caller waiting for it; the dial itself goes on for
   * the sessions that follow, and is closed only if it fails.
   */
  async #sharedClient(
    address: URL,
    signal?: AbortSignal,
  ): Promise<MemoryClient.Client> {
    const key = address.href;
    const existing = this.#shared.get(key);
    if (existing !== undefined) {
      // A dial that fails fails every session waiting on it; a client that
      // connected and has since failed or closed is replaced.
      const client = await abortable(existing.client, signal);
      const state = client.connectionState;
      if (state === "connected" || state === "reconnecting") {
        return client;
      }
      if (this.#shared.get(key) === existing) {
        this.#shared.delete(key);
        await client.close().catch(() => {});
      }
      return await this.#sharedClient(address, signal);
    }
    const transport = new WebSocketTransport(
      toWebSocketAddress(address),
      this.#compressionEnabled,
      () => this.#retire(transport),
      this.#createSocket,
      this.#dials,
    );
    this.#transports.add(transport);
    const dialed: SharedConnection = {
      transport,
      client: MemoryClient.connect({
        transport,
        client: this.#clientInfo,
        instanceNames: this.#instanceNames,
        demand: this.#demand,
        syncCidReferences: this.#syncCidReferences,
        address: transport.address.href,
        firstHandshakeAttempts: MEMORY_FIRST_HANDSHAKE_ATTEMPTS,
      }).then((client) => {
        this.#relayNotices(client);
        return client;
      }),
    };
    this.#shared.set(key, dialed);
    // A failed dial takes its entry with it, whoever is waiting on it.
    dialed.client.catch(async () => {
      if (this.#shared.get(key) === dialed) {
        this.#shared.delete(key);
      }
      await transport.close().catch(() => {});
    });
    return await abortable(dialed.client, signal);
  }

  /** @inheritDoc */
  async serverFlags(
    space: MemorySpace,
    signal?: AbortSignal,
  ): Promise<MemoryProtocolFlags | null> {
    if (this.#sharedConnections) {
      const client = await this.#sharedClient(
        this.#resolveAddress(space),
        signal,
      );
      // A shared connection may be reconnecting, and the flags it holds are
      // then the previous server's until the new handshake is done.
      await client.restoreConnection();
      return client.serverFlags;
    }
    const transport = this.#dedicatedTransport(space);
    let client: MemoryClient.Client | undefined;
    try {
      client = await MemoryClient.connect({
        transport,
        signal,
        client: this.#clientInfo,
        instanceNames: this.#instanceNames,
        demand: this.#demand,
        syncCidReferences: this.#syncCidReferences,
      });
      return client.serverFlags;
    } finally {
      await (client?.close() ?? transport.close()).catch(() => {});
    }
  }

  /** @inheritDoc */
  async redeemInvite(
    space: MemorySpace,
    invite: { inviteId: string; code: string },
    signer?: Signer,
    signal?: AbortSignal,
  ): Promise<RedeemReceipt> {
    const transport = this.#dedicatedTransport(space);
    let client: MemoryClient.Client | undefined;
    try {
      client = await MemoryClient.connect({
        transport,
        signal,
        client: this.#clientInfo,
        instanceNames: this.#instanceNames,
        demand: this.#demand,
        syncCidReferences: this.#syncCidReferences,
        address: transport.address.href,
        firstHandshakeAttempts: MEMORY_FIRST_HANDSHAKE_ATTEMPTS,
      });
      const { session, redemption } = await client.mountRedeeming(
        space,
        invite,
        this.#sessionPrincipal(signer ?? this.#defaultSigner),
        signal,
      );
      // Ended on the server first, as a replica ends its session, so a server
      // that ends a closed session's demand does not keep it as client demand
      // after the connection goes. The caller can stop the wait for the
      // answer as it can stop the mount, and the connection closes below
      // either way.
      await abortable(session.endOnServer(), signal);
      await session.close();
      return redemption;
    } finally {
      await (client?.close() ?? transport.close()).catch(() => {});
    }
  }

  /**
   * Forgets a transport that has closed, folding what it carried into the
   * factory's totals so a closed connection's traffic stays counted.
   */
  #retire(transport: WebSocketTransport): void {
    this.#transports.delete(transport);
    this.#closedTransports++;
    const carried = transport.getSizes();
    const totals = this.#closedTransportSizes;
    totals.messagesSent += carried.messagesSent;
    totals.bytesSent += carried.bytesSent;
    totals.messagesReceived += carried.messagesReceived;
    totals.bytesReceived += carried.bytesReceived;
  }

  /**
   * Helper for `#createDedicated()` and `serverFlags()`, which makes the
   * transport of a connection for one space alone, naming the space in its
   * address.
   */
  #dedicatedTransport(space: MemorySpace): WebSocketTransport {
    const transport = new WebSocketTransport(
      toSpaceWebSocketAddress(this.#resolveAddress(space), space),
      this.#compressionEnabled,
      () => this.#retire(transport),
      this.#createSocket,
      this.#dials,
    );
    this.#transports.add(transport);
    return transport;
  }

  /**
   * Helper for `create()`, which dials a connection for this session alone,
   * naming the space in its address.
   */
  async #createDedicated(
    space: MemorySpace,
    principal: MemoryClient.SessionPrincipal,
    mountOptions: MemoryClient.MountOptions,
    signal?: AbortSignal,
  ) {
    const transport = this.#dedicatedTransport(space);
    let client: MemoryClient.Client | undefined;
    const abortError = (): Error =>
      signal?.reason instanceof Error
        ? signal.reason
        : new Error("memory replica route replaced");

    try {
      // `connect` and `mount` each refuse an aborted signal on entry, so the
      // only window this method has to check for itself is the one after the
      // mount resolves, below.
      client = await MemoryClient.connect({
        transport,
        signal,
        client: this.#clientInfo,
        instanceNames: this.#instanceNames,
        demand: this.#demand,
        syncCidReferences: this.#syncCidReferences,
        address: transport.address.href,
        firstHandshakeAttempts: MEMORY_FIRST_HANDSHAKE_ATTEMPTS,
      });
      this.#relayNotices(client);
      const closeForAbort = (): void => {
        void client?.close().catch(() => {});
      };
      signal?.addEventListener("abort", closeForAbort, { once: true });
      try {
        const session = await client.mount(
          space,
          mountOptions,
          principal,
          signal,
        );
        if (signal?.aborted) throw abortError();
        return { client, session };
      } finally {
        signal?.removeEventListener("abort", closeForAbort);
      }
    } catch (error) {
      await (client?.close() ?? transport.close()).catch(() => {});
      throw signal?.aborted ? abortError() : error;
    }
  }
}
