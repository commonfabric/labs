import {
  bundledBuild,
  comparePeerBuilds,
  normalizeBuildMarker,
} from "@commonfabric/platform/peer-build";
import { isCanonicalEd25519DID } from "@commonfabric/identity";
import type { FabricPlainObject, FabricValue } from "@commonfabric/api";
import { cloneIfNecessary, debugStr } from "@commonfabric/data-model";
import { SlotLimitError } from "@commonfabric/data-model/codec-json";
import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { getLogger } from "@commonfabric/logger";
import { maxOf } from "@commonfabric/collections/math";
import {
  isObjectNotArray,
  isPlainObject,
  unsafeObjectKeyIn,
} from "@commonfabric/js-values/types";
import { backtickQuote } from "@commonfabric/text/markdown";

import {
  type BranchCreateRequest,
  type BranchCreateResult,
  type BranchDeleteRequest,
  type BranchDeleteResult,
  type BranchInfo,
  type BranchListRequest,
  type BranchListResult,
  type BranchName,
  type BranchRestoreRequest,
  type BranchRestoreResult,
  carriesMarkedSplice,
  type ClientCommit,
  type CommitSummary,
  compatibleMemoryProtocolFlags,
  type ConnectionAuthResult,
  type ConnectionChallengeResult,
  decodeTrustedMemoryBoundary,
  DEFAULT_BRANCH,
  encodeMemoryBoundary,
  type EntityId,
  type EntityIdListOptions,
  type EntityIdListResult,
  type EntityIdLookupResult,
  type EntitySnapshot,
  type EventAttentionResolveResult,
  type GenesisRoot,
  getMemoryProtocolFlags,
  type GraphQuery,
  type GraphQueryResult,
  type HistoryListRequest,
  type HistoryListResult,
  MAX_ENTITY_ID_PAGE_SIZE,
  MAX_UNTRUSTED_MESSAGE_SLOTS,
  MEMORY_PROTOCOL,
  type MemoryProtocolFlags,
  type OperationFieldQuery,
  type OperationFieldQueryResult,
  parseMemoryProtocolFlags,
  PATTERN_LIFECYCLE_MAX_BYTES,
  type PatternLifecycleVerb,
  type PresenceJoinResult,
  type PresencePublication,
  type PresenceRecord,
  type PresenceRemoveMessage,
  type PresenceUpsertMessage,
  type ResponseMessage,
  SERVED_REQUEST_MAX_BYTES,
  type ServedRequestKind,
  type ServerMessage,
  SESSION_REPORT_TEXT_MAX,
  type SessionAdmissibleMessage,
  type SessionDescriptor,
  type SessionEffectMessage,
  type SessionHolding,
  type SessionOpenAuthMetadata,
  type SessionOpenChallenge,
  type SessionOpenResult,
  type SessionReadCeiling,
  type SessionReport,
  type SessionRevokedMessage,
  type SessionSync,
  type SpaceInviteRequest,
  type SqliteDbRef,
  type SqliteParamsWire,
  type SqliteQueryReader,
  type SqliteQueryResult,
  type SqliteQueryWireResult,
  type SqliteRegisterDiskSourceResult,
  sqliteRowFromWire,
  type ViewInterest,
  type WatchAddResult,
  type WatchSetRequest,
  type WatchSetResult,
  type WatchSpec,
} from "../v2.ts";
import type { RedeemReceipt } from "../space-invites.ts";
import { encodeGroupedCommitReads } from "./grouped-commit-reads.ts";
import {
  compressClientMessageLabels,
  expandServerMessageCommitLabels,
  hasServerMessageCommitLabelMetadata,
} from "./commit-label-table.ts";
import {
  type ClientInfo,
  createClientInfo,
  parseClientInfo,
} from "./client-info.ts";
import type { AppliedCommit } from "./engine.ts";
import { logIncomingFrame, logOutgoingFrame } from "./frame-log.ts";
import {
  MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES,
  memoryMessageFrameBytes,
} from "./message-compression.ts";
import {
  ROUTED_BODY_LIMIT,
  ROUTED_DEFAULT_SLOT_LIMIT,
  ROUTED_HOLDINGS_LIMIT,
  ROUTED_PART_BYTES,
  ROUTED_QUEUE_LIMIT,
  type RoutedRequestBounds,
} from "./routed-limits.ts";
import {
  isPresenceRoom,
  PresenceError,
  validatePresencePublication,
} from "./presence.ts";
import { parseSessionReport } from "./session-reports.ts";
import {
  expandServerMessageLabels,
  hasServerMessageLabelMetadata,
} from "./sync-label-table.ts";
import {
  assertCidReferencesWellFormed,
  fetchedSchemaDocument,
  hasServerMessageCidReferences,
  namesPrincipal,
  resolveServerMessageCidReferences,
} from "./sync-cid-references.ts";
import { containsReservedSchemaRefSubstring } from "./sync-schema-ref.ts";
import { expandServerMessageSchemas } from "./sync-schema-table.ts";
import {
  type PartLimits,
  payloadFits,
  serverMessageSync,
  splitWatchSetRequest,
  SyncPartAssembler,
  type SyncPartSession,
  wholeLimits,
} from "./message-parts.ts";
import { type ArmedTurn, armTurn } from "@commonfabric/async/turn";
import {
  lookupSchemaDocument,
  registerSchemaDocument,
} from "../../runner/src/schema-registry.ts";

/**
 * Passed to `SpaceSession.watchSetSync()` by `restore()` alone, marking the
 * watch set a restore re-establishes, which is sent without waiting for its
 * session to reopen. It is not exported, so no other caller can skip that
 * wait.
 */
const RESTORE_WATCH_SET: unique symbol = Symbol("restore watch set");

/**
 * Returned by `Client.#authenticate()` and a signed open's turn when the
 * connection they signed for is gone: the caller waits for the reconnect and
 * signs again.
 */
const STALE: unique symbol = Symbol("stale connection");

/** A mount's removable subscription to a direct renewal's complete outcome. */
type RenewalWaiter = (result: string | typeof STALE | Error) => void;

/** Thrown inside the shared authentication to settle it as `STALE`. */
const STALE_AUTHENTICATION: unique symbol = Symbol("stale authentication");

/** The error a reopen fails with when the connection drops under it. */
const connectionLostWhileRestoring = (): Error =>
  toConnectionError(
    new Error("memory connection lost while restoring the session"),
  );

/**
 * A `PatternLifecycleRefusal` raised before a request is sent, shaped as the
 * server's own refusal arrives: `.code` names the reason.
 */
const lifecycleRefusal = (code: string, message: string): Error => {
  const error = new Error(message);
  error.name = "PatternLifecycleRefusal";
  return Object.assign(error, { code });
};

/**
 * A `ServedRequestRefusal` raised before a request is sent, shaped as the
 * server's own refusal arrives: `.code` names the reason.
 */
export const servedRefusal = (code: string, message: string): Error => {
  const error = new Error(message);
  error.name = "ServedRequestRefusal";
  return Object.assign(error, { code });
};

/**
 * A `SpaceInviteRefusal` raised on the client's side, shaped as the server's
 * own refusal arrives: `.code` names the reason.
 */
export const spaceInviteRefusalError = (
  code: string,
  message: string,
): Error => {
  const error = new Error(message);
  error.name = "SpaceInviteRefusal";
  return Object.assign(error, { code });
};

/** An invitation operation a session may send: any but redemption. */
export type InviteAdministration = SpaceInviteRequest["invite"];

const logger = getLogger("memory.v2.client", {
  enabled: true,
  level: "warn",
});

/** The key a session's reference hold is filed under in its client. */
const cidReferenceHoldKey = (
  session: { readonly space: string; readonly sessionId: string },
): string => JSON.stringify([session.space, session.sessionId]);

/**
 * A session's syncs held until the schema document bodies the first of them
 * lacks have arrived, in arrival order, with the hashes whose fetch failed.
 */
type CidReferenceHold = {
  /** The session the held syncs are for. */
  readonly session: SyncPartSession;
  readonly queue: unknown[];
  readonly unresolvable: Set<string>;

  /**
   * The hashes whose bodies this hold's own space returned verified, which a
   * schema that names a principal needs before it resolves.
   */
  readonly fetched: Set<string>;

  /** The turn the next held message is handed on in, while one is armed. */
  turn?: ArmedTurn;

  /** Resolved once the hold ends, its syncs handed on or discarded. */
  readonly ended: PromiseWithResolvers<void>;
};

/**
 * Names an error by its name and message, for a log line. The message is
 * JSON-quoted: it can carry text a peer chose, such as a session id, and a
 * line break in it would read as a log record of its own.
 */
const describeError = (error: unknown): string =>
  error instanceof Error
    ? `${JSON.stringify(error.name)}: ${JSON.stringify(error.message)}`
    : JSON.stringify(String(error ?? "no error"));

export type Transport = {
  /** Whether this transport can exchange negotiated compression envelopes. */
  readonly supportsMessageCompression?: boolean;

  /** Whether bounded routed transport records can be sent. */
  readonly supportsRouterStreaming?: boolean;

  /**
   * Bounds on one message this transport carries to a direct server, when
   * tighter than the server's own, as a test's transport sets them; a watch
   * set past them is staged in parts. A routed connection's bounds come from
   * the router's `hello.ok`.
   */
  readonly messageLimits?: PartLimits;

  /**
   * Hands `payload` to the connection, opening one first when there is none.
   *
   * Rejects with an error named `ConnectionError` (see `connectionError()`)
   * when the connection was lost or could not be opened before the write was
   * confirmed. The payload may still have reached the peer, so the request
   * has no verdict either way. The client keeps a commit rejected that way
   * for replay on the next connection, so the transport must report the same
   * loss to its close receiver, which starts the reconnect that replays it;
   * `reset()` and `close()` are the exceptions, as the client calls them
   * itself. A transport that knows it wrote none of the payload, such as one
   * whose socket was replaced while the payload waited its turn, rejects
   * with `unsentConnectionError()`, so that the client knows no server holds
   * it. A transport whose write of this very payload failed on an open
   * connection rejects with `writeFailedError()` instead, so that the client
   * stops replaying a commit whose own write keeps failing. Any other
   * rejection fails the request with that error. A response that arrived
   * before the rejection answers the request instead, whatever the
   * rejection.
   */
  send(payload: string): Promise<void>;

  close(): Promise<void>;

  /**
   * Discards the current connection without disposing the transport. The next
   * send opens a fresh connection; frames and close callbacks from the
   * discarded one are ignored.
   * Reconnectable transports implement this so a failed session restoration
   * can retry the handshake on a connection that has not accepted `hello`.
   * Without it, a failed reconnect terminates the client with that failure.
   */
  reset?(): void;

  setReceiver(receiver: (payload: string) => void): void;
  setCloseReceiver?(receiver: (error?: Error) => void): void;

  /** Enables compression after a successful capability handshake. */
  setMessageCompressionEnabled?(enabled: boolean): void;

  /**
   * Selects routed envelopes and optional streaming after authentication
   * negotiation. `uploadWindow` advertises peer credit in on-wire record bytes;
   * the transport selects credits only when it supports the advertised window.
   * `frameSlots` is a positive safe integer or `null` to disable slot counting;
   * an omitted value selects the transport's default bound.
   * `compressedBodies` selects the routed compression envelope for streamed
   * bodies in both directions, once `routedCompressionV1` was negotiated.
   * `requestBounds` are the bounds on one request a streamed selection sends,
   * learned from the router's `hello.ok`: a request whose body would exceed
   * `requestBounds.raw` on the wire is rejected unsent with an error named
   * `MessageTooLargeError` (see `oversizedRequestError()`); an omitted value
   * selects the transport's default bounds. `largeMessages` says that
   * `routedLargeMessagesV1` was negotiated: the transport takes each routed
   * message it receives up to `ROUTED_LARGE_FRAME_BOUNDS`. A transport that
   * supports router streaming must honor it, since the client offers the
   * capability only over such a transport.
   */
  setRoutedMessagesEnabled?(
    enabled: boolean,
    transportVersion?: number,
    uploadWindow?: number,
    frameSlots?: number | null,
    compressedBodies?: boolean,
    requestBounds?: RoutedRequestBounds,
    largeMessages?: boolean,
  ): void;

  /**
   * Resolves once every server frame this transport held at the call has been
   * handed to the receiver, and at once when it held none or has closed.
   * Frames that arrive after the call do not extend the wait. A transport
   * that hands each frame over as it arrives holds none and leaves this out.
   */
  delivered?(): Promise<void>;
};

/**
 * The frames this process received as a server's `session/effect` push. A
 * server sends one per fan-out turn, carrying every change since its last
 * turn to the documents the session watches, so a session that has applied
 * every frame before one is current through that frame's `toSeq`. Watch
 * mutation replies, restore syncs and the client's own caught-up markers are
 * not pushes: a watch mutation reply covers only the roots it added.
 */
const pushedSyncs = new WeakSet<SessionSync>();

/**
 * Returns whether `sync` arrived as a server's `session/effect` push, and so
 * is current through its `toSeq` for a session that applied every frame
 * before it. The guarantee is the server's publication turn: a commit that
 * bypasses that turn can reach the head a push is stamped with before its
 * changes reach the push.
 */
export function isPushedSync(sync: SessionSync): boolean {
  return pushedSyncs.has(sync);
}

export type ConnectOptions = {
  /** Runtime identity attached to every session mounted on this client. */
  client?: ClientInfo;

  transport: Transport;
  signal?: AbortSignal;

  /** Where `transport` connects, named in the error of a failed connect. */
  address?: string;

  /**
   * Whether the runtime this client serves names instances (INV-16,
   * 04-protocol.md §4.1.2). When `true`, every `session.open` the client
   * sends, a reopen included, declares `instanceNames: true`, and a handshake
   * with a server that does not advertise `instanceNameMark` fails the
   * connection permanently, before any open is signed. Absent or `false`, the
   * client declares nothing and its sessions are positional.
   */
  instanceNames?: boolean;

  /**
   * Whether this client's sessions are demand (`SessionDescriptor.demand`).
   * When `false`, every `session.open` the client sends, a reopen included,
   * declares `demand: false`: no one waits on these sessions' results, so the
   * server neither serves a space for them nor keeps it served. Absent or
   * `true`, the client declares nothing and its sessions are demand.
   */
  demand?: boolean;

  /**
   * Whether this client takes `cid:` schema documents by reference
   * (`syncCidReferencesV1`; `docs/specs/content-addressed-schemas.md`,
   * "Delivery by reference"). When `true`, its `hello` advertises the
   * capability, and a server that advertises it too names the schema
   * documents its registry holds by id, leaving this client to resolve or
   * fetch their bodies. Absent or `false`, the client advertises nothing and
   * receives every body.
   */
  syncCidReferences?: boolean;

  /**
   * How many handshakes the connect may make, one when absent. Each after the
   * first follows a failed one after the reconnect backoff. A permanent
   * failure fails the connect at once, and so does any failure on a transport
   * without `reset()`, which cannot discard a failed connection to try again.
   * When more than one is allowed and every one fails, the connect rejects
   * with `firstHandshakeFailedError()`. Must be a positive safe integer.
   */
  firstHandshakeAttempts?: number;
};

/**
 * The connection states a `Client` distinguishes, one member per branch of
 * its `#ensureConnected()` guard — the decision every request passes through,
 * which reads the same fields to settle whether to proceed, to reconnect, or
 * to throw. A branch added to that guard is a member owed here.
 */
export type ConnectionState =
  | "connected"
  | "reconnecting"
  | "failed"
  | "closed";

export type MountOptions = {
  /** Require the space's complete persisted custom-root intent. */
  genesisRoot?: GenesisRoot;

  /** Require the space's sealed declared kind. */
  spaceKind?: string;

  sessionId?: string;
  seenSeq?: number;
  sessionToken?: string;

  /** See the wire `SessionDescriptor.resumeKey`. `mount()` makes one for
   * each session, replacing any a caller passes. */
  resumeKey?: string;

  /** See the wire `SessionDescriptor.resumeAttempt`. `mount()` sends 1, and
   * each reopen of the session the next number. */
  resumeAttempt?: number;

  /** The session-level delegated READ binding (OW31; see the wire
   * `SessionDescriptor.actingAs`): only the serving plane's managers set
   * it, on loopback or on the route to a space's owner; the server admits
   * it for delegating-class principals only. Carried on reopen so a route
   * replacement keeps the binding. */
  actingAs?: "space-owner";

  /** The session's declared read ceiling (the wire
   * `SessionDescriptor.readCeiling`): set by a client runtime under server
   * execution that is configured with one, and carried on every reopen so
   * a resumed session is bounded exactly as the first open was. */
  readCeiling?: SessionReadCeiling;

  /**
   * An invitation the open redeems before its grant is checked (the wire
   * `SessionDescriptor.invite`). Sent on the mount's own open and on none of
   * the session's reopens, which the grant it conferred already admits.
   */
  invite?: { inviteId: string; code: string };

  /**
   * The branch the session is of (the wire `SessionDescriptor.branch`),
   * carried on every reopen. Absent, the default branch.
   */
  branch?: BranchName;

  /**
   * Asks the server to fork `branch` when the space has none of that name
   * (the wire `SessionDescriptor.forkBranch`), carried on every reopen.
   */
  forkBranch?: true;
};

/**
 * The kind a space's genesis commit declares, as a `session.open` result
 * reported it: `kind` is absent when the genesis commit declares none, or when
 * the server does not advertise `spaceKind` and so reports none.
 */
export type DeclaredSpaceKind = { readonly kind?: string };

/**
 * What `result`, a `session.open` result, says of the kind the space's genesis
 * commit declares, or `undefined` when it says nothing either way: a result
 * for a space with no history reports no kind, whatever its genesis commit
 * will declare.
 */
function declaredSpaceKindOf(
  result: SessionOpenResult,
): DeclaredSpaceKind | undefined {
  if (result.spaceKind !== undefined) return { kind: result.spaceKind };
  return result.serverSeq > 0 ? {} : undefined;
}

export type SessionOpenAuth = {
  invocation: FabricPlainObject;
  authorization: FabricValue;
};

export type SessionOpenAuthContext = {
  challenge: SessionOpenChallenge;
  audience: string;
  /** Pinned deployment for a routed connection-auth invocation. */
  deployment?: string;
  /**
   * The proof chain this open presents, as `SessionPrincipal.proofs` gave it
   * for this open: a signed open names each proof's CID in `prf` and carries
   * the bytes as `authorization.proofs`. Absent for an open presenting none.
   */
  proofs?: readonly Uint8Array[];
};

export type SessionOpenAuthFactory = (
  space: string,
  session: SessionDescriptor,
  context: SessionOpenAuthContext,
) => Promise<SessionOpenAuth | undefined> | SessionOpenAuth | undefined;

/** Signed direct invocation/authorization, or a routed binary statement transport. */
export type ConnectionAuth = {
  invocation: FabricPlainObject;
  authorization: FabricValue;
} | { statement: string };

/** Signs a `connection.auth` over the audience and challenge in `context`. */
export type ConnectionAuthFactory = (
  context: SessionOpenAuthContext,
) => Promise<ConnectionAuth> | ConnectionAuth;

/**
 * The key a session acts as, and how that key signs. Against a server
 * advertising `connectionAuth` the key signs once per connection, whatever
 * the number of sessions mounted as it. Routed challenges require fresh signing
 * for renewal on that connection; against any other server it signs
 * each `session.open`.
 */
export type SessionPrincipal = {
  /** DID of the key. */
  readonly did: string;

  /** Signs the key's `connection.auth`. */
  readonly authorizeConnection: ConnectionAuthFactory;

  /** Signs a `session.open`, for a server that verifies only those. */
  readonly authorizeSessionOpen: SessionOpenAuthFactory;

  /**
   * The proof chain an open of a session mounted as this key presents
   * (04-protocol.md §4.5.1, "Proof chains"), asked for at every open and
   * reopen so that each presents the chain as it stands then: each
   * delegation's bytes as its issuer encoded them, root first, the last
   * one's audience being this key, or `undefined` for no chain. An open
   * naming the connection's authenticated principal carries them as
   * `authorization.proofs`; `authorizeSessionOpen` is expected to carry them
   * the same way and to name their CIDs in the signed `prf`. Absent for a
   * key that never presents one.
   */
  readonly proofs?: (space: string) => readonly Uint8Array[] | undefined;
};

/** How a session is authenticated when it opens and each time it reopens. */
export type SessionAuth = SessionOpenAuthFactory | SessionPrincipal;

/**
 * What a presence room delivers to an observer, in the order it happens. A
 * `snapshot` opens the membership and reopens it after every reconnect, each
 * time with the participant id the relay assigned for that connection; a
 * `failure` carries a refused publication or the session's termination, and
 * nothing follows the latter.
 */
export type PresenceEvent =
  | {
    kind: "snapshot";
    participantId: string;
    participants: PresenceRecord[];
  }
  | { kind: "upsert"; participant: PresenceRecord }
  | { kind: "remove"; participantId: string }
  | { kind: "failure"; error: Error };

/** One observer's membership in one presence room. */
export interface PresenceMembership {
  /** The id the relay assigned this connection in the room; changes on reconnect. */
  readonly participantId: string;

  /**
   * Replaces the record this session holds in the room, at the next
   * revision. It does not wait for the relay: a refused publication reaches
   * the observer as a `failure`. Throws a `PresenceError` for a publication
   * outside the relay's bounds, before anything is sent.
   */
  publish(publication: PresencePublication): void;

  /**
   * Ends this observer's membership. The session leaves the room once its
   * last observer has left; calling it again does nothing.
   */
  leave(): Promise<void>;
}

/**
 * What one session holds for one room: its observers, the relay's view of the
 * room as the session last applied it, and the record it last published.
 */
type PresenceRoomState = {
  room: string;
  observers: Set<(event: PresenceEvent) => void>;
  participantId: string;
  participants: Map<string, PresenceRecord>;

  /** Revision of the last publication; `0` until one is made. */
  revision: number;

  /** The last publication, republished after a reconnect. */
  publication: PresencePublication | null;

  /** Settles when the relay has responded to the current join. */
  joined: Promise<void>;
};

/**
 * A commit a session has issued and not yet seen answered, kept for replay on
 * the next connection while its outcome is unknown.
 */
type OutstandingCommit = {
  /** The commit, sent unchanged on every attempt. */
  commit: ClientCommit;

  /** Settles with the server's verdict on the commit. */
  pending: PromiseWithResolvers<AppliedCommit>;

  /**
   * The server's acceptance, once its response has arrived. The commit stays
   * outstanding until its send settles as well, which a transport may report
   * only after the frames the server sent while handling it.
   */
  applied?: AppliedCommit;

  /**
   * How many attempts failed because the commit's own write failed on an open
   * connection. The client stops replaying the commit once this reaches
   * `MAX_OWN_WRITE_FAILURES`.
   */
  writeFailures?: number;

  /**
   * Set as the commit's first send begins, and taken back where the
   * transport reports it wrote none of that send
   * ({@link isUnsentConnectionError}). Until then, a commit carrying a marked
   * splice is refused where the connection it would go out on does not
   * advertise `markedSplicesV1` ({@link isMarkedSpliceRefusal}). From then on
   * every attempt sends it unchanged, whatever the connection advertises: the
   * store may already hold it, and it tells a resend of a commit it took from
   * a new one by the commit's bytes.
   */
  sent?: true;
};

/**
 * A watch mutation's request, from its first send until its mutation has
 * applied the response or failed. A session's restore sends it again when the
 * server has not answered it (see `SpaceSession.#resendWatchRequests()`), and
 * only the response to its latest send counts.
 */
type WatchRequest<R> = {
  /**
   * Sends the request, as it stands at the time of the call. `onResponse`
   * runs as the response arrives, before anything that arrives after it.
   */
  readonly send: (onResponse: () => void) => Promise<R>;

  /** The response to the latest send. */
  response: Promise<R>;

  /**
   * The server's answer to the latest send: `undefined` while there is none,
   * which includes a send lost with its connection.
   */
  verdict: "ok" | "error" | undefined;

  /**
   * Resolves once the request has been sent again after its latest send, and
   * rejects with the session's close error if the session closes first.
   */
  resent: PromiseWithResolvers<void>;

  /**
   * How many sends failed because the request's own write failed on an open
   * connection. The request fails once this reaches `MAX_OWN_WRITE_FAILURES`.
   */
  writeFailures: number;
};

/** A `WatchRequest.resent` for a request just sent. */
const awaitResend = (): PromiseWithResolvers<void> => {
  const resent = Promise.withResolvers<void>();
  // Rejected on close whether or not the request's mutation is waiting on it.
  resent.promise.catch(() => {});
  return resent;
};

export type WatchMutationResult = {
  view: WatchView;

  /** Effects delivered before the first watch response, in wire order. */
  precedingSyncs: SessionSync[];

  sync: SessionSync;
};

const RECONNECT_BASE_DELAY_MS = 25;
const RECONNECT_MAX_DELAY_MS = 30_000;
/**
 * The least a routed `connection.auth` refused for now waits before it is
 * sent again: a router refuses one when its source's authentications pass
 * their rate, which refills over seconds, not milliseconds.
 */
const ROUTED_RETRY_FLOOR_MS = 1_000;
/**
 * How long a refused statement's challenge must still last when it is sent
 * again, by this clock: a router refuses a statement whose challenge has
 * expired by its own clock, which may run a little ahead.
 */
const ROUTED_RESEND_MARGIN_S = 5;
/** How often one refused statement is sent again before a new challenge. */
const ROUTED_RESENDS = 3;
/**
 * How many keys sign one challenge on a routed connection before the next
 * key asks for another. A router closes the connection on a challenge's
 * 65th signer by default (its `max_principals_per_challenge`), so this
 * stays well under that.
 */
const ROUTED_SIGNERS_PER_CHALLENGE = 32;
/** Marks an error a router's refusal of a routed authentication. */
const ROUTED_AUTH_REFUSAL: unique symbol = Symbol("routed auth refusal");
const RECONNECT_JITTER_RATIO = 0.2;

const reconnectDelayMs = (attempt: number): number => {
  const baseDelay = Math.min(
    RECONNECT_MAX_DELAY_MS,
    RECONNECT_BASE_DELAY_MS * 2 ** attempt,
  );
  return Math.min(
    RECONNECT_MAX_DELAY_MS,
    Math.floor(baseDelay * (1 + Math.random() * RECONNECT_JITTER_RATIO)),
  );
};

/** The error a mount fails with when its caller's `signal` has aborted. */
const mountCancelled = (signal: AbortSignal): Error =>
  signal.reason instanceof Error
    ? signal.reason
    : new Error("memory session mount cancelled");

/**
 * A statement a router refused for now: the challenge it answers, when that
 * challenge expires (unix seconds), when it was refused (milliseconds) and
 * how often it has been sent again since.
 */
type RefusedStatement = {
  context: SessionOpenAuthContext;
  signed: ConnectionAuth;
  expiresAt: number;
  at: number;
  resends: number;
};

/**
 * Whether a statement a router refused for now may be sent again: it has
 * been sent again fewer than `ROUTED_RESENDS` times, and its challenge
 * still has the margin left once the wait after the refusal is over.
 */
const resendable = (refused: RefusedStatement): boolean => {
  const sentAt = Math.max(Date.now(), refused.at + ROUTED_RETRY_FLOOR_MS);
  return refused.resends < ROUTED_RESENDS &&
    refused.expiresAt * 1000 - sentAt >= ROUTED_RESEND_MARGIN_S * 1000;
};

// The view's entity key: per scope INSTANCE where the frame names one
// (server-execution v2 stage A, OW17's wire leg — lease-holder frames
// carry `scopeKey`, and such a session may hold two instances of one
// (branch, id, scope) at once), else per scope NAME as always. An unkeyed
// frame's key text is byte-identical to before.
const watchKey = (
  branch: string,
  id: string,
  scope: string | undefined,
  scopeKey?: string,
): string => `${branch}\0${scopeKey ?? scope ?? "space"}\0${id}`;

const compareEntitySnapshot = (
  left: EntitySnapshot,
  right: EntitySnapshot,
): number =>
  left.branch.localeCompare(right.branch) ||
  (left.scope ?? "space").localeCompare(right.scope ?? "space") ||
  left.id.localeCompare(right.id);

const runWithAbortSignal = async <T>(
  signal: AbortSignal | undefined,
  fallbackMessage: string,
  start: () => T | PromiseLike<T>,
): Promise<T> => {
  const abortError = (): Error =>
    signal?.reason instanceof Error
      ? signal.reason
      : new Error(fallbackMessage);
  if (signal?.aborted) {
    throw abortError();
  }
  if (signal === undefined) {
    return await start();
  }

  const cancelled = Promise.withResolvers<never>();
  const cancel = (): void => cancelled.reject(abortError());
  signal.addEventListener("abort", cancel, { once: true });
  // A `start` that throws rejects `work`, which settles the race below.
  const work = Promise.try(start);
  if (signal.aborted) {
    cancel();
  }
  try {
    return await Promise.race([work, cancelled.promise]);
  } finally {
    signal.removeEventListener("abort", cancel);
  }
};

/** Sessions a reconnect restores at once; the rest wait for a free slot. */
export const RESTORE_CONCURRENCY = 128;

/**
 * Runs `run` on every item, at most `limit` at a time, and settles once all
 * have settled, in item order, as `Promise.allSettled` does.
 */
export async function settleBounded<T>(
  items: readonly T[],
  limit: number,
  run: (item: T) => Promise<unknown>,
): Promise<PromiseSettledResult<unknown>[]> {
  const results: PromiseSettledResult<unknown>[] = new Array(items.length);
  let next = 0;
  const lane = async () => {
    while (next < items.length) {
      const index = next++;
      try {
        results[index] = {
          status: "fulfilled",
          value: await run(items[index]),
        };
      } catch (reason) {
        results[index] = { status: "rejected", reason };
      }
    }
  };
  await Promise.all(
    Array.from({ length: Math.min(limit, items.length) }, lane),
  );
  return results;
}

/** A request awaiting its response; see {@link Client.request}. */
type PendingRequest = PromiseWithResolvers<unknown> & {
  /** Hears the response as the client handles it, before any frame after it. */
  onResponse: (response: ResponseMessage<unknown>) => void;
};

export class Client {
  #pending = new Map<string, PendingRequest>();
  #clientUpdateError: Error | undefined;
  #spaces = new Set<SpaceSession>();
  #nextRequest = 1;
  #helloPending:
    | (PromiseWithResolvers<void> & { receiveError?: Error })
    | null = null;
  #sessionOpenAuthContext: SessionOpenAuthContext | null = null;
  #serverFlags: MemoryProtocolFlags | null = null;
  readonly #clientInfo: Readonly<ClientInfo>;

  /** Whether every open declares `instanceNames: true` (`ConnectOptions`). */
  readonly #instanceNames: boolean;

  /** Whether this client's sessions are demand (`ConnectOptions`). */
  readonly #demand: boolean;

  /** Whether this client's `hello` offers `syncCidReferencesV1` (`ConnectOptions`). */
  readonly #offersCidReferences: boolean;

  #syncLabelTable = false;
  #commitLabelTable = false;
  /** Whether both peers advertised `syncPartsV1`. */
  #syncParts = false;
  /** Whether both peers advertised `syncCidReferencesV1`. */
  #syncCidReferences = false;
  /**
   * The syncs held for schema document bodies, by session
   * (`cidReferenceHoldKey()`). A session with an entry has every later sync
   * appended to it, so its frames still reach it in the order they arrived.
   */
  #cidReferenceHolds = new Map<string, CidReferenceHold>();
  /**
   * The schema document body fetches in flight on this connection, by
   * `#cidBodyFetchKey()`, each settling `true` once its body has verified and
   * registered. A frame naming a hash already being fetched from the same
   * host waits for that fetch rather than starting one. The wait is bounded
   * by this connection: every request on it is answered, or the connection
   * closes (`docs/specs/content-addressed-schemas.md`, "Delivery by
   * reference").
   */
  #cidBodyFetches = new Map<string, Promise<boolean>>();
  /**
   * The bounds one request is held to on this connection, which a commit
   * past them is refused unsent: on a routed connection, the frame cap and
   * the bytes a request may take (`routedRequestBounds()`), in parts of
   * 1 MiB; on a direct one, the server's slot limit on a client message,
   * which is the one its `hello.ok` carries (`messageSlots`) or else the
   * default.
   */
  #requestLimits: PartLimits | undefined;
  /**
   * The bounds a watch set is staged in parts to fit: `#requestLimits`,
   * except that on a routed connection a watch set goes whole only within
   * `ROUTED_QUEUE_LIMIT`, since the router reads a control message whole
   * within its own 4 MiB, whatever it advertises for other requests.
   */
  #watchSetLimits: PartLimits | undefined;
  /** The wire bound on one request on a routed connection; else undefined. */
  #requestWireBytes: number | undefined;
  /** The endpoint charges this limit after expanding grouped commit reads. */
  #messageSlots?: number;
  /** The split syncs whose last part has not arrived, by session. */
  #syncPartAssembler = new SyncPartAssembler();
  /**
   * The space and session of each pending request that names one, so that
   * its response is held with the session's split sync.
   */
  #pendingSessions = new Map<string, { space: string; sessionId?: string }>();

  /**
   * Per key, the `connection.auth` it made on the current connection,
   * settling with the principal the server admitted it as. Emptied by every
   * `hello`, since a new connection has authenticated nobody.
   */
  #authenticated = new Map<string, Promise<string>>();
  #routedSigners = new Map<string, SessionPrincipal>();

  /**
   * Per authenticated key, the timer that renews its authentication before
   * the lease the server granted runs out.
   */
  #renewals = new Map<string, ReturnType<typeof setTimeout>>();

  /**
   * The keys that have signed the challenge `#sessionOpenAuthContext` holds.
   * A challenge accepts each key once, so a key in here authenticates over a
   * challenge it asks for.
   */
  #challengeSigners = new Set<string>();
  /**
   * On a routed connection, the latest request for a challenge that is
   * still unanswered. Its challenge becomes the held one, so another key
   * that needs a challenge waits for it before asking for its own.
   */
  #challengeAsked: Promise<ConnectionChallengeResult> | undefined;
  /** Statements a router refused for now, by principal; see `#authenticate`. */
  #refusedStatements = new Map<string, RefusedStatement>();
  /**
   * Ends the wait of each mount a router has refused for now and rejects
   * the mount with the error given. `close()` calls them, and so does a
   * connection failure that is permanent. See `#holdMount`.
   */
  #heldMounts = new Set<(error: Error) => void>();

  /** Direct renewals, shared with mounts through every retriable refusal. */
  #renewing = new Map<string, Set<RenewalWaiter>>();

  /**
   * Settles once every signed `session.open` issued so far has been
   * responded to. Each one uses the connection's single current challenge
   * and receives the next, so they are issued one at a time.
   */
  #signedOpens: Promise<unknown> = Promise.resolve();

  /**
   * Counts the connections this client has opened. A signature made under
   * one count and sent under another is over a challenge of a connection
   * that is gone.
   */
  #connectionEpoch = 0;

  #reconnecting: Promise<void> | null = null;
  #cancelReconnectDelay: (() => void) | null = null;
  #connected = false;
  #closed = false;

  /**
   * The connection restarts held sessions have asked for since none was
   * held (see `restartConnection()`), and the wait the next reconnect
   * attempt makes first after one. Each restart waits longer, so a restore
   * that keeps failing cannot reopen the connection as fast as it fails.
   */
  #restarts = 0;
  #restartDelayMs = 0;

  /**
   * The error that ended reconnection, set when a reconnect handshake fails
   * for a reason retrying cannot change (a protocol-flag mismatch — the
   * transport is fundamentally incompatible). The client stops reconnecting
   * and fails every further request with it, instead of looping forever. A
   * per-session authorization denial does _not_ land here: it terminates only
   * that session (see `SpaceSession.restore()`), leaving sessions for other
   * spaces on this client alive.
   */
  #fatalError: Error | null = null;

  /**
   * The resolvers for the promise `whenStateChanged()` hands out, or `null`
   * when nobody has called since the last notification. One set serves every
   * caller waiting on the same notification, and clearing it as the client
   * notifies is what makes a caller that registers again wait for the next
   * one rather than see the notification it has just observed.
   */
  #stateChanged: PromiseWithResolvers<void> | null = null;

  /** Observers of `session/admissible`, as `subscribeAdmissible()` added. */
  #admissibleObservers = new Set<
    (space: string, principal: string) => void
  >();

  /** Observers of restored connections, as `subscribeReconnected()` added. */
  #reconnectedObservers = new Set<() => void>();

  readonly #transport: Transport;

  private constructor(
    transport: Transport,
    clientInfo: Readonly<ClientInfo>,
    instanceNames: boolean,
    offersCidReferences: boolean,
    demand: boolean,
  ) {
    this.#clientInfo = clientInfo;
    this.#instanceNames = instanceNames;
    this.#demand = demand;
    this.#offersCidReferences = offersCidReferences;
    this.#transport = transport;
    this.#transport.setReceiver((payload) => this.#onMessage(payload));
    this.#transport.setCloseReceiver?.((error) => this.#onClose(error));
  }

  static async connect(options: ConnectOptions): Promise<Client> {
    const attempts = options.firstHandshakeAttempts ?? 1;
    if (!Number.isSafeInteger(attempts) || attempts < 1) {
      throw new RangeError(
        debugStr`Invalid first handshake attempts: $quote${attempts}`,
      );
    }
    const info = options.client === undefined
      ? createClientInfo({ application: "memory", gitSha: null })
      : parseClientInfo(options.client);
    if (info === null) throw new TypeError("Invalid memory client metadata");
    const client = new Client(
      options.transport,
      Object.freeze(info),
      options.instanceNames === true,
      options.syncCidReferences === true,
      options.demand !== false,
    );
    const abortError = (): Error =>
      options.signal?.reason instanceof Error
        ? options.signal.reason
        : new Error("memory client connection cancelled");
    const closeForAbort = (): void => {
      void client.close().catch(() => {});
    };
    options.signal?.addEventListener("abort", closeForAbort, { once: true });
    try {
      if (options.signal?.aborted) throw abortError();
      if (attempts === 1) {
        await client.#hello();
      } else {
        await client.#reconnect({ attempts, address: options.address });
        if (client.#fatalError !== null) throw client.#fatalError;
      }
      if (options.signal?.aborted) throw abortError();
      // The reconnect loop ends connected, failed, or closed. A client is
      // closed only by an abort of `signal` until `connect()` returns it, and
      // the check above reports that, so this one guards that invariant.
      if (!client.#connected) {
        // deno-coverage-ignore-start -- only an abort closes it mid-connect
        throw new Error("memory client closed before its first handshake");
      }
      // deno-coverage-ignore-stop
      return client;
    } catch (error) {
      await client.close().catch(() => {});
      throw options.signal?.aborted ? abortError() : error;
    } finally {
      options.signal?.removeEventListener("abort", closeForAbort);
    }
  }

  /** The flags the SERVER advertised in its `hello.ok` (null before the first
   *  handshake). Capability keys an old server never sent parse to `false`, so
   *  optional-capability consumers fail closed by reading this. */
  get serverFlags(): MemoryProtocolFlags | null {
    return this.#serverFlags;
  }

  /**
   * Most UTF-8 bytes one request sent whole may take on the current
   * connection: the routed bound on a routed connection, and the transport's
   * own where it declares one; `undefined` before the first handshake.
   */
  get requestBytesLimit(): number | undefined {
    return this.#requestLimits === undefined
      ? undefined
      : wholeLimits(this.#requestLimits).bytes;
  }

  /**
   * Most UTF-8 bytes one request's text may take on the current connection
   * however its body is sent: on a routed connection the wire bound, since
   * text within it stays within it on the wire, compressed or not, and
   * elsewhere `requestBytesLimit`; `undefined` before the first handshake.
   * A request that cannot be refused once the transport has it, as an
   * oversized one can when it compresses poorly, is held to this.
   */
  get requestWireBytesLimit(): number | undefined {
    return this.#requestWireBytes ?? this.requestBytesLimit;
  }

  /**
   * Indicates whether `encoded`, a request encoded for the current
   * connection, fits what that connection takes in one request sent whole,
   * in bytes and in values. Everything fits before the first handshake.
   *
   * @internal For `SpaceSession`.
   */
  fitsOneRequest(encoded: string): boolean {
    return this.#requestLimits === undefined ||
      payloadFits(encoded, wholeLimits(this.#requestLimits));
  }

  /**
   * How many requests this client has sent and not yet seen answered or
   * settled: a diagnostic, since every entry is dropped when its response
   * arrives, its send is refused, or its connection closes.
   */
  get pendingRequestCount(): number {
    return this.#pending.size;
  }

  /**
   * Resolves once every server frame the transport held at the call has
   * reached this client, and every sync then held for the schema documents
   * it names has been handed on or discarded: every such sync, or with
   * `session`, only that session's, so one space's barrier does not wait on
   * another space's body fetch. What a frame goes on to do from there — a
   * response resolving, a sync frame handed to its session — is microtask
   * work after that.
   */
  async delivered(
    session?: { readonly space: string; readonly sessionId: string },
  ): Promise<void> {
    await this.#transport.delivered?.();
    const holds = session === undefined
      ? [...this.#cidReferenceHolds.values()]
      : [this.#cidReferenceHolds.get(cidReferenceHoldKey(session))].filter(
        (hold) => hold !== undefined,
      );
    await Promise.all(holds.map((hold) => hold.ended.promise));
  }

  /**
   * Calls `observer` with each `session/admissible` the server sends: the
   * space it refused `principal` on this client, which a `session.open`
   * would now be admitted to. The notice is a hint, and grants nothing until
   * a session opens. Returns the function that ends the subscription.
   */
  subscribeAdmissible(
    observer: (space: string, principal: string) => void,
  ): () => void {
    this.#admissibleObservers.add(observer);
    return () => {
      this.#admissibleObservers.delete(observer);
    };
  }

  /**
   * Calls `observer` each time the client has its connection back after
   * losing it: a reconnect has finished its handshake and restored every
   * session it holds, apart from those a retriable denial holds, which
   * restore on their own. The connection `connect()` opens is not one, and
   * neither is a reconnect attempt that fails, so a connection that keeps
   * failing calls it once per time it comes back and no oftener. Returns the
   * function that ends the subscription.
   */
  subscribeReconnected(observer: () => void): () => void {
    this.#reconnectedObservers.add(observer);
    return () => {
      this.#reconnectedObservers.delete(observer);
    };
  }

  async close(): Promise<void> {
    this.#closed = true;
    this.#connected = false;
    this.#noteStateChange();
    this.#cancelReconnectDelay?.();
    this.#cancelRenewals();
    this.#endRenewals(new Error("memory client closed"));
    this.#endHeldMounts(new Error("memory client closed"));
    this.#dropCidReferenceHolds();
    this.#rejectPending(new Error("memory client closed"));
    // Session background sends may be waiting for peer upload credit. Closing
    // the transport rejects those waits before session teardown awaits them.
    await this.#transport.close();
    await Promise.all([...this.#spaces].map((space) => space.close()));
    this.#spaces.clear();
    await this.#reconnecting?.catch(() => undefined);
  }

  async mount(
    space: string,
    options: MountOptions = {},
    auth?: SessionAuth,
    signal?: AbortSignal,
  ): Promise<SpaceSession> {
    return (await this.#mount(space, options, auth, signal)).session;
  }

  /**
   * Like `mount()`, except that the open first redeems `invite` as the
   * principal `auth` authenticates, so a principal the space's access list
   * does not name yet is admitted by the grant the invitation confers. Returns
   * the session with the redemption's receipt.
   *
   * @throws `SpaceInviteRefusal`, with the invitation service's code as
   *   `.code`, when the service refuses the redemption, or with
   *   `invite-service-unsupported`, before anything is sent, when the server
   *   does not advertise `spaceInvites`.
   */
  async mountRedeeming(
    space: string,
    invite: { inviteId: string; code: string },
    auth?: SessionAuth,
    signal?: AbortSignal,
  ): Promise<{ session: SpaceSession; redemption: RedeemReceipt }> {
    const { session, result } = await this.#mount(
      space,
      { invite },
      auth,
      signal,
    );
    if (result.invite === undefined) {
      await session.close();
      throw protocolError(
        "memory server opened the session without redeeming its invitation",
      );
    }
    return { session, redemption: result.invite };
  }

  /** Helper for `mount()`, which also returns the open's result. */
  async #mount(
    space: string,
    options: MountOptions,
    auth: SessionAuth | undefined,
    signal: AbortSignal | undefined,
  ): Promise<{ session: SpaceSession; result: SessionOpenResult }> {
    options = {
      ...options,
      ...(options.genesisRoot === undefined ? {} : {
        genesisRoot: cloneIfNecessary(options.genesisRoot, { frozen: false }),
      }),
      // The session this mount makes is the key's holder, so a caller's key
      // is replaced, and this open is its first.
      resumeKey: crypto.randomUUID(),
      resumeAttempt: 1,
    };
    let opening: Promise<{ result: SessionOpenResult }> | undefined;
    let result: SessionOpenResult;
    let answeredOnEpoch: number | undefined;
    try {
      ({ result, answeredOnEpoch } = await runWithAbortSignal(
        signal,
        "memory session mount cancelled",
        () => (opening = this.#openSession(space, options, auth, undefined, {
          signal,
        })),
      ));
      // The caller may have cancelled just as the open was answered.
      if (signal?.aborted) throw mountCancelled(signal);
    } catch (error) {
      // A cancelled mount hands out no session, so one the server opened for
      // it has no holder to close it.
      if (signal?.aborted) {
        void opening?.then(({ result: { sessionId } }) =>
          this.#closeUnheldSession(space, sessionId)
        ).catch(() => undefined);
      }
      throw error;
    }
    // A resumed session can receive `session/effect` while `openSession()`
    // awaits catch-up. Reconnect restoration routes those frames to the
    // existing `SpaceSession`; a new mount's routing entry is registered below.
    const session = new SpaceSession(
      this,
      space,
      result.sessionId,
      result.sessionToken,
      result.serverSeq,
      auth,
      signal,
      options.actingAs,
      options.readCeiling,
      options.genesisRoot,
      options.spaceKind,
      declaredSpaceKindOf(result),
      options.resumeKey,
      options.resumeAttempt,
      result.serverBuild,
      options.branch,
      options.forkBranch,
      result.accessListsEnforced === true,
    );
    this.#spaces.add(session);
    // The server answered the open on a connection the client has since
    // replaced: the reconnect restored the client's sessions without this
    // one, which is open only on the connection that is gone. It is restored
    // on the connection that is up before it is handed out.
    if (answeredOnEpoch !== undefined && this.#staleSince(answeredOnEpoch)) {
      try {
        session.handleDisconnect();
        // The mount's caller can cancel it here as it can while the open is
        // made: a host that stays down would otherwise keep a cancelled
        // mount waiting for it.
        await runWithAbortSignal(
          signal,
          "memory session mount cancelled",
          async () => {
            await this.restoreConnection();
            // A reconnect that had not yet taken stock of the client's
            // sessions when this one was registered has restored it already,
            // or holds it after a refusal for now. A held session is left to
            // the retry its hold has scheduled: a restore made here would
            // send its open again at once, ahead of the backoff the hold
            // keeps.
            if (session.restorePending && !session.held) {
              await session.restore();
            }
            // A restore that a permanent denial ended terminated the session
            // rather than failing; one a refusal for now holds is still
            // pending.
            await session.whenRestored();
          },
        );
        // The caller may have cancelled just as the restore completed, as it
        // may just as the open is answered.
        if (signal?.aborted) throw mountCancelled(signal);
      } catch (error) {
        // No caller is handed this session, so nothing else would close it.
        await session.close().catch(() => undefined);
        throw error;
      }
    }
    return { session, result };
  }

  forgetSession(session: SpaceSession): void {
    this.#spaces.delete(session);
  }

  /**
   * Refuses every later `session.open` from this client with `error`, a
   * refusal `isClientUpdateRequiredError()` recognizes, as a response that
   * carries `clientUpdateRequired` does. Once one is kept, a later one changes
   * nothing.
   *
   * @internal For `SpaceSession`.
   */
  noteClientUpdateRequired(error: Error): void {
    this.#clientUpdateError ??= error;
  }

  /**
   * Sends `message` and returns the `ok` of the server's response, or throws
   * its error. A request made while the connection is down waits for the
   * reconnect, unless `options.whileConnected` is set, in which case it
   * throws a `ConnectionError`: a request a session's restore makes would
   * otherwise wait for the reconnect that is running that restore. One made
   * with `options.epoch` throws a `ConnectionError` unless it goes on that
   * connection, whose negotiation `options.encoded`, `message` encoded for
   * it, then belongs to.
   *
   * The request settles once its send has too, which a transport may report
   * only after the server has handled the request, and so after the frames
   * the server sent while handling it. `options.onResponse` hears the
   * response as the client handles it, before any frame after it.
   *
   * `options.beforeSend` runs once the request is encoded for the connection
   * it goes out on, with nothing left that could still stop it there, so that
   * `serverFlags` and the request bounds are that connection's; it is handed
   * the encoding, and throwing stops the request, unsent, with the error
   * thrown.
   */
  async request<Result>(
    message: FabricPlainObject,
    options: {
      whileConnected?: boolean;
      epoch?: number;
      encoded?: string;
      checkNewCommitSlots?: boolean;
      onResponse?: (response: ResponseMessage<Result>) => void;
      beforeSend?: (encoded: string) => void;
    } = {},
  ): Promise<Result> {
    if (options.whileConnected === true && !this.#connected) {
      throw connectionLostWhileRestoring();
    }
    const epoch = await this.#ensureConnected();
    // A request that belongs with others on one connection, as a staged
    // watch set's parts do, is not sent on another.
    if (options.epoch !== undefined && epoch !== options.epoch) {
      throw connectionError("Memory connection changed between request parts");
    }
    // Readiness can change across the await even for an already-live transport.
    // Reject before encoding or registration so this request uses neither stale
    // negotiation nor a pending slot created after the discard's rejection sweep.
    if (this.#closed) {
      throw new Error("memory client is closed");
    }
    if (this.#fatalError !== null) throw this.#fatalError;
    if (this.#staleSince(epoch)) {
      throw connectionError(
        "Memory connection changed before request encoding",
      );
    }
    if (
      message.type === "session.open" && this.#clientUpdateError !== undefined
    ) {
      throw this.#clientUpdateError;
    }
    const requestId = message.requestId as string;
    const encoded = options.encoded !== undefined && options.epoch === epoch
      ? options.encoded
      : this.#encodeRequest(message, options.checkNewCommitSlots);
    options.beforeSend?.(encoded);
    const { onResponse } = options;
    // Set as the response arrives, which on some transports is before the
    // send settles.
    let answered = false;
    const pending: PendingRequest = Object.assign(
      Promise.withResolvers<unknown>(),
      {
        onResponse: (response: ResponseMessage<unknown>) => {
          answered = true;
          onResponse?.(response as ResponseMessage<Result>);
        },
      },
    );
    // The rejection handler below only attaches after the transport send
    // completes, and send suspends across event-loop turns on any real
    // transport — close()'s rejectPending() can fire in that window with
    // no handler attached yet, surfacing as an unhandled rejection. The
    // pre-attached no-op keeps the window closed; the await below still
    // observes the rejection.
    pending.promise.catch(() => {});
    this.#pending.set(requestId, pending);
    if (
      (this.#syncParts || this.#syncCidReferences) &&
      typeof message.space === "string"
    ) {
      const descriptor = message.session;
      const sessionId = typeof message.sessionId === "string"
        ? message.sessionId
        : isObjectNotArray(descriptor) &&
            typeof descriptor.sessionId === "string"
        ? descriptor.sessionId
        : undefined;
      this.#pendingSessions.set(requestId, {
        space: message.space,
        ...(sessionId === undefined ? {} : { sessionId }),
      });
    }
    logOutgoingFrame(message, memoryMessageFrameBytes(encoded));
    try {
      await this.#transport.send(encoded);
    } catch (error) {
      // A response that arrived before the send settled answers the request,
      // whatever the send then reports: the server has acted on it.
      if (answered) {
        // The close that reports a lost connection records a send lost with
        // it. Any other failure is recorded only here, since the request
        // itself no longer fails with it.
        if (!isConnectionError(error)) {
          logger.warn("send-failed-after-answer", () => [
            `request ${requestId} was answered before its send failed: ` +
            describeError(error),
          ]);
        }
      } else {
        // A send the transport refused outright gets no response, so its
        // entry would otherwise stay until the connection closes. A send lost
        // with its connection is settled by the close that reports the loss.
        if (!isConnectionError(error)) {
          this.#pending.delete(requestId);
          this.#pendingSessions.delete(requestId);
        }
        throw error;
      }
    }
    const result = await pending.promise as ResponseMessage<Result>;
    if (result.error) {
      const error = new Error(result.error.message);
      error.name = result.error.name;
      if (result.error.clientUpdateRequired === true) {
        Object.assign(error, { clientUpdateRequired: true });
        this.#clientUpdateError ??= error;
      }
      if (result.error.precondition !== undefined) {
        (error as Error & { precondition?: string }).precondition =
          result.error.precondition;
      }
      if (result.error.retryAfterSeq !== undefined) {
        (error as Error & { retryAfterSeq?: number }).retryAfterSeq =
          result.error.retryAfterSeq;
      }
      if (result.error.conflicts !== undefined) {
        (error as Error & { conflicts?: unknown }).conflicts =
          result.error.conflicts;
      }
      if (result.error.retriable !== undefined) {
        (error as Error & { retriable?: boolean }).retriable =
          result.error.retriable;
      }
      if (result.error.code !== undefined) {
        (error as Error & { code?: string }).code = result.error.code;
      }
      if (result.error.permanentEvidence === true) {
        (error as Error & { permanentEvidence?: true }).permanentEvidence =
          true;
      }
      if (result.error.aclRevision !== undefined) {
        (error as Error & { aclRevision?: number }).aclRevision =
          result.error.aclRevision;
      }
      if (result.error.deleted === true) {
        (error as Error & { deleted?: true }).deleted = true;
      }
      serverVerdicts.add(error);
      throw error;
    }
    return result.ok as Result;
  }

  /**
   * Sends a `session.watch.set` and returns the `ok` of its response. A set
   * whose encoding exceeds the connection's bounds, sent to a server that
   * takes a set in parts, goes as staged parts issued back to back on one
   * connection before anything else the caller sends. The server refuses a
   * part that does not follow the parts it holds, and with it the rest, so
   * the set is applied whole or not at all; the first refusal is the set's.
   * On a routed connection, a set past those bounds that the server cannot
   * take in parts is refused before anything is sent, with an error named
   * `MessageTooLargeError`, since the router would refuse it whole.
   *
   * The split reads the bounds of the connection the call is made on, so a
   * session calls this only while the client is connected. The parts go out
   * without an await, in the order the caller's other requests would be
   * issued, and a part that finds the connection replaced fails as lost with
   * it.
   *
   * @internal For `SpaceSession`.
   */
  async requestWatchSet(
    message: WatchSetRequest,
    options: { onResponse?: () => void } = {},
  ): Promise<WatchSetResult> {
    const epoch = this.#connectionEpoch;
    const encoded = this.#encodeRequest(message);
    const limits = this.#watchSetLimits;
    let parts: WatchSetRequest[] = [message];
    if (limits !== undefined && !payloadFits(encoded, wholeLimits(limits))) {
      if (this.#serverFlags?.watchSetPartsV1 === true) {
        parts = splitWatchSetRequest(message, limits);
      } else if (this.#requestWireBytes !== undefined) {
        // `#requestWireBytes` is set on a routed connection alone.
        throw oversizedWatchSetRefusal(
          memoryMessageFrameBytes(encoded),
          wholeLimits(limits),
        );
      }
    }
    if (parts.length === 1) {
      return await this.request<WatchSetResult>(message, {
        ...options,
        epoch,
        encoded,
      });
    }
    // The last part's response is the set's.
    const answers = parts.map((part, index) =>
      this.request<WatchSetResult>(part, {
        epoch,
        ...(index === parts.length - 1
          ? { onResponse: options.onResponse }
          : {}),
      })
    );
    for (const answer of answers) answer.catch(() => {});
    const results = await Promise.allSettled(answers);
    const refused = results.find((result) => result.status === "rejected");
    if (refused !== undefined) throw refused.reason;
    return (results.at(-1) as PromiseFulfilledResult<WatchSetResult>).value;
  }

  /**
   * Helper for the requests, which encodes `message` for this connection.
   * Retained requests stay inline so replay uses the next connection's
   * negotiation; only the value handed to the transport encoder is compacted.
   */
  #encodeRequest(
    message: FabricPlainObject,
    checkNewCommitSlots = false,
  ): string {
    const inline = this.#commitLabelTable
      ? compressClientMessageLabels(message)
      : message;
    if (this.#serverFlags?.groupedCommitReadsV1 === true) {
      try {
        const packed = encodeGroupedCommitReads(
          inline,
          checkNewCommitSlots ? this.#messageSlots : undefined,
        );
        if (packed !== undefined && this.fitsOneRequest(packed)) return packed;
      } catch (error) {
        if (!(error instanceof SlotLimitError)) throw error;
        throw Object.assign(
          new Error(
            `memory v2 commit not sent: expanded reads exceed the ${this.#messageSlots}-slot limit`,
          ),
          { name: "MessageTooLargeError" },
        );
      }
    }
    return encodeMemoryBoundary(inline);
  }

  /**
   * The holdings a request declares on this connection, given the ones its
   * session holds. A router and a routed toolshed close the connection on
   * a frame that names more than `ROUTED_HOLDINGS_LIMIT` holdings, and the
   * reconnect would declare the same list again, so on a routed connection
   * a longer list is cut to the limit. Declaring fewer is safe: the server
   * delivers again every document the list does not name, so the documents
   * cut are sent a second time and none is skipped. A direct server takes
   * the whole list.
   *
   * The cut has a cost beyond that second delivery. The server removes only
   * documents the list names, so a document that was cut and has since left
   * the session's watch set gets no remove: the replica keeps the value it
   * last had for it until the document is watched again. The documents cut
   * come back in the response's sync, in parts when it is too large for one
   * message (`syncPartsV1`).
   *
   * @internal For `SpaceSession`.
   */
  declarableHoldings<Holdings extends SessionHolding[] | undefined>(
    holdings: Holdings,
  ): Holdings | SessionHolding[] {
    return holdings !== undefined && holdings.length > ROUTED_HOLDINGS_LIMIT &&
        this.#sessionOpenAuthContext?.deployment !== undefined
      ? holdings.slice(0, ROUTED_HOLDINGS_LIMIT)
      : holdings;
  }

  /**
   * Ends the authentication of the key `did` on the current connection.
   * Sessions mounted as it stay open, and a later mount as it authenticates
   * again, as does a mount as it that is still under way. Sends nothing for
   * a key this connection has not authenticated.
   */
  async release(did: string): Promise<void> {
    this.#cancelRenewal(did);
    const renewal = this.#renewing.get(did);
    if (renewal !== undefined) this.#finishRenewal(did, renewal, STALE);
    this.#routedSigners.delete(did);
    this.#refusedStatements.delete(did);
    if (!this.#authenticated.delete(did)) return;
    await this.request({
      type: "connection.release",
      requestId: this.#nextRequestId(),
      principal: did,
    });
  }

  /**
   * Opens or reopens a session, authenticated as `auth` says: named as a
   * principal the connection has authenticated where the server advertises
   * `connectionAuth`, and otherwise signed for this one session. A reopen
   * that a session's restore makes sets `options.restoring`, and is then
   * rejected with a `ConnectionError` if the connection drops under it. A
   * direct mount joining a renewal waits through that renewal's retries. A
   * mount that a router refuses for now is tried again on the same
   * connection until it is admitted or refused for good, the client closes
   * or fails for good, or `options.signal` aborts. A connection that drops
   * under a request the mount has sent still fails the mount.
   *
   * Nothing else ends that wait. Some refusals for now clear only when
   * this client gives something up: a connection at its session limit, or
   * at its limit of authenticated keys, stays there while the client keeps
   * its sessions open and its keys renewed. A mount made without a signal
   * then waits until the client closes, as the runner's `createSpace` and
   * `spaceKind` do.
   */
  async openSession(
    space: string,
    mount: MountOptions,
    auth?: SessionAuth,
    holdings?: SessionHolding[],
    options: { restoring?: boolean; signal?: AbortSignal } = {},
  ): Promise<SessionOpenResult> {
    const { result } = await this.#openSession(
      space,
      mount,
      auth,
      holdings,
      options,
    );
    return result;
  }

  /**
   * Helper for `openSession()` and `#mount()`, which also returns the epoch
   * of the connection that answered the `session.open`.
   */
  async #openSession(
    space: string,
    mount: MountOptions,
    auth: SessionAuth | undefined,
    holdings: SessionHolding[] | undefined,
    options: { restoring?: boolean; signal?: AbortSignal },
  ): Promise<{ result: SessionOpenResult; answeredOnEpoch?: number }> {
    if (this.#clientUpdateError !== undefined) throw this.#clientUpdateError;
    // Set as the answer to the open arrives.
    let answeredOnEpoch: number | undefined;
    const noteAnswer = {
      onResponse: () => {
        answeredOnEpoch = this.#connectionEpoch;
      },
    };
    const session: SessionDescriptor = {
      ...mount,
      client: this.#clientInfo,
      ...(this.#instanceNames ? { instanceNames: true as const } : {}),
      ...(this.#demand ? {} : { demand: false as const }),
    };
    const whileConnected = options.restoring === true;
    // A mount made while the connection is down waits for the reconnect to
    // finish, restores included, before it joins the key's authentication
    // or the signed-open chain: joined earlier, the restores would wait for
    // it while it waited for them. A reopen is part of that reconnect and
    // fails instead when the connection drops under it.
    if (!whileConnected) {
      await this.#ensureConnected();
    }
    // Every open passes through here — a first mount and each reopen after
    // a dropped connection alike — so this is where a declared ceiling is
    // held to the server it is declared to. A server that does not
    // advertise `sessionReadCeiling` would accept the descriptor and serve
    // every query unbounded.
    const requireCapabilities = (
      proofs: readonly Uint8Array[] | undefined,
    ): void => {
      if (
        session.readCeiling !== undefined &&
        this.serverFlags?.sessionReadCeiling !== true
      ) {
        throw protocolError(
          "memory server does not record a session's read ceiling " +
            "(`sessionReadCeiling` is not among its protocol flags), so a " +
            "session declaring one cannot be bounded by it",
        );
      }
      // A server that does not know the field would open the session on
      // the default branch, and the session would write there.
      // The server forks only a branch the open names, so an open asking
      // for a fork of none would be of the default branch, and write there.
      if (
        session.forkBranch === true &&
        (session.branch === undefined || session.branch === DEFAULT_BRANCH)
      ) {
        throw protocolError(
          "a session that asks for its branch to be forked names the branch",
        );
      }
      if (session.branch !== undefined && this.serverFlags?.branches !== true) {
        throw protocolError(
          "memory server does not open a session on a branch (`branches` " +
            "is not among its protocol flags)",
        );
      }
      if (
        session.genesisRoot !== undefined &&
        this.serverFlags?.genesisRoot !== true
      ) {
        throw protocolError(
          "memory server does not support a custom root intent",
        );
      }
      if (
        session.spaceKind !== undefined && this.serverFlags?.spaceKind !== true
      ) {
        throw protocolError(
          "memory server does not seal a space's declared kind",
        );
      }
      // A server that does not know the field would open, or refuse, the
      // session without redeeming anything.
      if (
        session.invite !== undefined && this.serverFlags?.spaceInvites !== true
      ) {
        throw spaceInviteRefusalError(
          "invite-service-unsupported",
          "memory server does not redeem invitations on `session.open`",
        );
      }
      // A server admitting no chain refuses an open presenting one, so a
      // key holding a chain is told here rather than refused there.
      if (
        proofs !== undefined && this.serverFlags?.sessionOpenProofs !== true
      ) {
        throw protocolError(
          "memory server does not admit a session.open proof chain " +
            "(`sessionOpenProofs` is not among its protocol flags), so a " +
            "session presenting one cannot act under it",
        );
      }
    };
    // A mount whose caller has cancelled it sends nothing more.
    const requireUncancelled = (): void => {
      if (options.signal?.aborted) throw mountCancelled(options.signal);
    };
    // The refusals for now a mount has waited after; see `#holdMount`.
    let refusals = 0;
    // A drop while an open is being signed leaves it with a challenge of
    // the connection that is gone. A reopen fails then, for its reconnect
    // to retry; a mount waits for the reconnect and signs again.
    for (;;) {
      // Checked each round: a round after the first follows a reconnect or
      // a held mount's wait. The caller may have cancelled the mount
      // meanwhile, and the next connection's server may advertise other
      // capabilities than the one the first round was checked against.
      requireUncancelled();
      // The chain as it stands for this round's open, asked for once so the
      // capability check and the open it admits see the same chain.
      const proofs = typeof auth === "object"
        ? auth.proofs?.(space)
        : undefined;
      requireCapabilities(proofs);
      if (
        typeof auth === "object" && this.serverFlags?.connectionAuth === true
      ) {
        try {
          // Direct mounts share the renewal's outcome, including its
          // backoff, rather than one authentication attempt's response.
          const renewal = whileConnected
            ? undefined
            : this.#renewing.get(auth.did);
          const principal = await (renewal === undefined
            ? this.#authenticate(auth, whileConnected)
            : this.#waitForRenewal(renewal, options.signal));
          if (principal !== STALE) {
            requireUncancelled();
            // The chain rides outside any signature here: the connection
            // authenticated the key, and each proof carries its own.
            const result = await this.request<SessionOpenResult>({
              type: "session.open",
              requestId: this.#nextRequestId(),
              space,
              principal,
              session,
              ...(proofs === undefined ? {} : {
                authorization: {
                  proofs: proofs.map((proof) =>
                    new FabricBytes(proof)
                  ),
                },
              }),
              ...(holdings !== undefined
                ? { holdings: this.declarableHoldings(holdings) }
                : {}),
            }, { whileConnected, ...noteAnswer });
            return { result, answeredOnEpoch };
          }
        } catch (error) {
          // A router's refusal for now passes without a new connection,
          // whether of a challenge for the key, of its statement or of the
          // open: a source's authentication rate refills, and a toolshed
          // that is down or restarting comes back. A reopen fails here, and
          // its session holds and tries again. Nothing does that for a
          // mount, whose caller would be told the space failed to open, so
          // a mount is held here instead: it waits, then goes round again
          // on this connection, as often as it takes, since a held session
          // has no limit either. `#authenticate` then sends the statement
          // it kept, or signs a new challenge once that statement may not
          // be sent again. If the connection drops while the mount waits,
          // the next round waits for the reconnect and starts over; a drop
          // under a request the mount has sent fails it, as it does any
          // mount. A direct server's denial goes to the caller.
          if (
            whileConnected || !isRetriableAuthorizationError(error) ||
            this.#sessionOpenAuthContext?.deployment === undefined
          ) throw error;
          await this.#holdMount(refusals++, options.signal);
          continue;
        }
        await this.#ensureConnected();
        continue;
      }
      const sign = typeof auth === "object" ? auth.authorizeSessionOpen : auth;
      const opened = this.#signedOpens.then(
        async (): Promise<SessionOpenResult | typeof STALE> => {
          if (!this.#connected) {
            if (whileConnected) throw connectionLostWhileRestoring();
            return STALE;
          }
          const epoch = this.#connectionEpoch;
          // A mount its caller has cancelled gives up its turn here. One
          // cancelled while it waited asks for no signature and sends
          // nothing. One cancelled while its signer holds the turn stops
          // waiting for the signer, which if it never returned would keep
          // every later signed open waiting; whatever it returns after that
          // is used for nothing.
          const signed = await runWithAbortSignal(
            options.signal,
            "memory session mount cancelled",
            () =>
              sign?.(space, session, {
                ...this.sessionOpenAuthContext(),
                ...(proofs === undefined ? {} : { proofs }),
              }),
          );
          // The caller may have cancelled just as the signer returned.
          requireUncancelled();
          if (this.#staleSince(epoch)) {
            if (whileConnected) throw connectionLostWhileRestoring();
            return STALE;
          }
          const result = await this.request<SessionOpenResult>({
            type: "session.open",
            requestId: this.#nextRequestId(),
            space,
            session,
            ...(signed ? signed : {}),
            ...(holdings !== undefined ? { holdings } : {}),
          }, { whileConnected, ...noteAnswer });
          // The next challenge an answer carries is its connection's: one
          // answered on a connection since replaced has none for this one.
          if (!this.#staleSince(epoch)) {
            this.#updateSessionOpenAuthContext(result.sessionOpen);
          }
          return result;
        },
      );
      this.#signedOpens = opened.catch(() => undefined);
      const result = await opened;
      if (result === STALE) {
        await this.#ensureConnected();
        continue;
      }
      return { result, answeredOnEpoch };
    }
  }

  /**
   * Helper for `openSession()`, which waits before a mount tries again
   * after a router's refusal for now. `refusals` counts the refusals the
   * mount has already waited after. The wait is the reconnect backoff for
   * that count on top of a second, so mounts refused together do not all
   * try again in the same millisecond. The wait ends early, and rejects,
   * when the client closes or fails for good or when `signal` aborts, so no
   * timer outlives any of those.
   */
  #holdMount(refusals: number, signal?: AbortSignal): Promise<void> {
    if (this.#closed) return Promise.reject(new Error("memory client closed"));
    if (this.#fatalError) return Promise.reject(this.#fatalError);
    if (signal?.aborted) return Promise.reject(mountCancelled(signal));
    return new Promise<void>((resolve, reject) => {
      const settle = (error?: Error): void => {
        clearTimeout(timer);
        this.#heldMounts.delete(settle);
        signal?.removeEventListener("abort", abort);
        if (error === undefined) resolve();
        else reject(error);
      };
      const abort = (): void => settle(mountCancelled(signal!));
      const timer = setTimeout(
        () => settle(),
        ROUTED_RETRY_FLOOR_MS + reconnectDelayMs(refusals),
      );
      this.#heldMounts.add(settle);
      signal?.addEventListener("abort", abort, { once: true });
    });
  }

  /** Ends the wait of every held mount and rejects each with `error`. */
  #endHeldMounts(error: Error): void {
    for (const end of [...this.#heldMounts]) end(error);
  }

  /**
   * Whether work begun under connection `epoch` belongs to a connection that
   * dropped or was replaced while the work was suspended.
   */
  #staleSince(epoch: number): boolean {
    return !this.#connected || this.#connectionEpoch !== epoch;
  }

  isConnected(): boolean {
    return this.#connected;
  }

  /**
   * The state this client is in now, decided in the branch order
   * `#ensureConnected()` uses. Reading `#connected` before falling through to
   * `reconnecting` is what makes this agree with `isConnected()` across the
   * window a successful reconnect opens, where the handshake has already
   * marked the client connected while the reconnect it belongs to is still in
   * flight.
   *
   * The agreement stops there rather than holding in general. A `close()`
   * landing while a handshake continuation is queued leaves `#connected` true
   * under `#closed`, and this reports `closed` where `isConnected()` reports
   * `true`. Where they differ, this is the accurate one.
   */
  get connectionState(): ConnectionState {
    if (this.#closed) return "closed";
    if (this.#fatalError) return "failed";
    if (this.#connected) return "connected";
    return "reconnecting";
  }

  /**
   * Resolves the next time the client settles its connection state, which is
   * usually a change to `.connectionState` and sometimes is not. A caller
   * waits on that instead of registering and removing a listener:
   *
   * ```js
   * while (client.connectionState !== desired) {
   *   await client.whenStateChanged();
   * }
   * ```
   *
   * That loop reads the getter and calls this in one synchronous step, which
   * is what stops a change slipping between the two. A caller that awaits
   * anything else in between can miss one.
   *
   * It yields no value, deliberately: the state can move again between the
   * resolution and the caller resuming, so anything handed over would be
   * stale by construction. Giving up on a reconnect shows it concretely. The
   * reconnect loop's catch settles on `reconnecting` and notifies, then
   * records a permanent failure in the same synchronous block, so a waiter
   * resuming on a microtask reads `failed` — the state when it looks, not
   * the one that held when it was woken.
   *
   * A wakeup carrying no change is harmless for the same reason: the loop
   * re-tests and waits again. Calling `close()` on a closed client is one.
   *
   * The bound on it: `closed` is the one state nothing follows. Closing an
   * already-closed client still wakes a waiter, which reads `closed` again,
   * so a loop waiting for any other state never leaves. `failed` is left
   * only by `close()`, never by a reconnect. Test for both rather than
   * waiting through them.
   */
  whenStateChanged(): Promise<void> {
    this.#stateChanged ??= Promise.withResolvers<void>();
    return this.#stateChanged.promise;
  }

  /**
   * The `session.open` metadata of the last `hello.ok`. Every client
   * `connect()` returns has one, since a `hello.ok` without it fails the
   * handshake; before that it throws the error that handshake would.
   */
  sessionOpenAuthContext(): SessionOpenAuthContext {
    return this.#sessionOpenAuthContext ??
      requireSessionOpenAuthMetadata(undefined);
  }

  #updateSessionOpenAuthContext(sessionOpen: unknown): void {
    this.#sessionOpenAuthContext = requireSessionOpenAuthMetadata(sessionOpen);
    this.#challengeSigners.clear();
  }

  /**
   * Helper for `mount()`, which ends a session the server holds on this
   * connection and no `SpaceSession` stands for. A server that does not
   * advertise `sessionClose` keeps it until the connection closes.
   */
  async #closeUnheldSession(space: string, sessionId: string): Promise<void> {
    if (
      this.#closed || !this.#connected ||
      this.serverFlags?.sessionClose !== true
    ) return;
    await this.request({
      type: "session.close",
      requestId: this.#nextRequestId(),
      space,
      sessionId,
    });
  }

  /**
   * Helper for `openSession()`, which authenticates the key of `principal`
   * on the current connection unless it already has, or is about to have.
   * Every caller naming one key waits for the same `connection.auth`, whose
   * requests are made `whileConnected` if the first of those callers asks.
   */
  async #authenticate(
    principal: SessionPrincipal,
    whileConnected: boolean,
    freshChallenge = false,
    routedChallenge?: SessionOpenAuthContext["challenge"],
  ): Promise<string | typeof STALE> {
    this.#routedSigners.set(principal.did, principal);
    // A connection that is down holds the challenge of the one that is
    // gone, and its authentications too: `#authenticated` is emptied by the
    // next hello, which a reconnect may put off, so this is tested before
    // the map is read. A key found there meanwhile is one the next
    // connection has not authenticated.
    if (!this.#connected) {
      if (whileConnected) throw connectionLostWhileRestoring();
      return STALE;
    }
    const existing = this.#authenticated.get(principal.did);
    if (existing !== undefined) {
      try {
        return await existing;
      } catch (error) {
        // The authentication tells the caller that began it that the
        // connection is gone with this signal, which that caller reads as
        // `STALE`. A caller that waited for it reads it the same way.
        if (error !== STALE_AUTHENTICATION) throw error;
        if (whileConnected) throw connectionLostWhileRestoring();
        return STALE;
      }
    }
    const epoch = this.#connectionEpoch;
    const held = this.sessionOpenAuthContext();
    const renewal = this.#renewing.get(principal.did);
    // The server refuses a challenge that has expired, and one this key has
    // already signed, so either case takes a challenge of its own. The
    // expiry is read by this clock, which may lag the server's: a direct
    // server's refusal marked retriable is answered once with a challenge
    // asked for outright.
    // A statement a router refused for now was refused before its
    // challenge was spent, so a pushed challenge aside, it is sent again
    // while that challenge lasts, a second or more after the refusal,
    // rather than asking for one challenge after another.
    const refused = routedChallenge === undefined &&
        held.deployment !== undefined
      ? this.#refusedStatements.get(principal.did)
      : undefined;
    let resend = refused !== undefined && resendable(refused);
    // Whether this key may sign the challenge `context` holds: it has not
    // signed it, the challenge has not expired, and on a routed connection
    // it has signers to spare. A key that takes it is added to its signers.
    const takes = (context: SessionOpenAuthContext): boolean => {
      if (
        this.#challengeSigners.has(principal.did) ||
        context.challenge.expiresAt <= Math.floor(Date.now() / 1000) ||
        (context.deployment !== undefined &&
          this.#challengeSigners.size >= ROUTED_SIGNERS_PER_CHALLENGE)
      ) return false;
      this.#challengeSigners.add(principal.did);
      return true;
    };
    const needsChallenge = !resend &&
      (routedChallenge !== undefined || freshChallenge || !takes(held));
    const authenticated = (async () => {
      let context: SessionOpenAuthContext;
      let signed: ConnectionAuth;
      // A drop while the key signed, or while a refused statement waited,
      // leaves the signature over a challenge of the connection that is
      // gone; `hello` has emptied the map, so the next caller starts over on
      // the new connection.
      const requireCurrentConnection = (): void => {
        if (!this.#staleSince(epoch)) return;
        if (whileConnected) throw connectionLostWhileRestoring();
        throw STALE_AUTHENTICATION;
      };
      if (resend) {
        const wait = refused!.at + ROUTED_RETRY_FLOOR_MS - Date.now();
        if (wait > 0) {
          await new Promise((r) => setTimeout(r, wait));
          // Checked here as well as below: a statement that may no longer
          // be sent would otherwise ask the next connection for a
          // challenge that this authentication then throws away.
          requireCurrentConnection();
        }
        // The wait may have taken longer than asked; the challenge is
        // checked again before the statement goes.
        resend = resendable(refused!);
      }
      /** `held` with `challenge` in place of its own. */
      const over = (
        challenge: SessionOpenAuthContext["challenge"],
      ): SessionOpenAuthContext => ({
        audience: held.audience,
        ...(held.deployment === undefined
          ? {}
          : { deployment: held.deployment }),
        challenge,
      });
      const ask = () =>
        this.request<ConnectionChallengeResult>({
          type: "connection.challenge",
          requestId: this.#nextRequestId(),
        }, { whileConnected });
      // On a routed connection a challenge asked for outright becomes the
      // held one, with this key its first signer, so the keys that follow
      // sign it too. A router allows a connection 16 unexpired challenges,
      // and a client that opens spaces as many new keys would otherwise
      // ask for one each. A key that needs a challenge while another key's
      // request for one is unanswered waits for that one and signs it if
      // it may. A renewal still asks for its own, without waiting.
      const shared = async (): Promise<SessionOpenAuthContext> => {
        for (;;) {
          const asking = freshChallenge ? undefined : this.#challengeAsked;
          if (asking !== undefined) {
            try {
              await asking;
            } catch (error) {
              // Lost with its connection, which is not a refusal of this
              // key: the caller waits for the next connection.
              requireCurrentConnection();
              throw error;
            }
            requireCurrentConnection();
            const current = this.sessionOpenAuthContext();
            if (takes(current)) return current;
            continue;
          }
          const asked = ask();
          this.#challengeAsked = asked;
          let challenge: SessionOpenAuthContext["challenge"];
          try {
            ({ challenge } = await asked);
          } finally {
            if (this.#challengeAsked === asked) {
              this.#challengeAsked = undefined;
            }
          }
          requireCurrentConnection();
          const context = over(challenge);
          this.#sessionOpenAuthContext = context;
          this.#challengeSigners = new Set([principal.did]);
          return context;
        }
      };
      if (resend) {
        ({ context, signed } = refused!);
      } else {
        context = routedChallenge !== undefined
          ? over(routedChallenge)
          : !needsChallenge && refused === undefined
          ? held
          : held.deployment !== undefined
          ? await shared()
          : over((await ask()).challenge);
        signed = await principal.authorizeConnection(context);
      }
      requireCurrentConnection();
      try {
        const result = await this.request<ConnectionAuthResult>({
          type: "connection.auth",
          requestId: this.#nextRequestId(),
          ...signed,
        }, { whileConnected });
        this.#refusedStatements.delete(principal.did);
        this.#scheduleRenewal(principal, epoch, result.expiresAt);
        // A restore can authenticate during renewal backoff. Its success
        // replaces the retry timer, so it must also release the mounts
        // waiting for that renewal's outcome.
        if (renewal !== undefined && !this.#staleSince(epoch)) {
          this.#finishRenewal(principal.did, renewal, result.principal);
        }
        return result.principal;
      } catch (error) {
        if (
          context.deployment !== undefined &&
          isRetriableAuthorizationError(error) && !this.#staleSince(epoch)
        ) {
          this.#refusedStatements.set(principal.did, {
            context,
            signed,
            expiresAt: context.challenge.expiresAt,
            at: Date.now(),
            resends: resend ? refused!.resends + 1 : 0,
          });
        } else this.#refusedStatements.delete(principal.did);
        throw error;
      }
    })();
    this.#authenticated.set(principal.did, authenticated);
    try {
      return await authenticated;
    } catch (error) {
      if (this.#authenticated.get(principal.did) === authenticated) {
        this.#authenticated.delete(principal.did);
      }
      if (error === STALE_AUTHENTICATION) return STALE;
      if (
        renewal !== undefined &&
        this.#renewing.get(principal.did) === renewal &&
        !this.#staleSince(epoch) &&
        error instanceof Error && isPermanentAuthorizationError(error)
      ) {
        this.#finishRenewal(principal.did, renewal, error);
      }
      // A router's refusal for now, of the statement or of a challenge for
      // it, passes over seconds: a held restore waits a second or more after
      // it, as a renewal does; see `#holdRestore`.
      if (
        held.deployment !== undefined && isRetriableAuthorizationError(error)
      ) {
        (error as { [ROUTED_AUTH_REFUSAL]?: true })[ROUTED_AUTH_REFUSAL] = true;
      }
      // A router's refusal for now is answered by sending the statement
      // again later, not by a new challenge now.
      if (
        !needsChallenge && held.deployment === undefined &&
        isRetriableAuthorizationError(error) && !this.#staleSince(epoch)
      ) {
        return await this.#authenticate(principal, whileConnected, true);
      }
      throw error;
    }
  }

  /**
   * Helper for `#authenticate()`, which arms the renewal of `principal`'s
   * authentication ahead of `expiresAt`, the unix second its lease runs out
   * at: two minutes ahead, or halfway through a lease shorter than four. A
   * renewal signs a challenge asked for outright, since the one held may be
   * one the key has signed. A renewal the server refuses for good ends the
   * sessions mounted as the key, as a refused reopen ends a session.
   */
  #scheduleRenewal(
    principal: SessionPrincipal,
    epoch: number,
    expiresAt: number,
  ): void {
    const leaseMs = expiresAt * 1000 - Date.now();
    this.#armRenewal(
      principal,
      epoch,
      0,
      Math.max(0, leaseMs - Math.min(120_000, leaseMs / 2)),
    );
  }

  /**
   * Arms another attempt at authenticating `principal` after the server
   * refused one for now: a renewal, or the answer to a pushed challenge.
   * `attempt` counts those refusals from 1. The attempt waits the reconnect
   * backoff for that count, on top of a second against a router, whose
   * refusal for now passes over seconds. The backoff is added to the second
   * and not capped below by it, so its jitter is kept and keys refused
   * together do not all try again in the same millisecond.
   *
   * It arms nothing when the connection of `epoch` is gone, since the next
   * connection authenticates the key itself, or when a renewal is already
   * armed for the key. An authentication admitted after the refused one
   * began arms that renewal, and replacing it with a retry would leave the
   * admitted lease without one.
   */
  #retryRenewal(
    principal: SessionPrincipal,
    epoch: number,
    attempt: number,
  ): void {
    if (this.#staleSince(epoch) || this.#renewals.has(principal.did)) return;
    // A router's refusal for now passes over seconds; a direct server's
    // retries at the reconnect backoff.
    const floor = this.#sessionOpenAuthContext?.deployment === undefined
      ? 0
      : ROUTED_RETRY_FLOOR_MS;
    this.#armRenewal(
      principal,
      epoch,
      attempt,
      floor + reconnectDelayMs(attempt - 1),
    );
  }

  /**
   * Sets the timer that authenticates `principal` again after `delayMs`.
   * Attempt 0 renews a lease; a later attempt follows a refusal for now.
   * It sets none for a key released since its authentication began, whether
   * that authentication was then admitted or refused for now: a released
   * key is not kept authenticated.
   */
  #armRenewal(
    principal: SessionPrincipal,
    epoch: number,
    attempt: number,
    delayMs: number,
  ): void {
    if (!this.#routedSigners.has(principal.did)) return;
    this.#cancelRenewal(principal.did);
    // A close, a failure for good and the next hello cancel the timer. A
    // drop does not: a renewal that falls due while the connection is down
    // finds it down in `#authenticate()`, which sends nothing then.
    const timer = setTimeout(() => {
      this.#renewals.delete(principal.did);
      // A first attempt replaces the authentication whose lease is running
      // out. A retry has nothing to replace. The refused attempt's entry is
      // gone, and an authentication admitted since then armed its own
      // renewal, which cancelled this timer or, if it was armed first, kept
      // `#retryRenewal` from arming this one. So an entry found here is
      // another caller's and still under way, and the retry waits for it:
      // replacing it would send the key's statement twice, and a router
      // closes the connection on a second statement for a challenge it has
      // accepted.
      if (attempt === 0) {
        this.#authenticated.delete(principal.did);
        // The authentication replaced may be one still under way, sending
        // a statement kept from a refusal for now. Dropping that statement
        // makes this renewal sign a challenge of its own, as a lease's
        // renewal always does, where it would send the kept one again
        // beside the copy that is unanswered.
        this.#refusedStatements.delete(principal.did);
      }
      if (
        this.#sessionOpenAuthContext?.deployment === undefined &&
        !this.#renewing.has(principal.did)
      ) {
        this.#renewing.set(principal.did, new Set());
      }
      const renewal = this.#renewing.get(principal.did);
      const finish = (result: string | typeof STALE | Error): void => {
        if (renewal === undefined) return;
        this.#finishRenewal(principal.did, renewal, result);
      };
      void this.#authenticate(principal, false, true).then(finish, (error) => {
        // A renewal refused for now is tried again after a backoff, so the
        // grant does not lapse and leave the principal's opens to a final
        // denial.
        if (isRetriableAuthorizationError(error)) {
          this.#retryRenewal(principal, epoch, attempt + 1);
          return;
        }
        finish(error instanceof Error ? error : new Error(String(error)));
        if (renewal !== undefined || !isPermanentAuthorizationError(error)) {
          return;
        }
        for (const session of [...this.#spaces]) {
          if (session.principal === principal.did) {
            session.handleConnectionFailure(error);
          }
        }
      });
    }, delayMs);
    this.#renewals.set(principal.did, timer);
  }

  #cancelRenewal(did: string): void {
    const timer = this.#renewals.get(did);
    if (timer !== undefined) {
      clearTimeout(timer);
      this.#renewals.delete(did);
    }
  }

  #cancelRenewals(): void {
    for (const timer of this.#renewals.values()) clearTimeout(timer);
    this.#renewals.clear();
  }

  /** Waits for a direct renewal, removing the mount's waiter on cancellation. */
  #waitForRenewal(
    renewal: Set<RenewalWaiter>,
    signal?: AbortSignal,
  ): Promise<string | typeof STALE> {
    if (signal?.aborted) return Promise.reject(mountCancelled(signal));
    return new Promise((resolve, reject) => {
      const settle: RenewalWaiter = (result) => {
        renewal.delete(settle);
        signal?.removeEventListener("abort", abort);
        if (result instanceof Error) reject(result);
        else resolve(result);
      };
      const abort = () => settle(mountCancelled(signal!));
      renewal.add(settle);
      signal?.addEventListener("abort", abort, { once: true });
    });
  }

  /** Delivers one renewal's outcome without removing a replacement renewal. */
  #finishRenewal(
    did: string,
    renewal: Set<RenewalWaiter>,
    result: string | typeof STALE | Error,
  ): void {
    if (this.#renewing.get(did) === renewal) {
      this.#renewing.delete(did);
      // The refusal applies to the key's lease even when a restore, rather
      // than the renewal timer, made the authentication attempt.
      if (result instanceof Error && isPermanentAuthorizationError(result)) {
        this.#cancelRenewal(did);
        for (const session of [...this.#spaces]) {
          if (session.principal === did) {
            session.handleConnectionFailure(result);
          }
        }
      }
    }
    for (const settle of renewal) settle(result);
  }

  /** Settles direct renewal waiters when their connection ends or is replaced. */
  #endRenewals(error?: Error): void {
    for (const [did, renewal] of this.#renewing) {
      this.#finishRenewal(did, renewal, error ?? STALE);
    }
  }

  /**
   * Discards the connection after a receive failure or a held session's
   * retried restore fails with `error`: every session restores on the next
   * connection, after a backoff that grows with each restart until no
   * session is held.
   *
   * @internal For `SpaceSession`.
   */
  restartConnection(error: Error): void {
    // A closed or failed client is never connected.
    if (!this.#connected) return;
    logger.warn("connection-restart", () => [
      "discarding the connection, and every session's requests in flight " +
      `on it, after a held session's retried restore failed: ` +
      describeError(error),
    ]);
    if (!this.#discardConnection(error)) return;
    this.#restartDelayMs = reconnectDelayMs(this.#restarts++);
    // A discarded connection reports no close, so the reconnect starts here.
    void this.#reconnect().catch(() => undefined);
  }

  /**
   * Notes that a session's hold ended other than by a drop: it reopened, or
   * it closed, ended or lost its route. Once no session is held, restarts
   * back off from the start again.
   *
   * @internal For `SpaceSession`.
   */
  noteHoldEnded(): void {
    if (![...this.#spaces].some((session) => session.held)) this.#restarts = 0;
  }

  /**
   * Waits for the transport handshake and restoration of existing sessions,
   * except those a retriable denial holds: each restores on its own.
   */
  async restoreConnection(): Promise<void> {
    await this.#ensureConnected();
    await this.#reconnecting;
  }

  async #hello(): Promise<void> {
    this.#endRenewals();
    this.#syncLabelTable = false;
    this.#commitLabelTable = false;
    this.#syncParts = false;
    this.#syncCidReferences = false;
    this.#dropCidReferenceHolds();
    this.#syncPartAssembler.clear();
    this.#requestLimits = undefined;
    this.#watchSetLimits = undefined;
    this.#requestWireBytes = undefined;
    this.#transport.setMessageCompressionEnabled?.(false);
    this.#connectionEpoch += 1;
    this.#authenticated.clear();
    this.#routedSigners.clear();
    this.#transport.setRoutedMessagesEnabled?.(false);
    this.#cancelRenewals();
    this.#challengeSigners.clear();
    this.#challengeAsked = undefined;
    this.#refusedStatements.clear();
    // Signed opens waiting on the old connection's chain settle on their
    // own, as stale, and the restores that follow this handshake must not
    // wait behind them.
    this.#signedOpens = Promise.resolve();
    const ack: PromiseWithResolvers<void> & { receiveError?: Error } = Promise
      .withResolvers<void>();
    this.#helloPending = ack;
    // `sessionReportV1`, `watchRemoveV1`, `watchSetPartsV1`,
    // `patternLifecycle`, `patternLifecycleOrigins`,
    // `patternLifecycleScopes`, `servedRequests`, `spaceInvites`,
    // `spaceInvitesRevision`, `instanceNameMark` and `branches` are the
    // server's capabilities alone: the client reads them from `hello.ok` and
    // never offers them. Other flags an endpoint does not know are ignored
    // there, since the routed flag allowlists were removed (infra DEVIATIONS
    // row 41).
    const {
      sessionReportV1: _reportsServerOnly,
      watchRemoveV1: _removalServerOnly,
      watchSetPartsV1: _stagedSetsServerOnly,
      patternLifecycle: _lifecycleServerOnly,
      patternLifecycleOrigins: _lifecycleOriginsServerOnly,
      patternLifecycleScopes: _lifecycleScopesServerOnly,
      servedRequests: _servedServerOnly,
      spaceInvites: _invitesServerOnly,
      spaceInvitesRevision: _invitesRevisionServerOnly,
      instanceNameMark: _instanceNameMarkServerOnly,
      branches: _branchesServerOnly,
      ...expectedFlags
    } = getMemoryProtocolFlags();
    const offerRoutedCompression = this.#offersRoutedCompression(
      expectedFlags,
    );
    try {
      const hello = {
        type: "hello",
        protocol: MEMORY_PROTOCOL,
        flags: {
          ...expectedFlags,
          routedAuthV1: this.#transport.setRoutedMessagesEnabled !== undefined,
          messageCompressionV1: expectedFlags.messageCompressionV1 &&
            this.#transport.supportsMessageCompression === true,
          // End-to-end compression of streamed bodies through a router.
          routedCompressionV1: offerRoutedCompression,
          routedLargeMessagesV1: this.#offersLargeMessages(expectedFlags),
          syncCidReferencesV1: this.#offersCidReferences,
        },
      };
      const encoded = encodeMemoryBoundary(hello);
      logOutgoingFrame(hello, memoryMessageFrameBytes(encoded));
      await Promise.all([this.#transport.send(encoded), ack.promise]);
      // A synchronous transport can deliver another frame after `hello.ok`
      // settles `ack`, before its send finishes. That failure still wins.
      if (ack.receiveError !== undefined) throw ack.receiveError;
      this.#connected = true;
      this.#noteStateChange();
    } finally {
      this.#helloPending = null;
    }
  }

  /**
   * Whether this client's hello offers `routedLargeMessagesV1`: it streams,
   * so its transport takes the larger messages once told.
   */
  #offersLargeMessages(
    flags: { readonly routedLargeMessagesV1?: boolean },
  ): boolean {
    return flags.routedLargeMessagesV1 === true &&
      this.#transport.supportsRouterStreaming === true;
  }

  /**
   * Whether this client's hello offers `routedCompressionV1`: it compresses
   * and streams, so it can tell a compressed body from router credit.
   */
  #offersRoutedCompression(
    flags: { readonly messageCompressionV1: boolean },
  ): boolean {
    return flags.messageCompressionV1 &&
      this.#transport.supportsMessageCompression === true &&
      this.#transport.supportsRouterStreaming === true;
  }

  #onMessage(payload: string): void {
    if (
      this.#closed || this.#fatalError !== null ||
      (!this.#connected && this.#helloPending === null)
    ) return;
    let message: unknown;
    try {
      const decodeStart = performance.now();
      message = decodeTrustedMemoryBoundary(payload);
      logger.time(decodeStart, "receive", "decodeBoundary");
      logIncomingFrame(message, memoryMessageFrameBytes(payload));
      if (!this.#syncLabelTable && hasServerMessageLabelMetadata(message)) {
        throw protocolError("Unnegotiated `syncLabelTableV1` metadata");
      }
      if (
        !this.#commitLabelTable && hasServerMessageCommitLabelMetadata(message)
      ) {
        throw protocolError("Unnegotiated `commitLabelTableV1` metadata");
      }
      // A frame whose raw text lacks every reserved reference prefix cannot
      // carry a schema reference (strings serialize verbatim — see the note
      // on encodeMemoryBoundary), so the expansion walk over its upserts is
      // skipped entirely.
      if (containsReservedSchemaRefSubstring(payload)) {
        const schemaExpansionStart = performance.now();
        message = expandServerMessageSchemas(message);
        logger.time(schemaExpansionStart, "receive", "schemaExpansion");
      }
      // Label/path expansion accounts for complete metadata, including schemas
      // carried by nested links, against its logical expansion limit.
      if (this.#syncLabelTable) {
        const labelExpansionStart = performance.now();
        message = expandServerMessageLabels(message);
        logger.time(labelExpansionStart, "receive", "labelExpansion");
      }
      if (this.#commitLabelTable) {
        const commitLabelExpansionStart = performance.now();
        message = expandServerMessageCommitLabels(message);
        logger.time(
          commitLabelExpansionStart,
          "receive",
          "commitLabelExpansion",
        );
      }
      // The parts of a split sync are held until the last arrives, and the
      // sync is then handled as the one they divide. A message that carries
      // no sync passes whatever the assembler holds, and so does a whole
      // sync while it holds none.
      const sync = serverMessageSync(message);
      if (!this.#syncParts) {
        if (sync?.more !== undefined) {
          throw protocolError("Unnegotiated `syncPartsV1` sync part");
        }
      } else if (
        sync !== undefined &&
        (sync.more !== undefined || this.#syncPartAssembler.pending)
      ) {
        message = this.#syncPartAssembler.accept(
          message as ServerMessage,
          this.#messageSession(message),
        );
        if (message === undefined) return;
      }
      if (!this.#syncCidReferences) {
        if (hasServerMessageCidReferences(message)) {
          throw protocolError("Unnegotiated `syncCidReferencesV1` reference");
        }
      } else {
        message = this.#admitCidReferences(message);
        if (message === undefined) return;
      }
    } catch (cause) {
      const error = new Error("Unable to parse memory server message", {
        cause,
      });
      error.name = "InvalidMessageError";
      if (this.#helloPending !== null) {
        this.#helloPending.receiveError = error;
        this.#helloPending.reject(error);
      } else {
        // Dropping one effect would let a later effect advance past an update
        // the replica never applied. Restore against what each session holds.
        for (const session of this.#spaces) session.invalidateDelivery(error);
        this.restartConnection(error);
      }
      return;
    }

    if (this.#helloPending !== null) {
      const helloOk = parseHelloOk(message);
      if (
        helloOk?.flags.routedAuthV1 === true &&
        this.#transport.setRoutedMessagesEnabled === undefined
      ) {
        this.#helloPending.reject(
          new Error("Routed transport codec unavailable"),
        );
        return;
      }
      if (helloOk !== null) {
        const expectedFlags = getMemoryProtocolFlags();
        if (!helloOk.flags.stableExpressionResultIds) {
          this.#helloPending.reject(permanentProtocolError(
            "The memory server does not enforce stable expression result " +
              "identities. Update the server before connecting this runtime.",
          ));
          return;
        }
        // A server that does not advertise it would admit this runtime's
        // commits and record no mark, leaving the data it names open to
        // positional runtimes (INV-16).
        if (this.#instanceNames && !helloOk.flags.instanceNameMark) {
          this.#helloPending.reject(permanentProtocolError(
            "The memory server does not record which spaces hold data " +
              "written with instance names, and this runtime names " +
              "instances. Update the server before connecting this runtime.",
          ));
          return;
        }
        if (!compatibleMemoryProtocolFlags(helloOk.flags, expectedFlags)) {
          // A data-model wire-contract mismatch: this client and server cannot
          // talk at all, and no retry changes that. Mark it permanent so a
          // reconnect that hits it gives up rather than retrying a doomed
          // handshake.
          const error = permanentProtocolError(
            debugStr`memory flag mismatch: client=$quote,long${expectedFlags} server=$quote,long${helloOk.flags}`,
          );
          this.#helloPending.reject(error);
          return;
        }
        // The server's advertised flags (refreshed per hello, so a reconnect
        // to a different server version updates them). Optional-capability
        // consumers (e.g. the runner's sqlite write-gate relaxation) read
        // these; absent-on-old-server keys parse to false — fail closed.
        this.#serverFlags = helloOk.flags;
        try {
          this.#sessionOpenAuthContext = requireSessionOpenAuthMetadata(
            helloOk.sessionOpen,
          );
        } catch (error) {
          this.#helloPending.reject(
            error instanceof Error ? error : protocolError(String(error)),
          );
          return;
        }
        const routed = this.#sessionOpenAuthContext.deployment !== undefined;
        if (
          routed !== helloOk.flags.routedAuthV1 ||
          (routed && !helloOk.flags.connectionAuth)
        ) {
          this.#helloPending.reject(
            permanentProtocolError(
              "Routed authentication metadata does not match negotiated flags",
            ),
          );
          return;
        }
        const transportVersion = this.#transport.supportsRouterStreaming
          ? helloOk.routerTransport
          : undefined;
        const streamed = routed && transportVersion === 1;
        // Offered in this hello and in the router's.
        const compressedBodies = routed &&
          this.#offersRoutedCompression(expectedFlags) &&
          helloOk.flags.messageCompressionV1 &&
          helloOk.flags.routedCompressionV1 === true;
        const compression = expectedFlags.messageCompressionV1 &&
          this.#transport.supportsMessageCompression === true &&
          helloOk.flags.messageCompressionV1;
        const requestBounds = routedRequestBounds(
          streamed,
          helloOk.routerRequestBytes,
          helloOk.routerRequestExpandedBytes,
        );
        // Offered in this hello and in the router's, on either framing: the
        // toolshed cannot tell which framing the client chose.
        const largeMessages = routed &&
          this.#offersLargeMessages(expectedFlags) &&
          helloOk.flags.routedLargeMessagesV1 === true;
        this.#transport.setRoutedMessagesEnabled?.(
          routed,
          transportVersion,
          helloOk.routerUploadWindow,
          routed ? helloOk.routerFrameSlots : undefined,
          compressedBodies,
          streamed ? requestBounds : undefined,
          largeMessages,
        );
        this.#transport.setMessageCompressionEnabled?.(compression);
        this.#syncLabelTable = expectedFlags.syncLabelTableV1 &&
          helloOk.flags.syncLabelTableV1;
        this.#commitLabelTable = expectedFlags.commitLabelTableV1 &&
          helloOk.flags.commitLabelTableV1;
        this.#syncParts = expectedFlags.syncPartsV1 &&
          helloOk.flags.syncPartsV1;
        this.#syncCidReferences = this.#offersCidReferences &&
          helloOk.flags.syncCidReferencesV1;
        // A router advertises its frame limit. The endpoint behind it can
        // have a higher slot limit than the direct protocol default.
        const directSlots = helloOk.messageSlots ?? MAX_UNTRUSTED_MESSAGE_SLOTS;
        this.#messageSlots = routed ? helloOk.messageSlots : directSlots;
        // A request is measured before it is compressed: against the
        // expanded bound when it will go compressed, and the wire bound
        // otherwise. The transport refuses, unsent, one whose body still
        // exceeds the wire bound, as when its sender turns compression off.
        this.#requestLimits = routed
          ? {
            bytes: ROUTED_PART_BYTES,
            values: helloOk.routerFrameSlots === undefined
              ? ROUTED_DEFAULT_SLOT_LIMIT
              : helloOk.routerFrameSlots,
            whole: streamed && compressedBodies && compression
              ? requestBounds.expanded
              : requestBounds.raw,
          }
          : this.#transport.messageLimits ?? {
            bytes: Number.MAX_SAFE_INTEGER,
            values: directSlots,
          };
        this.#watchSetLimits = routed
          ? {
            ...this.#requestLimits,
            whole: Math.min(requestBounds.raw, ROUTED_QUEUE_LIMIT),
          }
          : this.#requestLimits;
        this.#requestWireBytes = routed ? requestBounds.raw : undefined;
        this.#helloPending.resolve();
        return;
      }

      if (isResponse(message) && message.requestId === "handshake") {
        if (message.error) {
          const error = new Error(message.error.message);
          error.name = message.error.name;
          this.#helloPending.reject(error);
        } else {
          const error = new Error("memory handshake failed");
          error.name = "ProtocolError";
          this.#helloPending.reject(error);
        }
        return;
      }

      const error = new Error("memory handshake expected hello.ok");
      error.name = "ProtocolError";
      this.#helloPending.reject(error);
      return;
    }

    this.#dispatchMessage(message);
  }

  /**
   * Helper for `#onMessage()` and `#drainCidReferenceHold()`, which hands a
   * decoded message on a ready connection to the session or request it is
   * for.
   */
  #dispatchMessage(message: unknown): void {
    if (isObjectNotArray(message) && message.type === "connection/challenge") {
      const principal = typeof message.principal === "string"
        ? this.#routedSigners.get(message.principal)
        : undefined;
      if (
        principal === undefined ||
        this.#sessionOpenAuthContext?.deployment === undefined
      ) {
        this.#rejectPending(
          permanentProtocolError("Unexpected routed authentication challenge"),
        );
        return;
      }
      try {
        const context = requireSessionOpenAuthMetadata({
          ...this.#sessionOpenAuthContext,
          challenge: message.challenge,
        });
        const epoch = this.#connectionEpoch;
        this.#authenticated.delete(principal.did);
        this.#cancelRenewal(principal.did);
        void this.#authenticate(principal, false, true, context.challenge)
          .catch((error) => {
            // Refused for now: the router has refused the opens waiting for
            // this signature for now too, and the session or the mount
            // behind each tries again, which authenticates the key again.
            // No open may have been waiting, though; the renewal cancelled
            // above was then the key's only other authentication, and
            // without one its lease runs out and its sessions are denied
            // for good. So another attempt is armed, as after a renewal
            // refused for now. Refused for good: only the sessions mounted
            // as this key end, as when a renewal is. Neither touches the
            // connection's other requests.
            if (isRetriableAuthorizationError(error)) {
              this.#retryRenewal(principal, epoch, 1);
              return;
            }
            if (isPermanentAuthorizationError(error)) {
              for (const session of [...this.#spaces]) {
                if (session.principal === principal.did) {
                  session.handleConnectionFailure(error);
                }
              }
              return;
            }
            this.#rejectPending(error);
          });
      } catch (error) {
        this.#rejectPending(
          error instanceof Error ? error : protocolError(String(error)),
        );
      }
      return;
    }
    if (isSessionEffect(message)) {
      for (const session of this.#spaces) {
        if (
          session.sessionId === message.sessionId &&
          session.space === message.space
        ) {
          session.handleEffect(message.effect);
        }
      }
      return;
    }
    if (isSessionRevoked(message)) {
      for (const session of [...this.#spaces]) {
        if (
          session.sessionId === message.sessionId &&
          session.space === message.space
        ) {
          session.handleRevoked(message.reason);
        }
      }
      return;
    }
    if (isSessionAdmissible(message)) {
      for (const observer of [...this.#admissibleObservers]) {
        try {
          observer(message.space, message.principal);
        } catch (cause) {
          console.error("session-admissible subscriber threw:", cause);
        }
      }
      return;
    }
    if (isPresencePush(message)) {
      for (const session of this.#spaces) {
        if (
          session.sessionId === message.sessionId &&
          session.space === message.space
        ) {
          session.handlePresence(message);
        }
      }
      return;
    }
    if (isResponse(message)) {
      const pending = this.#pending.get(message.requestId);
      if (pending) {
        pending.resolve(message);
        this.#pending.delete(message.requestId);
        this.#pendingSessions.delete(message.requestId);
        try {
          pending.onResponse(message);
        } catch (cause) {
          console.error("request response observer threw:", cause);
        }
      }
    }
  }

  /**
   * Helper for `#onMessage()`: the session a decoded server message is for,
   * a response's being the one its request named, or opened.
   */
  #messageSession(message: unknown): SyncPartSession | undefined {
    if (!isObjectNotArray(message)) return undefined;
    if (
      typeof message.space === "string" &&
      typeof message.sessionId === "string"
    ) {
      return { space: message.space, sessionId: message.sessionId };
    }
    if (message.type !== "response" || typeof message.requestId !== "string") {
      return undefined;
    }
    const request = this.#pendingSessions.get(message.requestId);
    const sessionId = isObjectNotArray(message.ok) &&
        typeof message.ok.sessionId === "string"
      ? message.ok.sessionId
      : request?.sessionId;
    return request === undefined || sessionId === undefined
      ? undefined
      : { space: request.space, sessionId };
  }

  /**
   * Helper for `#onMessage()`, which resolves the schema document
   * references in a decoded message's sync from the realm registry. Returns
   * the message to handle now, or `undefined` when it is held: because it
   * names a body the registry lacks, which is then fetched, or because an
   * earlier sync of its session is held. A held session's syncs are handed
   * on in order once the bodies arrive (`#drainCidReferenceHold()`).
   *
   * @throws TypeError on a malformed reference, as a decode failure.
   */
  #admitCidReferences(message: unknown): unknown {
    if (serverMessageSync(message) === undefined) return message;
    const session = this.#messageSession(message);
    // A sync no session claims answers no request this client holds, and is
    // dropped as it is handed on, so nothing is fetched for it.
    if (session === undefined) return message;
    const key = cidReferenceHoldKey(session);
    const held = this.#cidReferenceHolds.get(key);
    if (held !== undefined) {
      // Checked now, so that a malformed sync fails as it arrives, as any
      // undecodable message does, rather than when the hold hands it on.
      assertCidReferencesWellFormed(message);
      held.queue.push(message);
      return undefined;
    }
    const resolved = resolveServerMessageCidReferences(
      message,
      lookupSchemaDocument,
    );
    if (resolved.missing.length === 0) return resolved.message;
    const hold: CidReferenceHold = {
      session,
      queue: [message],
      unresolvable: new Set(),
      fetched: new Set(),
      ended: Promise.withResolvers(),
    };
    this.#cidReferenceHolds.set(key, hold);
    this.#fetchHeldCidBodies(key, hold, resolved.missing);
    return undefined;
  }

  /**
   * Helper for the reference hold, which fetches the bodies `hashes` name
   * for the first held sync, then hands on what the hold can now resolve.
   * The fetch goes only on the connection current now, the one the hold
   * belongs to, since a later connection discards the hold.
   */
  #fetchHeldCidBodies(
    key: string,
    hold: CidReferenceHold,
    hashes: readonly string[],
  ): void {
    void this.#fetchCidBodies(hold.session, hashes, this.#connectionEpoch).then(
      ({ unresolved, fetched, lost }) => {
        // A hold its connection's end already discarded has nothing to hand
        // on.
        if (this.#cidReferenceHolds.get(key) !== hold) return;
        for (const hash of fetched) hold.fetched.add(hash);
        if (lost) {
          this.#dropCidReferenceHold(key, hold);
          return;
        }
        if (unresolved.size > 0) {
          // The server recorded these documents as delivered, and a dropped
          // reference leaves them unheld, so the next restore declares what the
          // session actually holds rather than leaving them elided.
          const error = new Error(
            "Schema documents named by reference could not be fetched",
          );
          for (const session of this.#spaces) {
            if (cidReferenceHoldKey(session) === key) {
              session.invalidateDelivery(error);
            }
          }
        }
        for (const hash of unresolved) hold.unresolvable.add(hash);
        this.#drainCidReferenceHold(key, hold);
      },
    );
  }

  /**
   * Helper for the reference hold, which discards one session's hold when the
   * connection its fetch went out on is lost. The server recorded the held
   * syncs as delivered, so the session's next restore declares what its
   * replica actually holds, and the resume delivers them again.
   */
  #dropCidReferenceHold(key: string, hold: CidReferenceHold): void {
    this.#cidReferenceHolds.delete(key);
    hold.turn?.cancel();
    hold.ended.resolve();
    const error = connectionError(
      "Memory connection closed while syncs waited for schema documents",
    );
    for (const session of this.#spaces) {
      if (cidReferenceHoldKey(session) === key) {
        session.invalidateDelivery(error);
      }
    }
  }

  /**
   * Helper for the reference hold, which hands on the held syncs of one
   * session in order, one a turn, as far as the registry now resolves them,
   * and fetches again for the first that names a body still missing. A
   * reference whose fetch failed is dropped, so arrival validation
   * quarantines what reaches it. A hold the connection outlived is
   * discarded by `#hello()`, and every hold by `close()`.
   */
  #drainCidReferenceHold(key: string, hold: CidReferenceHold): void {
    hold.turn = undefined;
    // Every held sync was checked as it arrived (`#admitCidReferences()`),
    // so resolving one cannot throw.
    const resolved = resolveServerMessageCidReferences(
      hold.queue[0],
      lookupSchemaDocument,
      hold.unresolvable,
      hold.fetched,
    );
    if (resolved.missing.length > 0) {
      this.#fetchHeldCidBodies(key, hold, resolved.missing);
      return;
    }
    hold.queue.shift();
    this.#dispatchMessage(resolved.message);
    if (hold.queue.length === 0) {
      this.#cidReferenceHolds.delete(key);
      hold.ended.resolve();
      return;
    }
    // One held message a turn, as a transport hands messages over: a
    // message's continuations — a watch answer's, which installs the view an
    // effect after it applies to — run before the next one is handled.
    hold.turn = armTurn(() => this.#drainCidReferenceHold(key, hold));
  }

  /**
   * Helper for `#hello()` and `close()`, which discards the holds of a
   * connection being replaced or closed. Its server recorded their syncs as
   * delivered, so each held session's next restore declares what its replica
   * actually holds.
   */
  #dropCidReferenceHolds(): void {
    if (this.#cidReferenceHolds.size === 0) return;
    const error = connectionError(
      "Memory connection closed while syncs waited for schema documents",
    );
    for (const session of this.#spaces) {
      if (this.#cidReferenceHolds.has(cidReferenceHoldKey(session))) {
        session.invalidateDelivery(error);
      }
    }
    for (const hold of this.#cidReferenceHolds.values()) {
      hold.turn?.cancel();
      hold.ended.resolve();
    }
    this.#cidReferenceHolds.clear();
  }

  /**
   * Fetches the schema document bodies `hashes` name from `session`'s space
   * with one query, and registers each that verifies. A hash another fetch
   * from the same host is already fetching is waited for instead, and only a
   * body that verified ends that wait: on any other outcome the hash is
   * fetched again from this space. A schema that names a principal is always
   * fetched from this space, never waited for and never taken from the
   * registry, so whether it is fetched says nothing about what this client
   * holds. Returns the hashes still unresolved afterward, each logged, the
   * hashes this space returned verified, and whether a fetch went unanswered
   * because the connection was lost. Every request goes on the connection
   * `epoch` names, and one that would go on another counts as lost. Never
   * rejects.
   */
  async #fetchCidBodies(
    session: SyncPartSession,
    hashes: readonly string[],
    epoch: number,
  ): Promise<
    { unresolved: Set<string>; fetched: Set<string>; lost: boolean }
  > {
    const namesPrincipalHere = (hash: string): boolean => {
      const schema = lookupSchemaDocument(hash);
      return schema !== undefined &&
        namesPrincipal(schema, lookupSchemaDocument);
    };
    const own: string[] = [];
    const shared: [string, Promise<boolean>][] = [];
    for (const hash of hashes) {
      const inFlight = namesPrincipalHere(hash)
        ? undefined
        : this.#cidBodyFetches.get(this.#cidBodyFetchKey(session, hash));
      if (inFlight === undefined) own.push(hash);
      else shared.push([hash, inFlight]);
    }
    const fetched = new Set<string>();
    let answered = true;
    if (own.length > 0) {
      const request = this.#requestCidBodies(session, own, epoch);
      for (const hash of own) {
        const done = request.then((reply) =>
          reply.answered && reply.verified.has(hash)
        );
        const key = this.#cidBodyFetchKey(session, hash);
        this.#cidBodyFetches.set(key, done);
        void done.then(() => {
          if (this.#cidBodyFetches.get(key) === done) {
            this.#cidBodyFetches.delete(key);
          }
        });
      }
      const reply = await request;
      answered = reply.answered;
      for (const hash of reply.verified) fetched.add(hash);
    }
    const retry: string[] = [];
    for (const [hash, done] of shared) {
      // A shared body that names a principal is fetched again from this
      // space too, so that this space sees the same fetch either way.
      if (
        (!await done && lookupSchemaDocument(hash) === undefined) ||
        namesPrincipalHere(hash)
      ) {
        retry.push(hash);
      }
    }
    if (answered && retry.length > 0) {
      const reply = await this.#requestCidBodies(session, retry, epoch);
      answered = reply.answered;
      for (const hash of reply.verified) fetched.add(hash);
    }
    if (!answered) return { unresolved: new Set(), fetched, lost: true };
    const unresolved = new Set(
      hashes.filter((hash) =>
        lookupSchemaDocument(hash) === undefined ||
        (namesPrincipalHere(hash) && !fetched.has(hash))
      ),
    );
    if (unresolved.size > 0) {
      logger.error("schema-doc-reference-unresolved", () => [
        `Schema documents named by reference could not be fetched from ${
          backtickQuote(session.space)
        }; the documents whose refs reach them are quarantined:`,
        [...unresolved].map((hash) => `cid:${hash}`).join(", "),
      ]);
    }
    return { unresolved, fetched, lost: false };
  }

  /**
   * Helper for `#fetchCidBodies()`, which names the fetch of `hash` for
   * `session` in `#cidBodyFetches`, so that frames share a fetch only when
   * one host answers both. A direct connection reaches one host for every
   * space, so a hash names one fetch. A routed connection (`routedAuthV1`)
   * reaches a host per space, so a fetch is shared only within its space: a
   * host that leaves a fetch unanswered then holds back only frames that
   * came from it.
   */
  #cidBodyFetchKey(session: SyncPartSession, hash: string): string {
    return this.#serverFlags?.routedAuthV1 === true
      ? JSON.stringify([session.space, hash])
      : hash;
  }

  /**
   * Helper for `#fetchCidBodies()`, which asks `session`'s space for the
   * `cid:` documents `hashes` name with a one-shot query, and registers
   * each returned body that verifies as the schema document its id names.
   * The query goes only on the connection `epoch` names. Returns whether the
   * query was answered, `false` when that connection was lost, and the
   * hashes whose bodies it returned verified. Never rejects: a refused query
   * is logged and registers nothing.
   */
  async #requestCidBodies(
    session: SyncPartSession,
    hashes: readonly string[],
    epoch: number,
  ): Promise<{ answered: boolean; verified: Set<string> }> {
    const verified = new Set<string>();
    try {
      const result = await this.request<GraphQueryResult>({
        type: "graph.query",
        requestId: crypto.randomUUID(),
        space: session.space,
        sessionId: session.sessionId,
        query: {
          roots: hashes.map((hash) => ({
            id: `cid:${hash}`,
            selector: { path: [], schema: false },
          })),
        },
      }, { epoch });
      for (const entity of result.entities) {
        // Only a `cid:` document is a body: an entity under any other id is
        // not one, whatever its content hashes to.
        if (!entity.id.startsWith("cid:")) continue;
        const hash = entity.id.slice("cid:".length);
        const schema = fetchedSchemaDocument(hash, entity.document);
        if (schema === undefined) continue;
        registerSchemaDocument(hash, schema);
        verified.add(hash);
      }
      return { answered: true, verified };
    } catch (error) {
      if (this.#closed || isConnectionError(error)) {
        return { answered: false, verified };
      }
      logger.warn("schema-doc-fetch-failed", () => [
        `Fetching ${hashes.length} schema document bodies from ${
          backtickQuote(session.space)
        } failed: ${describeError(error)}`,
      ]);
      return { answered: true, verified };
    }
  }

  #nextRequestId(): string {
    return `req:${this.#nextRequest++}`;
  }

  /** Returns the observed connection epoch for post-await readiness checks. */
  async #ensureConnected(): Promise<number> {
    if (this.#closed) {
      throw new Error("memory client is closed");
    }
    if (this.#fatalError) {
      throw this.#fatalError;
    }
    if (this.#connected) {
      return this.#connectionEpoch;
    }
    await this.#reconnect();
    // `#reconnect()` resolves without connecting when a close ends it, or when
    // it gives up on a permanent handshake failure. Either is thrown here
    // rather than returning as if connected.
    if (this.#closed) {
      throw new Error("memory client is closed");
    }
    if (this.#fatalError) {
      throw this.#fatalError;
    }
    return this.#connectionEpoch;
  }

  #onClose(error?: Error): void {
    if (this.#closed) {
      return;
    }
    logger.warn("connection-closed", () => [
      `connection closed with ${this.#spaces.size} session(s) open, ` +
      `reconnecting: ${describeError(error)}`,
    ]);
    this.#connected = false;
    this.#endRenewals(toConnectionError(error));
    this.#noteStateChange();
    // A drop while a session is held counts as a restart: a peer that denies
    // a reopen and then drops the connection would otherwise be reconnected
    // to at once, every time.
    if ([...this.#spaces].some((session) => session.held)) {
      this.#restartDelayMs = reconnectDelayMs(this.#restarts++);
    }
    // A frame the transport could not decode (see `receiveFailedError()`) may
    // already count as delivered on the server, exactly like a frame this
    // client could not parse in `#onMessage()`: each session restores from
    // its own baseline rather than the server's delivery cache.
    if (error !== undefined && isOwnReceiveFailure(error)) {
      for (const session of this.#spaces) session.invalidateDelivery(error);
    }
    for (const session of this.#spaces) {
      session.handleDisconnect();
    }
    this.#rejectPending(toConnectionError(error));
    void this.#reconnect().catch(() => undefined);
  }

  /**
   * Reconnects, handshaking until one succeeds, the client closes, or a
   * failure is permanent. `firstHandshake`, for the handshakes a connect
   * makes, bounds them: the last allowed one to fail fails the client with
   * `firstHandshakeFailedError()`. A client already closed or failed makes
   * no handshake, and its callers read which from the client.
   */
  async #reconnect(
    firstHandshake?: { attempts: number; address?: string },
  ): Promise<void> {
    if (this.#reconnecting) {
      return await this.#reconnecting;
    }
    // A loop that runs waits before it ends, so `#reconnecting` holds it by
    // the time its `finally` runs, and nothing else starts a loop while it
    // runs. The `finally` clears it in the same turn as the loop's last
    // check, so a restart or a drop from then on starts a new loop. On a
    // closed or failed client the loop runs no iteration, and its settled
    // promise stays here, which every later call returns at once.
    this.#reconnecting = (async () => {
      try {
        let attempt = 0;
        while (!this.#closed && this.#fatalError === null) {
          const restartDelayMs = this.#restartDelayMs;
          this.#restartDelayMs = 0;
          if (restartDelayMs > 0) {
            await this.#waitForReconnectDelay(restartDelayMs);
            if (this.#closed) return;
          }
          try {
            await this.#hello();
            // Sessions restore RESTORE_CONCURRENCY at a time, so a connection
            // holding hundreds of them does not send them all at once and
            // meet a router's in-flight limit. A failure is thrown only after
            // all of them have settled, so a retry starts from a connection
            // nothing is still using.
            const restored = await settleBounded(
              [...this.#spaces],
              RESTORE_CONCURRENCY,
              (session) => session.restore(),
            );
            for (const outcome of restored) {
              if (outcome.status === "rejected") throw outcome.reason;
            }
            // A restart or a drop that landed while the restores settled
            // discarded this connection, so go round again: the loop ends
            // only connected, closed or failed, and nothing waiting on it
            // resumes on a discarded connection.
            if (!this.#connected) continue;
            if (![...this.#spaces].some((session) => session.held)) {
              this.#restarts = 0;
            }
            this.#noteReconnected();
            return;
          } catch (error) {
            const err = error instanceof Error
              ? error
              : new Error(String(error));
            if (
              firstHandshake !== undefined &&
              attempt + 1 >= firstHandshake.attempts
            ) {
              // A close, as the abort of a connect's signal makes, cancelled
              // the attempts rather than spending them.
              if (this.#closed) return;
              const failure = firstHandshakeFailedError(
                attempt + 1,
                firstHandshake.address,
                err,
              );
              logger.error("first-handshake-failed", () => [failure.message]);
              this.#discardConnection(failure);
              return;
            }
            if (!this.#discardConnection(err)) return;
            await this.#waitForReconnectDelay(reconnectDelayMs(attempt));
            attempt += 1;
          }
        }
      } finally {
        this.#reconnecting = null;
      }
    })();
    await this.#reconnecting;
  }

  /**
   * Helper for the reconnect loop and `restartConnection()`, which discards
   * the connection after `err` and reports whether a reconnect can follow.
   */
  #discardConnection(err: Error): boolean {
    logger.warn("connection-discarded", () => [
      `discarding the connection with ${this.#spaces.size} session(s) ` +
      `open: ${describeError(err)}`,
    ]);
    this.#connected = false;
    this.#endRenewals(toConnectionError(err));
    this.#noteStateChange();
    if (
      isPermanentConnectionFailure(err) || this.#transport.reset === undefined
    ) {
      // A permanent failure, or a transport unable to discard the failed
      // connection, cannot recover by repeating the handshake. Preserve the
      // cause for every present and future request.
      this.#fatalError = err;
      // Redundant today: the notification above has already woken every
      // waiter, and none of them resumes until this block finishes, so each
      // reads the state this line settles. It stays because no write to a
      // field `.connectionState` reads leaves its block without a
      // notification covering it, and that rule is what lets the write
      // sites be checked rather than reasoned about one by one.
      this.#noteStateChange();
      // A failed client authenticates nothing again, so no renewal timer
      // outlives it, as none outlives a close.
      this.#cancelRenewals();
      this.#endHeldMounts(err);
      this.#rejectPending(err);
      for (const session of [...this.#spaces]) {
        session.handleConnectionFailure(err);
      }
      return false;
    }
    // Requests lost with this connection have no server verdict. Keep their
    // commits outstanding for replay, regardless of which error caused a
    // session's restore to fail.
    this.#rejectPending(toConnectionError(err));
    for (const session of this.#spaces) {
      session.handleDisconnect();
    }
    // A restore can fail after hello succeeded while the socket stays open.
    // The next hello needs a new connection and auth challenge.
    this.#transport.reset();
    return true;
  }

  /**
   * Waits `delayMs` between a failed reconnect attempt and the next. The
   * reconnect attempt itself is event-driven: `hello()` awaits the transport's
   * real open/error/close. The pause runs on a timer, since a returning server
   * raises no event to await. The delay bounds the retry rate, and `close()`
   * ends it through the stored canceller.
   */
  #waitForReconnectDelay(delayMs: number): Promise<void> {
    if (this.#closed) {
      return Promise.resolve();
    }
    return new Promise<void>((resolve) => {
      const timer = setTimeout(() => {
        this.#cancelReconnectDelay = null;
        resolve();
      }, delayMs);
      this.#cancelReconnectDelay = () => {
        clearTimeout(timer);
        this.#cancelReconnectDelay = null;
        resolve();
      };
    });
  }

  /**
   * Wakes every caller waiting on `whenStateChanged()`. Runs after a write
   * that can move `.connectionState`, including one that leaves it where it
   * was: a wakeup with nothing behind it costs a waiter one re-read, which is
   * the loop it is already in.
   */
  #noteStateChange(): void {
    const waiting = this.#stateChanged;
    this.#stateChanged = null;
    waiting?.resolve();
  }

  /**
   * Helper for the reconnect loop, which tells every `subscribeReconnected()`
   * observer that the connection is back. One that throws is reported and
   * does not keep the rest from hearing.
   */
  #noteReconnected(): void {
    for (const observer of [...this.#reconnectedObservers]) {
      try {
        observer();
      } catch (cause) {
        console.error("reconnected subscriber threw:", cause);
      }
    }
  }

  #rejectPending(error: Error): void {
    for (const pending of this.#pending.values()) {
      pending.reject(error);
    }
    this.#pending.clear();
    this.#pendingSessions.clear();
    this.#helloPending?.reject(error);
    this.#helloPending = null;
  }
}

export class SpaceSession {
  /** Receive failure requiring an explicit client-owned restoration baseline. */
  #invalidDelivery: Error | undefined;
  #outstandingCommits = new Map<number, OutstandingCommit>();
  #watchSpecs: WatchSpec[] = [];
  #viewInterests: ViewInterest[] = [];
  #viewsDirty = false;
  #viewIntentVersion = 0;
  #restoreComplete: PromiseWithResolvers<void> | undefined;
  #viewCapabilityLostObservers = new Set<() => void>();
  #terminationObservers = new Set<(error: Error) => void>();
  #serverSeqObservers = new Set<(serverSeq: number) => void>();
  #watchSpecPositions = new Map<string, number[]>();
  #watchView: WatchView | null = null;
  #precedingWatchSyncs: SessionSync[] = [];

  /**
   * The sends of watch requests, and of the watch set a restore
   * re-establishes, whose responses this session may yet apply, each named by
   * the promise of its response.
   */
  #awaitedWatchResponses = new Set<Promise<unknown>>();

  /**
   * What has arrived since the earliest awaited watch response that arrived,
   * in the order it arrived: each such response, and each effect that followed
   * one. An effect here is handled once every response ahead of it has been
   * applied or will not be, so it reaches the watch view and the mutation's
   * consumer after them, as the server sent it.
   */
  #arrivalsBehindWatchResponses: (
    | { kind: "response"; response: Promise<unknown> }
    | { kind: "effect"; effect: SessionSync }
  )[] = [];

  #sessionId: string;
  #sessionToken: string | undefined;
  #serverBuild: string | undefined;
  #serverSeq: number;
  #ackedSeq = 0;
  #pendingAckSeq = 0;
  #ackScheduled = false;
  #ackFlushing = false;
  #background = new Set<Promise<void>>();

  /**
   * Serializes the _application_ of watch responses (the `#watchSpecs` /
   * `#watchView` mutations) in call order, so application stays ordered even
   * when round trips overlap on the wire. The watch set `restore()`
   * re-establishes is issued and applied outside this chain and
   * `#watchIssue`; see `#sendRestoreWatchMutation()`.
   */
  #watchApply: Promise<void> = Promise.resolve();

  /**
   * Serializes request _issue_ in call order; in concurrent mode it advances
   * as soon as a request has been _sent_ (not answered), so multiple watch
   * round trips overlap on the wire. In single-flight mode it is unused and
   * each mutation's request and apply run together on `#watchApply`.
   */
  #watchIssue: Promise<void> = Promise.resolve();

  /**
   * The requests of watch mutations that have sent and not yet applied their
   * responses or failed, in the order they were first sent.
   */
  #unappliedWatchRequests = new Set<WatchRequest<unknown>>();

  /**
   * Whether watch-refresh round trips may overlap (default off). Per-session,
   * _not_ a process global. Set by the runner from the
   * `experimentalConcurrentWatchRefresh` storage setting; see
   * `docs/development/EXPERIMENTAL_OPTIONS.md`.
   */
  #concurrentWatchRefresh = false;

  #closed = false;
  #terminated = false;
  #closeError: Error | null = null;

  /**
   * The answer to the `session.close` this session sent, settled whether the
   * server answered or the request failed; absent until one is sent.
   */
  #ended: Promise<void> | undefined;

  #readyOnConnection = true;
  #restoring = false;
  /** Counts `restore()` calls, so only the latest one ends the restoring state. */
  #restoreRun = 0;

  /**
   * Whether this session waits on its own restore after a retriable denial
   * (see `restore`), on a connection its other sessions use.
   */
  #held = false;

  /** Cancels the pending retry of a held restore. */
  #heldRestore: (() => void) | undefined;

  /** How many restores this session has held since it last restored. */
  #heldRestores = 0;

  /**
   * Whether this session's watch set must be sent again: set when a reopen
   * starts a new server session, cleared only once the watch set is
   * re-established. A held restore can reopen the new session as resumed,
   * and must still send the watch set the denied attempt did not.
   */
  #watchSetOwed = false;
  #caughtUpLocalSeq = 0;
  #presenceRooms = new Map<string, PresenceRoomState>();

  /** Invoked when a restore REPLACES the session (a new session id, or the
   * same id re-opened without resume): the marker epoch reset, so
   * marker-keyed client state (parked accepted promotions) must be
   * reconciled immediately (CT-1927). */
  onSessionReplaced: (() => void) | undefined;

  /** Supplies the replica's declared holdings for a reconnect (see the
   * wire `SessionHolding`): consulted on every reopen. The session itself
   * holds no document state — the replica that consumes its frames does —
   * so the statement comes from the consumer. Absent, a reconnect
   * declares nothing and takes the declaration-less delivery paths (the
   * server-memory resume, the full re-establishment). Present, the
   * declaration is what makes those paths safe to skip — so a server that
   * cannot take it (`sessionHoldings` unadvertised) terminates the
   * session at restore rather than silently degrading (see `restore`). */
  holdingsProvider: (() => SessionHolding[] | undefined) | undefined;

  /**
   * Highest `caughtUpLocalSeq` already pushed into the `WatchView` (via a real
   * sync or a synthetic forward). Subscribers such as runner storage only
   * advance their own caught-up seq from emitted syncs, so a resume that
   * promotes `caughtUpLocalSeq` via the top-level `SessionOpenResult` field
   * (no sync) must be forwarded explicitly or their conflict-retry waiters
   * strand.
   */
  #forwardedCaughtUpLocalSeq = 0;

  #caughtUpLocalSeqWaiters: {
    localSeq: number;
    pending: PromiseWithResolvers<void>;
  }[] = [];

  readonly #client: Client;
  readonly #auth?: SessionAuth;
  readonly #routeSignal?: AbortSignal;
  readonly #actingAs?: "space-owner";
  readonly #readCeiling?: SessionReadCeiling;
  readonly #branch?: BranchName;
  readonly #forkBranch?: true;
  readonly #genesisRoot?: GenesisRoot;
  readonly #spaceKindIntent?: string;
  #declaredSpaceKind?: DeclaredSpaceKind;
  #accessListsEnforced: boolean;
  /** See the wire `SessionDescriptor.resumeKey`. */
  readonly #resumeKey: string;
  /** The `resumeAttempt` of this session's latest open. */
  #resumeAttempt: number;

  constructor(
    client: Client,
    readonly space: string,
    sessionId: string,
    sessionToken: string | undefined,
    serverSeq: number,
    auth?: SessionAuth,
    routeSignal?: AbortSignal,
    actingAs?: "space-owner",
    readCeiling?: SessionReadCeiling,
    genesisRoot?: GenesisRoot,
    spaceKindIntent?: string,
    declaredSpaceKind?: DeclaredSpaceKind,
    resumeKey: string = crypto.randomUUID(),
    resumeAttempt = 1,
    serverBuild?: string,
    branch?: BranchName,
    forkBranch?: true,
    accessListsEnforced = false,
  ) {
    this.#client = client;
    this.#accessListsEnforced = accessListsEnforced;
    this.#branch = branch;
    this.#forkBranch = forkBranch;
    this.#resumeKey = resumeKey;
    this.#resumeAttempt = resumeAttempt;
    this.#auth = auth;
    this.#routeSignal = routeSignal;
    this.#actingAs = actingAs;
    this.#readCeiling = readCeiling;
    this.#genesisRoot = genesisRoot === undefined
      ? undefined
      : cloneIfNecessary(genesisRoot, { frozen: false });
    this.#spaceKindIntent = spaceKindIntent;
    this.#declaredSpaceKind = declaredSpaceKind;
    this.#sessionId = sessionId;
    this.#sessionToken = sessionToken;
    this.#serverBuild = normalizeBuildMarker(serverBuild);
    logger.debug("peer-build", () => [this.space, this.buildDiagnostics]);
    this.#serverSeq = serverSeq;
    this.#ackedSeq = serverSeq;
  }

  get sessionId(): string {
    return this.#sessionId;
  }

  /**
   * The branch this session's opens name (`MountOptions.branch`): the default
   * branch when they name none. It is the branch the session is of, except
   * where an open asked the server to fork it (`MountOptions.forkBranch`) for
   * a principal that may not write to the space: the server then opens the
   * session on the default branch (04-protocol.md section 4.1.2), and
   * `session.open` does not say so.
   */
  get requestedBranch(): BranchName {
    return this.#branch ?? DEFAULT_BRANCH;
  }

  /** Serving-process provenance from the latest successful session open. */
  get buildDiagnostics() {
    return comparePeerBuilds(bundledBuild, this.#serverBuild);
  }

  get sessionToken(): string | undefined {
    return this.#sessionToken;
  }

  /** DID of the key this session acts as, when it was mounted with one. */
  get principal(): string | undefined {
    return typeof this.#auth === "object" ? this.#auth.did : undefined;
  }

  get serverSeq(): number {
    return this.#serverSeq;
  }

  /**
   * What this session's latest open told it of the kind the space's genesis
   * commit declares, or `undefined` when that open told it nothing either
   * way, having come before the space had any history. A session that opens
   * on a space with no history stays open as the space's genesis commits, and
   * learns its kind only by opening again.
   */
  get declaredSpaceKind(): DeclaredSpaceKind | undefined {
    return this.#declaredSpaceKind;
  }

  /**
   * Whether this session's latest open reported that the server enforces the
   * space's access list (`SessionOpenResult.accessListsEnforced`). Kept while
   * the connection is down, and replaced by each reopen's answer.
   */
  get accessListsEnforced(): boolean {
    return this.#accessListsEnforced;
  }

  /** The error this session was terminated with, or undefined while it is open.
   *  A permanent reopen denial stores its `AuthorizationError` here (see
   *  `restore`), which is what `#assertOpen` rethrows; a storage subscriber reads
   *  it to observe a denial that terminated the session without a fresh watch
   *  result to carry it. */
  get closeError(): Error | undefined {
    return this.#closeError ?? undefined;
  }

  /**
   * Whether this session is waiting on its own restore after a retriable
   * denial, such as the router's while its space's toolshed is down. Its
   * requests wait meanwhile, while the connection's other sessions work.
   */
  get held(): boolean {
    return this.#held;
  }

  /**
   * @internal Whether this session has a restore pending: its connection
   * dropped, or a restore has not finished, since it was last restored.
   */
  get restorePending(): boolean {
    return this.#restoreComplete !== undefined;
  }

  #assertOpen(): void {
    if (this.#closed) {
      throw this.#closeError ?? new Error("memory session closed");
    }
  }

  /**
   * Waits for restored session identity before constructing an ordinary
   * request: for this session's own restore where one is pending, whatever
   * the client's other sessions are doing, and otherwise for the connection.
   */
  async #ensureSessionRestored(): Promise<void> {
    this.#assertOpen();
    if (this.#restoreComplete !== undefined) {
      await this.#restoreComplete.promise;
    } else if (!this.#client.isConnected()) {
      await this.#client.restoreConnection();
    }
    this.#assertOpen();
  }

  /**
   * `beforeIssue` runs after the open-session check and before this mutation
   * enters the session's outstanding request state. Throwing prevents issue.
   */
  async transact(
    commit: ClientCommit,
    beforeIssue?: () => void,
  ): Promise<AppliedCommit> {
    this.#assertOpen();
    if (
      commit.operations.some((operation) =>
        operation.op === "apply-op" || operation.op === "release-op-field"
      ) && this.#client.serverFlags?.applyOp !== true
    ) {
      throw protocolError("memory server does not support apply-op");
    }
    const existing = this.#outstandingCommits.get(commit.localSeq);
    if (existing) {
      return await existing.pending.promise;
    }

    beforeIssue?.();
    const pending = Promise.withResolvers<AppliedCommit>();
    this.#outstandingCommits.set(commit.localSeq, {
      commit,
      pending,
    });

    const outstanding = this.#outstandingCommits.get(commit.localSeq);
    if (
      outstanding !== undefined &&
      this.#client.isConnected() &&
      this.#readyOnConnection &&
      !this.#restoring
    ) {
      this.#sendOutstandingCommit(commit.localSeq, outstanding);
    } else {
      // A terminal recovery failure rejects this commit through the session;
      // the background trigger must not also leave an unhandled rejection.
      void this.#client.restoreConnection().catch(() => undefined);
    }

    return await pending.promise;
  }

  async queryGraph(query: GraphQuery): Promise<GraphQueryResult> {
    await this.#ensureSessionRestored();
    const result = await this.#client.request<GraphQueryResult>({
      type: "graph.query",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      query,
    });

    this.#noteResult(result.serverSeq);
    return result;
  }

  async queryOperationField(
    query: Omit<OperationFieldQuery, "principal" | "sessionId">,
  ): Promise<OperationFieldQueryResult> {
    await this.#ensureSessionRestored();
    if (this.#client.serverFlags?.applyOp !== true) {
      throw protocolError("memory server does not support apply-op");
    }
    const result = await this.#client.request<OperationFieldQueryResult>({
      type: "op.query",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      query,
    });
    this.#noteResult(result.serverSeq);
    return result;
  }

  /**
   * Sends `report` about this session to the server (04-protocol.md §4.14).
   * Best-effort by design: nothing is sent to a server that does not
   * advertise `sessionReportV1`, or while the connection is down, and a
   * refusal is swallowed, since a diagnostic that fails to arrive costs only
   * the diagnostic. Strings longer than the protocol allows are cut to fit,
   * so the server never refuses a report for its length, and a report the
   * server would still refuse as malformed is not sent: the server could not
   * answer it under its request id.
   */
  async sendReport(report: SessionReport): Promise<void> {
    if (this.#closed || this.#client.serverFlags?.sessionReportV1 !== true) {
      return;
    }
    const fitted = parseSessionReport({
      ...report,
      action: report.action.slice(0, SESSION_REPORT_TEXT_MAX),
      document: {
        ...report.document,
        id: report.document.id.slice(0, SESSION_REPORT_TEXT_MAX),
      },
    });
    if (fitted === null) return;
    try {
      await this.#client.request({
        type: "session.report",
        requestId: crypto.randomUUID(),
        space: this.space,
        sessionId: this.#sessionId,
        report: fitted,
      }, { whileConnected: true });
    } catch {
      // A lost report is a lost diagnostic, never an error of the session's.
    }
  }

  /**
   * Joins the presence room `room` under this session's space and returns
   * the membership, after delivering the relay's current snapshot to
   * `observer`. Several observers may join one room; they share one
   * membership and one published record. Throws a `ProtocolError` when the
   * server does not advertise `presenceV1`, and a `PresenceError` for a
   * malformed room id.
   */
  async joinPresenceRoom(
    room: string,
    observer: (event: PresenceEvent) => void,
  ): Promise<PresenceMembership> {
    await this.#ensureSessionRestored();
    if (this.#client.serverFlags?.presenceV1 !== true) {
      throw protocolError("memory server does not support presence");
    }
    if (!isPresenceRoom(room)) {
      throw new PresenceError("Presence room id is invalid");
    }
    // The room's last observer may leave while the join is awaited, taking
    // the state with it; a state that is no longer the room's is not one to
    // attach to, so the join starts over on a fresh one.
    let state: PresenceRoomState;
    for (;;) {
      const existing = this.#presenceRooms.get(room);
      if (existing === undefined) {
        const created: PresenceRoomState = {
          room,
          observers: new Set(),
          participantId: "",
          participants: new Map(),
          revision: 0,
          publication: null,
          joined: Promise.resolve(),
        };
        created.joined = this.#joinPresence(created);
        this.#presenceRooms.set(room, created);
        state = created;
      } else {
        state = existing;
      }
      try {
        await state.joined;
      } catch (error) {
        if (
          this.#presenceRooms.get(room) === state && state.observers.size === 0
        ) {
          this.#presenceRooms.delete(room);
        }
        throw error;
      }
      this.#assertOpen();
      if (this.#presenceRooms.get(room) === state) break;
    }
    state.observers.add(observer);
    this.#deliverPresenceTo(observer, {
      kind: "snapshot",
      participantId: state.participantId,
      participants: [...state.participants.values()],
    });
    const joined = state;
    let left = false;
    return {
      get participantId() {
        return joined.participantId;
      },
      publish: (publication) => {
        if (left || this.#closed) return;
        validatePresencePublication(publication);
        joined.publication = publication;
        joined.revision += 1;
        this.#publishPresence(joined, joined.revision, publication);
      },
      leave: async () => {
        if (left) return;
        left = true;
        joined.observers.delete(observer);
        if (joined.observers.size > 0) return;
        if (this.#presenceRooms.get(room) === joined) {
          this.#presenceRooms.delete(room);
        }
        if (this.#closed) return;
        await joined.joined.catch(() => undefined);
        await this.#client.request({
          type: "presence.leave",
          requestId: crypto.randomUUID(),
          space: this.space,
          sessionId: this.#sessionId,
          room,
        }).catch(() => undefined);
      },
    };
  }

  /** Applies one presence push from the relay to its room's observers. */
  handlePresence(message: PresenceUpsertMessage | PresenceRemoveMessage): void {
    const state = this.#presenceRooms.get(message.room);
    if (state === undefined) return;
    if (message.type === "presence/upsert") {
      const { participant } = message;
      const held = state.participants.get(participant.participantId);
      // The relay pushes only a revision above the one it last accepted for
      // a membership, so an older one here arrived out of order; the newer
      // record already shown is kept.
      if (held !== undefined && held.revision >= participant.revision) return;
      state.participants.set(participant.participantId, participant);
      this.#deliverPresence(state, { kind: "upsert", participant });
      return;
    }
    if (!state.participants.delete(message.participantId)) return;
    this.#deliverPresence(state, {
      kind: "remove",
      participantId: message.participantId,
    });
  }

  async resolveEventAttention(
    eventId: string,
    seq: number,
    sidecarId: string,
    action: "retry" | "dismiss",
  ): Promise<EventAttentionResolveResult> {
    await this.#ensureSessionRestored();
    const result = await this.#client.request<EventAttentionResolveResult>({
      type: "event.attention.resolve",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      eventId,
      seq,
      sidecarId,
      action,
    });
    this.#noteResult(result.serverSeq);
    return result;
  }

  /**
   * Runs pattern-lifecycle verb `verb` with `body` in this session's space,
   * as the session's principal, and returns the verb's receipt
   * (04-protocol.md §4.3.10). The request is answered when the verb has
   * run, however long that takes.
   *
   * @throws `PatternLifecycleRefusal`, with the server's stable reason as
   *   `.code`, when the server refuses the verb. Two codes are raised here,
   *   before anything is sent: `lifecycle-unsupported` when the server does
   *   not advertise `patternLifecycle`, and `payload-too-large` when the
   *   request takes more than `PATTERN_LIFECYCLE_MAX_BYTES`, or more than
   *   the connection takes in one request (`requestWireBytesLimit`). A
   *   connection lost before the answer throws a `ConnectionError`, and the
   *   verb's outcome is then unknown.
   */
  async runPatternLifecycle(
    verb: PatternLifecycleVerb,
    body: FabricPlainObject,
  ): Promise<FabricPlainObject> {
    await this.#ensureSessionRestored();
    if (this.#client.serverFlags?.patternLifecycle !== true) {
      throw lifecycleRefusal(
        "lifecycle-unsupported",
        "The memory server does not advertise `patternLifecycle`",
      );
    }
    const message = {
      type: "pattern.lifecycle",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      verb,
      body,
    };
    const limit = Math.min(
      PATTERN_LIFECYCLE_MAX_BYTES,
      this.#client.requestWireBytesLimit ?? PATTERN_LIFECYCLE_MAX_BYTES,
    );
    const bytes = new TextEncoder().encode(encodeMemoryBoundary(message))
      .length;
    if (bytes > limit) {
      throw lifecycleRefusal(
        "payload-too-large",
        `A \`pattern.lifecycle\` request takes at most ${limit} bytes on ` +
          `this connection, and this one takes ${bytes}`,
      );
    }
    return await this.#client.request<FabricPlainObject>(message);
  }

  /**
   * Sends one crossing into this session's space to the process that owns
   * it, and returns what the owner's handler returns for it (04-protocol.md
   * §4.3.12). The session is a serving process's, opened as the delegating
   * class; the owner refuses any other.
   *
   * @throws `ServedRequestRefusal`, with the server's code as `.code`, when
   *   the owner refuses the crossing (`refused`, deterministic, or
   *   `unavailable`, `internal`), when the session's principal is outside the
   *   delegating class (`forbidden`), or, before sending, when the server
   *   does not advertise `servedRequests` (`served-unsupported`) or the
   *   request takes more than `SERVED_REQUEST_MAX_BYTES` or than the
   *   connection takes in one request (`payload-too-large`). A connection
   *   lost before the answer throws a `ConnectionError`, and the crossing's
   *   outcome is then unknown.
   */
  async runServed(
    kind: ServedRequestKind,
    body: FabricPlainObject,
  ): Promise<FabricPlainObject> {
    await this.#ensureSessionRestored();
    if (this.#client.serverFlags?.servedRequests !== true) {
      throw servedRefusal(
        "served-unsupported",
        "The memory server does not advertise `servedRequests`",
      );
    }
    const message = {
      type: "served",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      kind,
      body,
    };
    const limit = Math.min(
      SERVED_REQUEST_MAX_BYTES,
      this.#client.requestWireBytesLimit ?? SERVED_REQUEST_MAX_BYTES,
    );
    const bytes = new TextEncoder().encode(encodeMemoryBoundary(message))
      .length;
    if (bytes > limit) {
      throw servedRefusal(
        "payload-too-large",
        `A \`served\` request takes at most ${limit} bytes on this ` +
          `connection, and this one takes ${bytes}`,
      );
    }
    return await this.#client.request<FabricPlainObject>(message);
  }

  /**
   * Administers this session space's invitations, as the session's
   * principal, and returns what the invitation service returns for
   * `invite` (04-protocol.md §4.3.11).
   *
   * @throws `SpaceInviteRefusal`, with the service's code as `.code`, when
   *   the service refuses the operation, or with `invite-service-unsupported`
   *   when the server does not advertise `spaceInvites` or knows no
   *   invitation host.
   */
  async administerInvites(
    invite: InviteAdministration,
  ): Promise<FabricValue> {
    await this.#ensureSessionRestored();
    if (this.#client.serverFlags?.spaceInvites !== true) {
      throw spaceInviteRefusalError(
        "invite-service-unsupported",
        "The memory server does not administer invitations",
      );
    }
    return await this.#client.request<FabricValue>({
      type: "space.invite",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      invite,
    });
  }

  async listEntityIds(
    options: EntityIdListOptions = {},
  ): Promise<EntityIdListResult | undefined> {
    await this.#ensureSessionRestored();
    if (this.#client.serverFlags?.entityIdListing !== true) {
      return undefined;
    }
    const pagination = this.#client.serverFlags.entityIdPagination === true;
    if (!pagination && Object.keys(options).length > 0) {
      return undefined;
    }
    const result = await this.#client.request<EntityIdListResult>({
      type: "entity-id.list",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      ...(pagination
        ? { ...options, limit: options.limit ?? MAX_ENTITY_ID_PAGE_SIZE }
        : {}),
    });

    this.#noteResult(result.serverSeq);
    return result;
  }

  /**
   * Forks the branch `name` from `options.parentBranch` (absent, the default
   * branch) as of `options.forkSeq` (absent, the parent's head), and returns
   * it.
   *
   * @throws When the server does not advertise `branches`, when the session
   * lacks write access, when the name is taken, or when the fork point lies
   * outside the parent's history.
   */
  async createBranch(
    name: BranchName,
    options: { parentBranch?: BranchName; forkSeq?: number } = {},
  ): Promise<BranchInfo> {
    const result = await this.#branchRequest<BranchCreateResult>({
      type: "branch.create",
      name,
      ...options,
    });
    return result.branch;
  }

  /**
   * Deletes the branch `name`: it takes no further commit, and its name stays
   * taken.
   *
   * @throws When the server does not advertise `branches`, when the session
   * lacks write access, or when there is no such branch.
   */
  async deleteBranch(name: BranchName): Promise<void> {
    await this.#branchRequest<BranchDeleteResult>({
      type: "branch.delete",
      name,
    });
  }

  /**
   * Returns the space's branches, deleted ones included.
   *
   * @throws When the server does not advertise `branches`.
   */
  async listBranches(): Promise<BranchInfo[]> {
    const result = await this.#branchRequest<BranchListResult>({
      type: "branch.list",
    });
    return result.branches;
  }

  /**
   * Returns the commits of a branch's history, newest first: those of
   * `options.branch` (absent, the branch this session is of) below
   * `options.before`, and at most `options.limit` of them.
   *
   * @throws When the server does not advertise `branches`, or when there is
   * no such branch.
   */
  async listHistory(
    options: { branch?: BranchName; before?: number; limit?: number } = {},
  ): Promise<CommitSummary[]> {
    const result = await this.#branchRequest<HistoryListResult>({
      type: "history.list",
      ...options,
    });
    return result.commits;
  }

  /**
   * Restores the space's default branch to the state `options.source`
   * (absent, the default branch) held as of `options.sourceSeq` (absent, its
   * head), and returns the seq of the commit that did, or `undefined` when
   * the default branch already held that state.
   *
   * @throws When the server does not advertise `branches`, when the session
   * lacks owner access, or when the point lies outside the source's history.
   */
  async restoreBranch(
    options: { source?: BranchName; sourceSeq?: number } = {},
  ): Promise<number | undefined> {
    const result = await this.#branchRequest<BranchRestoreResult>({
      type: "branch.restore",
      ...options,
    });
    return result.seq;
  }

  /**
   * Helper for the branch and history methods, which sends `request` for
   * this session and notes the server seq its result reports.
   */
  async #branchRequest<Result extends { serverSeq: number } & FabricValue>(
    request:
      | Omit<BranchCreateRequest, "requestId" | "space" | "sessionId">
      | Omit<BranchDeleteRequest, "requestId" | "space" | "sessionId">
      | Omit<BranchListRequest, "requestId" | "space" | "sessionId">
      | Omit<HistoryListRequest, "requestId" | "space" | "sessionId">
      | Omit<BranchRestoreRequest, "requestId" | "space" | "sessionId">,
  ): Promise<Result> {
    await this.#ensureSessionRestored();
    if (this.#client.serverFlags?.branches !== true) {
      throw protocolError(
        "memory server does not serve branch and history requests " +
          "(`branches` is not among its protocol flags)",
      );
    }
    const result = await this.#client.request<Result>({
      ...request,
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
    });
    this.#noteResult(result.serverSeq);
    return result;
  }

  async entityIdExists(
    id: EntityId,
  ): Promise<EntityIdLookupResult | undefined> {
    await this.#ensureSessionRestored();
    if (this.#client.serverFlags?.entityIdLookup !== true) {
      return undefined;
    }
    const result = await this.#client.request<EntityIdLookupResult>({
      type: "entity-id.exists",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      id,
    });

    this.#noteResult(result.serverSeq);
    return result;
  }

  /** Run a server-side read-only SQLite query against a cell-derived db. */
  async sqliteQuery(
    db: SqliteDbRef,
    sql: string,
    params?: SqliteParamsWire,
    reader?: SqliteQueryReader,
  ): Promise<SqliteQueryResult> {
    await this.#ensureSessionRestored();
    if (
      reader !== undefined &&
      this.#client.serverFlags?.sqliteQueryReader !== true
    ) {
      throw new Error(
        "sqlite: server does not support carried reader authorization",
      );
    }
    const paramFields = params === undefined
      ? {}
      : !Array.isArray(params) && unsafeObjectKeyIn(params) !== undefined
      ? { namedParams: Object.entries(params) }
      : { params };
    const result = await this.#client.request<SqliteQueryWireResult>({
      type: "sqlite.query",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      db,
      sql,
      ...paramFields,
      ...(reader === undefined ? {} : { reader }),
    });
    return {
      rows: result.rows.map(sqliteRowFromWire),
      columns: result.columns,
    };
  }

  // No `sqliteExecute` write RPC: writes go through the commit fold (a `sqlite`
  // op inside `transact`), applied atomically with cell ops — never a standalone
  // non-atomic write request.

  /**
   * Register an injected on-disk SQLite source (Phase 7, read-only v1). After
   * this, server-side reads for `id` resolve against the on-disk file at `path`
   * (attached read-only) instead of the cell-derived db; writes are rejected.
   */
  async registerSqliteDiskSource(
    id: string,
    path: string,
    beforeIssue?: () => void,
  ): Promise<SqliteRegisterDiskSourceResult> {
    await this.#ensureSessionRestored();
    const requestId = crypto.randomUUID();
    beforeIssue?.();
    return await this.#client.request<SqliteRegisterDiskSourceResult>({
      type: "sqlite.register-disk-source",
      requestId,
      space: this.space,
      sessionId: this.#sessionId,
      id,
      path,
    });
  }

  async watchSet(watches: WatchSpec[]): Promise<WatchView> {
    this.#assertOpen();
    const hadView = this.#watchView !== null;
    const { view } = await this.watchSetSync(
      watches,
      undefined,
      undefined,
      undefined,
      ({ view, sync }) => {
        if (hadView && !isEmptySync(sync)) view.emit(sync);
      },
    );
    return view;
  }

  /**
   * Replaces watches, or replays the owned set after queued changes apply.
   * `restore` is passed by `restore()` alone, for the watch set it
   * re-establishes. `consume` integrates the result synchronously, before the
   * view emits any effect that arrived after the response.
   */
  async watchSetSync(
    watches: WatchSpec[] | undefined,
    holdings?: SessionHolding[] | (() => SessionHolding[]),
    views?: ViewInterest[],
    restore?: typeof RESTORE_WATCH_SET,
    consume?: (result: WatchMutationResult) => void,
  ): Promise<WatchMutationResult> {
    this.#assertOpen();
    if (
      (views?.length ?? 0) > 0 &&
      this.#client.serverFlags?.viewScopedReplicationV1 !== true
    ) {
      throw new Error("Server does not support view-scoped replication");
    }
    const viewIntentVersion = views === undefined
      ? undefined
      : ++this.#viewIntentVersion;
    if (views !== undefined) {
      this.#viewInterests = views;
      this.#viewsDirty = true;
    }
    let requestedWatches: WatchSpec[];
    return await this.#runWatchMutation(
      (onResponse) => {
        requestedWatches = watches ?? this.#watchSpecs;
        const held = typeof holdings === "function" ? holdings() : holdings;
        return this.#client.requestWatchSet({
          type: "session.watch.set",
          requestId: crypto.randomUUID(),
          space: this.space,
          sessionId: this.#sessionId,
          watches: requestedWatches,
          ...(views === undefined ? {} : { views }),
          ...(held !== undefined
            ? { holdings: this.#client.declarableHoldings(held) }
            : {}),
        }, { onResponse });
      },
      (result) => {
        this.#noteResult(result.serverSeq);
        // A replay sends `#watchSpecs` as it stands. The restore's replay does
        // not queue with other mutations, so one of them can change
        // `#watchSpecs` while its request is on the wire, and writing the sent
        // set back would undo that change.
        if (watches !== undefined) this.#replaceWatchSpecs(requestedWatches);
        if (viewIntentVersion === this.#viewIntentVersion) {
          this.#viewsDirty = false;
        }
        this.#noteOperationWatchCursors(result.sync);
        if (this.#watchView === null) {
          this.#watchView = WatchView.fromSync(result.sync);
        } else {
          this.#watchView.applySync(result.sync, false);
        }
        this.#scheduleAck(result.serverSeq);
        const mutation = {
          view: this.#watchView,
          precedingSyncs: this.#takePrecedingWatchSyncs(),
          sync: result.sync,
        };
        consume?.(mutation);
        return mutation;
      },
      watches === undefined ? "apply" : "issue",
      { restoring: restore === RESTORE_WATCH_SET },
    );
  }

  /** Observes a reconnect that cannot retain the view protocol. */
  subscribeViewCapabilityLost(observer: () => void): () => void {
    this.#viewCapabilityLostObservers.add(observer);
    return () => this.#viewCapabilityLostObservers.delete(observer);
  }

  /**
   * Observes the newest seq of the space this session has learned of
   * (`serverSeq`) moving forward, whether by an answer to a request of its
   * own or by an update the server pushes. The seq is that of the space's
   * own history. It moves for commits this session hears of, its own and
   * those to documents it watches, and for an answer that names the space's
   * head, as listing its history or its branches does, which can name a
   * commit this session is not sent, such as one of another branch.
   */
  subscribeServerSeq(observer: (serverSeq: number) => void): () => void {
    this.#serverSeqObservers.add(observer);
    return () => this.#serverSeqObservers.delete(observer);
  }

  /**
   * Observes this session ending with an error, which `closeError` then
   * holds: a revocation (a takeover, an authorization denial, or a space
   * marked for instance names, which requires an update), a permanent
   * reopen denial, a restore the server cannot base on declared holdings, or
   * a client that gives up reconnecting. A session that has already ended
   * that way reports to a late observer synchronously. Normal closure and
   * ordinary reconnects do not report.
   */
  subscribeTermination(observer: (error: Error) => void): () => void {
    if (this.#terminated) {
      try {
        observer(this.#closeError!);
      } catch (cause) {
        console.error("session-termination subscriber threw:", cause);
      }
      return () => {};
    }
    if (this.#closed) return () => {};
    this.#terminationObservers.add(observer);
    return () => this.#terminationObservers.delete(observer);
  }

  /**
   * Replaces renderer interests independently from ordinary explicit watches.
   * `consume` integrates the result synchronously in watch-mutation order,
   * before a later mutation can read holdings or apply its response, and
   * before the view emits any effect that arrived after the response.
   */
  async viewSetSync(
    views: ViewInterest[],
    consume?: (result: WatchMutationResult) => void,
  ): Promise<WatchMutationResult> {
    this.#assertOpen();
    if (
      views.length > 0 &&
      this.#client.serverFlags?.viewScopedReplicationV1 !== true
    ) {
      throw new Error("Server does not support view-scoped replication");
    }
    // Record desired ownership before queueing the request. Reconnect can
    // restore while an older watch mutation still holds the send queue.
    this.#viewInterests = views;
    this.#viewsDirty = true;
    const viewIntentVersion = ++this.#viewIntentVersion;
    return await this.#runWatchMutation(
      (onResponse) => {
        const holdings = this.#client.serverFlags?.sessionHoldings === true
          ? this.#client.declarableHoldings(this.#declaredHoldings())
          : undefined;
        return this.#client.requestWatchSet({
          type: "session.watch.set",
          requestId: crypto.randomUUID(),
          space: this.space,
          sessionId: this.#sessionId,
          watches: this.#watchSpecs,
          views,
          ...(holdings === undefined ? {} : { holdings }),
        }, { onResponse });
      },
      (result) => {
        if (viewIntentVersion === this.#viewIntentVersion) {
          this.#viewsDirty = false;
        }
        this.#noteResult(result.serverSeq);
        this.#noteOperationWatchCursors(result.sync);
        if (this.#watchView === null) {
          this.#watchView = WatchView.fromSync(result.sync);
        } else this.#watchView.applySync(result.sync, false);
        this.#scheduleAck(result.serverSeq);
        const mutation = {
          view: this.#watchView,
          precedingSyncs: this.#takePrecedingWatchSyncs(),
          sync: result.sync,
        };
        consume?.(mutation);
        return mutation;
      },
      "apply",
    );
  }

  async watchAdd(watches: WatchSpec[]): Promise<WatchView> {
    this.#assertOpen();
    const hadView = this.#watchView !== null;
    const { view } = await this.watchAddSync(watches, ({ view, sync }) => {
      if (hadView && !isEmptySync(sync)) view.emit(sync);
    });
    return view;
  }

  /**
   * Adds watches. `consume` integrates the result synchronously, before the
   * view emits any effect that arrived after the response.
   */
  async watchAddSync(
    watches: WatchSpec[],
    consume?: (result: WatchMutationResult) => void,
  ): Promise<WatchMutationResult> {
    this.#assertOpen();
    return await this.#runWatchMutation(
      async (onResponse) => {
        const requestStart = performance.now();
        const result = await this.#client.request<WatchAddResult>({
          type: "session.watch.add",
          requestId: crypto.randomUUID(),
          space: this.space,
          sessionId: this.#sessionId,
          watches,
        }, { onResponse });
        logger.time(requestStart, "watchAdd", "request");
        return result;
      },
      (result) => {
        const applyStart = performance.now();
        this.#noteResult(result.serverSeq);
        if (this.#watchSpecPositions.size !== this.#watchSpecs.length) {
          this.#replaceWatchSpecs([
            ...new Map(this.#watchSpecs.map((watch) => [watch.id, watch]))
              .values(),
          ]);
        }
        for (const watch of watches) {
          const positions = this.#watchSpecPositions.get(watch.id);
          if (positions !== undefined) this.#watchSpecs[positions[0]] = watch;
          else {
            this.#watchSpecPositions.set(watch.id, [this.#watchSpecs.length]);
            this.#watchSpecs.push(watch);
          }
        }
        this.#noteOperationWatchCursors(result.sync);
        if (this.#watchView === null) {
          this.#watchView = WatchView.fromSync(result.sync);
        } else {
          this.#watchView.applySync(result.sync, false);
        }
        this.#scheduleAck(result.serverSeq);
        const mutation = {
          view: this.#watchView,
          precedingSyncs: this.#takePrecedingWatchSyncs(),
          sync: result.sync,
        };
        logger.time(applyStart, "watchAdd", "apply");
        consume?.(mutation);
        return mutation;
      },
    );
  }

  /**
   * Removes watches from both the live session and reconnect intent, retaining
   * unrelated watches acquired by preceding mutations during concurrent refresh.
   * A server advertising `watchRemoveV1` is sent the ids alone, and answers
   * with what changed; any other is sent the whole remaining set. `consume`
   * integrates the result synchronously, before the view emits any effect
   * that arrived after the response.
   */
  async watchRemoveSync(
    watchIds: readonly string[],
    consume?: (result: WatchMutationResult) => void,
  ): Promise<WatchMutationResult> {
    const removed = new Set(watchIds);
    let watches: WatchSpec[] = [];
    return await this.#runWatchMutation(
      (onResponse) =>
        this.#client.request<WatchSetResult>(
          this.#client.serverFlags?.watchRemoveV1 === true
            ? {
              type: "session.watch.remove",
              requestId: crypto.randomUUID(),
              space: this.space,
              sessionId: this.#sessionId,
              watchIds: [...removed],
            }
            : {
              type: "session.watch.set",
              requestId: crypto.randomUUID(),
              space: this.space,
              sessionId: this.#sessionId,
              watches,
            },
          { onResponse },
        ),
      (result) => {
        this.#noteResult(result.serverSeq);
        this.#noteOperationWatchCursors(result.sync);
        if (this.#watchView === null) {
          this.#watchView = WatchView.fromSync(result.sync);
        } else {
          this.#watchView.applySync(result.sync, false);
        }
        this.#scheduleAck(result.serverSeq);
        const mutation = {
          view: this.#watchView,
          precedingSyncs: this.#takePrecedingWatchSyncs(),
          sync: result.sync,
        };
        consume?.(mutation);
        return mutation;
      },
      "apply",
      {
        // Cancellation is local intent from the moment this removal's turn
        // comes, while it waits for a restore and even when its request
        // fails: a reconnect must not restore a watch its last subscriber
        // removed.
        onTurn: () => {
          watches = this.#watchSpecs.filter((watch) => !removed.has(watch.id));
          this.#replaceWatchSpecs(watches);
        },
      },
    );
  }

  async ack(seenSeq: number): Promise<void> {
    if (this.#closed) {
      return;
    }
    if (!this.#client.isConnected() || seenSeq <= this.#ackedSeq) {
      this.#ackedSeq = Math.max(this.#ackedSeq, seenSeq);
      return;
    }
    await this.#client.request({
      type: "session.ack",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      seenSeq,
    });
    this.#ackedSeq = Math.max(this.#ackedSeq, seenSeq);
  }

  handleEffect(effect: SessionSync): void {
    if (this.#closed) {
      return;
    }
    if (this.#arrivalsBehindWatchResponses.length > 0) {
      this.#arrivalsBehindWatchResponses.push({ kind: "effect", effect });
      return;
    }
    this.#receiveEffect(effect);
  }

  /** Helper for `handleEffect()`, which handles an effect in its turn. */
  #receiveEffect(effect: SessionSync): void {
    if (this.#closed) {
      return;
    }
    pushedSyncs.add(effect);
    this.#noteResult(effect.toSeq);
    this.#noteOperationWatchCursors(effect);
    if (this.#watchView === null) {
      this.#watchView = WatchView.fromSync(effect);
      this.#precedingWatchSyncs.push(effect);
    } else if (this.#precedingWatchSyncs.length > 0) {
      this.#watchView.applySync(effect, false);
      this.#precedingWatchSyncs.push(effect);
    } else {
      this.#watchView.applySync(effect, true);
    }
    this.#scheduleAck(effect.toSeq);
    this.#noteCaughtUpLocalSeq(effect.caughtUpLocalSeq);
  }

  /** Waits for session authentication and watch restoration on this connection. */
  async whenRestored(): Promise<void> {
    this.#assertOpen();
    await this.#restoreComplete?.promise;
  }

  /** Requires the next restore to use the replica's actual holdings. */
  invalidateDelivery(error: Error): void {
    this.#invalidDelivery = error;
  }

  async restore(): Promise<void> {
    if (this.#closed) {
      return;
    }
    if (
      (this.holdingsProvider !== undefined ||
        this.#invalidDelivery !== undefined) &&
      this.#client.serverFlags?.sessionHoldings !== true
    ) {
      // Replica-owned holdings and receive failures require a client-owned
      // baseline: the server may have recorded an unapplied frame as delivered.
      this.#terminateSession(
        new Error(
          "memory session cannot be restored: the server does not " +
            "advertise sessionHoldings, so the replica's declared " +
            "holdings cannot be the reconnect's delivery base",
        ),
      );
      return;
    }
    // A `SessionHolding` cannot name explicit scope instances. Such a view
    // needs its replica's provider to supply a representable recovery baseline.
    if (
      this.#invalidDelivery !== undefined &&
      this.holdingsProvider === undefined &&
      this.#watchView?.entities.some((entity) => entity.scopeKey !== undefined)
    ) {
      this.#terminateSession(this.#invalidDelivery);
      return;
    }
    if (this.#restoreComplete === undefined) {
      this.#restoreComplete = Promise.withResolvers<void>();
      // Session closure rejects this barrier even if no consumer is waiting.
      this.#restoreComplete.promise.catch(() => {});
    }
    if (
      this.#client.serverFlags?.viewScopedReplicationV1 !== true &&
      (this.#viewInterests.length > 0 || this.#viewsDirty)
    ) {
      this.#viewInterests = [];
      this.#viewIntentVersion++;
      this.#viewsDirty = true;
      for (const observer of this.#viewCapabilityLostObservers) observer();
    }
    const run = ++this.#restoreRun;
    const invalidDelivery = this.#invalidDelivery;
    this.#cancelHeldRestore();
    this.#restoring = true;
    this.#readyOnConnection = false;
    let replayedThroughLocalSeq = 0;
    try {
      let restored: SessionOpenResult;
      try {
        restored = await this.#reopen();
      } catch (error) {
        if (isSessionRevokedError(error)) {
          this.#terminateSession(error as Error);
          return;
        }
        throw error;
      }
      if (this.#closed) {
        return;
      }
      // Reopened, the session no longer waits on its own retry. The restart
      // backoff starts over only once the whole restore succeeds: the watch
      // set can still be refused and hold the session again.
      const wasHeld = this.#held;
      this.#cancelHeldRestore();
      this.#held = false;
      this.#readyOnConnection = true;
      replayedThroughLocalSeq = Math.max(
        0,
        maxOf(this.#outstandingCommits.keys()),
      );
      const replayTasks = [...this.#outstandingCommits.entries()].map((
        [localSeq, pendingCommit],
      ) =>
        this.#sendOutstandingCommit(localSeq, pendingCommit, {
          throwOnConnectionError: true,
        })
      );
      // A watch response that arrived on the lost connection and has not been
      // applied waits on a request the restore sends again, so it never will
      // be: the effects that followed it come ahead of what the restore brings.
      for (const arrival of [...this.#arrivalsBehindWatchResponses]) {
        if (arrival.kind === "response") {
          this.#endWatchResponse(arrival.response);
        }
      }
      if (restored.sync) {
        this.#noteCaughtUpLocalSeq(restored.sync.caughtUpLocalSeq);
        this.#noteOperationWatchCursors(restored.sync);
        if (this.#watchView === null) {
          this.#watchView = WatchView.fromSync(restored.sync);
        } else {
          this.#watchView.applySync(restored.sync, false);
        }
        if (
          !isEmptySync(restored.sync) ||
          restored.sync.caughtUpLocalSeq !== undefined
        ) {
          this.#watchView.emit(restored.sync);
          if (restored.sync.caughtUpLocalSeq !== undefined) {
            this.#forwardedCaughtUpLocalSeq = Math.max(
              this.#forwardedCaughtUpLocalSeq,
              restored.sync.caughtUpLocalSeq,
            );
          }
        }
        this.#scheduleAck(restored.serverSeq);
      } else if (restored.resumed === true && this.#watchSpecs.length > 0) {
        this.#scheduleAck(restored.serverSeq);
      }
      this.#noteCaughtUpLocalSeq(restored.caughtUpLocalSeq);
      // Forward a top-level-only caught-up marker (resume with no sync) to
      // WatchView subscribers; the guard above suppresses a duplicate when a
      // real sync already carried it.
      this.#forwardCaughtUpLocalSeqToWatchers(restored.caughtUpLocalSeq);
      if (
        restored.resumed !== true &&
        (this.#watchSpecs.length > 0 || this.#viewInterests.length > 0)
      ) {
        this.#watchSetOwed = true;
      }
      if (this.#viewsDirty || this.#watchSetOwed) {
        // The server forgot this session (or never had it): re-establish
        // the watch set, declaring what the replica still holds so the
        // response carries the difference rather than the whole union.
        await this.watchSetSync(
          undefined,
          this.#declaredHoldings(),
          this.#viewsDirty || this.#viewInterests.length > 0
            ? this.#viewInterests
            : undefined,
          RESTORE_WATCH_SET,
          ({ view, sync }) => {
            if (!isEmptySync(sync)) view.emit(sync);
          },
        );
        this.#watchSetOwed = false;
      } else {
        this.#throwIfDisconnectedDuringRestore();
        this.#resendWatchRequests(restored.resumed !== true);
      }
      this.#rejoinPresenceRooms();
      await Promise.all(replayTasks);
      if (
        this.#client.isConnected() && this.#invalidDelivery === invalidDelivery
      ) this.#invalidDelivery = undefined;
      this.#restoreComplete?.resolve();
      this.#restoreComplete = undefined;
      this.#heldRestores = 0;
      if (wasHeld) this.#client.noteHoldEnded();
    } catch (error) {
      // A permanent authorization denial or explicit update requirement in the reopen — the initial
      // session.open OR the watch re-establishment (watchSetSync) that follows a
      // fresh, non-resumed session — terminates just this session with the real
      // error: its pending commits and waiters reject with it, and its next watch
      // or transact rethrows it. It must NOT propagate to the client-wide
      // reconnect loop, which would then fail sessions for other spaces on the
      // same client. Recoverable failures propagate to the reconnect loop.
      if (
        isPermanentAuthorizationError(error) ||
        isClientUpdateRequiredError(error)
      ) {
        this.#terminateSession(error as Error);
        return;
      }
      // A retriable denial of a session authenticated on the connection,
      // such as the router's while this space's toolshed is down, holds
      // this session alone: it retries on this connection with its own
      // backoff, keeping its commits and waiters, while the connection's
      // other sessions restore and new mounts proceed. A signed open's
      // retriable denial is an anti-replay race only a new connection's
      // challenge heals, so it still propagates.
      if (this.#holdsRestore(error)) {
        this.#holdRestore(
          (error as { [ROUTED_AUTH_REFUSAL]?: true })[ROUTED_AUTH_REFUSAL]
            ? ROUTED_RETRY_FLOOR_MS
            : 0,
        );
        return;
      }
      // A route cancelled during this restore ends the hold, as the abort
      // listener the restore removed would have.
      if (this.#routeSignal?.aborted) this.#endHold();
      throw error;
    } finally {
      if (run === this.#restoreRun) {
        this.#restoring = false;
        if (!this.#closed && this.#outstandingCommits.size > 0) {
          this.#replayOutstandingCommits(replayedThroughLocalSeq);
        }
      }
    }
  }

  /** Whether `restore()` holds this session on `error` rather than throwing. */
  #holdsRestore(error: unknown): boolean {
    return isRetriableAuthorizationError(error) &&
      typeof this.#auth === "object" &&
      this.#client.serverFlags?.connectionAuth === true;
  }

  /**
   * Helper for `restore()`, which retries this session's restore after the
   * reconnect backoff. A drop in the meantime cancels the retry, and the
   * client's reconnect restores the session instead.
   */
  #holdRestore(floorMs = 0): void {
    // After a denial in the watch phase the reopen has already made this
    // session ready. Only this keeps `restore()`'s `finally` from replaying
    // its commits, and `transact()` from sending new ones, before the
    // session is restored.
    this.#readyOnConnection = false;
    const signal = this.#routeSignal;
    // A route already cancelled, as it can be while the watch set is
    // re-established, ends the hold now, as a later cancellation would.
    if (signal?.aborted) {
      this.#endHold();
      return;
    }
    this.#held = true;
    // Closing the session or dropping the connection cancels this retry,
    // and `restore()` cancels it as it starts. `restore()` also does nothing
    // for a closed session and fails while disconnected, so the retry
    // checks neither. A router's refusal of the key's authentication passes
    // over seconds, so a retry after one waits a second with the backoff on
    // top of it, which keeps the backoff's jitter: sessions held together
    // do not all retry in the same millisecond.
    const timer = setTimeout(() => {
      void this.restore().catch((error) => {
        // A closed session needs no connection, and a cancelled route is
        // its owner's. Any other failure is what the reconnect loop
        // answers with a new connection, except a lost connection: a drop
        // has already started one, and a retry whose signer outlived its
        // connection must not discard the connection that replaced it.
        if (!this.#closed && !signal?.aborted && !isConnectionError(error)) {
          this.#client.restartConnection(
            error instanceof Error ? error : new Error(String(error)),
          );
        }
      });
    }, floorMs + reconnectDelayMs(this.#heldRestores++));
    // A route cancelled while the session waits ends the wait.
    const abort = () => this.#endHold();
    signal?.addEventListener("abort", abort, { once: true });
    this.#heldRestore = () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", abort);
    };
  }

  #cancelHeldRestore(): void {
    const cancel = this.#heldRestore;
    this.#heldRestore = undefined;
    cancel?.();
  }

  /**
   * Ends a hold other than by a drop: the session reopened, closed, ended or
   * lost its route. Once no session is held, the client's restarts back off
   * from the start again.
   */
  #endHold(): void {
    this.#cancelHeldRestore();
    if (!this.#held) return;
    this.#held = false;
    this.#client.noteHoldEnded();
  }

  /**
   * Asks the server to end this session with `session.close`, where the
   * server advertises `sessionClose` and the session is open on the
   * connection that is up, and resolves once the server has answered or the
   * request has failed. The server ends the session's presence memberships
   * and keeps it resumable for its detach grace, and a server that ends a
   * closed session's demand (04-protocol.md §4.3.7) counts it as client
   * demand no longer; a session whose connection only closes stays demand
   * for that grace, since its client may come back. Asks once: a later call
   * resolves with the first, and `close()` sends nothing more.
   *
   * The session serves no request once the server has ended it, so its
   * holder closes it next. A holder that closes the session's connection
   * too calls this first and waits for it, since `close()` does not wait for
   * the answer, and a connection closed meanwhile can drop the request
   * unsent.
   */
  endOnServer(): Promise<void> {
    if (this.#ended !== undefined) return this.#ended;
    if (
      this.#client.serverFlags?.sessionClose !== true ||
      !this.#client.isConnected() || !this.#readyOnConnection
    ) {
      return Promise.resolve();
    }
    this.#ended = this.#client.request({
      type: "session.close",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
    }, { whileConnected: true }).then(() => undefined, () => undefined);
    return this.#ended;
  }

  async close(): Promise<void> {
    if (this.#closed) {
      return;
    }
    this.#closed = true;
    this.#closeError = new Error("memory session closed");
    this.#endHold();
    // The server ends the session, and with it the session's presence
    // memberships. The answer is not waited for here; a caller that closes
    // the connection next waits for it through `endOnServer()` first.
    void this.endOnServer();
    if (this.#ended === undefined) {
      // No `session.close` was sent. The relay keeps a membership until it
      // hears otherwise, and a closed session sends nothing further on its
      // own, so each room is left now; the leave is not waited for.
      for (const state of this.#presenceRooms.values()) {
        void this.#client.request({
          type: "presence.leave",
          requestId: crypto.randomUUID(),
          space: this.space,
          sessionId: this.#sessionId,
          room: state.room,
        }).catch(() => undefined);
      }
    }
    // Observers hear the close as a failure.
    this.#endPresenceRooms(this.#closeError);
    this.#restoreComplete?.reject(this.#closeError);
    this.#restoreComplete = undefined;
    this.#endWatchRequests(this.#closeError);
    this.#readyOnConnection = false;
    this.#client.forgetSession(this);
    this.#rejectCaughtUpLocalSeqWaiters(this.#closeError);
    const background = [...this.#background];
    this.#background.clear();
    await Promise.allSettled(background);
    // No send is still in flight, so a commit still outstanding has no answer.
    this.#settleOutstandingCommits(new Error("memory session closed"));
    this.#replaceWatchSpecs([]);
    this.#viewInterests = [];
    this.#viewCapabilityLostObservers.clear();
    this.#terminationObservers.clear();
    this.#serverSeqObservers.clear();
    this.#watchView?.close();
    this.#watchView = null;
  }

  handleRevoked(reason: SessionRevokedMessage["reason"]): void {
    if (this.#closed) {
      return;
    }
    if (reason === "instance-names") {
      // A naming commit marked the space (INV-16). The revocation carries no
      // message, so the refusal's message is made from the space.
      const error = Object.assign(
        new Error(
          `Space ${this.space} now holds data written with instance names, ` +
            "which this runtime does not use",
        ),
        { name: "SessionRevokedError", clientUpdateRequired: true as const },
      );
      this.#client.noteClientUpdateRequired(error);
      this.#terminateSession(error);
      return;
    }
    const error = new Error(`memory session revoked: ${reason}`);
    error.name = reason === "taken-over"
      ? "SessionRevokedError"
      : "AuthorizationError";
    // A session open when its space is deleted reports the deletion as a
    // refused reopen would.
    if (reason === "deleted") {
      (error as Error & { deleted?: true }).deleted = true;
    }
    this.#terminateSession(error);
  }

  /**
   * Close this session terminally with `error`: settle its outstanding commits,
   * one the server has accepted with its verdict and the rest by rejecting
   * them, reject its caught-up waiters, forget it from the client, and drop its
   * watch state.
   * The stored error is what `#assertOpen()` rethrows for any later call, so a
   * storage subscriber observes the real cause on its next watch or transact.
   * Shared by session revocation, a permanent reopen authorization denial,
   * a restore against a server that cannot take declared holdings, and
   * a permanent connection failure.
   */
  #terminateSession(error: Error): void {
    // Terminal: nothing on this session works again. Termination observers
    // hear the error below; this line is the record of why.
    logger.error("session-terminated", () => [
      `session ${JSON.stringify(this.#sessionId)} on ` +
      `${JSON.stringify(this.space)} ended: ${describeError(error)}`,
    ]);
    this.#closed = true;
    this.#terminated = true;
    this.#closeError = error;
    this.#endHold();
    this.#restoreComplete?.reject(error);
    this.#restoreComplete = undefined;
    this.#endWatchRequests(error);
    this.#readyOnConnection = false;
    this.#client.forgetSession(this);
    // An accepted commit settles with its verdict: a session the commit's own
    // ACL write revokes is told so right after the verdict, which can reach it
    // before the commit's send settles.
    this.#settleOutstandingCommits(error);
    this.#rejectCaughtUpLocalSeqWaiters(error);
    this.#replaceWatchSpecs([]);
    this.#viewInterests = [];
    this.#viewCapabilityLostObservers.clear();
    this.#watchView?.close();
    this.#watchView = null;
    this.#endPresenceRooms(error);
    this.#serverSeqObservers.clear();
    const observers = [...this.#terminationObservers];
    this.#terminationObservers.clear();
    for (const observer of observers) {
      try {
        observer(error);
      } catch (cause) {
        console.error("session-termination subscriber threw:", cause);
      }
    }
  }

  /**
   * Settles and forgets every outstanding commit: one whose acceptance has
   * arrived with its verdict, the rest by rejecting them with `error`.
   */
  #settleOutstandingCommits(error: Error): void {
    for (const pending of this.#outstandingCommits.values()) {
      if (pending.applied !== undefined) {
        pending.pending.resolve(pending.applied);
      } else {
        pending.pending.reject(error);
      }
    }
    this.#outstandingCommits.clear();
  }

  /** Terminates the session when its client cannot restore the connection. */
  handleConnectionFailure(error: Error): void {
    if (this.#closed) return;
    this.#terminateSession(error);
  }

  /**
   * Marks the session as needing a restore on the next connection. A closed
   * session is no longer the client's, so the client never calls this on one.
   */
  handleDisconnect(): void {
    // The next connection restores this session; a held retry belongs to
    // the connection that is gone.
    this.#held = false;
    this.#cancelHeldRestore();
    this.#heldRestores = 0;
    this.#readyOnConnection = false;
    // The restore this session now needs is pending from here on, so a
    // request made before the reconnect reaches it waits for it.
    if (this.#restoreComplete === undefined) {
      this.#restoreComplete = Promise.withResolvers<void>();
      this.#restoreComplete.promise.catch(() => {});
    }
  }

  async #joinPresence(state: PresenceRoomState): Promise<void> {
    const result = await this.#client.request<PresenceJoinResult>({
      type: "presence.join",
      requestId: crypto.randomUUID(),
      space: this.space,
      sessionId: this.#sessionId,
      room: state.room,
    });
    state.participantId = result.participantId;
    state.participants = new Map(
      result.participants.map((participant) => [
        participant.participantId,
        participant,
      ]),
    );
  }

  /**
   * Sends `publication`, the room's record at `revision`, once the session is
   * restored and the current join has settled — a reconnect in progress
   * reopens the session and rejoins the room, and a publication sent before
   * either has completed would be refused as not joined. A publication
   * overtaken by a newer one while it waited is not sent: the relay wants
   * only the latest, and it refuses a revision that does not advance. A
   * connection error is not reported, since the reconnect that follows
   * rejoins and republishes; any other refusal reaches the observers.
   */
  #publishPresence(
    state: PresenceRoomState,
    revision: number,
    publication: PresencePublication,
  ): void {
    const send = async (): Promise<void> => {
      // A restore that begins while the join is awaited replaces it, so the
      // wait is repeated until the join awaited is still the room's.
      for (;;) {
        const joined = state.joined;
        await this.#ensureSessionRestored();
        await joined;
        if (state.joined === joined) break;
      }
      if (
        this.#closed || state.revision !== revision ||
        this.#presenceRooms.get(state.room) !== state
      ) {
        return;
      }
      await this.#client.request({
        type: "presence.publish",
        requestId: crypto.randomUUID(),
        space: this.space,
        sessionId: this.#sessionId,
        room: state.room,
        revision,
        name: publication.name,
        facets: publication.facets,
      });
    };
    void send().catch(this.#presenceFailure(state));
  }

  /**
   * What tells `state`'s observers that a presence request failed, unless
   * the connection went away or the client closed, which say so themselves.
   */
  #presenceFailure(state: PresenceRoomState): (error: unknown) => void {
    return (error) => {
      if (isConnectionError(error) || this.#closed) return;
      this.#deliverPresence(state, {
        kind: "failure",
        error: error instanceof Error ? error : new Error(String(error)),
      });
    };
  }

  /**
   * Rejoins every room after the session is re-established, delivering the
   * new snapshot and republishing the last record at a fresh revision. The
   * relay assigned a new participant id with the new connection, so a
   * snapshot rather than an upsert is what tells the observers.
   */
  #rejoinPresenceRooms(): void {
    for (const state of this.#presenceRooms.values()) {
      state.joined = this.#joinPresence(state);
      void state.joined.then(() => {
        if (this.#presenceRooms.get(state.room) !== state) return;
        this.#deliverPresence(state, {
          kind: "snapshot",
          participantId: state.participantId,
          participants: [...state.participants.values()],
        });
        if (state.publication !== null) {
          state.revision += 1;
          this.#publishPresence(state, state.revision, state.publication);
        }
      }).catch(this.#presenceFailure(state));
    }
  }

  #deliverPresence(state: PresenceRoomState, event: PresenceEvent): void {
    for (const observer of state.observers) {
      this.#deliverPresenceTo(observer, event);
    }
  }

  #deliverPresenceTo(
    observer: (event: PresenceEvent) => void,
    event: PresenceEvent,
  ): void {
    try {
      observer(event);
    } catch (cause) {
      console.error("presence observer threw:", cause);
    }
  }

  /** Ends every room with `error`, telling each observer once. */
  #endPresenceRooms(error: Error): void {
    const rooms = [...this.#presenceRooms.values()];
    this.#presenceRooms.clear();
    for (const state of rooms) {
      this.#deliverPresence(state, { kind: "failure", error });
    }
  }

  #queueBackground(task: Promise<void>): void {
    const tracked = task
      .catch(() => undefined)
      .finally(() => this.#background.delete(tracked));
    this.#background.add(tracked);
  }

  #scheduleAck(seenSeq: number): void {
    if (this.#closed) {
      return;
    }
    this.#pendingAckSeq = Math.max(this.#pendingAckSeq, seenSeq);
    if (this.#ackScheduled || this.#ackFlushing) {
      return;
    }
    this.#ackScheduled = true;
    this.#queueBackground(
      (async () => {
        await new Promise<void>((resolve) => setTimeout(resolve, 0));
        this.#ackScheduled = false;
        this.#ackFlushing = true;
        try {
          await this.#flushScheduledAcks();
        } finally {
          this.#ackFlushing = false;
          if (
            this.#pendingAckSeq > this.#ackedSeq &&
            !this.#closed &&
            this.#client.isConnected()
          ) {
            this.#scheduleAck(this.#pendingAckSeq);
          }
        }
      })(),
    );
  }

  async #flushScheduledAcks(): Promise<void> {
    while (true) {
      const target = this.#pendingAckSeq;
      if (
        this.#closed || target <= this.#ackedSeq || !this.#client.isConnected()
      ) {
        this.#ackedSeq = Math.max(this.#ackedSeq, target);
        return;
      }
      await this.#client.request({
        type: "session.ack",
        requestId: crypto.randomUUID(),
        space: this.space,
        sessionId: this.#sessionId,
        seenSeq: target,
      });
      this.#ackedSeq = Math.max(this.#ackedSeq, target);
      if (this.#pendingAckSeq <= this.#ackedSeq) {
        return;
      }
    }
  }

  /**
   * Enable/disable concurrent watch refresh for THIS session (default off).
   * Set by the runner from the `experimentalConcurrentWatchRefresh` storage
   * setting. Per-session by design — no process global — so one storage
   * manager's choice never leaks to another client in the same process.
   */
  setConcurrentWatchRefresh(enabled: boolean): void {
    this.#concurrentWatchRefresh = enabled;
  }

  #takePrecedingWatchSyncs(): SessionSync[] {
    const syncs = this.#precedingWatchSyncs;
    this.#precedingWatchSyncs = [];
    // Effects can arrive between request issue and response application. They
    // were observed against the old watch spec, so replay their operation
    // cursors after the mutation has installed the new spec as well.
    for (const sync of syncs) this.#noteOperationWatchCursors(sync);
    return syncs;
  }

  /**
   * Serialize a watch mutation (`watch.set` / `watch.add`). `send` issues the
   * request; `apply` mutates the session view (`#watchSpecs` / `#watchView`)
   * from the response. Splitting them lets concurrent mode overlap the request
   * round trips while keeping application ordered. A mutation whose request is
   * derived from session state (`watchRemoveSync`) passes `sendAfter: "apply"`,
   * which also holds `send` until every preceding response has been applied;
   * it still claims its place in issue order, so later mutations wait behind
   * it.
   *
   * A mutation whose turn comes while its session is disconnected or has not
   * reopened keeps the turn and waits in it until the restore completes, so
   * mutations reach the wire in call order across a reconnect. `onTurn` runs
   * when the turn comes, before that wait. A request lost with its connection
   * is sent again by the restore that follows, and its mutation applies the
   * response to that (see `#applyWatchResponse()`). `restoring` marks the
   * watch set `restore()` re-establishes, which does not queue here at all.
   */
  async #runWatchMutation<R, T>(
    send: (onResponse: () => void) => Promise<R>,
    apply: (result: R) => T,
    sendAfter: "issue" | "apply" = "issue",
    options: { restoring?: boolean; onTurn?: () => void } = {},
  ): Promise<T> {
    this.#assertOpen();
    if (options.restoring === true) {
      return await this.#sendRestoreWatchMutation(send, apply);
    }
    const { onTurn } = options;
    if (!this.#concurrentWatchRefresh) {
      // Single-flight (default): send + apply run together, chained on the
      // prior mutation's completion. Nothing is issued until the previous
      // mutation fully resolves. `apply` runs some microtasks after the
      // response arrives, and a transport can hand over a later effect in
      // between; `handleEffect()` holds such an effect until `apply` has run
      // (`#arrivalsBehindWatchResponses`).
      const previous = this.#watchApply;
      const current: Promise<T> = previous.catch(() => undefined).then(
        async () => {
          onTurn?.();
          while (this.#watchMutationWaitsForRestore()) {
            await this.#waitForSessionRestore();
          }
          this.#assertOpen();
          return await this.#applyWatchResponse(
            this.#sendWatchRequest(send),
            apply,
          );
        },
      );
      this.#watchApply = current.then(() => undefined, () => undefined);
      return await current;
    }
    // Concurrent: preserve wire order across the WHOLE watch-mutation family
    // (set + add) by issuing requests in call order, while applying responses
    // in that same order.
    //  - `#watchIssue` advances as soon as `send()` has been called (its frame
    //    scheduled ahead of the next mutation's), so an earlier `watch.set` can
    //    never be overtaken on the wire by a later `watch.add`.
    //  - the apply step waits for [prior apply, this response], so `#watchSpecs`
    //    / `#watchView` mutate in call order regardless of which response lands
    //    first.
    const previousApply = this.#watchApply;
    // A removal derives a full replacement set from `#watchSpecs`, so its
    // send must see earlier acquisitions applied. Reserve its place in the
    // issue chain while waiting, keeping later acquisitions behind it.
    const readyToIssue = sendAfter === "apply"
      ? Promise.all([this.#watchIssue, previousApply])
      : this.#watchIssue;
    let request!: WatchRequest<R>;
    const issued = readyToIssue.catch(() => undefined).then(async () => {
      onTurn?.();
      while (this.#watchMutationWaitsForRestore()) {
        await this.#waitForSessionRestore();
      }
      this.#assertOpen();
      request = this.#sendWatchRequest(send);
    });
    this.#watchIssue = issued.then(() => undefined, () => undefined);

    const current: Promise<T> = Promise.all([
      previousApply.catch(() => undefined),
      issued,
    ]).then(() => this.#applyWatchResponse(request, apply));
    this.#watchApply = current.then(() => undefined, () => undefined);
    return await current;
  }

  /**
   * Whether a watch mutation sent now would reach a session its server does
   * not have open: the connection is down, or this session has not reopened
   * on the current connection. The second is separate because a session's
   * restore takes as long as its own reopening takes, so a session can sit
   * connected with its restore unfinished. `#readyOnConnection` is false
   * only while a reconnect is running, while this session's restore is
   * pending, or once the session has closed, and `#waitForSessionRestore()`
   * waits on the first two and throws on the third, so a turn waiting on this
   * never spins.
   */
  #watchMutationWaitsForRestore(): boolean {
    return !this.#client.isConnected() || !this.#readyOnConnection;
  }

  /**
   * Helper for `#runWatchMutation()`, which waits for this session's restore,
   * if one is pending, and otherwise for the reconnect in progress, if any.
   * The caller checks `#watchMutationWaitsForRestore()` again afterwards, in
   * the same synchronous step as its send, since the connection can drop in
   * between. Throws the session's close error when the session closes, and the
   * client's error when it gives up reconnecting.
   */
  async #waitForSessionRestore(): Promise<void> {
    this.#assertOpen();
    if (this.#restoreComplete !== undefined) {
      await this.#restoreComplete.promise;
    } else if (!this.#client.isConnected()) {
      await this.#client.restoreConnection();
    }
  }

  /**
   * Helper for `#runWatchMutation()`, which sends a mutation's request and
   * tracks it until the mutation has applied the response or failed.
   */
  #sendWatchRequest<R>(
    send: (onResponse: () => void) => Promise<R>,
  ): WatchRequest<R> {
    const request: WatchRequest<R> = {
      send,
      response: this.#sendAwaitedWatchRequest(send),
      verdict: undefined,
      resent: awaitResend(),
      writeFailures: 0,
    };
    this.#noteWatchVerdict(request);
    this.#unappliedWatchRequests.add(request);
    return request;
  }

  /**
   * Sends a watch request with `send`, and returns the promise of its
   * response, which effects arriving after the response then wait for, until
   * `#endWatchResponse()` is called with it.
   */
  #sendAwaitedWatchRequest<R>(
    send: (onResponse: () => void) => Promise<R>,
  ): Promise<R> {
    // The response arrives after `send` returns, since a request is sent
    // only after an await.
    const response: Promise<R> = send(() => {
      if (!this.#awaitedWatchResponses.has(response)) return;
      this.#arrivalsBehindWatchResponses.push({ kind: "response", response });
    });
    this.#awaitedWatchResponses.add(response);
    return response;
  }

  /**
   * Records that the response `response` promises has been applied or will
   * not be, and handles the effects that no longer wait behind a response.
   */
  #endWatchResponse(response: Promise<unknown>): void {
    this.#awaitedWatchResponses.delete(response);
    this.#arrivalsBehindWatchResponses = this.#arrivalsBehindWatchResponses
      .filter((arrival) =>
        arrival.kind === "effect" || arrival.response !== response
      );
    for (;;) {
      const [arrival] = this.#arrivalsBehindWatchResponses;
      if (arrival?.kind !== "effect") return;
      this.#arrivalsBehindWatchResponses.shift();
      try {
        this.#receiveEffect(arrival.effect);
        // deno-coverage-ignore-start -- only a bug in effect handling lands here
      } catch (cause) {
        // The effect never reached the replica, which is now behind the
        // server: restore against what it holds, as for a frame the client
        // could not read.
        const error = cause instanceof Error ? cause : new Error(String(cause));
        this.invalidateDelivery(error);
        this.#client.restartConnection(error);
      }
      // deno-coverage-ignore-stop
    }
  }

  /**
   * Records the server's answer to `request`'s latest send as its `verdict`
   * once there is one. A send lost with its connection gets none, unless the
   * request's own write has failed `MAX_OWN_WRITE_FAILURES` times. The
   * handlers are attached before any other, so they run first.
   */
  #noteWatchVerdict<R>(request: WatchRequest<R>): void {
    const { response } = request;
    response.then(
      () => {
        if (request.response === response) request.verdict = "ok";
      },
      (error) => {
        if (request.response !== response) return;
        if (isOwnWriteFailure(error)) request.writeFailures++;
        if (
          !isConnectionError(error) ||
          request.writeFailures >= MAX_OWN_WRITE_FAILURES
        ) {
          request.verdict = "error";
        }
      },
    );
  }

  /**
   * Helper for `#runWatchMutation()`, which applies the response to
   * `request`'s latest send, and rejects with the server's error when that
   * response is one. A send lost with its connection is followed by the
   * restore that sends the request again, so the mutation waits for that
   * send and then for its response. The session's close ends the wait for a
   * send that will not come, and the mutation rejects with the close error.
   */
  async #applyWatchResponse<R, T>(
    request: WatchRequest<R>,
    apply: (result: R) => T,
  ): Promise<T> {
    try {
      for (;;) {
        const { response, resent } = request;
        const answered = response.then((result) => ({ result }));
        let answer: { result: R } | void;
        try {
          // Sending the request again ends this wait as well. The session's
          // close, which rejects `resent`, does not: the response is still
          // the server's own answer to the request.
          answer = await Promise.race([
            answered,
            resent.promise.then(() => undefined, () => answered),
          ]);
        } catch (error) {
          if (response !== request.response) continue;
          if (request.verdict !== undefined) {
            throw request.writeFailures >= MAX_OWN_WRITE_FAILURES
              ? ownWriteError(error as Error)
              : error;
          }
          await resent.promise;
          continue;
        }
        if (answer !== undefined && response === request.response) {
          return apply(answer.result);
        }
      }
    } finally {
      this.#unappliedWatchRequests.delete(request);
      this.#endWatchResponse(request.response);
    }
  }

  /**
   * Fails every watch mutation waiting for its request to be sent again with
   * `error`, as the session closes.
   */
  #endWatchRequests(error: Error): void {
    for (const request of this.#unappliedWatchRequests) {
      request.resent.reject(error);
    }
  }

  /**
   * Helper for `restore()`, which sends again, in the order they were first
   * sent, the watch requests from the first one the server has not answered
   * onwards, its refusals excepted: the server applies them in that order
   * again, so a request sent again cannot undo a later one. When
   * `reestablished`, the server holds a session other than the one that
   * answered the rest, so every request not refused is sent again. A mutation
   * applies only the response to its request's latest send. Called in the
   * same synchronous step as the reopen's completion, after the watch set the
   * restore re-establishes if it sends one, so that these precede on the wire
   * every mutation made after them. The caller checks first that the client is
   * still connected.
   */
  #resendWatchRequests(reestablished: boolean): void {
    let resending = reestablished;
    for (const request of this.#unappliedWatchRequests) {
      resending ||= request.verdict === undefined;
      if (resending && request.verdict !== "error") {
        const { resent } = request;
        // Only the response to the latest send is applied.
        this.#endWatchResponse(request.response);
        request.response = this.#sendAwaitedWatchRequest(request.send);
        request.verdict = undefined;
        request.resent = awaitResend();
        this.#noteWatchVerdict(request);
        resent.resolve();
      }
    }
  }

  /**
   * Helper for `restore()`, which sends the watch set it re-establishes
   * without queuing on the watch-mutation chain, followed by the watch requests
   * the session has to send again (see `#resendWatchRequests()`). Mutations
   * waiting on that chain hold their turns until the restore completes, so
   * queuing behind them would wait on the restore itself; they follow it
   * instead, in call order.
   */
  async #sendRestoreWatchMutation<R, T>(
    send: (onResponse: () => void) => Promise<R>,
    apply: (result: R) => T,
  ): Promise<T> {
    this.#throwIfDisconnectedDuringRestore();
    const response = this.#sendAwaitedWatchRequest(send);
    try {
      this.#resendWatchRequests(true);
      return apply(await response);
    } finally {
      this.#endWatchResponse(response);
    }
  }

  /**
   * Helper for `restore()`, which throws a connection error when the client
   * is no longer connected. A request `restore()` made then would wait for
   * the reconnect that is running this restore; the error makes the reconnect
   * retry instead. Called synchronously before each such request, so no drop
   * can land between the check and the request's own.
   */
  #throwIfDisconnectedDuringRestore(): void {
    if (!this.#client.isConnected()) {
      throw toConnectionError(
        new Error("memory connection lost while restoring the session"),
      );
    }
  }

  #noteResult(serverSeq: number): void {
    if (serverSeq <= this.#serverSeq) return;
    // A session closing still hears its in-flight requests answered, and
    // reports none of them.
    if (this.#closed) {
      this.#serverSeq = serverSeq;
      return;
    }
    this.#serverSeq = serverSeq;
    for (const observer of [...this.#serverSeqObservers]) {
      try {
        observer(serverSeq);
      } catch (cause) {
        console.error("server-seq subscriber threw:", cause);
      }
    }
  }

  #noteOperationWatchCursors(sync: SessionSync): void {
    if ((sync.operationFields?.length ?? 0) === 0) return;
    const delivered = new Map(
      sync.operationFields!.map((delivery) =>
        [
          delivery.watchId,
          delivery.field.cursor,
        ] as const
      ),
    );
    for (const [id, cursor] of delivered) {
      for (const position of this.#watchSpecPositions.get(id) ?? []) {
        const watch = this.#watchSpecs[position];
        if (watch.kind !== "operation") continue;
        const query = { ...watch.query };
        if (cursor === null) delete query.after;
        else if (cursor !== undefined) query.after = cursor;
        this.#watchSpecs[position] = { ...watch, query };
      }
    }
  }

  /** Replaces reconnect intent and indexes every accepted list position. */
  #replaceWatchSpecs(watches: readonly WatchSpec[]): void {
    this.#watchSpecs = [...watches];
    this.#watchSpecPositions = new Map();
    for (let position = 0; position < watches.length; position++) {
      const id = watches[position].id;
      const positions = this.#watchSpecPositions.get(id);
      if (positions === undefined) this.#watchSpecPositions.set(id, [position]);
      else positions.push(position);
    }
  }

  #noteCaughtUpLocalSeq(localSeq: number | undefined): void {
    if (localSeq === undefined) {
      return;
    }
    this.#caughtUpLocalSeq = Math.max(this.#caughtUpLocalSeq, localSeq);
    const ready: PromiseWithResolvers<void>[] = [];
    this.#caughtUpLocalSeqWaiters = this.#caughtUpLocalSeqWaiters.filter(
      (waiter) => {
        if (waiter.localSeq <= this.#caughtUpLocalSeq) {
          ready.push(waiter.pending);
          return false;
        }
        return true;
      },
    );
    for (const pending of ready) {
      pending.resolve();
    }
  }

  /**
   * Forwards a caught-up marker to `WatchView` subscribers when it was
   * delivered out-of-band (the top-level `SessionOpenResult.caughtUpLocalSeq`
   * on resume) rather than via a sync they already observed. Emits an empty
   * caught-up sync so downstream waiters (notably runner storage's read-repair
   * gate) resolve instead of stranding after a reconnect.
   */
  #forwardCaughtUpLocalSeqToWatchers(
    localSeq: number | undefined,
  ): void {
    if (
      localSeq === undefined ||
      localSeq <= this.#forwardedCaughtUpLocalSeq ||
      this.#watchView === null
    ) {
      return;
    }
    this.#forwardedCaughtUpLocalSeq = localSeq;
    this.#watchView.emit({
      type: "sync",
      fromSeq: this.#serverSeq,
      toSeq: this.#serverSeq,
      caughtUpLocalSeq: localSeq,
      upserts: [],
      removes: [],
    });
  }

  #waitForCaughtUpLocalSeq(localSeq: number): Promise<void> {
    if (this.#closed) {
      return Promise.reject(
        this.#closeError ?? new Error("memory session closed"),
      );
    }
    if (this.#caughtUpLocalSeq >= localSeq) {
      return Promise.resolve();
    }
    const pending = Promise.withResolvers<void>();
    this.#caughtUpLocalSeqWaiters.push({ localSeq, pending });
    return pending.promise;
  }

  #rejectCaughtUpLocalSeqWaiters(error: Error | null): void {
    const waiters = this.#caughtUpLocalSeqWaiters;
    this.#caughtUpLocalSeqWaiters = [];
    for (const waiter of waiters) {
      waiter.pending.reject(error ?? new Error("memory session closed"));
    }
  }

  /** The consumer's current delivery base for reconnects and view changes. */
  #declaredHoldings(): SessionHolding[] | undefined {
    const holdings = this.holdingsProvider?.();
    if (holdings !== undefined || this.#invalidDelivery === undefined) {
      return holdings;
    }
    // A server may have recorded a malformed frame as delivered. The local
    // view, not that delivery cache, defines the baseline for its replacement.
    return this.#watchView?.entities.map((entity) => ({
      id: entity.id,
      scope: entity.scope,
      branch: entity.branch,
      seq: entity.seq,
      ...(entity.document === null ? { deleted: true as const } : {}),
    })) ?? [];
  }

  async #reopen(): Promise<SessionOpenResult> {
    const oldSessionId = this.#sessionId;
    const session = {
      ...(this.#genesisRoot === undefined
        ? {}
        : { genesisRoot: this.#genesisRoot }),
      ...(this.#spaceKindIntent === undefined
        ? {}
        : { spaceKind: this.#spaceKindIntent }),
      sessionId: this.#sessionId,
      seenSeq: this.#serverSeq,
      sessionToken: this.#sessionToken,
      resumeKey: this.#resumeKey,
      resumeAttempt: ++this.#resumeAttempt,
      // The delegated READ binding survives a route replacement (OW31):
      // a reopen without it would silently drop to envelope-only READ.
      ...(this.#actingAs !== undefined ? { actingAs: this.#actingAs } : {}),
      // The server takes a session's ceiling from the descriptor of its
      // LAST open: a reopen without it would leave the session reading
      // unbounded from the first dropped connection on.
      ...(this.#readCeiling !== undefined
        ? { readCeiling: this.#readCeiling }
        : {}),
      // A reopen without it would move the session to the default branch.
      ...(this.#branch !== undefined ? { branch: this.#branch } : {}),
      ...(this.#forkBranch === true ? { forkBranch: true as const } : {}),
    };
    const holdings = this.#declaredHoldings();
    const restored = await runWithAbortSignal(
      this.#routeSignal,
      "memory session route cancelled",
      () => {
        this.#throwIfDisconnectedDuringRestore();
        return this.#client.openSession(
          this.space,
          session,
          this.#auth,
          holdings,
          { restoring: true },
        );
      },
    );
    const sessionChanged = restored.sessionId !== oldSessionId;
    const sessionReplaced = sessionChanged || restored.resumed !== true;
    this.#sessionId = restored.sessionId;
    this.#sessionToken = restored.sessionToken ?? this.#sessionToken;
    this.#declaredSpaceKind = declaredSpaceKindOf(restored);
    this.#accessListsEnforced = restored.accessListsEnforced === true;
    this.#serverBuild = normalizeBuildMarker(restored.serverBuild);
    logger.debug("peer-build", () => [this.space, this.buildDiagnostics]);
    this.#noteResult(restored.serverSeq);

    if (sessionReplaced) {
      const sessionChangedError = new Error(
        sessionChanged
          ? `session changed: ${oldSessionId} -> ${restored.sessionId}`
          : `session replaced without resume: ${restored.sessionId}`,
      );
      if (sessionChanged) {
        for (const pending of this.#outstandingCommits.values()) {
          pending.pending.reject(sessionChangedError);
        }
        this.#outstandingCommits.clear();
      }
      this.#caughtUpLocalSeq = 0;
      this.#forwardedCaughtUpLocalSeq = 0;
      // An unforwarded effect belongs to the retired session's delivery
      // epoch. A replacement establishes its own watch state and must not
      // apply that effect as though the new session delivered it. Nor is any
      // response the retired session sent applied, so nothing waits on one.
      this.#precedingWatchSyncs = [];
      this.#arrivalsBehindWatchResponses = [];
      this.#rejectCaughtUpLocalSeqWaiters(sessionChangedError);
      // The marker epoch died with the old session: obligations it staged
      // are gone, and the fresh session's markers know nothing of the old
      // localSeqs. Consumers holding marker-keyed state (the runner's
      // parked accepted promotions, CT-1927) must reconcile now rather
      // than wait for markers that can never arrive.
      this.onSessionReplaced?.();
    }
    this.#noteCaughtUpLocalSeq(restored.caughtUpLocalSeq);

    return restored;
  }

  #replayOutstandingCommits(minLocalSeqExclusive = 0): void {
    if (
      this.#outstandingCommits.size === 0 ||
      !this.#readyOnConnection ||
      !this.#client.isConnected()
    ) {
      return;
    }
    for (
      const [localSeq, pendingCommit] of this.#outstandingCommits.entries()
    ) {
      if (localSeq <= minLocalSeqExclusive) {
        continue;
      }
      this.#sendOutstandingCommit(localSeq, pendingCommit);
    }
  }

  #sendOutstandingCommit(
    localSeq: number,
    pendingCommit: OutstandingCommit,
    options: {
      throwOnConnectionError?: boolean;
    } = {},
  ): Promise<void> {
    const task = (async () => {
      if (
        this.#closed ||
        !this.#readyOnConnection ||
        !this.#client.isConnected()
      ) {
        return;
      }

      // Whether this attempt began the commit's first send.
      let firstSend = false;
      try {
        const applied = await this.#client.request<AppliedCommit>({
          type: "transact",
          requestId: crypto.randomUUID(),
          space: this.space,
          sessionId: this.#sessionId,
          commit: pendingCommit.commit,
        }, {
          onResponse: (response) => {
            if (response.ok !== undefined) pendingCommit.applied = response.ok;
          },
          checkNewCommitSlots: pendingCommit.sent !== true,
          beforeSend: (encoded) => {
            if (pendingCommit.sent === true) return;
            // A connection refuses a request past its bounds by closing, and
            // the commit would be sent again on each connection after it, so
            // one that does not fit is refused here instead.
            if (!this.#client.fitsOneRequest(encoded)) {
              throw oversizedCommitRefusal(
                memoryMessageFrameBytes(encoded),
                this.#client.requestBytesLimit,
              );
            }
            if (
              carriesMarkedSplice(pendingCommit.commit) &&
              this.#client.serverFlags?.markedSplicesV1 !== true
            ) {
              throw markedSpliceRefusal();
            }
            pendingCommit.sent = true;
            firstSend = true;
          },
        });
        this.#noteResult(applied.seq);
        if (this.#outstandingCommits.get(localSeq) === pendingCommit) {
          this.#outstandingCommits.delete(localSeq);
        }
        pendingCommit.pending.resolve(applied);
        if (!this.#closed) {
          void this.ack(applied.seq).catch(() => undefined);
        }
      } catch (error) {
        // A first send the transport wrote none of reached no server, so the
        // next attempt is a first send again, checked on its own connection.
        if (firstSend && isUnsentConnectionError(error)) {
          delete pendingCommit.sent;
        }
        if (isConnectionError(error) || isSessionRevokedError(error)) {
          // A commit whose own write fails on one new connection after
          // another is at fault itself, and replaying it again would only take
          // the next connection down with it. It is rejected with the write's
          // error rather than a `ConnectionError`, which a caller would retry.
          if (isOwnWriteFailure(error)) {
            pendingCommit.writeFailures = (pendingCommit.writeFailures ?? 0) +
              1;
          }
          if ((pendingCommit.writeFailures ?? 0) >= MAX_OWN_WRITE_FAILURES) {
            if (this.#outstandingCommits.get(localSeq) === pendingCommit) {
              this.#outstandingCommits.delete(localSeq);
            }
            pendingCommit.pending.reject(ownWriteError(error as Error));
          }
          if (options.throwOnConnectionError) {
            throw error;
          }
          return;
        }
        if (this.#outstandingCommits.get(localSeq) === pendingCommit) {
          this.#outstandingCommits.delete(localSeq);
        }
        if (isRetryableConflict(error)) {
          error.readyToRetry = () => this.#waitForCaughtUpLocalSeq(localSeq);
        }
        pendingCommit.pending.reject(
          error instanceof Error ? error : new Error(String(error)),
        );
      }
    })();
    this.#queueBackground(task);
    return task;
  }
}

type RetryableConflictError = Error & {
  name: "ConflictError";
  retryAfterSeq: number;
  readyToRetry?: () => Promise<void>;
};

function isRetryableConflict(error: unknown): error is RetryableConflictError {
  return error instanceof Error && error.name === "ConflictError" &&
    typeof (error as { retryAfterSeq?: unknown }).retryAfterSeq === "number";
}

export class WatchView {
  #queue: GraphQueryResult[] = [];
  #pending = new Set<PromiseWithResolvers<IteratorResult<GraphQueryResult>>>();
  #subscribers = 0;
  #syncQueue: SessionSync[] = [];
  #syncPending = new Set<PromiseWithResolvers<IteratorResult<SessionSync>>>();
  /** Callers of `whenSyncsConsumed()`, until the consumer comes back. */
  #syncsConsumedWaiters: Array<() => void> = [];
  #entities = new Map<string, EntitySnapshot>();
  #orderedEntitiesCache: EntitySnapshot[] | null = null;
  #closed = false;
  #serverSeq = 0;

  static fromSync(sync: SessionSync): WatchView {
    const view = new WatchView();
    view.applySync(sync, false);
    return view;
  }

  get entities(): EntitySnapshot[] {
    return [...this.#orderedEntities()];
  }

  get serverSeq(): number {
    return this.#serverSeq;
  }

  subscribe(): AsyncIterator<GraphQueryResult> {
    this.#subscribers += 1;
    let active = true;
    const iteratorPending = new Set<
      PromiseWithResolvers<IteratorResult<GraphQueryResult>>
    >();
    return {
      next: async () => {
        if (this.#closed || !active) {
          return {
            done: true,
            value: undefined as never,
          };
        }
        const queued = this.#queue.shift();
        if (queued) {
          return { done: false, value: queued };
        }
        const pending = Promise.withResolvers<
          IteratorResult<GraphQueryResult>
        >();
        this.#pending.add(pending);
        iteratorPending.add(pending);
        try {
          return await pending.promise;
        } finally {
          iteratorPending.delete(pending);
        }
      },
      return: () => {
        if (active) {
          active = false;
          this.#subscribers = Math.max(0, this.#subscribers - 1);
        }
        for (const pending of iteratorPending) {
          this.#pending.delete(pending);
          pending.resolve({
            done: true,
            value: undefined as never,
          });
        }
        iteratorPending.clear();
        return Promise.resolve({
          done: true,
          value: undefined as never,
        });
      },
    };
  }

  applySync(sync: SessionSync, emit: boolean): void {
    const upserts = new Map<string, EntitySnapshot>();
    for (const upsert of sync.upserts) {
      upserts.set(
        watchKey(upsert.branch, upsert.id, upsert.scope, upsert.scopeKey),
        {
          branch: upsert.branch,
          id: upsert.id,
          ...(upsert.scope !== undefined ? { scope: upsert.scope } : {}),
          ...(upsert.scopeKey !== undefined
            ? { scopeKey: upsert.scopeKey }
            : {}),
          seq: upsert.seq,
          document: upsert.doc ?? null,
          // `upsert.coverClass` is deliberately NOT cached here: no
          // WatchView consumer reads it (the arrival-witness predicate's
          // consumer is the runner replica's confirmed record, which
          // integrates frames directly), and a correct cache would need
          // the replica's same-seq-preserve rule — a classless refresh
          // snapshot would otherwise CLEAR a known class. Dead weight
          // until a real consumer arrives with the rule.
        },
      );
    }

    const removeKeys = new Set<string>();
    for (const remove of sync.removes) {
      const key = watchKey(
        remove.branch,
        remove.id,
        remove.scope,
        remove.scopeKey,
      );
      removeKeys.add(key);
    }

    let changedEntities = false;
    for (const [key, entity] of upserts) {
      if (!removeKeys.has(key)) {
        this.#entities.set(key, entity);
        changedEntities = true;
      }
    }

    for (const key of removeKeys) {
      changedEntities = this.#entities.delete(key) || changedEntities;
    }

    if (changedEntities) {
      this.#orderedEntitiesCache = null;
    }

    this.#serverSeq = Math.max(this.#serverSeq, sync.toSeq);
    if (emit) {
      this.emit(sync);
    }
  }

  emit(sync: SessionSync): void {
    this.pushSync(sync);
    if (
      this.#subscribers > 0 || this.#pending.size > 0 || this.#queue.length > 0
    ) {
      this.push(this.snapshot());
    }
  }

  snapshot(): GraphQueryResult {
    return {
      serverSeq: this.#serverSeq,
      entities: [...this.#orderedEntities()],
    };
  }

  subscribeSync(): AsyncIterator<SessionSync> {
    return {
      next: async () => {
        if (this.#closed) {
          return {
            done: true,
            value: undefined as never,
          };
        }
        const queued = this.#syncQueue.shift();
        if (queued) {
          return { done: false, value: queued };
        }
        const pending = Promise.withResolvers<IteratorResult<SessionSync>>();
        this.#syncPending.add(pending);
        this.#releaseSyncsConsumedWaiters();
        return await pending.promise;
      },
    };
  }

  /**
   * Resolves once the consumer of `subscribeSync()` has come back for another
   * sync with none left to give it, or once this view has closed. A consumer
   * that finishes with each sync before it asks for the next has then finished
   * with every sync pushed before this call.
   */
  whenSyncsConsumed(): Promise<void> {
    if (
      this.#closed ||
      (this.#syncQueue.length === 0 && this.#syncPending.size > 0)
    ) {
      return Promise.resolve();
    }
    const { promise, resolve } = Promise.withResolvers<void>();
    this.#syncsConsumedWaiters.push(resolve);
    return promise;
  }

  /** Helper for `subscribeSync()` and `close()`, which ends the waits. */
  #releaseSyncsConsumedWaiters(): void {
    for (const resolve of this.#syncsConsumedWaiters.splice(0)) resolve();
  }

  push(result: GraphQueryResult): void {
    if (this.#closed) {
      return;
    }
    const pending = this.#pending.values().next().value;
    if (pending) {
      this.#pending.delete(pending);
      pending.resolve({ done: false, value: result });
      return;
    }
    this.#queue.push(result);
  }

  pushSync(sync: SessionSync): void {
    if (this.#closed) {
      return;
    }
    const pending = this.#syncPending.values().next().value;
    if (pending) {
      this.#syncPending.delete(pending);
      pending.resolve({ done: false, value: sync });
      return;
    }
    this.#syncQueue.push(sync);
  }

  close(): void {
    if (this.#closed) {
      return;
    }
    this.#closed = true;
    for (const pending of this.#pending) {
      pending.resolve({
        done: true,
        value: undefined as never,
      });
    }
    this.#pending.clear();
    this.#subscribers = 0;
    this.#releaseSyncsConsumedWaiters();
    for (const pending of this.#syncPending) {
      pending.resolve({
        done: true,
        value: undefined as never,
      });
    }
    this.#syncPending.clear();
    this.#queue = [];
    this.#syncQueue = [];
  }

  #orderedEntities(): EntitySnapshot[] {
    if (this.#orderedEntitiesCache === null) {
      this.#orderedEntitiesCache = [...this.#entities.values()]
        .sort(compareEntitySnapshot);
    }
    return this.#orderedEntitiesCache;
  }
}

export const connect = Client.connect;

/**
 * A transport over a connection whose server frames are handed to it one at
 * a time ({@link QueuedFrameTransport.deliver}). It delivers them on event
 * loop turns, one frame per turn, like a socket: no response or push ever
 * arrives inside the sender's own await cascade, so code that accidentally
 * depends on "nothing arrives until I yield" fails here the way it would
 * against a deployment. One frame per macrotask also guarantees a frame's
 * full microtask cascade (response resolution, `request()` continuation,
 * caller continuation) completes before the next frame delivers.
 * Client→server keeps awaiting the server's processing: the server's fan-out
 * drain-wait counts a frame from `receive()` entry, and a send that merely
 * enqueued would let fan-out read heads that predate a write already handed
 * to the transport. Frames staged at `close()` are dropped, since nothing
 * arrives after the socket is gone, and `delivered()` waits for the frames
 * held at the call.
 *
 * The pump takes each turn through `armTurn`, so a queued frame always has an
 * armed zero-delay timer for `clock.settle()` to see without the delivery
 * itself waiting on one. A posted message is not an option in its place:
 * Node's MessageChannel replaces the web one as soon as anything in the
 * process loads node compatibility, and its ports deliver inside a microtask
 * cascade rather than on a turn of their own.
 *
 * `loopback()` builds one over an in-process connection; the serving worker's
 * plane builds one over its port.
 */
export const queuedFrameTransport = (
  connection: {
    /** Hands one client frame to the server; settles once it has taken it. */
    receive(payload: string): Promise<void>;
    close(): void;
  },
): QueuedFrameTransport => {
  let receiver = (_payload: string) => {};
  let closeReceiver: ((error?: Error) => void) | undefined;
  let closed = false;
  const queue: string[] = [];
  let turn: ArmedTurn | null = null;
  // Frames queued and frames handed over since the transport opened. A
  // `delivered()` caller waits for `handedOver` to reach the `queued` it saw,
  // so frames queued after its call never extend its wait.
  let queued = 0;
  let handedOver = 0;
  // Callers of `delivered()`, in call order and so in order of their targets.
  const deliveryWaiters: { target: number; resolve: () => void }[] = [];
  const releaseWaiters = () => {
    while (
      deliveryWaiters.length > 0 &&
      (closed || deliveryWaiters[0].target <= handedOver)
    ) {
      deliveryWaiters.shift()!.resolve();
    }
  };
  // A turn is armed only while a frame is queued, and `end()` cancels it, so
  // a turn that runs finds the transport open and a frame to hand over.
  const drainOne = () => {
    turn = null;
    const frame = queue.shift()!;
    handedOver++;
    receiver(frame);
    if (queue.length > 0) schedule();
    releaseWaiters();
  };
  const schedule = () => {
    turn ??= armTurn(drainOne);
  };
  const end = () => {
    closed = true;
    turn?.cancel();
    turn = null;
    queue.length = 0;
    releaseWaiters();
  };
  return {
    async send(payload: string) {
      if (closed) throw connectionError("memory transport closed");
      await connection.receive(payload);
    },
    close() {
      end();
      connection.close();
      return Promise.resolve();
    },
    setReceiver(next) {
      receiver = next;
    },
    setCloseReceiver(next) {
      closeReceiver = next;
    },
    delivered() {
      if (closed || handedOver >= queued) return Promise.resolve();
      const { promise, resolve } = Promise.withResolvers<void>();
      deliveryWaiters.push({ target: queued, resolve });
      return promise;
    },
    deliver(frame) {
      if (closed) return;
      queue.push(frame);
      queued++;
      schedule();
    },
    lose(error) {
      if (closed) return;
      end();
      closeReceiver?.(error);
    },
  };
};

/** What {@link queuedFrameTransport} returns. */
export type QueuedFrameTransport = Transport & {
  /** Hands one server frame over, to reach the receiver on its own turn. */
  deliver(frame: string): void;

  /**
   * Reports the connection lost to the close receiver, dropping the frames
   * held: what a transport over a port does when the port closes under it.
   */
  lose(error: Error): void;
};

/**
 * A transport to an in-process server, delivering its frames as
 * {@link queuedFrameTransport} does. Nothing calls `lose()` over it, so a
 * disconnect the server initiates is invisible over loopback. The server
 * takes the connection as one from this process unless `inProcess` is
 * `false`, which a test passes where its loopback transport stands for the
 * deployment's network.
 */
export const loopback = (
  server: {
    connect(
      send: (message: ServerMessage, payload?: string) => void,
      syncParts?: PartLimits,
      options?: { inProcess?: boolean },
    ): {
      receive(payload: string): Promise<void>;
      close(): void;
    };
  },
  options: {
    syncParts?: PartLimits;
    messageLimits?: PartLimits;
    inProcess?: boolean;
  } = {},
): Transport => {
  // The transport exists before the connection, so a frame the server
  // sends as it connects is queued rather than lost.
  const built: { connection?: ReturnType<typeof server.connect> } = {};
  const transport = queuedFrameTransport({
    receive: (payload) => built.connection!.receive(payload),
    close: () => built.connection?.close(),
  });
  built.connection = server.connect(
    (message, payload) => {
      transport.deliver(payload ?? encodeMemoryBoundary(message));
    },
    options.syncParts,
    { inProcess: options.inProcess ?? true },
  );
  return options.messageLimits === undefined
    ? transport
    : { ...transport, messageLimits: options.messageLimits };
};

/**
 * Returns an error named `ConnectionError`: the name the client reads as a
 * request that reached no verdict because its connection was lost or could not
 * be opened. A transport rejects a send with one under the conditions
 * `Transport.send()` describes.
 */
export const connectionError = (message: string, cause?: unknown): Error => {
  const error = new Error(message, cause === undefined ? undefined : { cause });
  error.name = "ConnectionError";
  return error;
};

/**
 * Like `connectionError()`, except that it also marks the payload's own write
 * as what failed, on a connection that was open until then, as opposed to a
 * payload lost because the connection closed under it. The client counts such
 * failures against a commit or a watch request, and stops sending again one
 * whose own write has failed `MAX_OWN_WRITE_FAILURES` times.
 */
export const writeFailedError = (message: string, cause?: unknown): Error =>
  Object.assign(connectionError(message, cause), { ownWriteFailed: true });

/**
 * Like `connectionError()`, except that it marks a payload the transport is
 * sure it wrote none of to any connection, such as one queued behind earlier
 * writes whose socket was replaced before its turn: no server holds it
 * ({@link isUnsentConnectionError}).
 */
export const unsentConnectionError = (
  message: string,
  cause?: unknown,
): Error => markUnsent(connectionError(message, cause));

/**
 * Marks `error`, a `ConnectionError` such as a `writeFailedError()`, as one
 * for a payload the transport wrote none of, as
 * {@link unsentConnectionError} does, and returns it.
 */
export const markUnsent = (error: Error): Error =>
  Object.assign(error, { unsent: true });

/** Whether `error` is an {@link unsentConnectionError}. */
export const isUnsentConnectionError = (error: unknown): boolean =>
  isConnectionError(error) && (error as { unsent?: unknown }).unsent === true;

/**
 * Like `connectionError()`, except that it marks a frame the transport
 * received and could not decode: a frame past the negotiated size or slot cap,
 * a compressed frame that does not inflate, or an invalid router credit. A
 * transport reports such a failure to its close receiver with this error, and
 * the client then treats every session's delivery as invalid, since the server
 * may have recorded the undecodable frame as delivered.
 */
export const receiveFailedError = (message: string, cause?: unknown): Error =>
  Object.assign(connectionError(message, cause), { ownReceiveFailed: true });

/**
 * Returns the error a transport rejects a send with once it is closed for
 * good. The client gives up on a connection that fails with it, rather than
 * repeating a handshake that no later attempt can complete.
 */
export const transportClosedError = (message: string): Error =>
  Object.assign(new Error(message), { permanent: true });

/**
 * Returns the error a connect rejects with when every one of the `attempts`
 * handshakes it was allowed has failed, `cause` being the last failure. It
 * names `address` when given, and the client reads it as permanent.
 */
export const firstHandshakeFailedError = (
  attempts: number,
  address: string | undefined,
  cause: Error,
): Error =>
  Object.assign(
    connectionError(
      (address === undefined
        ? "Memory connection"
        : `Memory connection to ${backtickQuote(address)}`) +
        ` failed its first handshake ${attempts} times; the last failure was ` +
        `${describeError(cause)}`,
      cause,
    ),
    { permanent: true, firstHandshakeFailed: true },
  );

/**
 * Returns whether `error` is one `firstHandshakeFailedError()` made: a
 * connection that never completed a handshake.
 */
export const isFirstHandshakeFailure = (error: unknown): boolean =>
  (error as { firstHandshakeFailed?: unknown } | null)
    ?.firstHandshakeFailed === true;

const isOwnReceiveFailure = (error: unknown): boolean =>
  (error as { ownReceiveFailed?: unknown } | null)?.ownReceiveFailed === true;

/**
 * How many attempts may fail because one commit's or watch request's own write
 * failed before the client stops sending it again and rejects it with the
 * write's error (see `ownWriteError()`).
 */
const MAX_OWN_WRITE_FAILURES = 5;

const isOwnWriteFailure = (error: unknown): boolean =>
  (error as { ownWriteFailed?: unknown } | null)?.ownWriteFailed === true;

/**
 * The error a request whose own write failed `MAX_OWN_WRITE_FAILURES` times is
 * rejected with: the write's own error rather than a `ConnectionError`, which a
 * caller would retry.
 */
const ownWriteError = (error: Error): Error =>
  error.cause instanceof Error
    ? error.cause
    : new Error(error.message, { cause: error.cause });

const toConnectionError = (error?: Error): Error =>
  connectionError(error?.message ?? "memory transport closed", error);

/**
 * The errors `Client.request()` built from a server response. Each is the
 * server's verdict on a request, whatever its message says, so none of them is
 * a lost connection.
 */
const serverVerdicts = new WeakSet<Error>();

const isConnectionError = (error: unknown): boolean =>
  error instanceof Error && !serverVerdicts.has(error) &&
  (error.name === "ConnectionError" ||
    error.message.includes("transport closed") ||
    error.message.includes("disconnect"));

const protocolError = (message: string): Error => {
  const error = new Error(message);
  error.name = "ProtocolError";
  return error;
};

/**
 * The refusal of a commit carrying a marked splice (`PatchOp`'s `pinned`)
 * whose first send would go out on a connection that does not advertise
 * `markedSplicesV1`, as the server it reaches may then read the splice as
 * overwriting nothing. Nothing was sent, so the commit's writer can diff the
 * change again for the connection as it is. Named `ConflictError`, a refusal
 * its writer can retry; it carries no seq to wait for, as the store's own
 * conflicts do.
 */
/**
 * A session's refusal of a commit, unsent, because its encoding, `bytes`
 * long, is past the bounds its connection holds one request to, of `limit`
 * bytes and of a number of values. It
 * carries the name the memory server gives a message it refuses for its
 * size, which the runner reads as a terminal rejection.
 */
const oversizedCommitRefusal = (
  bytes: number,
  limit: number | undefined,
): Error =>
  Object.assign(
    new Error(
      `memory v2 commit not sent: its encoding, ${bytes} bytes, is past ` +
        `the bounds this connection holds one request to (at most ${limit} ` +
        "bytes)",
    ),
    { name: "MessageTooLargeError" },
  );

/**
 * A transport's refusal of a request, unsent, because the body it would send,
 * `bytes` long on the wire, is past the `limit` bytes its connection takes in
 * one request. It carries the name {@link oversizedCommitRefusal} gives a
 * commit refused before it reaches the transport, so the client rejects the
 * request once and does not send it again, and the runner reads the
 * rejection of a commit as terminal.
 */
export const oversizedRequestError = (bytes: number, limit: number): Error =>
  Object.assign(
    new Error(
      `memory v2 request not sent: its body, ${bytes} bytes on the wire, is ` +
        `past the ${limit} bytes this connection takes in one request`,
    ),
    { name: "MessageTooLargeError" },
  );

/**
 * A client's refusal of a watch set, unsent, because its encoding, `bytes`
 * long, is past the bytes or the values in `limits` that a routed connection
 * takes in one control message, and the server does not take a set in parts.
 * It carries the name {@link oversizedCommitRefusal} gives a commit refused
 * for its size.
 */
const oversizedWatchSetRefusal = (
  bytes: number,
  limits: PartLimits,
): Error =>
  Object.assign(
    new Error(
      `memory v2 watch set not sent: its encoding, ${bytes} bytes, does not ` +
        `fit the bounds this connection holds a watch set to (at most ` +
        `${limits.bytes} bytes` +
        (limits.values === null ? "" : ` and ${limits.values} JSON values`) +
        "), and the server does not take a set in parts",
    ),
    { name: "MessageTooLargeError" },
  );

const markedSpliceRefusal = (): Error =>
  Object.assign(
    new Error(
      "memory v2 commit not sent: it marks a splice, and the connection " +
        "does not advertise markedSplicesV1",
    ),
    { name: "ConflictError", markedSpliceRefusal: true },
  );

/**
 * Whether `error` is a session's refusal of a commit, unsent, because it
 * marks a splice and its connection does not advertise `markedSplicesV1`.
 */
export const isMarkedSpliceRefusal = (error: unknown): boolean =>
  error instanceof Error &&
  (error as { markedSpliceRefusal?: unknown }).markedSpliceRefusal === true;

// A ProtocolError that no retry can heal (the peers disagree on a data-model
// wire contract). Tagged so the reconnect loop gives up rather than retrying it.
const permanentProtocolError = (message: string): Error =>
  Object.assign(new Error(message), { name: "ProtocolError", permanent: true });

/**
 * Whether `error` is an authorization denial the server marked `retriable`:
 * an anti-replay race (an expired, used, or mismatched challenge, a stale
 * signed `exp`) or a lease that has run out, each of which a new signature
 * heals.
 */
const isRetriableAuthorizationError = (error: unknown): boolean =>
  error instanceof Error && error.name === "AuthorizationError" &&
  (error as { retriable?: unknown }).retriable === true;

/**
 * Whether `error` is an authorization denial retrying cannot change. A
 * retriable auth failure — an anti-replay race the server marked `retriable`
 * (an expired/used/mismatched challenge, a stale signed `exp`) — is excluded,
 * so the client keeps reopening through a token-refresh window or a challenge
 * race a fresh handshake heals.
 */
export function isPermanentAuthorizationError(error: unknown): boolean {
  return error instanceof Error && error.name === "AuthorizationError" &&
    (error as { retriable?: unknown }).retriable !== true;
}

/**
 * Recognizes the memory server's refusal of a deleted space: an
 * `AuthorizationError` marked `deleted`, which no principal's retry can undo
 * (INV-15 in `docs/specs/memory-v2/09-invariants.md`).
 */
export function isDeletedSpaceError(error: unknown): error is Error & {
  /** The space is deleted, and refused to every principal for good. */
  deleted: true;
} {
  return error instanceof Error && error.name === "AuthorizationError" &&
    (error as { deleted?: unknown }).deleted === true;
}

/** Recognizes a server refusal whose recovery requires replacing the runtime. */
export function isClientUpdateRequiredError(error: unknown): error is Error & {
  /** Explicit recovery instruction, independent of the refusal's error name. */
  clientUpdateRequired: true;
} {
  return error instanceof Error &&
    (error as { clientUpdateRequired?: unknown }).clientUpdateRequired === true;
}

// A reconnect handshake failure the whole client must give up on rather than
// retry: an incompatible protocol negotiation at hello, or a transport closed
// for good (`transportClosedError()`). An authorization denial
// is deliberately NOT here — it is per-space, handled inside restore() by
// terminating just that session, so it never escalates to a client-wide failure
// that would take down sessions for other spaces.
const isPermanentConnectionFailure = (error: Error): boolean =>
  (error as { permanent?: unknown }).permanent === true;

const requireSessionOpenAuthMetadata = (
  value: unknown,
): SessionOpenAuthMetadata => {
  if (value === undefined) {
    throw protocolError(
      "memory server did not provide session.open authentication metadata",
    );
  }
  if (!isObjectNotArray(value)) {
    throw protocolError(
      "memory server sent malformed session.open authentication metadata",
    );
  }

  const sessionOpen = value as {
    audience?: unknown;
    challenge?: unknown;
    deployment?: unknown;
  };
  if (sessionOpen.challenge === undefined) {
    throw protocolError(
      "memory server did not provide a session.open challenge",
    );
  }
  if (sessionOpen.audience === undefined) {
    throw protocolError(
      "memory server did not provide a session.open audience",
    );
  }
  if (typeof sessionOpen.audience !== "string") {
    throw protocolError(
      "memory server sent malformed session.open authentication metadata",
    );
  }
  if (!isObjectNotArray(sessionOpen.challenge)) {
    throw protocolError(
      "memory server sent malformed session.open authentication metadata",
    );
  }
  const challenge = sessionOpen.challenge as {
    value?: unknown;
    expiresAt?: unknown;
  };
  if (
    typeof challenge.value !== "string" ||
    typeof challenge.expiresAt !== "number"
  ) {
    throw protocolError(
      "memory server sent malformed session.open authentication metadata",
    );
  }
  return {
    audience: sessionOpen.deployment === undefined ||
        isCanonicalEd25519DID(sessionOpen.audience)
      ? sessionOpen.audience
      : (() => {
        throw protocolError("malformed routed audience");
      })(),
    ...(sessionOpen.deployment === undefined ? {} : {
      deployment: requireDeployment(sessionOpen.deployment),
    }),
    challenge: {
      value: challenge.value,
      expiresAt: challenge.expiresAt,
    },
  };
};

const requireDeployment = (value: unknown): string => {
  if (typeof value !== "string" || !/^[\x21-\x7e]{1,256}$/.test(value)) {
    throw protocolError("memory server sent malformed routed deployment");
  }
  return value;
};

/**
 * The bounds on one request a routed connection takes. In legacy routed
 * framing, which the router buffers, it is `ROUTED_QUEUE_LIMIT` on the wire
 * and expanded. Streamed, it is what the router advertises, clamped to this
 * SDK's ceilings rather than refused, so that a newer router's larger bound
 * still connects: an absent wire bound is `ROUTED_QUEUE_LIMIT`, and an absent
 * expanded bound is the wire bound, which no expanded bound is below.
 */
const routedRequestBounds = (
  streamed: boolean,
  requestBytes: number | undefined,
  requestExpandedBytes: number | undefined,
): RoutedRequestBounds => {
  if (!streamed) {
    return { raw: ROUTED_QUEUE_LIMIT, expanded: ROUTED_QUEUE_LIMIT };
  }
  const raw = Math.min(requestBytes ?? ROUTED_QUEUE_LIMIT, ROUTED_BODY_LIMIT);
  return {
    raw,
    expanded: Math.max(
      raw,
      Math.min(
        requestExpandedBytes ?? raw,
        MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES,
      ),
    ),
  };
};

/** Whether `value`, an optional `hello.ok` field, is absent or a bound. */
const isOptionalBound = (value: unknown): value is number | undefined =>
  value === undefined ||
  (typeof value === "number" && Number.isSafeInteger(value) && value > 0);

const parseHelloOk = (
  message: unknown,
): {
  flags: MemoryProtocolFlags;
  sessionOpen?: unknown;
  routerTransport?: number;
  routerUploadWindow?: number;
  routerFrameSlots?: number | null;
  routerRequestBytes?: number;
  routerRequestExpandedBytes?: number;
  messageSlots?: number;
} | null => {
  if (!isPlainObject(message)) {
    return null;
  }
  if (message.type !== "hello.ok" || message.protocol !== MEMORY_PROTOCOL) {
    return null;
  }
  const parsed = parseMemoryProtocolFlags(message.flags);
  if (parsed === null) {
    return null;
  }
  // Only private transport version 1 is known here. Any other advertised
  // version offers no streaming to this client, which keeps the legacy
  // routed framing the server must still accept; it does not fail the
  // handshake, since the router may offer a version this build predates.
  const routerTransport = message.routerTransport === 1 ? 1 : undefined;
  const frameSlots = message.routerFrameSlots;
  if (
    frameSlots !== undefined && frameSlots !== null &&
    (typeof frameSlots !== "number" || !Number.isSafeInteger(frameSlots) ||
      frameSlots <= 0)
  ) {
    return null;
  }
  const requestBytes = message.routerRequestBytes;
  const requestExpandedBytes = message.routerRequestExpandedBytes;
  if (
    !isOptionalBound(requestBytes) || !isOptionalBound(requestExpandedBytes)
  ) {
    return null;
  }
  // A server's limit is never below the default, so a lower one is not a
  // limit any server was given.
  const messageSlots = message.messageSlots;
  if (
    messageSlots !== undefined &&
    (typeof messageSlots !== "number" ||
      !Number.isSafeInteger(messageSlots) ||
      messageSlots < MAX_UNTRUSTED_MESSAGE_SLOTS)
  ) {
    return null;
  }
  return {
    flags: parsed,
    sessionOpen: message.sessionOpen,
    ...(routerTransport === undefined ? {} : { routerTransport }),
    ...(typeof message.routerUploadWindow === "number"
      ? { routerUploadWindow: message.routerUploadWindow }
      : {}),
    ...(frameSlots === undefined ? {} : { routerFrameSlots: frameSlots }),
    ...(requestBytes === undefined ? {} : { routerRequestBytes: requestBytes }),
    ...(requestExpandedBytes === undefined
      ? {}
      : { routerRequestExpandedBytes: requestExpandedBytes }),
    ...(messageSlots === undefined ? {} : { messageSlots }),
  };
};

const isSessionEffect = (
  message: unknown,
): message is SessionEffectMessage => {
  return isPlainObject(message) && message.type === "session/effect";
};

const isSessionRevoked = (
  message: unknown,
): message is SessionRevokedMessage => {
  if (!isPlainObject(message)) return false;
  const { type, space, sessionId, reason } = message;
  return type === "session/revoked" &&
    typeof space === "string" &&
    typeof sessionId === "string" &&
    (reason === "taken-over" || reason === "unauthorized" ||
      reason === "deleted" || reason === "instance-names");
};

const isSessionAdmissible = (
  message: unknown,
): message is SessionAdmissibleMessage =>
  isPlainObject(message) && message.type === "session/admissible" &&
  typeof message.space === "string" && typeof message.principal === "string";

const isPresencePush = (
  message: unknown,
): message is PresenceUpsertMessage | PresenceRemoveMessage => {
  if (!isPlainObject(message)) return false;
  const { type, space, sessionId, room } = message;
  return (type === "presence/upsert" || type === "presence/remove") &&
    typeof space === "string" &&
    typeof sessionId === "string" &&
    typeof room === "string";
};

const isResponse = (message: unknown): message is ResponseMessage<unknown> => {
  return isPlainObject(message) && message.type === "response" &&
    typeof message.requestId === "string";
};

const isEmptySync = (sync: SessionSync): boolean =>
  sync.upserts.length === 0 && sync.removes.length === 0 &&
  (sync.crossings?.length ?? 0) === 0 &&
  (sync.operationFields?.length ?? 0) === 0 && sync.viewPlans === undefined;

const isSessionRevokedError = (error: unknown): boolean =>
  error instanceof Error && error.name === "SessionRevokedError";
