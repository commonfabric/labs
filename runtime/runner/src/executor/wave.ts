// The wave accumulator (server-execution v2 Phase 1 stage D,
// docs/specs/server-side-execution/serving-loop.md §3c–§3d): the seal
// destination a serving runtime's action transactions close into, and the
// wave commit step that batches what sealing attached.
//
// One abstraction, two destinations: `action(tx)` keeps its object and
// interface — 1 action run = 1 IExtendedStorageTransaction — and only the
// DESTINATION differs. On a client (the OFF arm always, and ON-arm
// speculation) seal == commit exactly as today. Server-side, under
// EXPERIMENTAL_SERVER_EXECUTION, the tx seals here instead: its writes
// apply to the space replica's optimistic overlay — the accumulator's
// layered view, store snapshot at the wave's input seq + previously
// sealed writes, which later action runs read through the ordinary read
// path — and the store commit is deferred to the wave.
//
// Sealing fires everything commit fires today: the per-action-run CFC
// gates run unchanged in ExtendedStorageTransaction.commit() before the
// destination dispatch (§3c — the unit is the RUN, `action × instance`,
// never the action), the reactivity log keeps feeding the scheduler's
// dependency graph from the tx journal, and the sealed commit's read set
// feeds the wave's per-doc CAS basis and the scheduler_basis rows (§3b).
// Identity annotations attach AT SEAL TIME, when the run still knows who
// it ran as; the wave commit step only batches what sealing attached — by
// then no single "current user" exists to consult, which is the model,
// not a gap (protocol.md §1).
//
// Nothing installs this on main: the serving loop that drives waves is
// Phase 1 stage F. The machinery lands dark, exercised by tests.

import type { CellScope } from "@commonfabric/api";
import { type DID, isDID } from "@commonfabric/identity/did";
import { aclDocId } from "@commonfabric/memory/acl";
import {
  type ClientCommit,
  type CommitPrecondition,
  type ConfirmedRead,
  type DerivedWriteAnnotation,
  type Operation,
  type PatchOp,
  resolveScopeKey,
  type ScopeKey,
  type ScopeKeyIdentity,
  type SessionReadCeiling,
  STREAM_ENTRIES_DOC_PREFIX,
  toDirtyKey,
} from "@commonfabric/memory/v2";
import type { SessionOverwrite } from "@commonfabric/memory/v2/engine";
import type { OutboxAppendRow } from "@commonfabric/memory/v2/execution-outbox";
import type {
  ServedAclChange,
  ServedAclChangeVerdict,
} from "@commonfabric/memory/v2/server";
import type {
  CommitError,
  DroppedSealedWrites,
  IExtendedStorageTransaction,
  ISpaceReplica,
  IStorageTransaction,
  ITransactionSealSink,
  MemorySpace,
  NativeStorageCommit,
  Result,
  SealedCommitVerdict,
  SealedNativeCommit,
  SealedReads,
  StorageTransactionRejected,
  TransactionSealDestination,
  Unit,
  URI,
  WaveWithdrawalCause,
} from "../storage/interface.ts";
import {
  isPrefixPath,
  parsePointer,
  pathsOverlap,
} from "../../../memory/v2/path.ts";
import { getLogger } from "@commonfabric/logger";
import { isArrayIndexPropertyName } from "@commonfabric/js-values/arrays";
import {
  isObjectNotArray,
  isObjectOrArray,
} from "@commonfabric/js-values/types";
import { applyAccessListChanges, validateStoredAcl } from "../acl-manager.ts";
import type { SpaceAccessChange } from "../builder/types.ts";
import { ACL_DOCUMENT_WRITE_REFUSED } from "../scheduler/types.ts";
import { normalizeCellScope, scopeRank } from "../scope.ts";
import {
  getTransactionReadActivities,
  hasPendingWriteElision,
} from "../storage/transaction-inspection.ts";
import {
  markServedDerivationTx,
  markServedWaveRunTx,
} from "../storage/reactivity-log.ts";
import { waveClaimIsWithheld } from "./processed-claim.ts";

const logger = getLogger("wave-accumulator", {
  enabled: true,
  level: "warn",
});

/**
 * What kind of run a contribution came from, deciding its writes' conflict
 * class at the wave commit's per-doc CAS (serving-loop.md §3d):
 *
 * - `derivation` writes are PURE — re-derivable, so a write whose doc head
 *   advanced past the wave's basis is DROPPED; recomputation arrives through
 *   the ordinary dependency path (serving-loop.md §3d, RULED 2026-08-05),
 *   unless the commits that superseded the run's writes left its documents
 *   with no value, which re-arms the run ({@link SupersededOutput});
 * - `event-handler` writes are NON-RE-DERIVABLE consequences — rebased and
 *   retried on conflict, and REQUEUED (rolled back to unconsequenced,
 *   never lost) when the rebase conflicts semantically;
 * - `bookkeeping` is the SANCTIONED INTERNAL STAMP KIND stage F names
 *   when it installs the seal destination (serving-loop.md §3d, RULED
 *   2026-08-05: unstamped seals are refused, so the loop's own writes —
 *   the watermark-doc advance today; the acked-effect retirement write
 *   when Phase 4 lands the client-effect channel, protocol.md §5 —
 *   declare this kind; stage G's outbox-ROW retirement is an unstamped
 *   engine-table delete on plane (c), never a commit). A bookkeeping write
 *   conflicts with commits past the wave's basis. A scoped-default seed also
 *   checks for writes its replica had yet to see at seal (`conflictsFor`).
 *   Conflict class: non-re-derivable, so a raced bookkeeping PATCH rebases
 *   when it commutes with the concurrent commit (the loop's steady-state
 *   watermark advance is a key-path patch); a write that cannot rebase
 *   — a whole-doc set (the first-ever watermark write materializing
 *   the doc), or a semantic conflict such as a whole-doc authored
 *   intrusion — DROPS the contribution whole: there is no event to
 *   requeue, and no re-advance is scheduled by the drop itself. The
 *   loop's watermark advance is INPUT-driven, so the dropped doc write
 *   is re-landed only by the next input batch's advance — on a quiet
 *   space the doc simply lags (while the wave's commit metadata and
 *   the loop's in-memory W, decided before the drop, already carry the
 *   advance — see space-server.ts's bookkeeping-write comment). A
 *   builtin's ending for a request that never went out
 *   (builtins.md §2) is not input-driven, and the loop does not land a
 *   dropped one again: it is written again only when its node runs
 *   again, which the requeue closure's re-arm of a derivation that read
 *   it causes, and so does a commit to the node's own cells that it
 *   reads. Watermark forgery is the open problem protocol.md §1's threat
 *   model records.
 *
 * The remaining §3d non-re-derivable members — `eventWatermark` advances
 * and effect intents — are produced by Phase 3 events and the stage-G
 * effect channel; they seal as `event-handler`-class contributions when
 * their producers exist.
 */
export type WaveRunKind = "derivation" | "event-handler" | "bookkeeping";

/**
 * The run identity a seal attaches to its writes (protocol.md §1's
 * transaction identity model). Stamped onto the action's transaction by
 * whatever drives the run — the serving loop knows what it is running
 * (the demand's instance, or the event's server-stamped `firedAt` actor) —
 * and consumed here at seal time.
 */
export interface WaveRunContext {
  /** Durable action identity for basis rows (serving-loop.md §3b):
   * restart-stable, never per-process. */
  actionId: string;

  kind: WaveRunKind;

  /** ATTRIBUTION — the acting identity, one per action run, where the run
   * has one. A run with no acting identity (a space-scope derivation
   * before any narrowing) carries none (protocol.md §1). */
  acting?: { user: string; session?: string };

  /** The event this handler run consequences (`consequenceOf` carriage). */
  eventId?: string;

  /** The durable stream entry this handler run is processing (Phase 3;
   * OW14's source-event carriage): a cross-space append the run emits
   * records `{sidecarId, eventId}` on its outbox row so a
   * deterministic delivery refusal can write its failure notice onto
   * the SOURCE entry (protocol.md §2b's LT4 ruling). */
  streamEntry?: { sidecarId: string; index: number; seq: number };

  /** The same-wave parent event of a cascade-minted event: a requeued
   * parent folds this contribution into the requeue set (§3d; the
   * model's C8d rollback closure). */
  parentEventId?: string;

  /** This handler run is the LT1 same-space IN-PROCESS copy of an event
   * some contribution of this wave emitted (cell.ts's serving-arm send;
   * stage C build W3, (α3)): its durable entry rides the EMITTER's
   * sealed write and the batch marks it there — so an LT1 copy whose
   * emitter write this wave withdraws, or whose emitter never reached
   * the wave at all (a refused or failed emitter seal), has NO durable
   * entry behind it and is refused as an orphan (events.md §4's third
   * clause). Never set on a drain copy (which carries a `streamEntry`)
   * or a plain in-process event on the serving runtime. */
  lt1?: true;

  /** The scope INSTANCE this run ran as, for basis rows'
   * action_scope_key. Typed as the shared `ScopeKey` vocabulary so a
   * caller cannot hand the basis index a scope NAME or a hand-rolled
   * format (key-vocabulary.md §4). Defaults to `"space"` — the
   * pre-narrowing instance; stage F's serving loop supplies per-run
   * demanded instances. */
  actionScopeKey?: ScopeKey;

  /** M1 — the PER-RUN identity this run's scoped reads and writes
   * resolve their instance keys against (scopes.md §5, §7 M1): the
   * demand-supplied instance identity for a derivation, the event's
   * server-stamped `firedAt` pair for a handler. When absent the
   * accumulator falls back to its wave-level identity (the OFF-arm
   * cardinality-1 posture, and pre-narrowing space-scope runs, which
   * resolve no scoped addresses at all). */
  scopeKeyIdentity?: ScopeKeyIdentity;

  /** The read ceiling of the session this run's scoped addresses resolve
   * to (`scopeKeyIdentity.sessionId`), read from the memory server's session
   * record at the stamp (`Server.sessionReadCeiling`): declared by the client
   * in its signed `session.open` descriptor, or assigned by the server. A
   * query whose result is materialized for that session alone reads under
   * it whatever the run (06-cfc.md, "Runtime read ceiling"). Absent when
   * that session declared none. */
  sessionReadCeiling?: SessionReadCeiling;

  /** The read ceiling this run's cell reads are bounded by: the
   * `sessionReadCeiling` when the run acts as that session
   * ({@link actsAsSession}), or when this runtime's derived writes would not
   * carry their inputs' labels. Absent on a shared instance resolved
   * against one of its demanders: that session does not act through it,
   * and each reader's own read of its labelled result meets that reader's
   * ceiling. */
  readCeiling?: SessionReadCeiling;

  /** The capability grant a provisioning run's FOREIGN writes are
   * admitted under (protocol.md §2's server-produced authored row, §2b):
   * carried with the acting identity into the foreign commit's metadata
   * for the target's delegated-capability admission. */
  capabilityRef?: string;

  /** Server-execution v2 fan-out stage B (RULED 2026-08-16, design §F):
   * this DERIVATION run's `acting`/`capabilityRef` are DERIVED FROM THE
   * SCOPE IT DISCOVERS — space → none; user → the user; session → the
   * pair — settled at the seal from the transaction's read-scope
   * ratchet ({@link settleScopeAttribution}), and at a mid-run emission
   * from the ratchet so far ({@link actingForEmission}). Stamped by the
   * serving loop for a demanded derivation instead of an eager acting
   * pair. Absent on handler runs (explicit `firedAt` actor — LD1),
   * bookkeeping, and every context off the serving posture. */
  attributionFromScope?: boolean;

  /** The BROADEST scope any emission from this run was attributed at
   * (the early-emit guard's evidence): set by {@link actingForEmission};
   * a seal whose final discovered scope is NARROWER than it refuses the
   * contribution fail-closed (design risk 4 — an under-attributed event
   * never commits; the retry, at the moved ratchet, attributes it
   * right). */
  emissionAttributionScope?: CellScope;
}

const waveRunContexts = new WeakMap<object, WaveRunContext>();

/** The scope name a run's stamped instance key stands at (`space`,
 * `user:…`, `session:…`) — the attribution FLOOR of a fanned-out run:
 * what the node has already learned by running (its known-scope ratchet
 * for this principal), below which no read of THIS run can be. */
const scopeOfInstanceKey = (key: ScopeKey | undefined): CellScope =>
  key === undefined
    ? "space"
    : key.startsWith("session:")
    ? "session"
    : key.startsWith("user:")
    ? "user"
    : "space";

/** The identity components a scope-attributed run ACTS AS at `scope`
 * (design §F): space → none; user → `{user}` (a user-scoped instance
 * value belongs to all of the user's sessions — the representative
 * session was resolution scaffolding); session → `{user, session}`. */
const actingAtScope = (
  identity: ScopeKeyIdentity | undefined,
  scope: CellScope,
): { user: string; session?: string } | undefined => {
  if (identity?.principal === undefined || scope === "space") {
    return undefined;
  }
  if (scope === "user" || identity.sessionId === undefined) {
    return { user: identity.principal };
  }
  return { user: identity.principal, session: String(identity.sessionId) };
};

/**
 * Whether a served run acts as the session its scoped addresses resolve to,
 * so that session's read ceiling bounds its reads (serving-loop.md §3c). A
 * handler does when it carries a session actor. A derivation does when its
 * stamped instance is that session's: a space or user instance is shared,
 * and the session it resolves against only stands in for its demanders.
 * Decided from the stamp, never from the order of the run's reads; a
 * shared instance that turns out to be the session's is refused at the seal
 * ({@link sealedOutsideSessionCeiling}).
 */
export function actsAsSession(run: {
  kind: WaveRunKind;
  acting?: { session?: string };
  actionScopeKey?: ScopeKey;
}): boolean {
  switch (run.kind) {
    case "event-handler":
      return run.acting?.session !== undefined;
    case "derivation":
      return scopeOfInstanceKey(run.actionScopeKey) === "session";
    case "bookkeeping":
      return false;
  }
}

/**
 * Whether a derivation read without its session's ceiling and then
 * discovered that it is that session's instance after all. Its contribution
 * is refused fail-closed: the scheduler has learned the narrower scope by
 * the seal, so the rerun is stamped as the session's instance and reads
 * under the ceiling.
 */
export function sealedOutsideSessionCeiling(
  context: WaveRunContext,
  discovered: CellScope,
): boolean {
  return context.kind === "derivation" &&
    context.sessionReadCeiling !== undefined &&
    context.readCeiling === undefined &&
    discovered === "session";
}

/**
 * Settle a scope-attributed derivation run's `acting` and `capabilityRef`
 * from its FINAL discovered scope, at the seal (server-execution v2
 * fan-out stage B, RULED 2026-08-16 — design §F): from here on every
 * consumer of the context — the write annotations, the foreign-write
 * accept gate, the delegated carriage, the outbox carriage a completion
 * inherits — reads the settled pair. A run that discovered nothing scoped
 * carries none (a space node demanded by anyone acts as nobody). No-op
 * for every other context.
 */
export function settleScopeAttribution(
  context: WaveRunContext,
  discovered: CellScope,
): void {
  if (context.attributionFromScope !== true) return;
  const acting = actingAtScope(context.scopeKeyIdentity, discovered);
  if (acting === undefined) {
    delete context.acting;
    delete context.capabilityRef;
    return;
  }
  context.acting = acting;
  context.capabilityRef = `demanded-run:${acting.user}`;
}

/**
 * The actor a run's MID-RUN emission carries (the LT6 send site; design
 * §F's point of use): a scope-attributed derivation derives it from the
 * broader of the transaction's read-scope ratchet SO FAR and the run's
 * stamped instance key (the node's known-scope ratchet — what running has
 * already discovered for this principal), and RECORDS the scope used so
 * the seal can refuse the contribution if the run later narrows below it
 * (the early-emit guard, fail-closed — design risk 4). Every other
 * context returns its stamped `acting` unchanged.
 */
export function actingForEmission(
  context: WaveRunContext,
  tx: IExtendedStorageTransaction,
): { user: string; session?: string } | undefined {
  if (context.attributionFromScope !== true) return context.acting;
  const soFar = normalizeCellScope(tx.getNarrowestReadScope?.());
  const floor = scopeOfInstanceKey(context.actionScopeKey);
  const scope = scopeRank(soFar) >= scopeRank(floor) ? soFar : floor;
  if (
    context.emissionAttributionScope === undefined ||
    scopeRank(scope) < scopeRank(context.emissionAttributionScope)
  ) {
    context.emissionAttributionScope = scope;
  }
  return actingAtScope(context.scopeKeyIdentity, scope);
}

/**
 * Stamp the run context onto an action's transaction before the run
 * commits. The wave machinery that drives the scheduler owns the stamp,
 * and it is MANDATORY: `seal()` REFUSES an unstamped transaction
 * (serving-loop.md §3d, RULED 2026-08-05) — every server-side commit
 * path declares its run context, and stage F names the sanctioned
 * internal stamp kinds (e.g. a bookkeeping kind) when it installs the
 * seal destination.
 */
export function stampWaveRunContext(
  tx: IExtendedStorageTransaction,
  context: WaveRunContext,
): void {
  waveRunContexts.set(tx, context);
  if (context.kind === "derivation") markServedDerivationTx(tx);
  markServedWaveRunTx(tx);
  // The tx→replica identity seam (server-execution v2 stage A, OW17): the
  // run's demand-supplied identity rides the STORAGE transaction too, so
  // its scoped reads resolve against ITS instance in the replica (one
  // local doc per instance) and its logged addresses name that instance
  // for the scheduler's per-instance dependency keys. Set exactly once
  // per transaction, before the run's first read (the storage tx
  // enforces both). A context without an identity — the wave-level
  // fallback, bookkeeping — leaves the manager's own in force.
  if (context.scopeKeyIdentity !== undefined) {
    tx.tx.scopeKeyIdentity = context.scopeKeyIdentity;
  }
}

export function waveRunContextOf(
  tx: IExtendedStorageTransaction,
): WaveRunContext | undefined {
  // Walk the wrapper chain (review thread r3739139477): the stamp is
  // keyed on the ORIGINAL transaction object, but scoped reads through
  // `Cell.sample()`/`Cell.sink()` arrive on a TransactionWrapper — a
  // different object — so a direct lookup missed the served run's
  // demand-supplied identity and the read resolved against the service
  // session (wrong scope instance, traversal keys recorded under the
  // service session). Duck-typed to avoid a storage-layer value import.
  let current: IExtendedStorageTransaction | undefined = tx;
  while (current !== undefined) {
    const context = waveRunContexts.get(current);
    if (context !== undefined) return context;
    current = (current as {
      wrappedTransaction?: IExtendedStorageTransaction;
    }).wrappedTransaction;
  }
  return undefined;
}

/**
 * Returns the actor a served run on `tx` acts for: the user its stamped run
 * context carries, when that is a DID. `undefined` for a run stamped with no
 * actor, and for a transaction the serving loop did not stamp, which
 * `waveRunContextOf()` tells apart.
 */
export function waveRunActorOf(
  tx: IExtendedStorageTransaction,
): DID | undefined {
  const user = waveRunContextOf(tx)?.acting?.user;
  return isDID(user) ? user : undefined;
}

/**
 * A delegated carriage (protocol.md §2b): the acting identity a write crossing
 * into another space is made for, and the grant it is admitted under.
 */
export type DelegatedCarriage = {
  acting: { user: string; session?: string };
  capabilityRef: string;
};

/**
 * The delegated carriage a run lends a bookkeeping write it triggers after it
 * is over: the run's settled acting identity and grant, or none for a run that
 * acted as nobody.
 */
export function delegatedCarriageOf(
  context: WaveRunContext | undefined,
): DelegatedCarriage | undefined {
  const acting = context?.acting;
  const capabilityRef = context?.capabilityRef;
  return acting !== undefined && capabilityRef !== undefined
    ? { acting, capabilityRef }
    : undefined;
}

// The DURABLE-acceptance settlement of a tx sealed into a wave: the seal
// resolves the tx's `commit().settled` (acceptance into the wave). Its writes
// become durable only at the wave commit — and a conflict there can
// withdraw the contribution after `commit().settled` resolved `ok`. A
// caller whose side effects must wait for durability (the pattern swap's
// teardown + reinstantiation, §3e) awaits this instead. Attached by the
// accumulator at seal, same side-table mechanism as the run context.
type WaveSettlement = Result<
  Unit & {
    /** The documents this derivation's writes were dropped from as
     * superseded, while the rest of its writes committed. */
    supersededOutputs?: readonly SupersededOutput[];
  },
  StorageTransactionRejected & {
    /** This run is owed again although its inputs may not have changed: it
     * read a contribution whose optimistic state was withdrawn, or was
     * deferred to keep the commit within its database limit. */
    rerunOwed?: true;

    /** The documents the wave dropped this run's writes to: a derivation's
     * superseded writes, or every write of a bookkeeping contribution dropped
     * whole over a concurrent write it cannot rebase over. */
    supersededOutputs?: readonly SupersededOutput[];

    /** Why the wave withdrew this transaction's contribution. */
    waveWithdrawalCause?: WaveWithdrawalCause;
  }
>;

/**
 * A document instance the wave dropped a write to (serving-loop.md §3d),
 * with the store's head for it at the drop: a derivation's write superseded
 * by a concurrent commit, or any write of a bookkeeping contribution dropped
 * whole over a concurrent write it cannot rebase over. Nothing wakes the derivation for the
 * superseding commit unless it read the document, and a computed never reads
 * its own output. That commit can leave the document with no value, as a
 * client's piece start does, and then the run can be owed again:
 * `scheduler/superseded-output.ts`. A retry of a dropped bookkeeping write
 * waits for the replica to take each such commit
 * (`Runtime.awaitCommitRetryReadiness`).
 */
export interface SupersededOutput {
  space: MemorySpace;
  id: string;
  scope?: CellScope;

  /** The identity the instance's scope resolves against. */
  scopeKeyIdentity?: ScopeKeyIdentity;

  /** The store's head for the instance when the wave dropped the write. */
  seq: number;
}

const waveSettlements = new WeakMap<
  IExtendedStorageTransaction,
  Promise<WaveSettlement>
>();

const scopedDefaultSeeds = new WeakSet<IStorageTransaction>();

/** Marks a seed whose writes depend on what its replica saw in the viewer's instance. */
export function markScopedDefaultSeed(tx: IExtendedStorageTransaction): void {
  scopedDefaultSeeds.add(tx.tx);
}

const requiresWaveAcceptance = new WeakSet<IStorageTransaction>();

/** Enrolls local state changes in wave acceptance even without storage writes. */
export function requireWaveAcceptance(tx: IExtendedStorageTransaction): void {
  requiresWaveAcceptance.add(tx.tx);
}

const stagedSpaceAccessChanges = new WeakMap<
  IStorageTransaction,
  Map<MemorySpace, SpaceAccessChange[]>
>();

/**
 * Stages `changes`, the access-list changes a served handler run made through
 * `grantSpaceAccess()` and `revokeSpaceAccess()`, by space and each space's in
 * call order, on the run's transaction `tx`. They ride `tx` into the wave it
 * seals into: the seal checks them, and the wave commits them ahead of
 * everything else the run wrote or sent (`WaveAccumulator.commitWave()`).
 */
export function stageSpaceAccessChanges(
  tx: IExtendedStorageTransaction,
  changes: ReadonlyMap<MemorySpace, readonly SpaceAccessChange[]>,
): void {
  let staged = stagedSpaceAccessChanges.get(tx.tx);
  if (staged === undefined) {
    staged = new Map();
    stagedSpaceAccessChanges.set(tx.tx, staged);
  }
  for (const [space, list] of changes) {
    const forSpace = staged.get(space) ?? [];
    for (const change of list) forSpace.push(change);
    staged.set(space, forSpace);
  }
}

/** The sealed tx's wave settlement: resolves ok when every sealed space
 * promoted or its write-free publication was accepted, error when any
 * withdrew (conflict drop, requeue, abort, abandon). Undefined for a tx
 * outside a wave or with neither sealed writes, opted-in local state, nor a
 * derivation's pending-output elision obligation. */
export function waveSettlementOf(
  tx: IExtendedStorageTransaction,
): Promise<WaveSettlement> | undefined {
  return waveSettlements.get(tx);
}

/**
 * The addressing/attribution pair on one batched write, with the action
 * whose run made it, is the wire-shape module's `DerivedWriteAnnotation`
 * (protocol.md §1, §7): one shared
 * shape for the runner attaching it at seal time and the engine consuming
 * the addressing half at admission — the LD3 direction of one definition,
 * imported by engine and runner alike.
 */
export type WaveWriteAnnotation = DerivedWriteAnnotation;

/**
 * One scheduler_basis row (serving-loop.md §3b): ids + seqs only, never
 * payloads. `seq: null` means "this wave's own commit seq" — in-wave reads
 * share it, and only the sink knows the number it allocates.
 */
export interface SchedulerBasisRow {
  action: string;
  actionScopeKey: ScopeKey;
  entitySpace: MemorySpace;
  entity: string;
  entityScopeKey: ScopeKey;
  seq: number | null;
}

/** One §3b overwrite unit of the wave's basis-index carriage: the LAST
 * run of (action, actionScopeKey) in the wave, whose rows replace that
 * instance's stored set. */
export interface WaveBasisInstanceRows {
  action: string;
  actionScopeKey: ScopeKey;
  rows: SchedulerBasisRow[];
}

/** The batched commit the wave hands the sink, per space. */
export interface WaveSpaceCommit {
  space: MemorySpace;

  /** Same-space emitted event entries this batch appends (LT1,
   * events.md §2): their declarations, so the engine's event-append
   * admission stamps each entry's stream `seq` (a derived append must
   * be DECLARED — seq stamping cannot be skipped by a plumbing bug). */
  eventAppends?: Array<{ id: string; scope?: CellScope; eventId: string }>;

  /** True for the home space's derived-class commit; false for a foreign
   * space's authored-class provisioning commit (protocol.md §2b). */
  home: boolean;

  /** The wave's read basis: the store seq of the wave's input snapshot.
   * The sink's re-verification compares doc heads against it. */
  basisSeq: number;

  /** Per doc-instance key (`${id} ${scopeKey}`): the head the wave's
   * REBASE decision observed (§3d's "re-CAS against the new head"). The
   * sink's re-verification MUST require these docs' heads to EQUAL the
   * recorded value — a head that moved past the decision invalidates the
   * field-level merge, and the wave re-decides against the new head. */
  rebasedHeads: ReadonlyArray<{ doc: string; head: number }>;

  /** Surviving operations, in seal order — the commit step never reorders
   * (§3's sealing-order MUST binds the loop's processing order; this step
   * preserves what it was handed). */
  operations: Operation[];

  preconditions: CommitPrecondition[];

  /** The read set the store validates as it does a client commit's — a
   * read whose document moved past its seq at its path refuses the whole
   * batch. A wave's batch carries none, its concurrency check being the
   * per-doc re-verification above; the serving loop's direct commit
   * carries its transaction's own reads. */
  confirmedReads?: ConfirmedRead[];

  /** The direct transaction's fixed instance-addressing identity, used only
   * for its confirmed reads and entity preconditions. It supplies no acting
   * principal and remains the same on a retry of the commit. */
  dependencyScopeIdentity?: ScopeKeyIdentity;

  /** Owning contribution index per precondition — home batch only; lets a
   * reported precondition failure resolve per write class. */
  preconditionOwners?: number[];

  /** Per surviving event-handler contribution — home batch only: the
   * recorded reads of its home transaction, which the sink re-verifies
   * inside its store transaction and reports stale ones of in the
   * rejection's `staleReads` (§3d). */
  handlerReads?: ReadonlyArray<{
    contribution: number;
    reads: ReadonlyArray<WaveReadQuery>;
  }>;

  /**
   * Owning contribution index per operation — home batch only. The sink
   * returns the failed operation for a proven-no-commit row-label refusal or
   * ACL-document refusal, letting the accumulator identify the one event
   * whose deterministic write was refused without terminalizing unrelated
   * events in the same wave.
   */
  operationOwners?: number[];

  annotations: WaveWriteAnnotation[];

  /** Every eventId whose handler consequences ride this commit. */
  consequenceOf: string[];

  /** Basis rows to write INSIDE the same store transaction (§3b's
   * carriage rule — never own commits, never commit metadata), already
   * grouped into overwrite units: per (action, instance), the LAST
   * contributing run's set. */
  basisInstances: WaveBasisInstanceRows[];

  /** The DR1 lease holder identity the derived-class admission checks. */
  holder: string | undefined;

  /** The watermark this home commit is current through (protocol.md §4);
   * every split of one wave repeats the same value. Absent for waves
   * driven outside a serving loop (no watermark exists to carry) and on
   * foreign batches. */
  derivedThrough?: number;

  /** Foreign provisioning batches only (protocol.md §2's server-produced
   * authored row, §2b): the ORIGINATING chain actor + the capability
   * grant the target's admission validates — delegation, never
   * session-identity impersonation. */
  delegated?: {
    actingPrincipal: string;
    actingSession?: string;
    capabilityRef: string;
  };

  /** Per-op resolved scope keys for the batch's folded `sqlite` ops
   * (stage G, discharging the stage-D sqlite bound): the accumulator
   * resolves each op's db scope against its RUN's identity (M1 — the
   * wave envelope has no session to resolve scoped files from), and the
   * sink attaches the matching cell-db file(s) before its store
   * transaction. Ops whose db declares the space scope carry `"space"`
   * explicitly — every sqlite op in the batch has an entry. */
  sqliteScopeKeys?: ReadonlyArray<{ op: number; scopeKey: ScopeKey }>;

  /** The wave's outbound cross-space event appends (serving-loop.md §5,
   * FP1): durable rows the sink writes INSIDE the wave's own store
   * transaction, from surviving contributions only — a withdrawn
   * contribution's appends never ride (its event replays and re-emits).
   * Home batch only. */
  outboxAppends?: readonly OutboxAppendRow[];
}

/**
 * Whether `error` is the seal's refusal of a transaction that writes a space's
 * ACL document, or of an access-list change it staged, carried as the
 * `reason` Error's message, the sentinel `ACL_DOCUMENT_WRITE_REFUSED`.
 */
export function isAclDocumentWriteRefusal(
  error: unknown,
): error is { readonly message: string; readonly reason: Error } {
  const reason = (error as { reason?: unknown } | undefined)?.reason;
  return reason instanceof Error &&
    reason.message === ACL_DOCUMENT_WRITE_REFUSED &&
    typeof (error as { message?: unknown }).message === "string";
}

/**
 * Why the sink refused a wave commit. `conflictedDocs` names doc-instance
 * keys whose head moved past the wave's basis after the accumulator's own
 * head query — the race window the resolve loop closes;
 * `failedPreconditions` names indexes into the batch's preconditions
 * array; `staleReads` names served handler reads a commit staled after the
 * accumulator's own read check. A rejection naming none of these ends the
 * one event that wrote `failedOperation` when it names one, and is
 * otherwise isolated: the wave withdraws half of what it holds at a time
 * until the rest commits or one unit is refused on its own.
 */
export interface WaveCommitRejection {
  /** `SpaceDeleted`: the commit's space is deleted (INV-15). */
  name:
    | "WaveCommitRejected"
    | "RowLabelCommitError"
    | "AclDocumentWriteRefused"
    | "UnencodableValueError"
    | "SpaceDeleted";
  message: string;
  conflictedDocs?: readonly string[];
  failedPreconditions?: readonly number[];

  /** Each by the contribution that read it and the read's position in that
   * contribution's entry of the batch's `handlerReads`, with the seq of the
   * newest commit that staled it (§3d). */
  staleReads?: ReadonlyArray<
    { contribution: number; read: number; seq: number }
  >;

  /**
   * Operation index for a deterministic `RowLabelCommitError`,
   * `AclDocumentWriteRefused` or `UnencodableValueError`.
   */
  failedOperation?: number;
}

/**
 * The recovery epoch of each deterministic refusal that, naming the
 * operation it refused, ends the one event that wrote that operation: the
 * same event replayed reaches the same refusal, so it is recorded as needing
 * attention rather than requeued.
 */
const TERMINAL_REJECTION_EPOCHS: Readonly<
  Partial<Record<WaveCommitRejection["name"], string>>
> = {
  RowLabelCommitError: "row-label-verdict",
  AclDocumentWriteRefused: "acl-document-write",
  UnencodableValueError: "unencodable-value",
};

/**
 * One confirmed read of a sealed event-handler run, as the wave hands it to
 * the sink's stale-read check (serving-loop.md §3d).
 */
export interface WaveReadQuery {
  /** The document the read named. */
  id: string;

  /** The scope the read named, absent for a space-scoped read. */
  scope?: CellScope;

  /** The instance key that scope resolves to for the run. */
  scopeKey: string;

  /** The path the read observed. */
  path: readonly string[];

  /** The store seq the read's confirmed value stood at. */
  seq: number;

  /** A shallow read, which only a write at or above its path stales. */
  nonRecursive?: boolean;
}

/**
 * A served access-list change together with the list of changes its
 * `change` function applies, so that a host whose memory server is on
 * another thread can send the list and rebuild the function there.
 */
export type ListedServedAclChange = ServedAclChange & {
  readonly changes: readonly SpaceAccessChange[];
};

/**
 * Where the wave commit step commits to. Stage F implements this on the
 * loopback plane (serving-loop.md §1 plane (a)) with the derived-class
 * admission of protocol.md §2; tests implement it directly against an
 * engine. The contract the implementations carry:
 *
 * - `commitWave` MUST apply the batch, its basis rows, and its
 *   consequence/annotation carriage in ONE store transaction;
 * - `commitWave` MUST re-verify, inside that transaction, every doc the
 *   batch writes: a doc in `rebasedHeads` must sit at EXACTLY the head
 *   the rebase decision observed, every other doc's head must not have
 *   passed `basisSeq`, and offenders are reported in `conflictedDocs` —
 *   the batch itself carries no store-level read CAS, and §3d forbids
 *   blind derived writes, so this re-verification is the load-bearing
 *   concurrency check;
 * - `commitWave` MUST re-verify, inside that same transaction, every read
 *   the batch's `handlerReads` carries — a served handler's recorded reads,
 *   each held to the store's head at its path under the holder exemption —
 *   and report the stale ones in `staleReads`, so that a commit admitted
 *   between the accumulator's own read check and the transaction requeues
 *   the event rather than landing a write computed from what the store
 *   has replaced (§3d);
 * - whole-wave CAS failure is FORBIDDEN (§3d): a rejection must name what
 *   conflicted (or which preconditions failed, by index) so the wave
 *   resolves per doc, per write class, and re-attempts. The loop
 *   converges without timers: drops and requeues are monotone, and a
 *   rebase re-decision happens only when a named doc's head actually
 *   advanced — each re-attempt observes strictly newer store state.
 */
export interface WaveCommitSink {
  /**
   * Whether the sink reports each batch it commits to the memory server
   * itself, as `Server.noteExecutorCommit()` takes it, before `commitWave`
   * returns; the loop then reports nothing for the batch. A sink on the
   * memory server's own thread does, so that the fan-out of a wave's rows
   * is under way before the loop, on another thread, does anything next.
   */
  readonly reportsCommits?: boolean;

  /** Current head seq per doc-instance key (`${id} ${scopeKey}`),
   * 0 for a doc never written. */
  currentHeads(
    space: MemorySpace,
    docs: ReadonlyArray<{ id: string; scope?: CellScope; scopeKey: string }>,
  ): Promise<ReadonlyMap<string, number>>;

  /** The value paths written to a doc-instance by commits after `sinceSeq`
   * — the field-level merge input for the rebase of non-re-derivable
   * writes (§3d). */
  concurrentWritePaths(
    space: MemorySpace,
    doc: { id: string; scope?: CellScope; scopeKey: string },
    sinceSeq: number,
  ): Promise<ReadonlyArray<readonly string[]>>;

  /**
   * Whether a commit after `sinceSeq` wrote `doc` that `holder`'s own
   * derived commits do not account for — §3d's INTRUSION on a document
   * this tenure derives into. A sink that cannot answer omits it, and the
   * pure-derivation arm's view check below then stands down.
   */
  intrusionSince?(
    space: MemorySpace,
    doc: { id: string; scope?: CellScope; scopeKey: string },
    sinceSeq: number,
    holder: string | undefined,
  ): Promise<boolean>;

  /**
   * The reads among `reads` that are STALE — a commit after the read's seq
   * wrote the read's path, and `holder`'s own derived commits do not account
   * for it — each with the seq of the newest such commit, which is what the
   * handler's replay waits for the replica to take (§3d). A tail append to a
   * stream sidecar stales no read of an existing entry. This is the
   * accumulator's own check, ahead of the per-doc dispositions; the sink's
   * `commitWave` makes it again inside its transaction. A sink that cannot
   * answer omits it, and the event-handler arm's read check stands down.
   */
  staleReads?(
    space: MemorySpace,
    reads: ReadonlyArray<WaveReadQuery>,
    holder: string | undefined,
  ): Promise<ReadonlyArray<{ read: WaveReadQuery; seq: number }>>;

  /**
   * Where the authored commits of `session` overwrote a doc-instance after
   * `sinceSeq` — §3d's supersession of an event consequence by a later write
   * of the session that fired the event. Splices overwrite the indices whose
   * value they changed, as ranges of an array (`SessionOverwrite`). Writes
   * that merge into existing content (appends, increments) overwrite nothing
   * and are not reported. A sink that cannot answer omits it, and no
   * consequence is superseded.
   */
  sessionOverwritePathsSince?(
    space: MemorySpace,
    doc: { id: string; scope?: CellScope; scopeKey: string },
    sinceSeq: number,
    session: { principal: string; sessionId: string },
  ): Promise<ReadonlyArray<SessionOverwrite>>;

  commitWave(
    batch: WaveSpaceCommit,
  ): Promise<Result<{ seq: number }, WaveCommitRejection>>;

  /**
   * Commits `change`, a served run's change to a space's access list, as a
   * commit of its own holding nothing else, under the run's delegated
   * carriage and admitted by the memory server's INV-12 check keyed on the
   * carried actor (`Server.commitServedAclChange()`). A change that leaves
   * the list as it is commits nothing, and resolves with no `seq`. A sink
   * that cannot commit one omits this, and a wave holding one cannot commit.
   */
  commitSpaceAccessChange?(
    change: ServedAclChange,
  ): Promise<Result<{ seq?: number }, WaveCommitRejection>>;
}

/**
 * The lease view the wave commit step checks (serving-loop.md §2, DR1):
 * work seals under the tenure it read and checks `isCurrentTenure` at its
 * commit step — a lease lost mid-wave aborts the in-flight wave commit.
 * `ExecutionLeaseCycle` satisfies this structurally.
 */
export interface WaveLease {
  readonly holder: string;
  readonly tenure: number;
  isCurrentTenure(sealedTenure: number): boolean;
}

/** What `WaveAccumulator.commitWave()` takes besides the sink. */
export interface WaveCommitOptions {
  /** The watermark the home commit carries (protocol.md §4's
   * `derivedThrough`). The serving loop passes the post-wave W —
   * unchanged from the current W on a budget-exhausted flush
   * (serving-loop.md §3). Absent for waves driven outside a loop. */
  derivedThrough?: number;
}

/** What appends the durable entry of an event in the wave delivering it. */
interface Lt1Emitter {
  /** Contribution whose sealed ops append the entry. */
  index: number;

  /** Home sidecar doc-instance key of that write. */
  docKey: string;

  /** Place of the entry in its stream, which has no seq until the wave
   * commits: behind every stored entry, in the order the wave appends. */
  entry: { sidecarId: string; index: number; seq: number };
}

/** One sealed action run held by the accumulator. */
interface WaveContribution {
  /** Set only where the commit step settles this run's withdrawal. */
  rerunOwed?: true;

  /** The withdrawn write that drew this run into the withdrawn-read
   * closure, the first one found. Set only by that closure, and read only
   * to name the cause when the run's withdrawal is reported. */
  withdrawnRead?: WithdrawnRead;

  /** Per doc-instance key, what this run's dropped writes lost to. Set only
   * where the commit step drops a derivation's write as superseded, or a
   * bookkeeping contribution whole. */
  supersededOutputs?: Map<string, SupersededOutput>;
  index: number;
  context: WaveRunContext;

  /** Whether the processed claim this wave writes for the run, a same-wave
   * copy of an event, records the outcome withheld
   * (`waveClaimIsWithheld()`). */
  claimWithheld?: true;

  /** Per-space sealed commits, in the tx's commit order (children first,
   * home last — protocol.md §2b). */
  spaces: SealedSpaceContribution[];

  /** Doc-instance keys read in spaces this run WROTE NOTHING to (the
   * sealSpaceReads handoff — stage F, discharging the stage-D bound):
   * `${space}\0${docInstanceKey}`, folded into the withdrawn-read
   * closure by DOC IDENTITY. Conservative by design: a reader of a doc
   * some withdrawn contribution wrote folds in even when it read the
   * pre-seal state (the closure has no layer provenance for these reads;
   * what the replica records of them, `readOnlyReads`, tells only of
   * rollbacks it has already made) — over-dropping a derivation is sound,
   * committing one derived from withdrawn state is not (§3d). */
  readOnlyReadKeys: Set<string>;

  /** What the replicas of those spaces hold of the pending writes the same
   * reads saw (`ISpaceReplica.sealReads()`), which says when an earlier
   * wave's withdrawal dropped one of them: `readOnlyReadKeys` reaches only
   * this wave's writers. */
  readOnlyReads: SealedReads[];

  /** Verdict for a publication obligation with no replica writes. */
  emptySettlement?: {
    promise: Promise<Result<Unit, StorageTransactionRejected>>;
    resolve: (result: Result<Unit, StorageTransactionRejected>) => void;
  };

  /** Cross-space event appends this run emitted (serving-loop.md §5,
   * FP1): folded into the home batch's durable rows iff the
   * contribution survives — a withdrawn contribution's appends never
   * ride (its event replays and re-emits, the model's committed-only
   * `cascadesCross` fold). */
  outboundAppends: OutboxAppendRow[];

  /**
   * The access-list changes this run staged (`stageSpaceAccessChanges()`),
   * one per space, in the memory server's form, which the seal admitted.
   * They commit ahead of every batch carrying the run's writes or appends,
   * iff the contribution survives the wave's conflict resolution.
   */
  spaceAccessChanges: readonly ListedServedAclChange[];

  /** The run's DISCOVERED scope at seal (scopes.md §2 S1 — the
   * transaction's read-scope ratchet, learned by running): the narrowest
   * scope of anything the run read, its diff bases and redirect slots
   * included. With the run identity it names the FULL instance address
   * the run actually served, which keys its basis rows (S4 —
   * server-execution v2 stage A). */
  discoveredScope: CellScope;

  /** Per home doc-instance key: the seq the replica's CONFIRMED view
   * stood at for that instance when this run sealed — the view its
   * writes rest on, which the wave's own basis can be ahead of
   * (#viewSeqsAtSeal). Derivations and scoped-default seeds need this view. */
  viewSeqs: ReadonlyMap<string, number> | undefined;
}

interface SealedSpaceContribution {
  space: MemorySpace;
  native: NativeStorageCommit;
  sealed: SealedNativeCommit;
  resolveVerdict: (verdict: SealedCommitVerdict) => void;
}

/** How the wave commit step disposed of one contribution. */
export type ContributionDisposition =
  | { kind: "committed" }
  /** Some writes dropped as superseded — a pure derivation's, or an event
   * consequence's that the firing session overwrote; survivors rode the
   * wave commit. `droppedOps` counts each dropped op, and each dropped
   * patch of an op whose other patches committed. The sealed commit's
   * local overlay rolls back the dropped writes and promotes the rest at
   * the wave commit's seq. */
  | { kind: "partially-dropped"; droppedOps: number }
  /** All ops withdrawn: a fully superseded derivation or event
   * consequence, or a derivation that read a withdrawn contribution's
   * sealed writes. */
  | { kind: "dropped" }
  /** A raced non-re-derivable consequence: rolled back to unconsequenced,
   * to be retried in a later wave — never lost, never doubled (§3d; NOT
   * events.md §5's DROP, which is for handlers that cannot run at all). */
  | { kind: "requeued" };

export interface WaveCommitOutcome {
  /** The home commit's store seq; absent when the wave had nothing to
   * commit or aborted. */
  seq?: number;

  /** `space-deleted`: the home commit was refused because the space is
   * deleted (INV-15), which no successor tenure could have admitted. */
  aborted?:
    | "lease-lost"
    | "abandoned"
    | "foreign-commit-failed"
    | "rejected"
    | "space-deleted";

  /** Superseded pure-derivation writes dropped at the per-doc CAS —
   * §7's `supersededWrites` counter feeds from this. */
  supersededWrites: number;

  /** Pure-derivation ops dropped because they read a withdrawn
   * contribution's sealed writes — re-derivable, and re-run through
   * their own reads when fresh state lands (§3d, RULED 2026-08-05).
   * Counted apart from `supersededWrites` so that counter keeps §3d's
   * exact meaning (doc head advanced past the basis). */
  dependencyDroppedWrites: number;

  /** Events rolled back to unconsequenced, in seal order — the serving
   * loop retries them in a later wave. */
  requeuedEventIds: string[];

  /** Events whose consequences committed (the commit's `consequenceOf`). */
  committedEventIds: string[];

  /** Refused handler runs for which the sink positively proved that no wave
   * commit occurred. The serving loop persists their commit-finalization
   * checkpoint in a later wave; ambiguous rejections never enter this list. */
  provenNoCommitDeliveryFailures: Array<{
    eventId: string;
    streamEntry: { sidecarId: string; index: number; seq: number };
    failureClass: "protocol";
    recoveryEpoch: string;
    permanentEvidence: true;
  }>;

  /**
   * The served event a wave commit was rejected for without the rejection
   * naming an operation, once the wave had withdrawn every other unit and
   * the event's run was refused on its own. Nothing shows the refusal is
   * permanent, so the serving loop holds the event to the failed-state
   * budget (events.md §5) rather than replaying it in every wave.
   */
  isolatedRejections: Array<{
    eventId: string;
    streamEntry: { sidecarId: string; index: number; seq: number };
  }>;

  /** Event-handler contributions REFUSED as orphans (server-execution v2
   * stage C build W3, (α3); events.md §4's third clause): runs of an
   * LT1 same-wave cascade whose durable entry rode an emitter write
   * this wave withdrew — a derivation's superseded per-doc drop, a
   * dropped-whole or requeued emitter — so the entry never lands and nothing
   * re-emits it (a re-armed emitter appends an entry of its own). Withdrawn,
   * disposition `dropped`,
   * NOT reported as requeued (there is no entry to retry); the serving
   * loop's `events.orphanDeliveriesRefused` feeds from this. */
  orphanDeliveriesRefused: number;

  dispositions: ContributionDisposition[];

  /** Foreign provisioning batches this wave DURABLY COMMITTED, in commit
   * order — the serving loop's input for the EXPLICIT WARM REQUEST
   * (serving-loop.md §1's third activation trigger; RULED 2026-08-21).
   * Populated as each foreign batch lands, so an abort AFTER some
   * batches landed still reports them (§2b never rolls a landed foreign
   * commit back — its setup is durable and the target should warm
   * regardless of the home commit's fate). `writes` are the staged doc
   * instances: space-scope ops as `"space"`, scoped ops resolved
   * against the batch's carried delegated identity (an op the carried
   * identity cannot name is omitted — it could not be demanded by that
   * name either). */
  foreignCommits: Array<{
    space: MemorySpace;
    seq: number;
    writes: Array<{ id: string; scopeKey: ScopeKey }>;
  }>;

  /** Events requeued at this commit step for a stale recorded read, the
   * later entries of their streams folded in behind them included (§3d) —
   * §7's `events.staleReadRequeues` feeds from this. */
  staleReadRequeues: number;

  /**
   * Events this commit step requeued because an entry ahead of theirs in the
   * stream had its consequence neither in the store nor in a contribution
   * this wave sealed before theirs (events.md §2). The later entries such a
   * requeue takes with it are not counted. §7's `events.streamOrderRequeues`
   * feeds from this.
   */
  streamOrderRequeues: number;

  /** Per event requeued for a stale read: the doc instances whose commits
   * the replica must have taken before the event re-drains, each with the
   * seq of the newest commit that staled a read of it, and the identity
   * their scopes resolve against — the catch-up gate (§3d). */
  requeueCatchUp: Array<{
    eventId: string;
    scopeKeyIdentity?: ScopeKeyIdentity;
    docs: Array<{ id: string; scope?: CellScope; seq: number }>;
  }>;
}

/** The home commit of a contribution that sealed nothing in the home space. */
const NOTHING_SEALED: Pick<ClientCommit, "operations" | "reads"> = {
  operations: [],
  reads: { confirmed: [], pending: [] },
};

const docInstanceKey = (id: string, scopeKey: string): string =>
  `${id} ${scopeKey}`;

/** A run's identity as a wave log message names it. */
function describeRunContext(context: WaveRunContext): string {
  return `action=${context.actionId ?? "<unstamped>"} ` +
    `kind=${context.kind ?? "<none>"} ` +
    `eventId=${context.eventId ?? "<none>"}`;
}

/** One read of a sealed write the wave withdrew: whose write it was, and
 * which doc instance it wrote. */
interface WithdrawnRead {
  /** The index of the contribution that wrote the doc. */
  owner: number;
  space: MemorySpace;

  /** The doc instance read, as `docInstanceKey()` writes it. */
  docKey: string;

  /** Whether the read's own pending layer names `owner`'s write. A read in
   * a space the run wrote nothing to carries no layer, and is matched to a
   * writer of the same doc instance alone; that read may predate the
   * write. */
  observed: boolean;
}

/** The staged doc instances of one foreign provisioning batch — the
 * warm request's payload (see `WaveCommitOutcome.foreignCommits`).
 * Space-scope ops key as `"space"`; scoped ops resolve against the
 * batch's carried delegated identity, exactly as the engine's
 * delegated admission keys them (scopes.md §5) — an op the carried
 * identity cannot name is omitted, since the target could not demand
 * it by that name either; sqlite ops carry no doc instance (and the
 * sink refuses them in foreign batches anyway). Deduped per
 * (id, scopeKey). Exported for its own contract tests. */
export const warmWritesOf = (
  batch: WaveSpaceCommit,
): Array<{ id: string; scopeKey: ScopeKey }> => {
  const writes = new Map<string, { id: string; scopeKey: ScopeKey }>();
  for (const op of batch.operations) {
    if (op.op === "sqlite") continue;
    let scopeKey: ScopeKey;
    const scope = normalizeCellScope(op.scope);
    if (scope === "space") {
      scopeKey = "space";
    } else if (batch.delegated !== undefined) {
      try {
        scopeKey = resolveScopeKey(scope, {
          principal: batch.delegated.actingPrincipal,
          ...(batch.delegated.actingSession !== undefined
            ? { sessionId: batch.delegated.actingSession as never }
            : {}),
        });
      } catch {
        continue;
      }
    } else {
      continue;
    }
    const key = toDirtyKey(op.id, scopeKey);
    if (!writes.has(key)) writes.set(key, { id: op.id, scopeKey });
  }
  return [...writes.values()];
};

/** Whether the value path `path` lies where `overwrite` overwrote: at or
 * beneath its value path, or at or beneath an element of its array at an
 * index from its `fromIndex` up to its `toIndex` (`SessionOverwrite`). */
const overwriteCovers = (
  overwrite: SessionOverwrite,
  path: readonly string[],
): boolean => {
  if (!("fromIndex" in overwrite)) return isPrefixPath(overwrite, path);
  const { array, fromIndex, toIndex = Infinity } = overwrite;
  if (path.length <= array.length || !isPrefixPath(array, path)) return false;
  const segment = path[array.length]!;
  if (!isArrayIndexPropertyName(segment)) return false;
  const index = Number(segment);
  return index >= fromIndex && index < toIndex;
};

/** The eventIds of the seq-LESS stream entries one sealed op appends —
 * the NEW events a wave carries (an engine-stamped entry carries its
 * seq; a rewrite of one needs no declaration). Mirrors the batch build's
 * entry-list walk (a `set` of the whole doc; a `patch` appending,
 * adding, or replacing `/value/entries`); read-only — it never clones
 * or marks. */
function seqLessStreamEntryEventIds(operation: Operation): string[] {
  const lists: unknown[][] = [];
  if (operation.op === "set") {
    const inner = (operation.value as { value?: { entries?: unknown[] } })
      ?.value;
    if (Array.isArray(inner?.entries)) lists.push(inner.entries);
  } else if (operation.op === "patch") {
    for (const patch of operation.patches) {
      if (
        (patch.op === "append" || patch.op === "add-unique") &&
        patch.path === "/value/entries" && Array.isArray(patch.values)
      ) {
        lists.push(patch.values as unknown[]);
      } else if (
        (patch.op === "add" || patch.op === "replace") &&
        patch.path === "/value/entries" && Array.isArray(patch.value)
      ) {
        lists.push(patch.value);
      }
    }
  }
  const ids: string[] = [];
  for (const list of lists) {
    for (const candidate of list) {
      const entry = candidate as { eventId?: unknown; seq?: unknown } | null;
      if (
        isObjectOrArray(entry) &&
        typeof entry.eventId === "string" && entry.seq === undefined
      ) {
        ids.push(entry.eventId);
      }
    }
  }
  return ids;
}

interface PendingAssembly {
  /** Undefined until the post-seal emptiness check: a tx with writes and
   * no context is refused; an empty tx needs none. */
  context: WaveRunContext | undefined;

  spaces: SealedSpaceContribution[];
  readOnlyReadKeys: Set<string>;
  readOnlyReads: SealedReads[];
  discoveredScope: CellScope;
}

/**
 * The wave accumulator: seal destination for one wave's action
 * transactions, and the wave commit step over what they sealed.
 *
 * Actions run serially per space (serving-loop.md §3d) and their commits
 * arrive through `seal()` in the scheduler's order; the accumulator
 * preserves that order end to end. Failure isolation is per action: a tx
 * that aborts, or fails its CFC gates, never reaches `seal()`; a tx whose
 * seal fails mid-way withdraws only its own already-sealed spaces.
 */
export class WaveAccumulator
  implements TransactionSealDestination, ITransactionSealSink {
  readonly #space: MemorySpace;
  readonly #basisSeq: number;

  /**
   * The serving loop's own direct commits landed while this wave was open
   * ({@link noteOwnCommit}), each with the doc instances it wrote and the
   * number of contributions sealed before it. A contribution sealed after
   * one read the replica with that commit applied, so a doc it writes that
   * sits exactly at the commit's seq is not a conflict for it.
   */
  readonly #ownCommits: Array<{
    seq: number;
    keys: Set<string>;
    sealedBefore: number;
  }> = [];

  /**
   * The predecessor's home commit where it landed after this wave took its
   * basis ({@link noteOwnWaveCommit}), with the doc instances it wrote.
   * Every contribution here read the replica with those writes applied,
   * since the serving runtime's own optimistic layer held them before the
   * commit was in flight, so a doc one writes that sits exactly at the
   * commit's seq is rebased to that head rather than conflicting.
   */
  readonly #ownWaveCommits: Array<{ seq: number; keys: Set<string> }> = [];

  /** The doc instances the home commit wrote, empty until it has landed. */
  #committedHomeKeys: ReadonlySet<string> = new Set();
  readonly #scopeKeyIdentity: ScopeKeyIdentity;
  readonly #replicaFor: (space: MemorySpace) => ISpaceReplica;
  readonly #lease: WaveLease | undefined;
  readonly #waitingDatabases: Set<string>;
  readonly #sealedTenure: number;
  readonly #foreignWrites: "refuse" | "accept";
  readonly #foreignWriteGrant:
    | ((
      space: MemorySpace,
      acting: { user: string; session?: string },
    ) => boolean | Promise<boolean>)
    | undefined;

  /** Grant verdicts per (space, acting user) for THIS wave — one probe
   * per crossing pair, not per sealed tx. A new wave re-probes (grants
   * can change between waves; a transient probe failure must not stick
   * beyond the wave that observed it). */
  readonly #foreignGrantVerdicts = new Map<string, Promise<boolean>>();

  readonly #onForeignWriteRefusal:
    | ((info: { space: MemorySpace; actionId?: string }) => void)
    | undefined;
  readonly #spaceAccessAuthority:
    | ((change: ServedAclChange) => Promise<ServedAclChangeVerdict>)
    | undefined;
  readonly #undeliveredStreamEventIds:
    | ((sidecarId: string) => readonly string[])
    | undefined;
  #contributions: WaveContribution[] = [];

  /**
   * What the serving loop still asks a wave once it is over, kept by
   * {@link #releaseSealedState} in place of the contributions. A node started
   * in a wave holds the transaction that sealed into it, which names the
   * wave, so what a wave keeps after its outcome stays on the heap with it.
   */
  #released:
    | {
      contributionCount: number;
      contentContributionCount: number;
      hasOutboundAppends: boolean;
      foreignSpaces: MemorySpace[];
      settlements: Promise<void>[];
    }
    | undefined;
  #assembly: PendingAssembly | undefined;
  #closed = false;
  #derivedThrough: number | undefined;

  /** Events one of whose EVENT-STAMPED transactions failed its seal
   * (owner review P1-2, 2026-08-12): the served navigateTo issues its
   * intent as a SEPARATE event-handler-stamped tx (builtins.md §4),
   * and an isolated seal failure of that tx must not leave the event
   * consequenced-clean — the wave host notes the failure here
   * (noteSealFailure), and commitWave seeds these events into the
   * requeue set, so the surviving sibling contributions (the handler
   * run carrying the entry's `consequenced` mark, events.md §4)
   * withdraw with the failed consequence and the entry stays pending
   * for the re-drain. Store-owned idempotency (the engine's nonce
   * dedupe) absorbs the re-run's re-issue. */
  readonly #sealFailedEventIds = new Set<string>();

  /** Foreign spaces whose co-hosted ENGINE failed to resolve for this
   * wave's commit step (Phase 5, the F1b fix): commitWave withdraws
   * exactly the contributions that sealed into these spaces (requeue
   * for events, drop for derivations — the standard per-kind
   * withdrawal semantics) and commits the rest, instead of the
   * resolution failure throwing out of the cycle and PARKING the home
   * space — the "space outage from one misdirected materialization"
   * class the RULED 2026-08-14 (c) accumulation refusal exists to
   * prevent, re-opened at the commit step for carriage-bearing writes
   * until this isolation. Marked by the serving loop's
   * per-space-caught foreign-engine resolution (failForeignSpace). */
  readonly #failedForeignSpaces = new Map<MemorySpace, string>();

  /** Outbound appends staged per transaction before its seal
   * (enqueueOutboundAppend); folded (by copy) into the contribution at
   * seal so only surviving contributions' appends ride the wave (FP1).
   * A post-seal enqueue on the same tx is refused — it could no longer
   * ride this wave's transaction. */
  readonly #pendingAppendsByTx = new WeakMap<object, OutboxAppendRow[]>();

  /** Transactions holding staged appends no seal has taken yet: the
   * source of `hasUnsealedAppends`, which reads their status so one that
   * aborted before sealing stops counting. */
  readonly #txsWithStagedAppends = new Set<IExtendedStorageTransaction>();

  readonly #sealedTxs = new WeakSet<object>();
  readonly #onUnstampedSeal: (() => void) | undefined;
  readonly #onEarlyEmitRefusal: (() => void) | undefined;
  readonly #onSessionCeilingRefusal: (() => void) | undefined;
  readonly #onUndemandedNarrowing: (() => void) | undefined;

  constructor(options: {
    /** The home space this wave derives for. */
    space: MemorySpace;

    /** Store seq of the wave's input snapshot: the per-doc CAS basis
     * (serving-loop.md §3b's snapshot discipline — mid-wave commits are
     * the NEXT wave's input). */
    basisSeq: number;

    /** The acting identity scoped writes resolve their instance keys
     * against, via the shared scope_key constructor — never a caller-
     * supplied format (key-vocabulary.md §3/§4). At OFF-arm cardinality 1
     * this is the runtime's own authenticated session; stage F's serving
     * loop supplies per-run demanded identities when it builds real
     * accumulators. */
    scopeKeyIdentity: ScopeKeyIdentity;

    replicaFor: (space: MemorySpace) => ISpaceReplica;
    lease?: WaveLease;

    /** The databases whose writes earlier waves deferred, longest waiting
     * first. The wave's commit takes the one it writes off, and adds those
     * it defers. */
    waitingDatabases?: Set<string>;

    /** Counted observation of §3d's unstamped-seal refusal (the
     * serving loop feeds its §7 `unstampedSealRefusals` counter):
     * called once per refused write-carrying transaction, right
     * before the refusal throws. The refusal semantics are unchanged
     * — this only makes the storm a counter fact. */
    onUnstampedSeal?: () => void;

    /** Counted observation of fan-out stage B's early-emit guard (the
     * serving loop feeds its §7 `earlyEmitRefusals` counter): called
     * once per contribution refused for an under-attributed emission. */
    onEarlyEmitRefusal?: () => void;

    /** Counted observation of the session-ceiling guard (the serving loop
     * feeds its `sessionCeilingRefusals` counter): called once per
     * contribution refused for reading as a shared instance before it
     * discovered session scope. */
    onSessionCeilingRefusal?: () => void;

    /** Counted observation of design §B5's accept-and-count residual
     * (the serving loop feeds `undemandedNarrowingRuns`): a derivation
     * run under the wave-level fallback identity that discovered a
     * scope narrower than `space`. */
    onUndemandedNarrowing?: () => void;

    /** Foreign-space writes at ACCUMULATION (serving-loop.md §3d, RULED
     * 2026-08-14 (c) — the lunch-wall trigger's ruled seat): on
     * `"refuse"` (the pre-Phase-5 default), a sealing tx carrying a
     * foreign-space commit is refused ACTION-SCOPED — that tx fails
     * loudly (its already-sealed spaces withdraw per §3d's failure
     * isolation) and the wave keeps serving everything else, instead
     * of the whole wave dying later at the commit step's
     * foreign-engine guard (loop-failed → park: a space outage from
     * one misdirected wish materialization). `"accept"` is the
     * Phase-5 SERVING posture (the serving loop passes it since
     * Phase 5): a foreign write is admitted IFF the sealing run's
     * context carries the §2b delegated carriage (acting identity +
     * capabilityRef — the sanctioned `.inSpace`/provisioning shape)
     * AND the acting identity holds a structural write grant for the
     * TARGET space (`foreignWriteGrant` below — carriage alone is a
     * shape, not an authorization: #stampRun mints it for every
     * acting run). A carriage-less or UNGRANTED foreign write keeps
     * refusing action-scoped and counted. The commit-step guard stays
     * as backstop. */
    foreignWrites?: "refuse" | "accept";

    /** The authorization predicate of the accept gate (Phase 5;
     * protocol.md §2b): whether `acting` holds a structural write
     * grant for `space`. REQUIRED with `foreignWrites: "accept"` — an
     * accept-mode wave without an authority probe would admit any
     * acting run into any co-hosted space (the F1 vacuous-gate class),
     * so the constructor refuses the combination. The serving loop
     * wires the co-hosted memory server's
     * `foreignWriteAuthorityFor` (the target's own ACL grant —
     * fail-closed otherwise, a space no store holds included);
     * a probe that THROWS refuses the crossing (fail closed), scoped
     * to this wave. Probed once per (space, acting user) per wave. */
    foreignWriteGrant?: (
      space: MemorySpace,
      acting: { user: string; session?: string },
    ) => boolean | Promise<boolean>;

    /** Fired once per refused foreign-space write (above): the serving
     * loop counts it into §7's `foreignWriteRefusals`. */
    onForeignWriteRefusal?: (
      info: { space: MemorySpace; actionId?: string },
    ) => void;

    /**
     * The memory server's decision on a served run's access-list change, as
     * committing it would decide against the store as it stands
     * (`Server.checkServedAclChange()`), asked when the run's transaction
     * seals. Without it the seal refuses every transaction carrying one.
     */
    spaceAccessAuthority?: (
      change: ServedAclChange,
    ) => Promise<ServedAclChangeVerdict>;

    /**
     * The event ids of the entries of the stream whose sidecar is
     * `sidecarId` that the store holds undelivered, in delivery order, asked
     * when the wave commits. Without it the wave holds a stream's entries
     * to their order only among the contributions it carries (events.md
     * §2).
     */
    undeliveredStreamEventIds?: (sidecarId: string) => readonly string[];
  }) {
    this.#space = options.space;
    this.#basisSeq = options.basisSeq;
    this.#scopeKeyIdentity = options.scopeKeyIdentity;
    this.#replicaFor = options.replicaFor;
    this.#lease = options.lease;
    this.#waitingDatabases = options.waitingDatabases ?? new Set();
    this.#sealedTenure = options.lease?.tenure ?? 0;
    this.#onUnstampedSeal = options.onUnstampedSeal;
    this.#onEarlyEmitRefusal = options.onEarlyEmitRefusal;
    this.#onSessionCeilingRefusal = options.onSessionCeilingRefusal;
    this.#onUndemandedNarrowing = options.onUndemandedNarrowing;
    this.#foreignWrites = options.foreignWrites ?? "refuse";
    this.#foreignWriteGrant = options.foreignWriteGrant;
    if (
      this.#foreignWrites === "accept" && this.#foreignWriteGrant === undefined
    ) {
      // The gate is an AUTHORIZATION boundary, not a shape check: an
      // accept posture with no authority probe is exactly the vacuous
      // gate the F1 review found (carriage is minted for every acting
      // run). Refuse the configuration instead of admitting it.
      throw new Error(
        'foreignWrites: "accept" requires a foreignWriteGrant authority ' +
          "probe (serving-loop.md §3d's accept gate; protocol.md §2b)",
      );
    }
    this.#onForeignWriteRefusal = options.onForeignWriteRefusal;
    this.#spaceAccessAuthority = options.spaceAccessAuthority;
    this.#undeliveredStreamEventIds = options.undeliveredStreamEventIds;
  }

  get space(): MemorySpace {
    return this.#space;
  }

  get basisSeq(): number {
    return this.#basisSeq;
  }

  /**
   * The doc instances (`${id} ${scopeKey}`) the home commit wrote as the
   * replica holds them, which leaves out the docs it field-merged against a
   * concurrent commit; empty until it has landed.
   */
  get committedHomeKeys(): ReadonlySet<string> {
    return this.#committedHomeKeys;
  }

  get contributionCount(): number {
    return this.#released?.contributionCount ?? this.#contributions.length;
  }

  /**
   * Record a direct commit of the serving loop's own that landed at `seq`
   * and is applied to the replica, while this wave is open, writing `docs`
   * (docs/features/server-pattern-lifecycle.md). The commit step then
   * treats a doc in `docs` sitting at exactly `seq` as observed, not
   * conflicting, for a contribution sealed from now on that read the doc at
   * `seq` or later and read no doc in `docs` earlier than `seq`. A
   * contribution sealed earlier, one with no read of the doc to show it
   * saw the commit, or one that read any of `docs` before the commit
   * reached the replica keeps the ordinary conflict, since its write may
   * rest on state the commit replaced.
   */
  noteOwnCommit(
    seq: number,
    docs: ReadonlyArray<{ id: string; scopeKey: ScopeKey }>,
  ): void {
    this.#ownCommits.push({
      seq,
      keys: new Set(docs.map((doc) => docInstanceKey(doc.id, doc.scopeKey))),
      sealedBefore: this.#contributions.length,
    });
  }

  /**
   * Notes that the predecessor wave's home commit landed at `seq`, writing
   * the doc instances `keys`, after this wave took its basis: the shape a
   * seal leaves when it opens this wave while that commit is in flight to
   * the store. A doc in `keys` that sits exactly at `seq` is not a conflict
   * for any contribution here, each of which read the replica with the
   * commit's writes applied: the replica's claim check refuses a run that
   * read them stale at its own commit (`StorageTransactionInconsistent`),
   * so no such run seals. The sink still re-verifies that the doc sits
   * there. A commit at or below the basis is covered by the basis itself and
   * leaves no note.
   */
  noteOwnWaveCommit(seq: number, keys: ReadonlySet<string>): void {
    if (seq <= this.#basisSeq) return;
    this.#ownWaveCommits.push({ seq, keys: new Set(keys) });
  }

  /** Contributions whose run kind is anything but the loop's own
   * "bookkeeping" stamps — the wave carried real derivation/handler
   * CONTENT whose commit seq can enter a client read basis. S1 (RULED
   * 2026-08-19, protocol.md §4): only such waves owe a drain-settle
   * quiescence advance; a bookkeeping-only wave (the watermark advance
   * itself, a notice-only seal) is never chased, or every advance
   * would mint a successor covering its own commit — the
   * #coverageHead commit-storm class. */
  get contentContributionCount(): number {
    if (this.#released !== undefined) {
      return this.#released.contentContributionCount;
    }
    let count = 0;
    for (const contribution of this.#contributions) {
      if (contribution.context.kind !== "bookkeeping") count += 1;
    }
    return count;
  }

  /** Whether this wave has been committed or abandoned — nothing may
   * seal into it, and effects handed over for it are stragglers (the
   * SpaceServer's park-race drop). */
  get closed(): boolean {
    return this.#closed;
  }

  /** How many sealed commits the accumulator still holds, across its contributions. */
  get accessForTestingOnly(): { readonly heldSealedCommits: number } {
    return {
      heldSealedCommits: this.#contributions.reduce(
        (count, contribution) => count + contribution.spaces.length,
        0,
      ),
    };
  }

  /** Whether any contribution staged outbound appends — the serving
   * loop's cheap gate on draining the durable outbox after this wave's
   * commit (a pre-disposition upper bound: withdrawn contributions'
   * appends never actually ride). */
  get hasOutboundAppends(): boolean {
    return this.#released?.hasOutboundAppends ??
      this.#contributions.some((c) => c.outboundAppends.length > 0);
  }

  /** Whether an append is staged by a transaction that can still seal.
   * Such an append rides the transaction's contribution once it seals,
   * so a wave holding one is not empty even with no contribution. A
   * transaction that is done or failed without sealing no longer counts:
   * its appends can never ride. */
  get hasUnsealedAppends(): boolean {
    for (const tx of this.#txsWithStagedAppends) {
      const status = tx.tx.status().status;
      if (status === "ready" || status === "pending") return true;
      this.#txsWithStagedAppends.delete(tx);
    }
    return false;
  }

  /** The FOREIGN spaces sealed contributions target (protocol.md §2b's
   * provisioning commits). The serving loop resolves these spaces'
   * co-hosted engines BEFORE driving the commit step, so the sink's
   * synchronous engineFor lookup never misses (Phase 5). */
  get foreignSpaces(): MemorySpace[] {
    if (this.#released !== undefined) return [...this.#released.foreignSpaces];
    const spaces = new Set<MemorySpace>();
    for (const contribution of this.#contributions) {
      for (const sealed of contribution.spaces) {
        if (sealed.space !== this.#space) spaces.add(sealed.space);
      }
    }
    return [...spaces];
  }

  /**
   * TransactionSealDestination: an action tx closes into the wave. Runs
   * the tx's own seal machinery (validation, per-space native commits in
   * commit order) with this accumulator as the per-space sink, then
   * records the contribution under the tx's stamped run context.
   */
  async seal(
    tx: IExtendedStorageTransaction,
  ): Promise<Result<Unit, CommitError>> {
    if (this.#closed) {
      return {
        error: {
          name: "StorageTransactionAborted",
          message: "wave already committed or abandoned; nothing may seal " +
            "into it (serving-loop.md §3: mid-wave commits are the next " +
            "wave's input)",
          reason: new Error("wave-closed"),
        },
      };
    }
    const inner = tx.tx;
    if (inner.sealInto === undefined) {
      return {
        error: {
          name: "StorageTransactionAborted",
          message: "storage transaction does not support sealing",
          reason: new Error("seal-unsupported"),
        },
      };
    }
    // The seal takes the transaction's staged appends here, whatever its
    // outcome: a refused or failed seal is as terminal for them as an
    // accepted one, since the transaction seals once, so none of them can
    // keep the wave counted as holding work.
    const pendingAppends = this.#pendingAppendsByTx.get(tx) ?? [];
    this.#txsWithStagedAppends.delete(tx);
    const spaceAccessChanges = [
      ...(stagedSpaceAccessChanges.get(inner) ?? new Map()),
    ].map(([space, changes]) => ({ space, changes }));
    stagedSpaceAccessChanges.delete(inner);
    const context = waveRunContextOf(tx);
    // seal() runs one tx at a time: sealInto hands spaces back through
    // sealSpaceCommit below, and actions run serially per space
    // (serving-loop.md §3d), so a live assembly means interleaved seals —
    // a wave-host bug, not a race to tolerate.
    if (this.#assembly !== undefined) {
      throw new Error(
        "concurrent seal() calls on one wave: actions run serially per " +
          "space (serving-loop.md §3d)",
      );
    }
    const discoveredScope = normalizeCellScope(tx.getNarrowestReadScope?.());
    if (context !== undefined) {
      // Fan-out stage B: a scope-attributed derivation's actor is
      // settled HERE — before sealInto, so the foreign-write accept gate
      // and every later consumer read the settled pair.
      settleScopeAttribution(context, discoveredScope);
      // The EARLY-EMIT GUARD (RULED 2026-08-16, fail-closed): an emission
      // this run attributed at a broader scope than it finally
      // discovered carried LESS actor than the run's true instance —
      // never commit it. The scheduler learned the discovered scope at
      // commit kickoff (before this seal), so the retry runs at the
      // moved ratchet and attributes the emission right.
      if (
        context.attributionFromScope === true &&
        context.emissionAttributionScope !== undefined &&
        scopeRank(discoveredScope) >
          scopeRank(context.emissionAttributionScope)
      ) {
        this.#onEarlyEmitRefusal?.();
        logger.warn("early-emit-refused", () => [
          `run ${context.actionId} emitted an event attributed at scope ` +
          `${context.emissionAttributionScope} and then discovered ` +
          `${discoveredScope}; the contribution is refused fail-closed ` +
          "(protocol.md §1 as amended 2026-08-16; the retry emits at the " +
          "learned scope)",
        ]);
        return {
          error: {
            name: "StorageTransactionAborted",
            message: "early emission under-attributed: the run emitted an " +
              `event at scope ${context.emissionAttributionScope} before ` +
              `discovering ${discoveredScope} (fan-out stage B's early-emit ` +
              "guard; the retry attributes it at the learned scope)",
            reason: new Error("early-emit-under-attributed"),
          },
        };
      }
      // The session-ceiling guard (fail-closed, the early-emit guard's
      // shape): a shared instance read without its session's ceiling and
      // then discovered it acts as that session. The retry runs as the
      // session's instance, under its ceiling.
      if (sealedOutsideSessionCeiling(context, discoveredScope)) {
        this.#onSessionCeilingRefusal?.();
        logger.warn("session-ceiling-refused", () => [
          `run ${context.actionId} ran as a shared instance and then ` +
          "discovered session scope; the contribution is refused " +
          "fail-closed (serving-loop.md §3c; the retry reads under the " +
          "session's ceiling)",
        ]);
        return {
          error: {
            name: "StorageTransactionAborted",
            message: "session read ceiling not applied: the run read as a " +
              "shared instance before discovering session scope (the " +
              "retry reads under the session's ceiling)",
            reason: new Error("session-ceiling-unapplied"),
          },
        };
      }
      // Design §B5 (RULED 2026-08-16 accept-and-count): a derivation run
      // NOBODY demanded with an identity — the wave-level fallback —
      // that narrowed wrote the service identity's inert instance.
      if (
        context.kind === "derivation" &&
        context.scopeKeyIdentity === undefined &&
        discoveredScope !== "space"
      ) {
        this.#onUndemandedNarrowing?.();
      }
    }
    this.#assembly = {
      context,
      spaces: [],
      readOnlyReadKeys: new Set(),
      readOnlyReads: [],
      // Read BEFORE sealInto: the seal's own bookkeeping reads nothing
      // scoped, and the ratchet is complete once the action body and its
      // result write have run.
      discoveredScope,
    };
    const localAcceptance = requiresWaveAcceptance.has(inner) ||
      (context?.kind === "derivation" && hasPendingWriteElision(tx));
    try {
      // An access-list change is decided before anything of the run reaches
      // the overlay. A refusal is deterministic, as the refusal of a write to
      // the list is, so it fails this run alone, and the entry the run
      // delivers carries the error (`noteSealFailure()`).
      let servedAclChanges: readonly ListedServedAclChange[] = [];
      if (spaceAccessChanges.length > 0) {
        const decided = await this.#admitSpaceAccessChanges(
          context,
          spaceAccessChanges,
        );
        if ("refused" in decided) {
          logger.warn("access-list-change-refused", () => [
            `access-list change refused at wave accumulation: action ` +
            `${context?.actionId ?? "<unstamped>"}: ${decided.refused}`,
          ]);
          return {
            error: {
              name: "StorageTransactionAborted",
              message: decided.refused,
              reason: new Error(ACL_DOCUMENT_WRITE_REFUSED),
            },
          };
        }
        servedAclChanges = decided.served;
      }
      // Closing releases the transaction's activity; write-free publication
      // obligations need its read identities after the storage no-op has closed.
      const localReads = Map.groupBy(
        localAcceptance
          ? [...getTransactionReadActivities(tx)].map((
            { space, id, scope },
          ) => ({ space, id, scope }))
          : [],
        ({ space }) => space,
      );
      // Taken now, as the seal checks the reads and before it waits on
      // anything, so that the replicas name the pending writes the reads
      // saw, even when one is rolled back during the seal.
      const localReadDependencies = [...localReads].flatMap(([space, reads]) =>
        this.#replicaFor(space).sealReads(reads, context?.scopeKeyIdentity) ??
          []
      );
      const result = await inner.sealInto(this);
      const assembly = this.#assembly;
      if (result.error) {
        // Failure isolation is per action (§3d): withdraw only this tx's
        // already-sealed spaces; the wave keeps every other contribution.
        for (const space of assembly.spaces) {
          space.resolveVerdict({
            withdrawn: { message: `seal failed: ${result.error.message}` },
          });
        }
        return result;
      }
      // A transaction with nothing to seal (read-only, or all-no-op),
      // no staged appends, and no publication obligation contributes nothing,
      // like commit's empty-transaction fast path, and needs no run context.
      // A derivation reusing a pending output carries an acceptance obligation
      // even when the equal-value write produces no storage operation. The §3d
      // refusal below guards consequences entering the wave: writes, staged
      // appends, and write-free publication. A serving runtime's ordinary read
      // probes (piece structure loads, pattern-identity reads) commit nothing.
      // A tx that sealed NOTHING but STAGED APPENDS — the Phase-3
      // pure-forwarding handler, whose only consequence is a
      // cross-space emit — MINTS a zero-write contribution below (the
      // stage-G review's M-A): the model explicitly permits committed
      // contributions with `writes: []` carrying cross-space appends
      // (its cascadesCross/consequenceOf folds run for every committed
      // contribution), and dropping the entry here lost the appends
      // silently.
      if (
        assembly.spaces.length === 0 && pendingAppends.length === 0 &&
        spaceAccessChanges.length === 0 && !localAcceptance
      ) {
        return result;
      }
      if (context === undefined) {
        // No anonymous fallback (serving-loop.md §3d, RULED 2026-08-05):
        // an unstamped seal WITH WRITES (or staged appends) is a
        // wave-host bug — every server-side commit path stamps its run
        // context before sealing, and stage F names the sanctioned
        // internal stamp kinds ("bookkeeping", for the loop's own
        // writes) when it installs the seal destination. The
        // already-sealed overlay writes are withdrawn before the throw,
        // so nothing anonymous survives in the wave OR the overlay.
        // Unreachable from the OFF arm: without a destination
        // installed, seal == commit and this class never runs.
        for (const space of assembly.spaces) {
          space.resolveVerdict({
            withdrawn: {
              message: "unstamped transaction refused at the seal " +
                "destination (serving-loop.md §3d)",
            },
          });
        }
        this.#onUnstampedSeal?.();
        throw new Error(
          "unstamped transaction sealed into a wave: stamp the run " +
            "context (stampWaveRunContext) before sealing — every " +
            "server-side commit path declares its run context " +
            "(serving-loop.md §3d, RULED 2026-08-05)",
        );
      }
      // A contribution with no replica writes still has its settlement wait
      // on the wave when it carries a publication obligation or an
      // access-list change, either of which the wave can withdraw.
      const emptySettlement = assembly.spaces.length === 0 &&
          (localAcceptance || spaceAccessChanges.length > 0)
        ? Promise.withResolvers<Result<Unit, StorageTransactionRejected>>()
        : undefined;
      if (emptySettlement !== undefined) {
        // A storage no-op has no sealSpaceReads handoff. Its publication
        // obligation still depends on the same reads as a written contribution.
        for (const [space, reads] of localReads) {
          this.#noteReadOnlyReadKeys(assembly, space, reads);
        }
        for (const reads of localReadDependencies) {
          assembly.readOnlyReads.push(reads);
        }
      }
      this.#sealedTxs.add(tx);
      const contribution: WaveContribution = {
        index: this.#contributions.length,
        context,
        spaces: assembly.spaces,
        readOnlyReadKeys: assembly.readOnlyReadKeys,
        readOnlyReads: assembly.readOnlyReads,
        ...(emptySettlement === undefined ? {} : { emptySettlement }),
        // Copied: a (refused) post-seal enqueue must not be able to
        // mutate the sealed contribution through the shared array.
        outboundAppends: [...pendingAppends],
        spaceAccessChanges: servedAclChanges,
        discoveredScope: assembly.discoveredScope,
        viewSeqs: context.kind === "derivation" || scopedDefaultSeeds.has(tx.tx)
          ? this.#viewSeqsAtSeal(assembly.spaces, context)
          : undefined,
        ...(waveClaimIsWithheld(tx) ? { claimWithheld: true as const } : {}),
      };
      this.#contributions.push(contribution);
      waveSettlements.set(
        tx,
        (emptySettlement?.promise ?? Promise.all(
          assembly.spaces.map((space) => space.sealed.settled),
        ).then((settled): Result<Unit, StorageTransactionRejected> =>
          settled.find((outcome) => outcome.error !== undefined) ?? { ok: {} }
        )).then((outcome): WaveSettlement => {
          const superseded = contribution.supersededOutputs === undefined
            ? {}
            : {
              supersededOutputs: [...contribution.supersededOutputs.values()],
            };
          return outcome.error === undefined
            ? { ok: { ...outcome.ok, ...superseded } }
            : {
              error: {
                ...outcome.error,
                ...(contribution.rerunOwed ? { rerunOwed: true } : {}),
                ...superseded,
              },
            };
        }),
      );
      return result;
    } finally {
      this.#assembly = undefined;
    }
  }

  /**
   * Note a seal FAILURE for an event-stamped transaction (owner review
   * P1-2): called by the wave host's seal wrapper whenever a wave-bound
   * seal resolves `{ error }`. The eventId folds into commitWave's
   * requeue set, so the event's other contributions withdraw with the
   * failed consequence — the event is never consequenced-clean while a
   * consequence of it failed to seal. Non-event transactions (and
   * unstamped ones) note nothing: derivations re-run through their own
   * reads, and bookkeeping re-derives next wave. A failure noted after
   * the wave CLOSED is unrepairable here — loud, because the event may
   * have gone consequenced-clean in the committed wave; the serving
   * loop's pre-commit seal-chain barrier is what keeps this arm
   * unreachable in production.
   *
   * `error` is the seal's refusal, when the caller has it. A refusal of a
   * write to a space's ACL document, or of an access-list change, by a run
   * delivering a durable entry (one whose context carries its `streamEntry`)
   * notes nothing: the refusal is deterministic, the scheduler seals it as
   * that entry's error consequence, and a replay would reach the identical
   * refusal. The same refusal of an in-process run, which has no entry to
   * carry the error, requeues its event like any other failed seal.
   */
  noteSealFailure(context: WaveRunContext | undefined, error?: unknown): void {
    if (context?.kind !== "event-handler" || context.eventId === undefined) {
      return;
    }
    if (
      isAclDocumentWriteRefusal(error) && context.streamEntry !== undefined
    ) {
      return;
    }
    if (this.#closed) {
      logger.error("seal-failure-after-close", () => [
        `event ${context.eventId}'s failed seal was noted after its ` +
        "wave closed; the event may be consequenced-clean with a lost " +
        "consequence (the serving loop's seal-chain barrier should " +
        "make this unreachable)",
      ]);
      return;
    }
    this.#sealFailedEventIds.add(context.eventId);
  }

  /**
   * Mark a FOREIGN space's co-hosted engine as unresolvable for this
   * wave (Phase 5, the F1b fix): called by the serving loop when
   * `engineForSpace` fails during the pre-commit foreign resolution.
   * commitWave withdraws the contributions that sealed into the space
   * (requeue for events — the entry stays pending and replays; drop
   * for derivations — recompute-on-demand covers them), commits the
   * rest, and never builds a batch the sink would need the missing
   * engine for. Action-scoped, mirroring the accumulation refusal's
   * posture — the alternative was the resolution failure throwing out
   * of the cycle: loop-failed → park + backoff for the HOME space, a
   * whole-space outage from one misdirected crossing.
   */
  failForeignSpace(space: MemorySpace, reason: string): void {
    if (this.#closed) return;
    if (space === this.#space) {
      throw new Error(
        "failForeignSpace on the wave's OWN home space: the home engine " +
          "is the loop's engine — its failure is a loop failure, not a " +
          "foreign-resolution one",
      );
    }
    this.#failedForeignSpaces.set(space, reason);
  }

  /**
   * Stage a cross-space event append for the run owning `tx`
   * (serving-loop.md §5, FP1): the entry becomes a durable engine-table
   * row written INSIDE the wave's own store transaction — iff the run's
   * contribution survives the wave commit. Phase 3's handler cascades
   * are the production producer; until then tests drive it (the
   * machinery lands dark, like stage D's).
   */
  enqueueOutboundAppend(
    tx: IExtendedStorageTransaction,
    entry: OutboxAppendRow,
  ): void {
    if (this.#closed) {
      throw new Error(
        "wave already committed or abandoned; nothing may stage appends " +
          "into it (serving-loop.md §3)",
      );
    }
    if (this.#sealedTxs.has(tx)) {
      throw new Error(
        "transaction already sealed; its appends rode (or were refused " +
          "with) its contribution — stage appends before the seal " +
          "(serving-loop.md §5)",
      );
    }
    // Fail-closed at the SOURCE, mirroring the delegated admission
    // floor (protocol.md §2): an entry the target would refuse
    // deterministically (the LT4 arm) must never become a durable row.
    // The OW15 carve-out (SHAPE RULED 2026-08-05, implemented with
    // Phase 3): a USERLESS entry stages IFF it is DECLARED
    // sessionless-space-scope — a chain with no actor anywhere, whose
    // delivered entry stamps `firedAt = { session: "server" }`. The
    // floor negatives hold both ways, the declaration alongside a
    // present actor is a refused contradiction, and grant presence
    // stays mandatory throughout.
    if (entry.capabilityRef === "") {
      throw new Error(
        "outbound append refused: the delegated admission floor requires " +
          "the capability grant (protocol.md §2) — the " +
          "sessionless-space-scope carve-out never lifts it",
      );
    }
    const userless = entry.actingPrincipal === undefined ||
      entry.actingPrincipal === "";
    if (userless && entry.sessionlessSpaceScope !== true) {
      throw new Error(
        "outbound append refused: a userless emission stages only under " +
          "the declared sessionless-space-scope carve-out (protocol.md " +
          "§2, SHAPE RULED 2026-08-05; events.md §2)",
      );
    }
    if (!userless && entry.sessionlessSpaceScope === true) {
      throw new Error(
        "outbound append refused: a sessionless-space-scope declaration " +
          "alongside an acting principal is a contradiction — the " +
          "declaration names a chain with NO actor (events.md §2)",
      );
    }
    if (
      userless && entry.actingSession !== undefined &&
      entry.actingSession !== ""
    ) {
      throw new Error(
        "outbound append refused: a sessionless-space-scope declaration " +
          "alongside an acting session is a contradiction (events.md §2)",
      );
    }
    let pending = this.#pendingAppendsByTx.get(tx);
    if (pending === undefined) {
      pending = [];
      this.#pendingAppendsByTx.set(tx, pending);
    }
    pending.push(entry);
    this.#txsWithStagedAppends.add(tx);
  }

  /**
   * Resolves when every sealed commit's local settlement (promotion or
   * rollback) has completed — after commitWave/abandon resolved the
   * verdicts. The serving loop awaits this before treating the replica's
   * overlay as quiescent; tests await it before asserting on replica
   * state.
   */
  async settled(): Promise<void> {
    await Promise.all(this.#released?.settlements ?? this.#settlements());
  }

  /** Every sealed commit's local settlement, each resolving however it ends. */
  #settlements(): Promise<void>[] {
    return this.#contributions.flatMap((contribution) =>
      [
        ...contribution.spaces.map((space) => space.sealed.settled),
        ...(contribution.emptySettlement === undefined
          ? []
          : [contribution.emptySettlement.promise]),
      ].map((settlement) => settlement.then(() => undefined, () => undefined))
    );
  }

  /**
   * Lets go of the sealed commits once the wave's outcome is decided, keeping
   * what is still asked of the wave afterwards: its counts, the spaces it
   * sealed into, and its settlement. Each sealed commit holds the documents
   * its run wrote and read, and a wave stays reachable for as long as a node
   * started in it runs.
   */
  #releaseSealedState(): void {
    this.#released = {
      contributionCount: this.#contributions.length,
      contentContributionCount: this.contentContributionCount,
      hasOutboundAppends: this.hasOutboundAppends,
      foreignSpaces: this.foreignSpaces,
      settlements: this.#settlements(),
    };
    this.#contributions = [];
    this.#assembly = undefined;
    this.#ownCommits.length = 0;
    this.#ownWaveCommits.length = 0;
    this.#foreignGrantVerdicts.clear();
    this.#txsWithStagedAppends.clear();
    this.#sealFailedEventIds.clear();
    this.#failedForeignSpaces.clear();
  }

  /**
   * ITransactionSealSink: one space of the currently-sealing tx. Applies
   * the native commit to the space replica's optimistic overlay (the
   * layered view later runs read) and holds the verdict open until the
   * wave commit step disposes of it.
   */
  async sealSpaceCommit(
    space: MemorySpace,
    native: NativeStorageCommit,
    source: IStorageTransaction,
  ): Promise<Result<Unit, CommitError>> {
    const assembly = this.#assembly;
    if (assembly === undefined) {
      return {
        error: {
          name: "StorageTransactionAborted",
          message: "sealSpaceCommit outside a seal() call",
          reason: new Error("seal-out-of-order"),
        },
      };
    }
    // No run on the served plane writes a space's ACL document, home or
    // foreign, in any memory ACL mode: nothing here checks INV-12's shape or
    // the acting user's level, and the engine-direct commit skips the memory
    // server's check (09-invariants.md, INV-12). A run changes an access list
    // only by staging the change (`stageSpaceAccessChanges()`), which the
    // memory server admits. Refusing at the seal fails only this run;
    // `noteSealFailure()` says what happens to its event.
    const aclId = aclDocId(space);
    if (native.operations.some((operation) => operation.id === aclId)) {
      const actionId = assembly.context?.actionId;
      logger.warn("acl-document-write-refused", () => [
        `access-list write refused at wave accumulation: action ` +
        `${actionId ?? "<unstamped>"} attempted to write ${aclId}`,
      ]);
      return {
        error: {
          name: "StorageTransactionAborted",
          message: `${aclId} is the space ACL document, and no run on the ` +
            `served plane may write it: action ` +
            `${actionId ?? "<unstamped>"} attempted to (INV-12)`,
          reason: new Error(ACL_DOCUMENT_WRITE_REFUSED),
        },
      };
    }
    if (space !== this.#space) {
      // Accumulation-time gate (serving-loop.md §3d, RULED 2026-08-14
      // (c); lifted by Phase 5 for the SANCTIONED shape only):
      //
      // - "refuse" (the pre-Phase-5 default): every foreign-space write
      //   refuses HERE, action-scoped — seal() fails this tx
      //   (withdrawing its already-sealed spaces) and the wave keeps
      //   every other contribution, instead of the whole wave dying at
      //   the commit step's foreign-engine guard (the lunch-wall
      //   trigger: a wish materialization resolving against the SERVICE
      //   identity's home space).
      // - "accept" (the Phase-5 serving posture): a foreign write is
      //   admitted IFF the sealing run's context carries the §2b
      //   delegated carriage — acting identity AND capabilityRef, the
      //   provisioning shape protocol.md §2's server-produced authored
      //   row requires on EVERY foreign commit — AND the acting
      //   identity holds a structural write grant for the TARGET space
      //   (the foreignWriteGrant probe; the F1 fix). Carriage alone is
      //   a shape, not an authorization — #stampRun mints it for every
      //   acting run, so a carriage-only gate admitted any served
      //   pattern acting for any user into ANY co-hosted space through
      //   the engine-direct sink (which bypasses session ACL). A
      //   carriage-less foreign write keeps refusing exactly like
      //   "refuse": admitting it would commit authored-class under the
      //   bare service envelope with no acting identity — the
      //   silent-empty-instance trap's write-side twin. An UNGRANTED
      //   one refuses the same way, loud and counted. The commit-step
      //   sink's delegated validation stays as backstop.
      const acting = assembly.context?.acting;
      const carriage = assembly.context !== undefined &&
        this.#delegatedFor(assembly.context) !== undefined;
      let why: string | undefined;
      if (this.#foreignWrites === "refuse") {
        why = "cross-space serving is Phase 5";
      } else if (!carriage || acting === undefined) {
        why = "the run context carries no §2b delegated carriage (acting " +
          "identity + capabilityRef; protocol.md §2's server-produced " +
          "authored row)";
      } else if (!(await this.#foreignGrantFor(space, acting))) {
        why = `the acting identity ${acting.user} holds no structural ` +
          `write grant for ${space} (protocol.md §2b: the target's own ` +
          "ACL grant; fail-closed otherwise)";
      }
      if (why !== undefined) {
        const actionId = assembly.context?.actionId;
        logger.warn("foreign-write-refused", () => [
          `foreign-space write refused at wave accumulation: action ` +
          `${actionId ?? "<unstamped>"} attempted to write ${space} from ` +
          `the wave serving ${this.#space} (serving-loop.md §3d, RULED ` +
          `2026-08-14 (c); ${why})`,
        ]);
        this.#onForeignWriteRefusal?.({
          space,
          ...(actionId !== undefined ? { actionId } : {}),
        });
        return {
          error: {
            name: "StorageTransactionAborted",
            message: `foreign-space write refused at wave accumulation ` +
              `(serving-loop.md §3d, RULED 2026-08-14 (c)): action ` +
              `${actionId ?? "<unstamped>"} may not write ${space} from ` +
              `the wave serving ${this.#space} — ${why}`,
            reason: new Error("foreign-write-refused"),
          },
        };
      }
    }
    const replica = this.#replicaFor(space);
    if (replica.sealNative === undefined) {
      return Promise.resolve({
        error: {
          name: "StorageTransactionAborted",
          message: `space replica for ${space} does not support sealing`,
          reason: new Error("seal-unsupported"),
        },
      });
    }
    const { promise, resolve } = Promise.withResolvers<SealedCommitVerdict>();
    // The tx→replica identity seam (server-execution v2 stage A, OW17):
    // the run's ops apply to ITS identity's local instances — the
    // replica's own when the context carries none (the wave-level
    // fallback, bookkeeping), byte-identical to before.
    const identity = assembly.context?.scopeKeyIdentity;
    const sealed = replica.sealNative(
      native,
      source,
      promise,
      identity !== undefined ? { identity } : undefined,
    );
    assembly.spaces.push({
      space,
      native,
      sealed,
      resolveVerdict: resolve,
    });
    return Promise.resolve({ ok: {} });
  }

  /**
   * ITransactionSealSink (optional half): the read set of a space the
   * currently-sealing tx read but wrote nothing to. Recorded per
   * contribution and folded into the withdrawn-read closure by doc
   * identity (see WaveContribution.readOnlyReadKeys — the stage-D
   * bound's discharge), and handed to that space's replica, which says
   * when an earlier wave's withdrawal drops a pending write they saw
   * (WaveContribution.readOnlyReads).
   */
  sealSpaceReads(
    space: MemorySpace,
    reads: readonly { space: MemorySpace; id: URI; scope?: CellScope }[],
  ): void {
    const assembly = this.#assembly;
    if (assembly === undefined) return;
    this.#noteReadOnlyReadKeys(assembly, space, reads);
    const sealed = this.#replicaFor(space).sealReads(
      reads,
      assembly.context?.scopeKeyIdentity,
    );
    if (sealed !== undefined) assembly.readOnlyReads.push(sealed);
  }

  /** Adds `reads`, in `space`, to `assembly.readOnlyReadKeys`. */
  #noteReadOnlyReadKeys(
    assembly: PendingAssembly,
    space: MemorySpace,
    reads: readonly { id: URI; scope?: CellScope }[],
  ): void {
    for (const read of reads) {
      assembly.readOnlyReadKeys.add(
        `${space}\0${
          docInstanceKey(
            read.id,
            this.#scopeKeyFor(read.scope, assembly.context ?? undefined),
          )
        }`,
      );
    }
  }

  /**
   * Abandon the wave: every sealed commit's local overlay rolls back, and
   * nothing reaches the store. The caller MUST abandon (or commit) before
   * any replica reset — a reset's local rejections would otherwise race
   * verdicts for a wave that no longer exists.
   */
  abandon(reason: string): void {
    if (this.#closed) return;
    this.#closed = true;
    for (const contribution of this.#contributions) {
      this.#withdraw(
        contribution,
        `wave abandoned: ${reason}`,
        "wave-abandoned",
      );
    }
    this.#releaseSealedState();
  }

  /** Whether the lease tenure this wave sealed under has ended. */
  get #tenureEnded(): boolean {
    return this.#lease !== undefined &&
      !this.#lease.isCurrentTenure(this.#sealedTenure);
  }

  #withdraw(
    contribution: WaveContribution,
    message: string,
    cause?: WaveWithdrawalCause,
  ): void {
    contribution.emptySettlement?.resolve({
      error: {
        name: "StoreError",
        message,
        cause: new Error(message),
        ...(cause === undefined ? {} : { waveWithdrawalCause: cause }),
      },
    });
    for (const space of contribution.spaces) {
      space.resolveVerdict({
        withdrawn: { message, ...(cause !== undefined ? { cause } : {}) },
      });
    }
  }

  /** Name a DROPPED contribution out loud (profile-starvation seat,
   * 2026-08-25). A dropped contribution's writes vanish with no basis
   * rows behind them (#basisRowsFor covers survivors only), so a
   * ONE-SHOT contribution — a bookkeeping continuation, a sidecar
   * instantiation — that gets dropped has nothing to re-run it, and on
   * a space that then goes quiet the loss is permanent and previously
   * INVISIBLE (the r05/p11 profile-starvation stores each carried one
   * such cascade with a single logged symptom). Requeued events stay
   * quiet — at-least-once redelivery is that class's normal path.
   * `detail`, when it returns text, follows the message: what the
   * contribution read that drew it into the drop. */
  #warnDropped(
    contribution: WaveContribution,
    message: string,
    detail?: () => string | undefined,
  ): void {
    logger.warn("contribution-dropped", () => {
      const why = detail?.();
      return [
        `wave ${this.#space} dropped contribution ` +
        `${describeRunContext(contribution.context)}: ${message}` +
        (why === undefined ? "" : ` ${why}`),
      ];
    });
  }

  /**
   * The withdrawn writes that drew `contribution` into the withdrawn-read
   * closure, one sentence per link, from the write it read back to the
   * withdrawal that started the chain — the one the closure did not cause,
   * which a requeue or a superseded write leaves unlogged. `undefined`
   * when the contribution was not withdrawn for a read.
   */
  #describeWithdrawnReads(
    contribution: WaveContribution,
    requeued: ReadonlySet<number>,
    droppedWhole: ReadonlySet<number>,
  ): string | undefined {
    const sentences: string[] = [];
    const visited = new Set<number>();
    let reader = contribution;
    while (
      reader.withdrawnRead !== undefined && !visited.has(reader.index)
    ) {
      visited.add(reader.index);
      const { owner, space, docKey, observed } = reader.withdrawnRead;
      const writer = this.#contributions[owner];
      // A read reaches the closure only through a write its owner withdrew
      // whole, or through that one doc's superseded write.
      const fate = requeued.has(owner)
        ? "was requeued"
        : droppedWhole.has(owner)
        ? "was dropped"
        : "had that write superseded by a concurrent commit";
      const read = `${sentences.length === 0 ? "It" : "That run"} read ` +
        `\`${docKey}\`${space === this.#space ? "" : ` in ${space}`}`;
      const run = describeRunContext(writer.context);
      sentences.push(
        observed
          ? `${read}, written by ${run}, which ${fate}.`
          : `${read}, which ${run} also wrote; that run ${fate}. The ` +
            "match is by doc alone, so the read may predate that write.",
      );
      reader = writer;
    }
    return sentences.length === 0 ? undefined : sentences.join(" ");
  }

  /**
   * The wave commit step (serving-loop.md §3d): per-doc CAS against the
   * wave's basis with per-WRITE-CLASS conflict handling, then one batched
   * commit per space through the sink — foreign provisioning commits
   * first, home derived commit after success (protocol.md §2b). Whole-wave
   * CAS failure and blind derived writes are forbidden by construction:
   * every conflicted doc is dropped (pure), rebased (non-re-derivable,
   * disjoint fields), or requeues its event (semantic conflict) before the
   * batch is handed to the sink, and the sink re-verifies the remainder
   * inside its store transaction.
   */
  async commitWave(
    sink: WaveCommitSink,
    options: WaveCommitOptions = {},
  ): Promise<WaveCommitOutcome> {
    if (this.#closed) {
      throw new Error("wave already committed or abandoned");
    }
    const outcome = await this.#commitHeld(sink, options);
    // A commit step that throws leaves the wave as it stood, with its
    // contributions undecided, as the serving loop expects of a cycle that
    // failed; only an outcome releases them.
    this.#releaseSealedState();
    return outcome;
  }

  /** The commit step over the sealed commits, which `commitWave()` then releases. */
  async #commitHeld(
    sink: WaveCommitSink,
    options: WaveCommitOptions,
  ): Promise<WaveCommitOutcome> {
    this.#closed = true;
    this.#derivedThrough = options.derivedThrough;
    const outcome: WaveCommitOutcome = {
      supersededWrites: 0,
      dependencyDroppedWrites: 0,
      requeuedEventIds: [],
      committedEventIds: [],
      provenNoCommitDeliveryFailures: [],
      isolatedRejections: [],
      orphanDeliveriesRefused: 0,
      dispositions: this.#contributions.map(() => ({ kind: "committed" })),
      foreignCommits: [],
      staleReadRequeues: 0,
      streamOrderRequeues: 0,
      requeueCatchUp: [],
    };

    // The lease check (serving-loop.md §2's stop-committing MUST): work
    // sealed under a lapsed tenure never commits. Recovery: the serving
    // loop PARKS the space on this abort, and re-activation's
    // fresh-runtime recompute-on-demand is the ONLY post-abort arm —
    // the withdrawal below re-arms nothing in place (no revert
    // consumer; inputs unchanged), so a loop that continued after the
    // abort would advance W over derivations that never re-ran
    // (space-server.ts's lease-lost-abort park).
    if (this.#tenureEnded) return this.#abortForLostLease(outcome);

    if (this.#contributions.length === 0) {
      return outcome;
    }

    // per-doc conflict resolution, per write class (§3d)

    const homeWrites = this.#contributions.map((contribution) =>
      this.#homeDocInstances(contribution)
    );

    /** `${space}\0${localSeq}` of each sealed commit → contribution index.
     * LocalSeqs are per-space replica counters, so the key names the space —
     * a pending read in a FOREIGN sealed commit resolves its layers
     * against that space's seals, which is what folds a reader of a
     * withdrawn foreign write into the withdrawal (the cross-space half
     * of the closure below). */
    const byLocalSeq = new Map<string, number>();

    for (const contribution of this.#contributions) {
      for (const sealed of contribution.spaces) {
        byLocalSeq.set(
          `${sealed.space}\0${sealed.sealed.localSeq}`,
          contribution.index,
        );
      }
    }
    const allDocs = new Map<
      string,
      { id: string; scope?: CellScope; scopeKey: string }
    >();
    for (const docs of homeWrites) {
      for (const [key, doc] of docs) allDocs.set(key, doc);
    }

    const conflicted = new Set<string>();
    const requeued = new Set<number>();
    const droppedWhole = new Set<number>();

    /** Event-handler contributions requeued for a stale recorded read, and
     * those folded in behind one of them for stream order (§3d): the
     * events `staleReadRequeues` counts. */
    const staleReadRequeued = new Set<number>();

    /** Event-handler contributions refused as ORPHANS (stage C build W3,
     * (α3)) — a subset of `droppedWhole`, kept apart for the
     * disposition message; the outcome COUNT is per EVENT
     * (`orphanRefusedEvents`), since an orphan-refused copy takes its
     * same-eventId siblings down with it (the sibling fold below). */
    const orphanRefused = new Set<number>();

    /** Contributions whose withdrawal owes their run again: see
     * `WaveSettlement.rerunOwed`. */
    const rerunOwed = new Set<number>();

    /** Withdraws `contribution` whole, as its kind does: an event requeues,
     * and anything else drops. */
    const withdrawWhole = (contribution: WaveContribution): void => {
      if (contribution.context.kind === "event-handler") {
        requeued.add(contribution.index);
      } else {
        droppedWhole.add(contribution.index);
        outcome.dependencyDroppedWrites += this.#homeOpCount(contribution);
      }
    };

    /** Contributions withdrawn to isolate a rejection that named no
     * operation: a subset of `requeued` and `droppedWhole`, kept apart for
     * the disposition message. */
    const isolationWithdrawn = new Set<number>();

    /**
     * Withdraws the later half of `units`, for a commit the sink rejected
     * with `message` and without naming what it refused, so that the next
     * attempt commits the earlier half or rejects it again. An event
     * requeues, and any other run drops, owed again once the wave commits,
     * so a later wave runs whatever was not at fault.
     */
    const isolate = (
      units: readonly WaveContribution[][],
      message: string,
    ): void => {
      const withdrawn = units.slice(Math.ceil(units.length / 2));
      logger.warn("wave-commit-isolating", () => [
        `wave commit rejected without naming an operation; withdrawing ` +
        `${withdrawn.length} of ${units.length} units to isolate its cause`,
        message,
      ]);
      for (const unit of withdrawn) {
        for (const contribution of unit) {
          isolationWithdrawn.add(contribution.index);
          if (contribution.context.kind !== "event-handler") {
            rerunOwed.add(contribution.index);
          }
          withdrawWhole(contribution);
        }
      }
    };

    const orphanRefusedEvents = new Set<string>();

    /** eventId → the contribution (and its home sidecar doc-instance
     * key) whose sealed ops APPEND that event's durable entry in THIS
     * wave — the LT1 same-wave emitters (cell.ts's serving-arm send
     * writes the entry into the emitting run's own tx). The orphan arm
     * of the requeue closure keys on it: a cascade child whose emitter
     * write is withdrawn has no durable entry behind it. */
    const emitterOf = this.#lt1EmittersByEventId();

    /** Where the durable entry `contribution` delivers sits in its stream. */
    const streamEntryOf = ({ context }: WaveContribution) =>
      context.streamEntry ??
        (context.eventId === undefined
          ? undefined
          : emitterOf.get(context.eventId)?.entry);

    /** per contribution: home doc-instance keys whose ops are dropped */
    const droppedDocs: Set<string>[] = this.#contributions.map(() => new Set());

    /** per contribution: home doc-instance key → the patches dropped from
     * that doc's ops, where the event's firing session overwrote some of the
     * handler's patches on the doc and not the rest (§3d). */
    const droppedPatches: Map<string, ReadonlySet<PatchOp>>[] = this
      .#contributions.map(() => new Map());

    /** per contribution: conflicted docs whose non-re-derivable ops
     * rebase — the disposition is PER (contribution, doc): one handler's
     * commuting patches never absolve another contribution's writes to
     * the same doc from their own drop/rebase/requeue check. */
    const rebasedDocs: Set<string>[] = this.#contributions.map(() => new Set());

    /** per rebased doc: the head every rebase decision on it observed
     * (§3d's "re-CAS against the new head" — the sink re-verifies the
     * doc still sits exactly there inside its store transaction). */
    const rebasedHeads = new Map<string, number>();

    /** Rebased docs whose write was field-merged against a concurrent
     * commit: the store then holds a merge the replica never did, which
     * is why the successor wave is not told of these. A doc rebased with
     * its write standing whole is not among them. */
    const mergedDocs = new Set<string>();

    const heads = new Map(
      await sink.currentHeads(this.#space, [...allDocs.values()]),
    );
    for (const [key] of allDocs) {
      const head = heads.get(key) ?? 0;
      if (head <= this.#basisSeq) continue;
      // A doc sitting exactly at the predecessor's commit that landed after
      // the basis (noteOwnWaveCommit) is rebased to that head for every
      // contribution writing it, and the sink re-verifies it there.
      if (
        this.#ownWaveCommits.some((own) =>
          own.seq === head && own.keys.has(key)
        )
      ) {
        rebasedHeads.set(key, head);
        for (const [index, docs] of homeWrites.entries()) {
          if (docs.has(key)) rebasedDocs[index].add(key);
        }
        continue;
      }
      conflicted.add(key);
    }

    /** Whether `key` conflicts FOR this contribution: the doc moved past
     * the wave's basis, or — for a pure derivation or a scoped-default
     * seed — past the view its own seal stood on, with an INTRUSION
     * accounting for the difference.
     *
     * The basis and that view differ because the basis is the serverSeq
     * the wave OPENED at, while the runs sealing into it read the
     * replica's. A seal opens a wave when none is open, so a run that read
     * before a commit was admitted can seal into a wave opened after it:
     * the basis counts that commit and the view does not, and the doc's
     * head then sits AT OR BELOW the basis while the derivation that wrote
     * it never saw the value there. Committing that write is §3d's
     * forbidden blind derived write — the shape that erased a user's first
     * PerUser input under the initialization materializing their scoped
     * slots.
     *
     * The intrusion question is what separates that from this tenure's own
     * derived commits, which advance a document under runs still in flight
     * as a matter of course: a view older than the head means nothing when
     * the loop itself moved it. So a document only this tenure writes
     * never conflicts here, which is §3d's own reading of a derived
     * document — there are no other writers on one.
     *
     * Dropping costs nothing: the value is re-derivable, and a derivation
     * that read the doc carries it in its basis rows, so the arrival of
     * the commit it missed re-runs it through the ordinary dependency
     * path. One that did not read the doc runs again only if the commits
     * it lost to left every doc with no value (SupersededOutput).
     *
     * A scoped-default seed also reads the lagging view. It probes a viewer's
     * instance, finds it absent because the replica has not taken the
     * viewer's first write, and creates it. Without the check that create
     * lands over the write. A bookkeeping write is not re-derivable, so a
     * conflict here goes to the rebase below, and one that cannot rebase,
     * such as that whole-document create, is dropped and reported to its
     * writer as a withdrawal it can retry. Other bookkeeping, including
     * piece starts and compile-cache writes, checks the wave's basis.
     *
     * An event-handler consequence takes no view check here: its reads are
     * held to the store ahead of this loop, and one with a stale read is
     * requeued whole before any doc of its reaches this, so what arrives
     * here rests on current reads and conflicts on its written docs against
     * the wave's basis alone. */
    const conflictsFor = async (
      contribution: WaveContribution,
      key: string,
      doc: { id: string; scope?: CellScope; scopeKey: string },
    ): Promise<boolean> => {
      if (conflicted.has(key)) return true;
      if (contribution.viewSeqs === undefined) return false;
      const held = contribution.viewSeqs.get(key) ?? 0;
      if ((heads.get(key) ?? 0) <= held) return false;
      return await sink.intrusionSince?.(
        this.#space,
        doc,
        held,
        this.#lease?.holder,
      ) === true;
    };

    /** The head a contribution observed on a conflicted doc through one of
     * the loop's own direct commits, or `undefined` when the doc moved for
     * some other reason, the contribution was sealed before the commit,
     * none of its reads of the doc shows it saw the commit, or a read of
     * any doc the commit wrote predates it. */
    const observedOwnCommit = (
      key: string,
      contribution: WaveContribution,
    ): number | undefined => {
      const head = heads.get(key);
      const own = this.#ownCommits.find((candidate) =>
        candidate.seq === head && candidate.keys.has(key) &&
        contribution.index >= candidate.sealedBefore
      );
      if (own === undefined) return undefined;
      const { confirmed, pending } = this.#homeCommit(contribution).reads;
      let observed = false;
      for (
        const { read, seq } of [
          ...confirmed.map((read) => ({ read, seq: read.seq })),
          ...pending.map((read) => ({ read, seq: read.basisSeq ?? 0 })),
        ]
      ) {
        const readKey = docInstanceKey(
          read.id,
          this.#scopeKeyFor(read.scope, contribution.context),
        );
        if (!own.keys.has(readKey)) continue;
        if (seq < own.seq) return undefined;
        if (readKey === key) observed = true;
      }
      return observed ? head : undefined;
    };

    /** The writes an event-handler contribution holds on `doc` that are
     * SUPERSEDED: the session that fired the event committed an authored
     * write to the doc after the event's durable entry, overwriting the path
     * the handler wrote (§3d). Returns `"doc"` when that holds for every
     * write on the doc, the superseded patches when it holds for some, and
     * `undefined` when it holds for none.
     *
     * That session fired the event, rendered its speculative echo, and wrote
     * over the echo, so its write is the later one in causal order however
     * late the consequence lands — the handler ran after it (a requeue, a
     * deferred drain), or the write landed mid-wave. Dropping the superseded
     * writes leaves the store as applying them at the event's position and
     * the session's write on top would, and nothing could have read the
     * dropped values in between, since they commit after the writes that
     * overwrite them.
     *
     * Only the firing session's writes supersede: another session's write is
     * concurrent with the event, not after it, and keeps commit order. A
     * handler write to a path above the one the session overwrote keeps its
     * rebase or requeue, as does an in-process copy, which has no durable
     * entry to order against. */
    const supersededByFiringSession = async (
      contribution: WaveContribution,
      doc: { id: string; scope?: CellScope; scopeKey: string },
    ): Promise<"doc" | Set<PatchOp> | undefined> => {
      const { context } = contribution;
      const session = context.acting?.session;
      if (
        context.kind !== "event-handler" ||
        context.streamEntry === undefined || context.acting === undefined ||
        session === undefined || session === "server" ||
        sink.sessionOverwritePathsSince === undefined
      ) {
        return undefined;
      }
      const overwritten = await sink.sessionOverwritePathsSince(
        this.#space,
        doc,
        context.streamEntry.seq,
        { principal: context.acting.user, sessionId: session },
      );
      if (overwritten.length === 0) return undefined;
      const covered = (path: string): boolean => {
        const parsed = parsePointer(path);
        return overwritten.some((overwrite) =>
          overwriteCovers(overwrite, parsed)
        );
      };
      const patches = new Set<PatchOp>();
      let whole = true;
      for (const operation of this.#homeCommit(contribution).operations) {
        if (
          operation.op === "sqlite" || operation.id !== doc.id ||
          this.#scopeKeyFor(operation.scope, context) !== doc.scopeKey
        ) {
          continue;
        }
        if (operation.op === "patch") {
          for (const patch of operation.patches) {
            if (
              covered(patch.path) &&
              (patch.op !== "move" || covered(patch.from))
            ) {
              patches.add(patch);
            } else {
              whole = false;
            }
          }
        } else if (
          (operation.op !== "set" && operation.op !== "delete") ||
          !covered("")
        ) {
          whole = false;
        }
      }
      if (whole) return "doc";
      return patches.size === 0 ? undefined : patches;
    };

    /** Records the store's head for `doc` as what `contribution`'s dropped
     * write to it lost to ({@link SupersededOutput}). */
    const noteSuperseded = (
      contribution: WaveContribution,
      key: string,
      doc: { id: string; scope?: CellScope },
    ): void => {
      const identity = contribution.context.scopeKeyIdentity ??
        this.#scopeKeyIdentity;
      (contribution.supersededOutputs ??= new Map()).set(key, {
        space: this.#space,
        id: doc.id,
        ...(doc.scope === undefined ? {} : { scope: doc.scope }),
        ...(identity === undefined ? {} : { scopeKeyIdentity: identity }),
        seq: heads.get(key) ?? 0,
      });
    };

    const resolveConflicts = async (): Promise<void> => {
      // A contribution a replica has already rejected on its own ran on
      // writes that never landed: a pending write it read was dropped, as
      // when an earlier wave withdraws the run that wrote it. It withdraws
      // whole, and the closure below takes its readers along. Asked on every
      // pass, since a rejection can land between passes. The serving loop
      // waits for an earlier wave to settle before committing the next, so
      // the earlier wave's rollbacks have all cascaded by the first pass.
      for (const contribution of this.#contributions) {
        if (
          !requeued.has(contribution.index) &&
          !droppedWhole.has(contribution.index) &&
          (contribution.spaces.some(({ sealed }) => sealed.rejectedLocally()) ||
            contribution.readOnlyReads.some((reads) => reads.rejectedLocally()))
        ) {
          withdrawWhole(contribution);
        }
      }
      for (const contribution of this.#contributions) {
        if (
          requeued.has(contribution.index) ||
          droppedWhole.has(contribution.index)
        ) {
          continue;
        }
        const docs = homeWrites[contribution.index];
        for (const [key, doc] of docs) {
          if (
            droppedDocs[contribution.index].has(key) ||
            rebasedDocs[contribution.index].has(key)
          ) {
            continue;
          }
          // The firing session wrote over this consequence after the event:
          // drop what it overwrote, and let the withdrawal closure below
          // fold in whatever read it. What survives on the doc goes through
          // the conflict check like any other write.
          const superseded = await supersededByFiringSession(
            contribution,
            doc,
          );
          if (superseded === "doc") {
            droppedDocs[contribution.index].add(key);
            continue;
          }
          if (superseded !== undefined) {
            droppedPatches[contribution.index].set(key, superseded);
          }
          if (!await conflictsFor(contribution, key, doc)) continue;
          const observed = observedOwnCommit(key, contribution);
          if (observed !== undefined) {
            // The doc moved by a direct commit this contribution read at
            // or after: its write stands, and the sink re-verifies the doc
            // still sits exactly there.
            rebasedDocs[contribution.index].add(key);
            rebasedHeads.set(key, observed);
            continue;
          }
          if (contribution.context.kind === "derivation") {
            // Pure derivation write superseded: DROP, sound because
            // re-derivable. Recomputation arrives through the ordinary
            // dependency path (§3d, RULED 2026-08-05), or, where the
            // superseding commits leave the run's docs with no value, through
            // the settlement this records for the scheduler.
            droppedDocs[contribution.index].add(key);
            outcome.supersededWrites += this.#homeOpCountFor(
              contribution,
              doc,
            );
            noteSuperseded(contribution, key, doc);
          } else {
            // Non-re-derivable consequence (event-handler and the loop's
            // bookkeeping alike): rebase against the new head —
            // field-level merge for writes that commute with the
            // concurrent commit. A semantic conflict requeues an EVENT
            // contribution whole; a bookkeeping contribution has no
            // event to requeue and DROPS whole instead — what lands it
            // again depends on which bookkeeping write it was (WaveRunKind
            // doc).
            // A seed can race a write its replica missed before the wave opened.
            const since = Math.min(
              this.#basisSeq,
              contribution.viewSeqs?.get(key) ?? this.#basisSeq,
            );
            const concurrent = await sink.concurrentWritePaths(
              this.#space,
              doc,
              since,
            );
            if (
              this.#rebases(
                contribution,
                doc,
                concurrent,
                droppedPatches[contribution.index].get(key),
              )
            ) {
              rebasedDocs[contribution.index].add(key);
              rebasedHeads.set(key, heads.get(key) ?? 0);
              mergedDocs.add(key);
            } else if (contribution.context.kind === "event-handler") {
              requeued.add(contribution.index);
              break;
            } else {
              droppedWhole.add(contribution.index);
              outcome.dependencyDroppedWrites += this.#homeOpCount(
                contribution,
              );
              // The runner retries a dropped piece start in place, and the
              // retry writes every one of these docs again over what its
              // replica holds of them.
              for (const [written, writtenDoc] of docs) {
                noteSuperseded(contribution, written, writtenDoc);
              }
              break;
            }
          }
        }
      }

      closeWithdrawals();
    };

    const closeWithdrawals = (): void => {
      // Requeue closure: same-wave cascade descendants of a requeued
      // event fold in (the model's parent walk), and so does anything
      // that READ a withdrawn sealed write — whether its owner withdrew
      // whole (requeue, dependency drop) or exactly that doc's write was
      // dropped as superseded. A write derived from withdrawn state must
      // not commit. The per-doc droppedDocs and droppedPatches clauses are
      // scoped to the HOME space: superseded drops are only ever resolved
      // for home docs, and doc-instance keys carry no space component.
      const readSawWithdrawnWrite = (
        ownerIndex: number,
        readDocKey: string,
        readSpace: MemorySpace,
      ): boolean =>
        requeued.has(ownerIndex) || droppedWhole.has(ownerIndex) ||
        (readSpace === this.#space &&
          (droppedDocs[ownerIndex].has(readDocKey) ||
            droppedPatches[ownerIndex].has(readDocKey)));
      // Sealed writers per `${space}\0${docInstanceKey}` — the doc-identity
      // index the read-only-space closure folds through (the closure has
      // no layer provenance for a read handed over by sealSpaceReads, so
      // the fold is by doc identity — conservative and sound; see
      // WaveContribution.readOnlyReadKeys).
      const sealedWriters = new Map<string, Set<number>>();
      for (const contribution of this.#contributions) {
        for (const sealed of contribution.spaces) {
          for (const operation of sealed.sealed.commit.operations) {
            if (operation.op === "sqlite") continue;
            const key = `${sealed.space}\0${
              docInstanceKey(
                operation.id,
                this.#scopeKeyFor(operation.scope, contribution.context),
              )
            }`;
            let owners = sealedWriters.get(key);
            if (owners === undefined) {
              owners = new Set();
              sealedWriters.set(key, owners);
            }
            owners.add(contribution.index);
          }
        }
      }
      const readOnlyReadSawWithdrawal = (
        contribution: WaveContribution,
      ): WithdrawnRead | undefined => {
        for (const readKey of contribution.readOnlyReadKeys) {
          const owners = sealedWriters.get(readKey);
          if (owners === undefined) continue;
          const docKey = readKey.slice(readKey.indexOf("\0") + 1);
          const readSpace = readKey.slice(
            0,
            readKey.indexOf("\0"),
          ) as MemorySpace;
          for (const owner of owners) {
            if (
              owner !== contribution.index &&
              readSawWithdrawnWrite(owner, docKey, readSpace)
            ) {
              return { owner, space: readSpace, docKey, observed: false };
            }
          }
        }
        return undefined;
      };
      let grew = true;
      while (grew) {
        grew = false;
        for (const contribution of this.#contributions) {
          const idx = contribution.index;
          if (droppedWhole.has(idx)) continue;
          const parent = contribution.context.parentEventId;
          const parentRequeued = parent !== undefined &&
            this.#contributions.some((c) =>
              requeued.has(c.index) && c.context.eventId === parent
            );
          // Requeue is atomic PER EVENT (events.md §4: the mark, the
          // watermark, and the consequences move together — Phase 4
          // review finding 1): an event can contribute SEVERAL
          // transactions to one wave — the handler run plus the served
          // navigateTo's intent tx (builtins.md §4) — and when ANY of
          // them requeues, every sibling with the same eventId folds
          // into the rollback. Without the fold, a requeued handler
          // beside a surviving intent marks the event consequenced
          // (survivedEventIds) while its consequences were withdrawn —
          // lost forever behind the idempotency skip; a requeued
          // intent beside a surviving handler strands the intent
          // behind the consequenced mark until an unrelated input
          // change happens to re-run the builtin (the store-owned
          // re-issue, independent review M2 — the event itself is
          // never re-drained, so the fold is what keeps intent and
          // consequences moving together).
          const sameEvent = contribution.context.eventId;
          const eventRequeued = sameEvent !== undefined &&
            this.#contributions.some((c) =>
              requeued.has(c.index) && c.context.eventId === sameEvent
            );
          const withdrawnRead = this.#readsWithdrawnContribution(
            contribution,
            byLocalSeq,
            readSawWithdrawnWrite,
          ) ?? readOnlyReadSawWithdrawal(contribution);
          const readWithdrawn = withdrawnRead !== undefined;
          // The ORPHAN arm (stage C build W3, (α3); events.md §4's third
          // clause, RULED 2026-08-18): an event-handler run of an LT1
          // same-wave cascade whose durable entry rode an emitter write
          // this wave WITHDRAWS — a DERIVATION emitter's superseded
          // per-doc drop (§3d: nothing re-emits the entry, and an emitter the
          // drop re-arms appends one of its own), a dropped-whole emitter, or
          // a requeued
          // emitter the parentEventId thread did not reach — has NO
          // durable entry behind it. Delivering it would commit one
          // consequence for zero entries: the invariant broken from the
          // other side. REFUSED: withdrawn whole, disposition `dropped`,
          // never reported as requeued (no entry exists to retry), and
          // its own readers, its cascade grandchildren, and its
          // same-eventId siblings (`eventOrphaned` below) fold through
          // the same closure. (A requeued EVENT-HANDLER emitter reaches its
          // children first through `parentRequeued` — C8d — and those
          // children requeue with it; this arm covers the emitters C8d
          // cannot name.)
          const lt1Copy = contribution.context.kind === "event-handler" &&
            contribution.context.lt1 === true &&
            contribution.context.eventId !== undefined;
          const emitter = lt1Copy
            ? emitterOf.get(contribution.context.eventId!)
            : undefined;
          // Orphaned when the wave holds NO contribution appending its
          // entry (the emitter's own seal was refused or failed — a late
          // copy never reaches a wave, α1b) or when the emitter's
          // contribution, or exactly its sidecar write, is withdrawn.
          const emitterWithdrawn = lt1Copy &&
            (emitter === undefined ||
              (emitter.index !== idx &&
                (requeued.has(emitter.index) ||
                  droppedWhole.has(emitter.index) ||
                  droppedDocs[emitter.index].has(emitter.docKey))));
          // The orphan fold is atomic PER EVENT too (stage C build W3
          // independent review M1, 2026-08-19): a same-eventId SIBLING
          // of an orphan-refused copy — the served navigateTo's intent
          // tx, committed inline by the refused run — is dropped whole
          // with it. Without the fold the handler half was refused while
          // the intent half LANDED: a navigation enacted for an event
          // with zero durable entries, events.md §4's FORBIDDEN
          // "handler delivery with no durable stream entry behind it",
          // half of it. `eventRequeued` above keys on `requeued` only and
          // cannot see a droppedWhole orphan, hence the separate fold.
          const eventOrphaned = sameEvent !== undefined &&
            orphanRefusedEvents.has(sameEvent);
          const orphaned = (emitterWithdrawn || eventOrphaned) &&
            !parentRequeued;
          if (requeued.has(idx) && !orphaned) continue;
          // A requeue keeps the order events.md §2 promises per stream: an
          // event-handler contribution whose durable entry sits later in
          // the same stream as a requeued one requeues with it, and its
          // replay re-drains behind that head (§3d). Later is by seq, and
          // by position among entries one commit appended, which share a
          // seq. An entry this wave appends sits behind every stored one.
          const entry = streamEntryOf(contribution);
          const requeuedAheadInStream = (
            within: ReadonlySet<number>,
          ): boolean =>
            contribution.context.kind === "event-handler" &&
            entry !== undefined &&
            this.#contributions.some((c) => {
              const ahead = streamEntryOf(c);
              return within.has(c.index) && ahead !== undefined &&
                ahead.sidecarId === entry.sidecarId &&
                (ahead.seq < entry.seq ||
                  (ahead.seq === entry.seq && ahead.index < entry.index));
            });
          const streamOrderRequeued = requeuedAheadInStream(requeued);
          if (
            !parentRequeued && !eventRequeued && !readWithdrawn &&
            !orphaned && !streamOrderRequeued
          ) {
            continue;
          }
          if (withdrawnRead !== undefined) {
            contribution.withdrawnRead = withdrawnRead;
          }
          if (contribution.context.kind === "event-handler") {
            if (orphaned) {
              requeued.delete(idx);
              rerunOwed.delete(idx);
              droppedWhole.add(idx);
              orphanRefused.add(idx);
              // Counted once per EVENT: the copy and its folded siblings
              // are one refused delivery. (`sameEvent` is defined here —
              // both arms that reach this branch require an eventId.)
              if (
                sameEvent !== undefined && !orphanRefusedEvents.has(sameEvent)
              ) {
                orphanRefusedEvents.add(sameEvent);
                outcome.orphanDeliveriesRefused += 1;
              }
            } else {
              requeued.add(idx);
              if (requeuedAheadInStream(staleReadRequeued)) {
                staleReadRequeued.add(idx);
              }
            }
          } else {
            if (readWithdrawn && contribution.context.kind === "derivation") {
              rerunOwed.add(idx);
            }
            droppedWhole.add(idx);
            outcome.dependencyDroppedWrites += this.#homeOpCount(
              contribution,
            );
          }
          grew = true;
        }
      }
    };

    // Seed the requeue set with events whose SEPARATE event-stamped
    // seal FAILED (noteSealFailure — owner review P1-2): every sealed
    // contribution of such an event requeues, so the handler run's
    // `consequenced` mark withdraws with the failed consequence and
    // the entry stays pending. resolveConflicts' per-event fold and
    // cascade closure take it from here (a cascade child's failed
    // intent rolls its own contributions back; the parent-fold rules
    // are the same ones every requeue obeys).
    if (this.#sealFailedEventIds.size > 0) {
      for (const contribution of this.#contributions) {
        if (
          contribution.context.kind === "event-handler" &&
          contribution.context.eventId !== undefined &&
          this.#sealFailedEventIds.has(contribution.context.eventId)
        ) {
          requeued.add(contribution.index);
        }
      }
    }

    // events.md §2: an entry commits only behind every earlier entry of its
    // stream. The serving loop commits a wave only once the wave before it
    // has its outcome, so the store is final about every earlier wave: an
    // earlier entry it holds without a consequence would be overtaken unless
    // a contribution this wave sealed before this one carries it, since a run
    // that sealed first ran without that entry's writes. An earlier entry
    // this wave carries and requeues takes the later ones with it in
    // `resolveConflicts()`.
    const outOfStreamOrder = new Set<string>();
    if (this.#undeliveredStreamEventIds !== undefined) {
      /**
       * Per stream sidecar: where each undelivered event stands in delivery
       * order, the events sealed so far, and how many of the undelivered
       * entries, counted from the first, those carry.
       */
      const streams = new Map<string, {
        position: Map<string, number>;
        carried: Set<string>;
        frontier: number;
        pending: readonly string[];
      }>();
      for (const contribution of this.#contributions) {
        const { kind, eventId, streamEntry } = contribution.context;
        if (
          kind !== "event-handler" || eventId === undefined ||
          streamEntry === undefined
        ) {
          continue;
        }
        let stream = streams.get(streamEntry.sidecarId);
        if (stream === undefined) {
          const pending = this.#undeliveredStreamEventIds(
            streamEntry.sidecarId,
          );
          stream = {
            position: new Map(pending.map((id, at) => [id, at])),
            carried: new Set(),
            frontier: 0,
            pending,
          };
          streams.set(streamEntry.sidecarId, stream);
        }
        const at = stream.position.get(eventId);
        if (
          at !== undefined && at > stream.frontier &&
          !requeued.has(contribution.index)
        ) {
          requeued.add(contribution.index);
          outOfStreamOrder.add(eventId);
        }
        stream.carried.add(eventId);
        while (stream.carried.has(stream.pending[stream.frontier])) {
          stream.frontier += 1;
        }
      }
    }
    outcome.streamOrderRequeues = outOfStreamOrder.size;

    // Seed withdrawals for contributions that sealed into a foreign
    // space whose co-hosted engine failed to resolve (failForeignSpace
    // — the F1b fix): action-scoped, per the standard kind semantics
    // (an event requeues and its entry replays; a derivation drops and
    // recompute-on-demand covers it). resolveConflicts' closures fold
    // in readers and same-event siblings; #buildForeignBatches only
    // iterates survivors, so no batch targeting the failed space ever
    // reaches the sink's engine lookup.
    if (this.#failedForeignSpaces.size > 0) {
      for (const contribution of this.#contributions) {
        const failed = contribution.spaces.some((sealed) =>
          sealed.space !== this.#space &&
          this.#failedForeignSpaces.has(sealed.space)
        );
        if (!failed) continue;
        withdrawWhole(contribution);
      }
    }

    // The stale-read check of the non-re-derivable class (§3d): an
    // event-handler contribution is held to its recorded reads, each at its
    // path against the store's head, exempting the tenure's own derived
    // commits as `conflictsFor` does for a derivation's view. A stale read
    // requeues the event whole, ahead of every per-doc disposition: the
    // run's output as a whole rests on what it read, and nothing here can
    // tell which write a read decided. What the replay waits for is the
    // newest commit that staled each read, carried out per doc.
    if (sink.staleReads !== undefined) {
      for (const contribution of this.#contributions) {
        const idx = contribution.index;
        if (
          contribution.context.kind !== "event-handler" ||
          requeued.has(idx) || droppedWhole.has(idx)
        ) {
          continue;
        }
        const reads = this.#handlerReadsOf(contribution);
        if (reads.length === 0) continue;
        const stale = await sink.staleReads(
          this.#space,
          reads,
          this.#lease?.holder,
        );
        if (stale.length === 0) continue;
        requeued.add(idx);
        staleReadRequeued.add(idx);
        this.#noteCatchUp(outcome, contribution, stale);
      }
    }

    await resolveConflicts();

    // The store attaches one database per commit. Those the events and runs
    // of this wave write take turns: the one that has waited longest goes
    // first, or the first one sealed when none has waited. An event or run
    // writing only others withdraws, through the same closure as a conflicted
    // consequence, to run in a later wave. An event's contributions are
    // atomic together, and one writing several databases stays whole for the
    // store to refuse.
    const writers = [
      ...Map.groupBy(
        this.#survivors(requeued, droppedWhole),
        (contribution) => contribution.context.eventId ?? contribution,
      ).values(),
    ].map((runs) => ({
      runs,
      databases: runs.flatMap((contribution) =>
        this.#homeCommit(contribution).operations.flatMap((operation) =>
          operation.op !== "sqlite" ? [] : [toDirtyKey(
            operation.db.id,
            this.#scopeKeyFor(operation.db.scope, contribution.context),
          )]
        )
      ),
    })).filter(({ databases }) => databases.length > 0);
    const written = new Set(writers.flatMap(({ databases }) => databases));
    const database = [...this.#waitingDatabases, ...written]
      .find((candidate) => written.has(candidate));
    for (const { runs, databases } of writers) {
      if (databases.some((candidate) => candidate === database)) continue;
      for (const waiting of databases) this.#waitingDatabases.add(waiting);
      for (const contribution of runs) {
        rerunOwed.add(contribution.index);
        withdrawWhole(contribution);
      }
    }
    closeWithdrawals();
    // The selected database gives up its turn even when the closure withdrew
    // its writers, so that a deferred run they read from goes next rather
    // than being deferred behind them again.
    if (database !== undefined) this.#waitingDatabases.delete(database);

    // access-list changes FIRST of all (space-access-changes.md): ahead of
    // every batch carrying a run's writes or appends, so whatever the run
    // sends lands after the change it made, as on a client. Each surviving
    // contribution's go in seal order, each space's as one commit. A change
    // the seal admitted can still be refused here, for a list changed since:
    // its contribution requeues, and the replay's seal decides it against the
    // list as it then stands. A change that landed stands whatever the wave
    // does next, as a foreign provisioning commit does, and a replay of its
    // event finds nothing left to change.
    let spaceAccessChangeRefused = false;
    for (const contribution of this.#contributions) {
      if (
        requeued.has(contribution.index) ||
        droppedWhole.has(contribution.index)
      ) {
        continue;
      }
      for (const served of contribution.spaceAccessChanges) {
        const { space } = served;
        if (this.#tenureEnded) return this.#abortForLostLease(outcome);
        const result = await this.#commitSpaceAccessChange(sink, served);
        if (result.error === undefined) continue;
        // A change to this tenure's own list refused for its deletion ends
        // the tenure, as the home commit's refusal would; one to another
        // space's list requeues like any other refusal, and the replay's
        // seal refuses it.
        if (result.error.name === "SpaceDeleted" && space === this.#space) {
          return this.#abortForDeletedSpace(outcome);
        }
        logger.warn("access-list-change-commit-refused", () => [
          `access-list change to ${space} by event ` +
          `${contribution.context.eventId} refused at the wave commit; ` +
          "its event requeues",
          result.error,
        ]);
        requeued.add(contribution.index);
        spaceAccessChangeRefused = true;
        break;
      }
    }
    if (spaceAccessChangeRefused) await resolveConflicts();

    // foreign provisioning commits FIRST (protocol.md §2b)
    //
    // Committed exactly once, before the home commit loop below: a home
    // re-attempt never re-sends them. A contribution that requeues AFTER
    // its foreign commit landed is the §2b replay-convergence case — its
    // event replays, deterministic destination ids make the
    // re-provisioning a CAS no-op, and the home links land with the
    // replayed consequence.
    // Accepted seq PER BATCH (space + delegated identity), not per
    // space: one wave may commit several batches into one foreign space
    // (one per acting identity), and each contribution must settle with
    // the seq of the batch ITS ops rode — a space-keyed map would
    // promote every contribution with the LAST batch's seq, skewing
    // replica heads and later conflict decisions.
    // A refused batch carrying several units' writes is isolated as a home
    // rejection naming no operation is (below): the later half withdraws,
    // and the batches not yet landed are built again from what survives.
    // A refused batch carrying one unit's writes withdraws that unit alone.
    const foreignSeqs = new Map<string, number>();
    let foreignRebuild = true;
    while (foreignRebuild) {
      foreignRebuild = false;
      for (
        const { key, batch, owners } of this.#buildForeignBatches(
          requeued,
          droppedWhole,
        )
      ) {
        if (foreignSeqs.has(key)) continue;
        // Tenure re-check per sink call (defense-in-depth over the entry
        // check): the entry check plus the memory server's lease map cover
        // today's synchronous sink, but an ASYNC sink would re-open the
        // same-process C7b window between entry and this call.
        if (this.#tenureEnded) {
          this.#abortAfterForeignFailure(outcome);
          outcome.aborted = "lease-lost";
          return outcome;
        }
        const result = await sink.commitWave(batch);
        if (result.error) {
          const units = this.#isolationUnits(
            this.#survivors(requeued, droppedWhole).filter((contribution) =>
              this.#foreignSealed(contribution).some((sealed) =>
                this.#foreignBatchKeyFor(sealed.space, contribution.context) ===
                  key
              )
            ),
          );
          if (units.length > 1) {
            isolate(units, result.error.message);
            await resolveConflicts();
            foreignRebuild = true;
            break;
          }
          logger.warn("wave-foreign-commit-failed", () => [
            `foreign provisioning commit to ${batch.space} failed; ` +
            "home commit withheld from the runs it carries (protocol.md §2b)",
            result.error,
          ]);
          if (units.length === 0) {
            this.#abortAfterForeignFailure(outcome);
            outcome.aborted = "foreign-commit-failed";
            return outcome;
          }
          // The one unit the batch carries withdraws whole, its home writes
          // included, and the rest of the wave goes on without it. A
          // deterministic refusal naming an operation ends the event that
          // wrote it, as at home; any other is held to the failed-state
          // budget.
          for (const contribution of units[0]) withdrawWhole(contribution);
          const epoch = TERMINAL_REJECTION_EPOCHS[result.error.name];
          const owner = epoch === undefined ||
              !Number.isInteger(result.error.failedOperation)
            ? undefined
            : owners[result.error.failedOperation!];
          const served = owner === undefined
            ? undefined
            : this.#servedEventOf(this.#contributions[owner]);
          if (served !== undefined) {
            outcome.provenNoCommitDeliveryFailures.push({
              ...served,
              failureClass: "protocol",
              recoveryEpoch: epoch!,
              permanentEvidence: true,
            });
          } else {
            this.#noteIsolatedRejection(outcome, units[0]);
          }
          await resolveConflicts();
          foreignRebuild = true;
          break;
        }
        foreignSeqs.set(key, result.ok.seq);
        // The warm request's payload (serving-loop.md §1; RULED
        // 2026-08-21): this batch durably STAGED SETUP into another
        // space. Recorded immediately — before the home commit's fate is
        // known — because §2b never rolls a landed foreign commit back:
        // whatever the wave does next, this setup is durable and its
        // target should warm.
        outcome.foreignCommits.push({
          space: batch.space,
          seq: result.ok.seq,
          writes: warmWritesOf(batch),
        });
      }
    }

    // the home commit, re-resolving on sink-reported races
    while (true) {
      const batch = this.#buildHomeBatch(
        requeued,
        droppedWhole,
        droppedDocs,
        droppedPatches,
        rebasedHeads,
      );

      // Empty-wave short-circuit — ONLY when there is truly nothing for
      // the store to see. A batch with preconditions still goes to the
      // sink even with zero ops: preconditions are commit GATES, and
      // short-circuiting them would resolve their contributions
      // committed without the engine ever validating the gate. A batch
      // with outbound appends goes too: the durable rows land inside
      // the wave's own transaction (FP1) — short-circuiting would lose
      // them.
      if (
        batch.operations.length === 0 && batch.consequenceOf.length === 0 &&
        batch.preconditions.length === 0 &&
        (batch.outboxAppends?.length ?? 0) === 0
      ) {
        this.#settleVerdicts(
          outcome,
          requeued,
          droppedWhole,
          droppedDocs,
          droppedPatches,
          homeWrites,
          0,
          foreignSeqs,
          orphanRefused,
          staleReadRequeued,
          rerunOwed,
          isolationWithdrawn,
        );
        return outcome;
      }

      // Tenure re-check before every home attempt (see the foreign-loop
      // note): the resolve loop may have awaited the sink several times.
      if (this.#tenureEnded) return this.#abortForLostLease(outcome);
      const result = await sink.commitWave(batch);
      if (!result.error) {
        this.#settleVerdicts(
          outcome,
          requeued,
          droppedWhole,
          droppedDocs,
          droppedPatches,
          homeWrites,
          result.ok.seq,
          foreignSeqs,
          orphanRefused,
          staleReadRequeued,
          rerunOwed,
          isolationWithdrawn,
        );
        // A doc this wave field-merged sits at a merge the replica never
        // held, so it is left out: a successor's write to it conflicts.
        const committed = new Set<string>();
        for (const contribution of this.#survivors(requeued, droppedWhole)) {
          for (const key of homeWrites[contribution.index].keys()) {
            if (
              !droppedDocs[contribution.index].has(key) && !mergedDocs.has(key)
            ) {
              committed.add(key);
            }
          }
        }
        this.#committedHomeKeys = committed;
        outcome.seq = result.ok.seq;
        return outcome;
      }
      // The memory server refuses a derived commit whose holder no longer
      // holds the lease (serving-loop.md §2), so a refusal under a tenure a
      // park ended meanwhile is a lease loss, with no conflict to resolve.
      if (this.#tenureEnded) return this.#abortForLostLease(outcome);
      // The space is deleted, which ends the tenure for good
      // (serving-loop.md, "A deleted space"): nothing to resolve, and no
      // successor could commit the wave.
      if (result.error.name === "SpaceDeleted") {
        return this.#abortForDeletedSpace(outcome);
      }

      // The sink re-verified inside its transaction and something moved
      // after our head query (or a precondition failed). Fold the news
      // in and resolve again; a rejection naming nothing withdraws half the
      // wave to isolate its cause. This converges without timers: drops and
      // requeues are monotone, a rebase re-decision runs only for a doc
      // whose head actually advanced — each pass observes strictly newer
      // store state — and an isolation withdraws at least one unit.
      const rejection = result.error;
      let progressed = false;
      const renamed: string[] = [];
      for (const key of rejection.conflictedDocs ?? []) {
        const wasRebased = rebasedHeads.has(key);
        if (!conflicted.has(key) || wasRebased) {
          conflicted.add(key);
          renamed.push(key);
          progressed = true;
        }
        if (wasRebased) {
          // The head moved past the rebase decision: the field-level
          // merge is void. Reset every contribution's rebase state for
          // this doc so the next resolve pass re-decides against the
          // new head (§3d's re-CAS).
          rebasedHeads.delete(key);
          mergedDocs.delete(key);
          for (const perContribution of rebasedDocs) {
            perContribution.delete(key);
          }
        }
      }
      for (const index of rejection.failedPreconditions ?? []) {
        const owner = batch.preconditionOwners?.[index];
        if (
          owner !== undefined && !requeued.has(owner) &&
          !droppedWhole.has(owner)
        ) {
          // A violated precondition (e.g. a create-only doc that appeared
          // mid-wave) is a semantic conflict for its contribution.
          withdrawWhole(this.#contributions[owner]);
          progressed = true;
        }
      }
      // The sink found reads stale inside its transaction: a commit landed
      // after our own check, and each owning event requeues as it would
      // have then (§3d). Gathered per contribution first, so the catch-up
      // names every doc the replay waits for, not the first one found.
      const staleByOwner = new Map<
        number,
        Array<{ read: WaveReadQuery; seq: number }>
      >();
      for (const stale of rejection.staleReads ?? []) {
        const owner = stale.contribution;
        const read = batch.handlerReads
          ?.find((entry) => entry.contribution === owner)
          ?.reads[stale.read];
        if (
          read === undefined || requeued.has(owner) || droppedWhole.has(owner)
        ) {
          continue;
        }
        let held = staleByOwner.get(owner);
        if (held === undefined) {
          held = [];
          staleByOwner.set(owner, held);
        }
        held.push({ read, seq: stale.seq });
      }
      for (const [owner, stale] of staleByOwner) {
        requeued.add(owner);
        staleReadRequeued.add(owner);
        this.#noteCatchUp(outcome, this.#contributions[owner], stale);
        progressed = true;
      }
      // A deterministic refusal naming its operation terminalizes the one
      // event that wrote it; replaying it would reach the identical refusal.
      const recoveryEpoch = TERMINAL_REJECTION_EPOCHS[rejection.name];
      const owner = recoveryEpoch === undefined ||
          !Number.isInteger(rejection.failedOperation)
        ? undefined
        : batch.operationOwners?.[rejection.failedOperation!];
      const refused = owner === undefined
        ? undefined
        : this.#servedEventOf(this.#contributions[owner]);
      // A rejection naming nothing the wave can resolve or end is isolated
      // instead: the later half of the surviving units withdraws and the rest
      // is attempted again, so innocent runs commit, and only a unit refused
      // on its own reaches the arm below.
      let isolated: WaveContribution[] | undefined;
      if (!progressed && refused === undefined) {
        const units = this.#isolationUnits(
          this.#survivors(requeued, droppedWhole),
        );
        if (units.length > 1) {
          isolate(units, rejection.message);
          progressed = true;
        } else {
          isolated = units[0];
        }
      }
      if (!progressed) {
        logger.warn("wave-commit-rejected", () => [
          "wave commit rejected without resolvable conflicts",
          rejection.message,
        ]);
        for (const contribution of this.#contributions) {
          this.#withdraw(
            contribution,
            `wave commit rejected: ${rejection.message}`,
          );
          outcome.dispositions[contribution.index] =
            contribution.context.kind === "event-handler"
              ? { kind: "requeued" }
              : { kind: "dropped" };
        }
        this.#reportRequeuedEvents(outcome, () => true);
        if (
          refused !== undefined &&
          !outcome.provenNoCommitDeliveryFailures.some((failure) =>
            failure.eventId === refused.eventId
          )
        ) {
          outcome.provenNoCommitDeliveryFailures.push({
            ...refused,
            failureClass: "protocol",
            recoveryEpoch: recoveryEpoch!,
            permanentEvidence: true,
          });
        }
        this.#noteIsolatedRejection(outcome, isolated);
        outcome.aborted = "rejected";
        return outcome;
      }
      if (renamed.length > 0) {
        const fresh = await sink.currentHeads(
          this.#space,
          renamed.map((key) => allDocs.get(key)!).filter((doc) =>
            doc !== undefined
          ),
        );
        for (const [key, head] of fresh) heads.set(key, head);
      }
      await resolveConflicts();
    }
  }

  //
  // helpers
  //

  /**
   * Helper for `seal()`, which decides `changes`, the access-list changes a
   * transaction staged under the run context `context`. Returns their memory
   * server form when it would admit each space's changes against the store
   * as it stands, and otherwise why the wave refuses them.
   */
  async #admitSpaceAccessChanges(
    context: WaveRunContext | undefined,
    changes: ReadonlyArray<{
      space: MemorySpace;
      changes: readonly SpaceAccessChange[];
    }>,
  ): Promise<{ refused: string } | { served: ListedServedAclChange[] }> {
    const authority = this.#spaceAccessAuthority;
    if (authority === undefined) {
      return { refused: "This wave admits no change to an access list." };
    }
    const admitted: ListedServedAclChange[] = [];
    for (const { space, changes: list } of changes) {
      const served = context === undefined
        ? undefined
        : this.#servedAclChangeFor(context, space, list);
      if (served === undefined) {
        return {
          refused: "Only a handler run delivering a durable stream entry " +
            "may change an access list, and only as the actor it acts for.",
        };
      }
      const verdict = await authority(served);
      if ("refused" in verdict) {
        return {
          refused: `The change to the access list of ${space} was refused: ` +
            verdict.refused,
        };
      }
      admitted.push(served);
    }
    return { served: admitted };
  }

  /**
   * Returns the memory server's form of `changes` to the access list of
   * `space`, made by the run of `context`, or `undefined` when that run may
   * not change an access list: when it is not a handler run delivering a
   * durable stream entry, carries no delegated carriage, or holds a change
   * made as an actor other than the carried one.
   */
  #servedAclChangeFor(
    context: WaveRunContext,
    space: MemorySpace,
    changes: readonly SpaceAccessChange[],
  ): ListedServedAclChange | undefined {
    const carriage = delegatedCarriageOf(context);
    const { eventId, streamEntry } = context;
    if (
      context.kind !== "event-handler" || eventId === undefined ||
      streamEntry === undefined || carriage === undefined ||
      changes.some((change) => change.actor !== carriage.acting.user)
    ) {
      return undefined;
    }
    return {
      space,
      actingPrincipal: carriage.acting.user,
      ...(carriage.acting.session !== undefined
        ? { actingSession: carriage.acting.session }
        : {}),
      capabilityRef: carriage.capabilityRef,
      sourceEvent: {
        space: this.#space,
        sidecarId: streamEntry.sidecarId,
        eventId,
      },
      change: (stored) =>
        applyAccessListChanges(space, validateStoredAcl(stored), changes),
      changes,
    };
  }

  /**
   * Helper for `commitWave()`, which commits `served`, an access-list change
   * the seal admitted, through `sink`.
   *
   * @throws Error when `sink` cannot commit an access-list change, which
   *   only a wave host that wired the seal's check and not the commit makes.
   */
  #commitSpaceAccessChange(
    sink: WaveCommitSink,
    served: ListedServedAclChange,
  ): Promise<Result<{ seq?: number }, WaveCommitRejection>> {
    if (sink.commitSpaceAccessChange === undefined) {
      throw new Error(
        "a contribution carries an access-list change, and the wave's " +
          "commit sink has no `commitSpaceAccessChange()` to commit it with",
      );
    }
    return sink.commitSpaceAccessChange(served);
  }

  #homeSealed(
    contribution: WaveContribution,
  ): SealedSpaceContribution | undefined {
    return contribution.spaces.find((s) => s.space === this.#space);
  }

  /** The operations and reads of a contribution's home seal; none for a
   * contribution that sealed nothing in the home space. */
  #homeCommit(
    contribution: WaveContribution,
  ): Pick<ClientCommit, "operations" | "reads"> {
    return this.#homeSealed(contribution)?.sealed.commit ?? NOTHING_SEALED;
  }

  /**
   * The confirmed reads of a contribution's home transaction, as the wave
   * hands them to the sink's stale-read check and carries them in the home
   * batch for the sink's re-verification (§3d). Empty for a contribution
   * that sealed nothing in the home space.
   */
  #handlerReadsOf(contribution: WaveContribution): WaveReadQuery[] {
    return this.#homeCommit(contribution).reads.confirmed.map((
      read,
    ): WaveReadQuery => ({
      id: read.id,
      ...(read.scope === undefined ? {} : { scope: read.scope }),
      scopeKey: this.#scopeKeyFor(read.scope, contribution.context),
      path: read.path,
      seq: read.seq,
      ...(read.nonRecursive === undefined
        ? {}
        : { nonRecursive: read.nonRecursive }),
    }));
  }

  /**
   * Records in `outcome` what the replay of `contribution`'s event waits
   * for: each doc instance a stale read named, at the newest seq that staled
   * a read of it — the catch-up gate's input (§3d). A contribution with no
   * event, such as an in-process cascade copy, gates nothing.
   */
  #noteCatchUp(
    outcome: WaveCommitOutcome,
    contribution: WaveContribution,
    stale: ReadonlyArray<{ read: WaveReadQuery; seq: number }>,
  ): void {
    const eventId = contribution.context.eventId;
    if (eventId === undefined) return;
    const docs = new Map<
      string,
      { id: string; scope?: CellScope; seq: number }
    >();
    for (const { read, seq } of stale) {
      const key = docInstanceKey(read.id, read.scopeKey);
      const held = docs.get(key);
      if (held === undefined || held.seq < seq) {
        docs.set(key, {
          id: read.id,
          ...(read.scope === undefined ? {} : { scope: read.scope }),
          seq,
        });
      }
    }
    const identity = contribution.context.scopeKeyIdentity;
    outcome.requeueCatchUp.push({
      eventId,
      ...(identity === undefined ? {} : { scopeKeyIdentity: identity }),
      docs: [...docs.values()],
    });
  }

  #foreignSealed(contribution: WaveContribution): SealedSpaceContribution[] {
    return contribution.spaces.filter((s) => s.space !== this.#space);
  }

  #homeDocInstances(
    contribution: WaveContribution,
  ): Map<string, { id: string; scope?: CellScope; scopeKey: string }> {
    const docs = new Map<
      string,
      { id: string; scope?: CellScope; scopeKey: string }
    >();
    for (const operation of this.#homeCommit(contribution).operations) {
      if (operation.op === "sqlite") continue;
      const scopeKey = this.#scopeKeyFor(operation.scope, contribution.context);
      docs.set(docInstanceKey(operation.id, scopeKey), {
        id: operation.id,
        scope: operation.scope,
        scopeKey,
      });
    }
    return docs;
  }

  /**
   * Where the replica's CONFIRMED view stands on each home doc a sealing
   * run writes — pending writes excluded, so what it reports is the state
   * the run's own layer sits on.
   *
   * Taken AT SEAL because that is the moment the contribution's writes
   * are fixed against a view. The wave's basis is the serverSeq it opened
   * at, which a seal can open after a commit this replica has not taken,
   * and the commit step runs later still, by which time the frame may
   * have landed and the replica no longer says what the run derived from.
   */
  #viewSeqsAtSeal(
    spaces: readonly SealedSpaceContribution[],
    context: WaveRunContext,
  ): ReadonlyMap<string, number> {
    const replica = this.#replicaFor(this.#space);
    const identity = context.scopeKeyIdentity ?? this.#scopeKeyIdentity;
    const home = spaces.find((space) => space.space === this.#space);
    const writes = (home?.sealed.commit.operations ?? []).filter((operation) =>
      operation.op !== "sqlite"
    );
    const seqs = new Map<string, number>();
    for (const operation of writes) {
      // Two operations on one instance read the same seq, so the second
      // overwrites the first with what it already held.
      seqs.set(
        docInstanceKey(
          operation.id,
          this.#scopeKeyFor(operation.scope, context),
        ),
        replica.confirmedDocumentSeq(
          operation.id as URI,
          operation.scope,
          identity,
        ),
      );
    }
    return seqs;
  }

  /** M1 (scopes.md §5, §7): a run's scoped addresses resolve against the
   * PER-RUN identity its context carries — the demand's instance identity
   * for derivations, the stamped `firedAt` pair for handlers — falling
   * back to the wave-level identity (OFF-arm cardinality 1, and runs
   * with no scoped addresses). */
  #scopeKeyFor(
    scope: CellScope | undefined,
    context?: WaveRunContext,
  ): ScopeKey {
    return resolveScopeKey(
      scope,
      context?.scopeKeyIdentity ?? this.#scopeKeyIdentity,
    );
  }

  #homeOpCount(contribution: WaveContribution): number {
    return this.#homeCommit(contribution).operations.filter((op) =>
      op.op !== "sqlite"
    ).length;
  }

  #homeOpCountFor(
    contribution: WaveContribution,
    doc: { id: string; scope?: CellScope; scopeKey: string },
  ): number {
    return this.#homeCommit(contribution).operations.filter((op) =>
      op.op !== "sqlite" && op.id === doc.id &&
      this.#scopeKeyFor(op.scope, contribution.context) === doc.scopeKey
    ).length;
  }

  /** Field-level merge check (§3d): every op this contribution holds on
   * the conflicted doc must be a patch whose value paths are disjoint
   * from the concurrent commits' written paths. A whole-doc set or delete
   * never commutes; overlapping paths are a semantic conflict. A patch in
   * `dropped` leaves the commit, and so is not judged. */
  #rebases(
    contribution: WaveContribution,
    doc: { id: string; scope?: CellScope; scopeKey: string },
    concurrentPaths: ReadonlyArray<readonly string[]>,
    dropped?: ReadonlySet<PatchOp>,
  ): boolean {
    for (const operation of this.#homeCommit(contribution).operations) {
      if (
        operation.op === "sqlite" || operation.id !== doc.id ||
        this.#scopeKeyFor(operation.scope, contribution.context) !==
          doc.scopeKey
      ) {
        continue;
      }
      if (operation.op !== "patch") return false;
      for (const patch of operation.patches) {
        if (dropped?.has(patch)) continue;
        const patchPath = parsePointer(patch.path);
        for (const concurrent of concurrentPaths) {
          if (!pathsOverlap(patchPath, concurrent)) continue;
          // Stream-sidecar refinement (Phase 3; events.md §4): the ONLY
          // concurrent writers a sidecar doc admits at `/value/entries`
          // are tail APPENDS — the authored shape guard refuses deeper
          // authored writes, whole-array rewrites, and deletes
          // (engine.ts validateEventAppends), and the loop's own derived
          // commits are self-echo-skipped. A tail append creates only
          // NEW indices, so an index-addressed consequence mark
          // (`/value/entries/<i>/...` for an entry that existed at the
          // wave basis) commutes with it — the general prefix-overlap
          // rule would requeue every event whose stream took a
          // concurrent fire, which the field-level merge exists to
          // avoid (serving-loop.md §3d).
          if (
            doc.id.startsWith(STREAM_ENTRIES_DOC_PREFIX) &&
            concurrent.length === 2 &&
            concurrent[0] === "value" &&
            concurrent[1] === "entries" &&
            patchPath.length > 2 &&
            String(Number(patchPath[2])) === String(patchPath[2])
          ) {
            continue;
          }
          return false;
        }
      }
    }
    return true;
  }

  /** eventId → the contribution whose sealed HOME ops append that
   * event's durable entry in this wave (a seq-LESS entry in a stream
   * sidecar — the LT1 same-space emission, cell.ts's serving arm), with
   * the sidecar's doc-instance key (the per-doc drop set's key). The
   * same seq-less-entry detection the batch build uses to declare
   * `eventAppends`; first writer wins (one entry, one emitter). Stage C
   * build W3, (α3). */
  #lt1EmittersByEventId(): Map<string, Lt1Emitter> {
    const emitters = new Map<string, Lt1Emitter>();
    for (const contribution of this.#contributions) {
      for (const operation of this.#homeCommit(contribution).operations) {
        if (operation.op === "sqlite" || operation.op === "delete") continue;
        if (!operation.id.startsWith(STREAM_ENTRIES_DOC_PREFIX)) continue;
        const docKey = docInstanceKey(
          operation.id,
          this.#scopeKeyFor(operation.scope, contribution.context),
        );
        for (const eventId of seqLessStreamEntryEventIds(operation)) {
          if (!emitters.has(eventId)) {
            emitters.set(eventId, {
              index: contribution.index,
              docKey,
              entry: {
                sidecarId: operation.id,
                index: emitters.size,
                seq: Infinity,
              },
            });
          }
        }
      }
    }
    return emitters;
  }

  /** A sealed write that is being withdrawn which this contribution READ, the
   * first one found, or `undefined` when it read none — in ANY space it sealed
   * into, resolving each space's pending-read layers against that space's own
   * seals (localSeqs are per-space counters). A withdrawn writer's foreign
   * write never lands (#buildForeignBatches excludes it), so a reader deriving
   * from it must fold in exactly like a home reader (§3d: no blind derived
   * writes). Bounded by what SEALS: the tx seals only spaces it wrote (or
   * gated), so a read in a space the run wrote nothing to never reaches the
   * accumulator — the third stage-D bound, documented at the sink
   * (engine-wave-sink.ts). */
  #readsWithdrawnContribution(
    contribution: WaveContribution,
    byLocalSeq: ReadonlyMap<string, number>,
    sawWithdrawnWrite: (
      ownerIndex: number,
      readDocKey: string,
      readSpace: MemorySpace,
    ) => boolean,
  ): WithdrawnRead | undefined {
    for (const spaceContribution of contribution.spaces) {
      for (const read of spaceContribution.sealed.commit.reads.pending) {
        const layers = Array.isArray(read.localSeq)
          ? read.localSeq
          : [read.localSeq];
        const readDocKey = docInstanceKey(
          read.id,
          this.#scopeKeyFor(read.scope, contribution.context),
        );
        for (const layer of layers) {
          const owner = byLocalSeq.get(`${spaceContribution.space}\0${layer}`);
          if (
            owner !== undefined &&
            sawWithdrawnWrite(owner, readDocKey, spaceContribution.space)
          ) {
            return {
              owner,
              space: spaceContribution.space,
              docKey: readDocKey,
              observed: true,
            };
          }
        }
      }
    }
    return undefined;
  }

  #survivors(
    requeued: ReadonlySet<number>,
    droppedWhole: ReadonlySet<number>,
  ): WaveContribution[] {
    return this.#contributions.filter((c) =>
      !requeued.has(c.index) && !droppedWhole.has(c.index)
    );
  }

  /**
   * Helper for `commitWave()`, which groups `contributions` into the units a
   * rejection naming no operation is isolated by, in seal order: an event's
   * contributions, those of its same-wave cascade included, make one unit,
   * and every other contribution is a unit of its own.
   */
  #isolationUnits(
    contributions: readonly WaveContribution[],
  ): WaveContribution[][] {
    const parents = new Map<string, string | undefined>();
    for (const { context } of this.#contributions) {
      if (context.eventId !== undefined) {
        parents.set(context.eventId, context.parentEventId);
      }
    }
    const rootOf = (eventId: string): string => {
      const seen = new Set<string>();
      let root = eventId;
      while (!seen.has(root)) {
        seen.add(root);
        const parent = parents.get(root);
        if (parent === undefined || !parents.has(parent)) break;
        root = parent;
      }
      return root;
    };
    return [
      ...Map.groupBy(
        contributions,
        (contribution): string | WaveContribution =>
          contribution.context.eventId === undefined
            ? contribution
            : rootOf(contribution.context.eventId),
      ).values(),
    ];
  }

  /**
   * The served event `contribution` delivers, with the place of its durable
   * entry in its stream, or `undefined` when it is no event handler run or
   * no stored entry stands behind its event.
   */
  #servedEventOf(
    contribution: WaveContribution | undefined,
  ): WaveCommitOutcome["isolatedRejections"][number] | undefined {
    const context = contribution?.context;
    const eventId = context?.eventId;
    if (context?.kind !== "event-handler" || eventId === undefined) {
      return undefined;
    }
    const streamEntry = context.streamEntry ??
      this.#contributions.find((sibling) =>
        sibling.context.eventId === eventId &&
        sibling.context.streamEntry !== undefined
      )?.context.streamEntry;
    return streamEntry === undefined ? undefined : { eventId, streamEntry };
  }

  /**
   * Records in `outcome` the served event of `unit`, a unit the sink refused
   * on its own without naming an operation, for the serving loop to hold to
   * the failed-state budget. A unit with no served event records nothing.
   */
  #noteIsolatedRejection(
    outcome: WaveCommitOutcome,
    unit: readonly WaveContribution[] | undefined,
  ): void {
    for (const contribution of unit ?? []) {
      const served = this.#servedEventOf(contribution);
      if (served !== undefined) {
        outcome.isolatedRejections.push(served);
        return;
      }
    }
  }

  /**
   * The writes of `contribution`'s home sealed commit that the wave commit
   * leaves out, keyed by the index of their operation in the commit's
   * operations: every operation on a document in `droppedDocs`, and the
   * indexes of the patches `droppedPatches` names in a patch operation on
   * any other document.
   */
  #droppedWritesOf(
    contribution: WaveContribution,
    droppedDocs: ReadonlySet<string>,
    droppedPatches: ReadonlyMap<string, ReadonlySet<PatchOp>>,
  ): DroppedSealedWrites {
    const dropped = new Map<number, "operation" | ReadonlySet<number>>();
    const { operations } = this.#homeCommit(contribution);
    for (const [index, operation] of operations.entries()) {
      if (operation.op === "sqlite") continue;
      const key = docInstanceKey(
        operation.id,
        this.#scopeKeyFor(operation.scope, contribution.context),
      );
      if (droppedDocs.has(key)) {
        dropped.set(index, "operation");
        continue;
      }
      const superseded = droppedPatches.get(key);
      if (superseded === undefined || operation.op !== "patch") continue;
      const patches = new Set(
        operation.patches.flatMap((patch, patchIndex) =>
          superseded.has(patch) ? [patchIndex] : []
        ),
      );
      if (patches.size > 0) dropped.set(index, patches);
    }
    return dropped;
  }

  #buildHomeBatch(
    requeued: ReadonlySet<number>,
    droppedWhole: ReadonlySet<number>,
    droppedDocs: ReadonlyArray<ReadonlySet<string>>,
    droppedPatches: ReadonlyArray<
      ReadonlyMap<string, ReadonlySet<PatchOp>>
    >,
    rebasedHeads: ReadonlyMap<string, number>,
  ): WaveSpaceCommit {
    const operations: Operation[] = [];
    const annotations: WaveWriteAnnotation[] = [];
    const preconditions: CommitPrecondition[] = [];
    const preconditionOwners: number[] = [];
    const operationOwners: number[] = [];
    const consequenceOf: string[] = [];
    const sqliteScopeKeys: Array<{ op: number; scopeKey: ScopeKey }> = [];
    const outboxAppends: OutboxAppendRow[] = [];
    const handlerReads: Array<{
      contribution: number;
      reads: WaveReadQuery[];
    }> = [];
    // §3b's overwrite unit: when one wave holds several runs of the same
    // (action, instance) — a later contribution re-ran the action against
    // earlier sealed writes — the LAST run's rows replace the earlier
    // run's as a set, exactly as they would across waves.
    const basisInstances = new Map<string, WaveBasisInstanceRows>();
    for (const contribution of this.#survivors(requeued, droppedWhole)) {
      const context = contribution.context;
      if (context.kind === "event-handler") {
        const reads = this.#handlerReadsOf(contribution);
        if (reads.length > 0) {
          handlerReads.push({ contribution: contribution.index, reads });
        }
      }
      // FP1's fold completeness (the stage-G review's M-A): appends and
      // consequence coverage ride EVERY survivor — one that sealed only
      // FOREIGN spaces, or sealed nothing at all (the zero-seal emitter
      // minted in seal()), still lands its cross-space appends as
      // durable rows in THIS home transaction and its eventId in the
      // commit's consequenceOf. The model is explicit: its
      // cascadesCross and consequenceOf folds run for every COMMITTED
      // contribution, writes or not — gating them on a home seal lost
      // both silently for the foreign-only and zero-seal shapes. A
      // withdrawn contribution's appends still never ride (the
      // survivors filter above): its event replays and re-emits.
      if (
        context.kind === "event-handler" && context.eventId !== undefined &&
        // One entry per EVENT (protocol.md §7: `consequenceOf` scales
        // with the wave's INPUT — the events drained — never with how
        // many transactions an event contributed; Phase 4's intent tx
        // is the second contribution an event can make).
        !consequenceOf.includes(context.eventId)
      ) {
        consequenceOf.push(context.eventId);
      }
      for (const append of contribution.outboundAppends) {
        outboxAppends.push(append);
      }
      const home = this.#homeSealed(contribution);
      if (home === undefined) continue;
      const dropped = this.#droppedWritesOf(
        contribution,
        droppedDocs[contribution.index],
        droppedPatches[contribution.index],
      );
      for (
        const [index, sealedOperation] of home.sealed.commit.operations
          .entries()
      ) {
        let operation = sealedOperation;
        const drop = dropped.get(index);
        if (drop === "operation") continue;
        if (drop !== undefined && operation.op === "patch") {
          const patches = operation.patches.filter((_, patch) =>
            !drop.has(patch)
          );
          if (patches.length === 0) continue;
          operation = { ...operation, patches };
        }
        const opIndex = operations.length;
        operations.push(operation);
        operationOwners.push(contribution.index);
        if (operation.op === "sqlite") {
          // The sqlite bound's discharge (stage G): the db file a folded
          // op targets is keyed per scope INSTANCE, resolved against the
          // RUN's identity exactly like the run's scoped cell writes (M1
          // — the wave envelope has no session to resolve it from). The
          // sink attaches the matching file(s) before its transaction.
          sqliteScopeKeys.push({
            op: opIndex,
            scopeKey: this.#scopeKeyFor(operation.db.scope, context),
          });
        }
        if (operation.op !== "sqlite") {
          const scoped = operation.scope !== undefined &&
            operation.scope !== "space";
          // Every write names the action whose run made it, a space-scoped
          // write of a run that acts as nobody included (protocol.md §1).
          annotations.push({
            op: opIndex,
            ...(scoped
              ? { scopeKey: this.#scopeKeyFor(operation.scope, context) }
              : {}),
            ...(context.acting !== undefined
              ? {
                actingUser: context.acting.user,
                ...(context.acting.session !== undefined
                  ? { actingSession: context.acting.session }
                  : {}),
              }
              : {}),
            action: context.actionId,
          });
        }
      }
      for (const precondition of home.sealed.commit.preconditions ?? []) {
        preconditions.push(precondition);
        preconditionOwners.push(contribution.index);
      }
      // Every survivor lands its basis rows — including one whose writes
      // were dropped per-doc as superseded: its reads are true, and no
      // recompute-owed mark exists (§3d, RULED 2026-08-05).
      //
      // S4 (serving-loop.md §3b; server-execution v2 stage A — basis
      // rows keyed by the FULL instance address the run served): the
      // rows land under the run's DISCOVERED scope resolved against its
      // identity — the instance address the run actually computed —
      // rather than under the demand's stamp. A user-scoped watch stamps
      // `user:<p>` on a node that discovered `space` (over-keyed rows,
      // F10), and a session-scoped watch stamps `session:<p>:<s>` on a
      // node that discovered `user` — the RAGGED case (narrowing below
      // the space→user hop is per principal, scopes.md §2 as amended
      // 2026-08-16): a departed session then leaves rows no run can ever
      // overwrite, a zombie the re-mark re-dirties at every activation.
      // The stamped key and every BROADER key on the run's own chain
      // (`space`, and `user:<p>` under a session instance) that differ
      // from the true key are cleared with an EMPTY replacement in the
      // SAME wave transaction — the "narrowing DELETES the rows it
      // stranded" rule, sound in both directions by monotonicity at the
      // top hop and within one principal (an instance narrower than
      // `space` for anyone is narrower for everyone; a principal's
      // sessions narrow together). A real row set already recorded in
      // this wave under a key is never overwritten by a clearance (map
      // insertion below is guarded), so in-wave order cannot lose rows.
      const trueKey = this.#trueBasisKey(contribution);
      basisInstances.set(`${context.actionId} ${trueKey}`, {
        action: context.actionId,
        actionScopeKey: trueKey,
        rows: this.#basisRowsFor(contribution),
      });
      for (const stranded of this.#strandedBasisKeys(contribution, trueKey)) {
        const clearanceKey = `${context.actionId} ${stranded}`;
        if (!basisInstances.has(clearanceKey)) {
          basisInstances.set(clearanceKey, {
            action: context.actionId,
            actionScopeKey: stranded,
            rows: [],
          });
        }
      }
    }
    // Same-space emitted entries (LT1): every surviving op that appends
    // a seq-LESS entry into a stream sidecar carries a NEW event — the
    // engine's admission requires its declaration to stamp the stream
    // seq (a rewrite — an already-stamped entry — needs none). An
    // entry whose event was PROCESSED IN THIS WAVE — the surviving
    // contribution of the LT1 in-process copy's OWN handler run
    // (`context.lt1 === true`; stamped by the SpaceServer from
    // `served.lt1`, cell.ts's serving arm) carries its eventId — is
    // marked `consequenced` in the batch op (a CLONE; the sealed arrays
    // are caller-shared), so the entry and its consequences commit
    // together (events.md §2's "an entry processed in its own wave
    // commits together with its consequences"; the engine admits
    // derived new appends already consequenced). A run that REQUEUED
    // is not a survivor: its entry lands unmarked and the next wave's
    // drain re-runs it (C8b); an emitter that requeued withdrew the
    // entry with its contribution (C8d).
    //
    // ONLY the copy's own run marks (stage C build W3 independent review
    // B1, 2026-08-19): an event can contribute SEVERAL transactions to
    // one wave — the handler run plus a separate event-handler-stamped
    // sibling carrying the same eventId (the served navigateTo's intent
    // tx, committed inline mid-run). When the sibling seals into the
    // appending wave and the handler's own tx does not (an async handler
    // still running when the flush deadline closed the wave — the copy is
    // then refused at its late seal, α1b), marking the entry on the
    // sibling's survival alone declared the event processed while its
    // consequences never landed: the drain saw a consequenced entry and
    // never re-delivered — a LOST delivery (zero completed runs), the
    // RULED sentence broken from the other side. A sibling-only survival
    // now leaves the entry UNMARKED; the drain re-runs the handler with a
    // streamEntry (its re-issued intent dedupes on navigateTo's
    // deterministic nonce at apply), and the effect lands exactly once.
    const survivedEventIds = new Set<string>();
    // Of those, the runs whose join was foreign to this space, whose entry
    // records the outcome withheld beside the mark (`processed-claim.ts`).
    const withheldEventIds = new Set<string>();
    for (const contribution of this.#survivors(requeued, droppedWhole)) {
      if (
        contribution.context.kind === "event-handler" &&
        contribution.context.eventId !== undefined &&
        contribution.context.lt1 === true
      ) {
        survivedEventIds.add(contribution.context.eventId);
        if (contribution.claimWithheld === true) {
          withheldEventIds.add(contribution.context.eventId);
        }
      }
    }
    const eventAppends: Array<{ id: string; eventId: string }> = [];
    // A fresh entry list whose OBJECT entries are shallow-copied: the
    // consequenced mark below lands on the copies while every deeper
    // value (payload included) stays SHARED by reference.
    const spineCloneEntryList = (entries: readonly unknown[]): unknown[] =>
      entries.map((entry) =>
        isObjectNotArray(entry)
          ? { ...(entry as Record<string, unknown>) }
          : entry
      );
    for (const [opIndex, original] of operations.entries()) {
      if (original.op === "sqlite" || original.op === "delete") continue;
      if (!original.id.startsWith(STREAM_ENTRIES_DOC_PREFIX)) continue;
      // Clone before any possible mark: the batch holds the SEALED
      // commits' own op objects (shared with replica overlays). Only
      // the SPINE is cloned — the op object, the containers down to
      // `/value/entries`, and the entry objects — NEVER
      // `structuredClone` (verdict blocker, 2026-08-12): event payloads
      // are FabricValues that can carry registry symbols, which
      // `structuredClone` refuses with `DataCloneError`, aborting wave
      // assembly for a valid event; cells it can copy get demoted.
      const entryLists: unknown[][] = [];
      let operation = original;
      if (original.op === "set") {
        const outer = original.value as
          | { value?: { entries?: unknown[] } }
          | undefined;
        const inner = outer?.value;
        if (Array.isArray(inner?.entries)) {
          const entries = spineCloneEntryList(inner.entries);
          operation = {
            ...original,
            value: { ...outer, value: { ...inner, entries } } as never,
          };
          entryLists.push(entries);
        }
      } else if (original.op === "patch") {
        const patches = original.patches.map((patch) => {
          if (
            (patch.op === "append" || patch.op === "add-unique") &&
            patch.path === "/value/entries"
          ) {
            const values = spineCloneEntryList(patch.values as unknown[]);
            entryLists.push(values);
            return { ...patch, values: values as never };
          }
          if (
            (patch.op === "add" || patch.op === "replace") &&
            patch.path === "/value/entries" && Array.isArray(patch.value)
          ) {
            const values = spineCloneEntryList(patch.value);
            entryLists.push(values);
            return { ...patch, value: values as never };
          }
          return patch;
        });
        operation = { ...original, patches };
      }
      operations[opIndex] = operation;
      for (const list of entryLists) {
        for (const [entryIndex, candidate] of list.entries()) {
          const entry = candidate as {
            eventId?: string;
            seq?: number;
            consequenced?: boolean;
          } | null;
          if (
            !isObjectOrArray(entry) ||
            typeof entry.eventId !== "string" || entry.seq !== undefined
          ) {
            continue;
          }
          if (
            !eventAppends.some((decl) =>
              decl.id === operation.id && decl.eventId === entry.eventId
            )
          ) {
            eventAppends.push({
              id: operation.id,
              eventId: entry.eventId,
            });
          }
          if (
            entry.consequenced !== true &&
            survivedEventIds.has(entry.eventId)
          ) {
            // Same-wave processing: mark the CLONE in place. `list` is
            // the spine clone's own array (spineCloneEntryList above),
            // so the sealed originals stay pristine.
            (list[entryIndex] as { consequenced?: boolean })
              .consequenced = true;
            if (withheldEventIds.has(entry.eventId)) {
              (list[entryIndex] as { withheld?: boolean }).withheld = true;
            }
          }
        }
      }
    }
    // The rebased ops stay in the batch; the sink re-verifies each
    // rebased doc still sits at the head the merge decision observed.
    return {
      space: this.#space,
      home: true,
      ...(eventAppends.length === 0 ? {} : { eventAppends }),
      basisSeq: this.#basisSeq,
      rebasedHeads: [...rebasedHeads.entries()].map(([doc, head]) => ({
        doc,
        head,
      })),
      operations,
      preconditions,
      preconditionOwners,
      operationOwners,
      annotations,
      consequenceOf,
      basisInstances: [...basisInstances.values()],
      holder: this.#lease?.holder,
      ...(this.#derivedThrough === undefined
        ? {}
        : { derivedThrough: this.#derivedThrough }),
      ...(sqliteScopeKeys.length === 0 ? {} : { sqliteScopeKeys }),
      ...(outboxAppends.length === 0 ? {} : { outboxAppends }),
      ...(handlerReads.length === 0 ? {} : { handlerReads }),
    };
  }

  /** The accept gate's authority verdict for one (space, acting user)
   * crossing (the F1 fix): probes `foreignWriteGrant` once per pair
   * per wave and caches the verdict promise. A probe that THROWS
   * refuses the crossing — fail closed, never an unhandled crash out
   * of the seal path — and the refusal is scoped to this wave (the
   * next wave's fresh accumulator re-probes). */
  #foreignGrantFor(
    space: MemorySpace,
    acting: { user: string; session?: string },
  ): Promise<boolean> {
    const key = `${space}\0${acting.user}`;
    let verdict = this.#foreignGrantVerdicts.get(key);
    if (verdict === undefined) {
      verdict = (async () => await this.#foreignWriteGrant!(space, acting))()
        .catch(
          (error) => {
            logger.warn("foreign-write-grant-probe-failed", () => [
              `the foreign-write authority probe for ${space} (acting ` +
              `${acting.user}) failed; refusing the crossing fail-closed ` +
              "for this wave (protocol.md §2b)",
              error,
            ]);
            return false;
          },
        );
      this.#foreignGrantVerdicts.set(key, verdict);
    }
    return verdict;
  }

  /** The delegated-identity carriage a contribution's foreign batch
   * carries (protocol.md §2's server-produced authored row): ONE
   * originating chain actor + ONE grant, or none. */
  #delegatedFor(context: WaveRunContext): {
    actingPrincipal: string;
    actingSession?: string;
    capabilityRef: string;
  } | undefined {
    const carriage = delegatedCarriageOf(context);
    return carriage === undefined ? undefined : {
      actingPrincipal: carriage.acting.user,
      ...(carriage.acting.session !== undefined
        ? { actingSession: carriage.acting.session }
        : {}),
      capabilityRef: carriage.capabilityRef,
    };
  }

  /** The foreign-batch grouping key — (space, acting identity, grant).
   * ONE construction, shared by the batch builder and the verdict
   * settlement, so a contribution always resolves with the seq of the
   * batch its ops actually rode. */
  #foreignBatchKeyFor(space: MemorySpace, context: WaveRunContext): string {
    const delegated = this.#delegatedFor(context);
    return `${space}\0${
      delegated === undefined ? "" : JSON.stringify(delegated)
    }`;
  }

  #buildForeignBatches(
    requeued: ReadonlySet<number>,
    droppedWhole: ReadonlySet<number>,
  ): Array<{ key: string; batch: WaveSpaceCommit; owners: number[] }> {
    // One batch per (space, acting identity, capability grant): a foreign
    // provisioning commit carries ONE originating chain actor + ONE
    // grant in its metadata (protocol.md §2's server-produced authored
    // row, §2b), so contributions acting as different principals never
    // share a commit.
    const batches = new Map<string, WaveSpaceCommit>();

    /** Per batch key, the owning contribution index of each operation, kept
     * off the batch, which crosses to the foreign space's owner. */
    const owners = new Map<string, number[]>();
    for (const contribution of this.#survivors(requeued, droppedWhole)) {
      for (const sealed of this.#foreignSealed(contribution)) {
        const context = contribution.context;
        const delegated = this.#delegatedFor(context);
        const batchKey = this.#foreignBatchKeyFor(sealed.space, context);
        let batch = batches.get(batchKey);
        if (batch === undefined) {
          batch = {
            space: sealed.space,
            home: false,
            basisSeq: this.#basisSeq,
            rebasedHeads: [],
            operations: [],
            preconditions: [],
            annotations: [],
            consequenceOf: [],
            basisInstances: [],
            holder: this.#lease?.holder,
            ...(delegated === undefined ? {} : { delegated }),
          };
          batches.set(batchKey, batch);
        }
        // No per-op annotations on a foreign batch: the annotation pair
        // is DERIVED-only carriage (protocol.md §7's closed list). The
        // delegated identity rides ONCE in the batch's commit metadata,
        // and the engine's delegated admission keys scoped writes from
        // that validated CARRIED identity (scopes.md §5: consequences
        // land in the actor's instances) — which is why batches group
        // per (space, actor, grant) above.
        for (const operation of sealed.sealed.commit.operations) {
          batch.operations.push(operation);
          let operationOwners = owners.get(batchKey);
          if (operationOwners === undefined) {
            operationOwners = [];
            owners.set(batchKey, operationOwners);
          }
          operationOwners.push(contribution.index);
        }
        for (const precondition of sealed.sealed.commit.preconditions ?? []) {
          batch.preconditions.push(precondition);
        }
      }
    }
    return [...batches.entries()].map(([key, batch]) => ({
      key,
      batch,
      owners: owners.get(key) ?? [],
    }));
  }

  /**
   * The basis-row instance key of a contribution (S4, stage A): the run's
   * DISCOVERED scope resolved against its identity — the full instance
   * address it served. `space` for a run that read nothing scoped; the
   * stamped identity's user or session instance otherwise. A discovered
   * scope the identity cannot resolve (a session-scoped read under a
   * sessionless actor — events.md §2's sessionless-actor shape) falls
   * back to the stamped key: the run could not have served an instance
   * it cannot name.
   */
  #trueBasisKey(contribution: WaveContribution): ScopeKey {
    const context = contribution.context;
    const stamped = context.actionScopeKey ?? "space";
    const identity = context.scopeKeyIdentity ?? this.#scopeKeyIdentity;
    try {
      return resolveScopeKey(contribution.discoveredScope, identity);
    } catch {
      return stamped;
    }
  }

  /** The keys S4 clears for a contribution whose true key differs from
   * what the demand stamped (see commitWave): the stamp itself, and every
   * strictly-broader key on the run's own chain. */
  #strandedBasisKeys(
    contribution: WaveContribution,
    trueKey: ScopeKey,
  ): ScopeKey[] {
    const context = contribution.context;
    const stranded = new Set<ScopeKey>();
    const stamped = context.actionScopeKey ?? "space";
    if (stamped !== trueKey) stranded.add(stamped);
    const identity = context.scopeKeyIdentity ?? this.#scopeKeyIdentity;
    const discovered = contribution.discoveredScope;
    if (scopeRank(discovered) > scopeRank("space")) stranded.add("space");
    if (scopeRank(discovered) > scopeRank("user")) {
      try {
        stranded.add(resolveScopeKey("user", identity));
      } catch {
        // an unresolvable user instance has no rows to strand
      }
    }
    stranded.delete(trueKey);
    return [...stranded];
  }

  /** Basis rows (§3b) for one surviving contribution: doc-granular
   * ids + seqs from the sealed commit's read set — confirmed reads carry
   * their store version; in-wave pending reads share the wave's own
   * commit seq (`seq: null`, filled by the sink). Keyed by the run's
   * TRUE instance key (S4, stage A — see #trueBasisKey). */
  #basisRowsFor(contribution: WaveContribution): SchedulerBasisRow[] {
    const context = contribution.context;
    const actionScopeKey = this.#trueBasisKey(contribution);
    const rows = new Map<string, SchedulerBasisRow>();
    for (const spaceContribution of contribution.spaces) {
      const reads = spaceContribution.sealed.commit.reads;
      for (const read of reads.confirmed) {
        const entityScopeKey = this.#scopeKeyFor(
          read.scope,
          contribution.context,
        );
        rows.set(`${spaceContribution.space} ${read.id} ${entityScopeKey}`, {
          action: context.actionId,
          actionScopeKey,
          entitySpace: spaceContribution.space,
          entity: read.id,
          entityScopeKey,
          seq: read.seq,
        });
      }
      for (const read of reads.pending) {
        const entityScopeKey = this.#scopeKeyFor(
          read.scope,
          contribution.context,
        );
        rows.set(`${spaceContribution.space} ${read.id} ${entityScopeKey}`, {
          action: context.actionId,
          actionScopeKey,
          entitySpace: spaceContribution.space,
          entity: read.id,
          entityScopeKey,
          seq: null,
        });
      }
    }
    return [...rows.values()];
  }

  #settleVerdicts(
    outcome: WaveCommitOutcome,
    requeued: ReadonlySet<number>,
    droppedWhole: ReadonlySet<number>,
    droppedDocs: ReadonlyArray<ReadonlySet<string>>,
    droppedPatches: ReadonlyArray<
      ReadonlyMap<string, ReadonlySet<PatchOp>>
    >,
    homeWrites: ReadonlyArray<
      ReadonlyMap<string, { id: string; scope?: CellScope; scopeKey: string }>
    >,
    homeSeq: number,
    foreignSeqs: ReadonlyMap<string, number>,
    orphanRefused: ReadonlySet<number>,
    staleReadRequeued: ReadonlySet<number>,
    rerunOwed: ReadonlySet<number>,
    isolationWithdrawn: ReadonlySet<number>,
  ): void {
    for (const idx of rerunOwed) this.#contributions[idx].rerunOwed = true;
    this.#reportRequeuedEvents(outcome, (idx) => requeued.has(idx));
    // Counted per EVENT, as the requeue is reported: an event sealing
    // several contributions counts once, and one the report leaves out (a
    // cascade child with no entry of its own) counts nowhere, and gates
    // nothing.
    const staleReadEvents = new Set<string>();
    for (const idx of staleReadRequeued) {
      const eventId = this.#contributions[idx].context.eventId;
      if (eventId !== undefined && outcome.requeuedEventIds.includes(eventId)) {
        staleReadEvents.add(eventId);
      }
    }
    outcome.staleReadRequeues = staleReadEvents.size;
    outcome.requeueCatchUp = outcome.requeueCatchUp.filter((gate) =>
      outcome.requeuedEventIds.includes(gate.eventId)
    );
    const acceptedBySpace = new Map<
      MemorySpace,
      Array<{
        contribution: SealedSpaceContribution;
        seq: number;
        dropped?: DroppedSealedWrites;
      }>
    >();
    for (const contribution of this.#contributions) {
      const idx = contribution.index;
      const context = contribution.context;
      if (requeued.has(idx)) {
        outcome.dispositions[idx] = { kind: "requeued" };
        // The withdraw rolls back every space's local overlay, foreign
        // included — a foreign provisioning commit that already landed
        // stays durable, and the requeued event's replay converges on
        // the same deterministic ids (protocol.md §2b).
        this.#withdraw(
          contribution,
          "raced consequence requeued: rolled back to unconsequenced, " +
            "retried in a later wave (serving-loop.md §3d)",
        );
        continue;
      }
      if (droppedWhole.has(idx)) {
        outcome.dispositions[idx] = { kind: "dropped" };
        const message = orphanRefused.has(idx)
          ? "orphan delivery refused: the event's durable entry rode an " +
            "emitter write this wave withdrew, so no entry exists behind " +
            "this run and nothing re-emits it (events.md §4 — one " +
            "durable entry, one completed run; stage C build W3, (α3))"
          : context.kind === "derivation" &&
              contribution.withdrawnRead !== undefined
          ? "pure derivation dropped: a read depended on a withdrawn " +
            "contribution; the current scheduled instance re-arms after " +
            "rollback (serving-loop.md §3d)"
          : isolationWithdrawn.has(idx)
          ? "deferred: withdrawn to isolate a wave commit rejected without " +
            "naming an operation, and a later wave runs this again " +
            "(serving-loop.md §3d)"
          : rerunOwed.has(idx)
          ? "deferred: the wave's commit writes another database, and a " +
            "later wave runs this again (serving-loop.md §3d)"
          : "contribution dropped from the wave commit " +
            "(serving-loop.md §3d)";
        this.#warnDropped(
          contribution,
          message,
          () =>
            this.#describeWithdrawnReads(contribution, requeued, droppedWhole),
        );
        this.#withdraw(contribution, message, "contribution-dropped");
        continue;
      }
      let dropped: DroppedSealedWrites | undefined;
      if (droppedDocs[idx].size > 0 || droppedPatches[idx].size > 0) {
        let droppedOps = 0;
        for (const key of droppedDocs[idx]) {
          const doc = homeWrites[idx].get(key);
          if (doc !== undefined) {
            droppedOps += this.#homeOpCountFor(contribution, doc);
          }
        }
        for (const [key, patches] of droppedPatches[idx]) {
          if (!droppedDocs[idx].has(key)) droppedOps += patches.size;
        }
        // No #warnDropped here: a superseded write is the EXPECTED path —
        // the superseding authored commit is the fresh state its readers
        // reconverge from — not the one-shot loss class the warn exists for.
        if (
          droppedDocs[idx].size === homeWrites[idx].size &&
          contribution.spaces.length === 1
        ) {
          outcome.dispositions[idx] = { kind: "dropped" };
          // The sealed commit's overlay rolls back whole and reconverges
          // from the superseding authored commit arriving as confirmed
          // state.
          this.#withdraw(
            contribution,
            (context.kind === "event-handler"
              ? "event consequence writes the firing session overwrote"
              : "superseded pure derivation writes") +
              " dropped from the wave commit (serving-loop.md §3d)",
            "contribution-dropped",
          );
          // A handler's superseded writes still consequence its event: the
          // wave commit carries the event in `consequenceOf`, as it does for
          // every surviving contribution.
          if (
            context.kind === "event-handler" &&
            context.eventId !== undefined &&
            !outcome.committedEventIds.includes(context.eventId)
          ) {
            outcome.committedEventIds.push(context.eventId);
          }
          continue;
        }
        outcome.dispositions[idx] = { kind: "partially-dropped", droppedOps };
        // The writes that rode the wave commit promote at its seq, and only
        // the dropped ones roll back.
        dropped = this.#droppedWritesOf(
          contribution,
          droppedDocs[idx],
          droppedPatches[idx],
        );
      } else {
        outcome.dispositions[idx] = { kind: "committed" };
      }
      contribution.emptySettlement?.resolve({ ok: {} });
      if (
        context.kind === "event-handler" && context.eventId !== undefined &&
        // One entry per EVENT: Phase 4's served navigateTo makes an
        // event contribute several transactions to one wave (the
        // handler run + the intent tx), and consumers count events,
        // not contributions.
        !outcome.committedEventIds.includes(context.eventId)
      ) {
        outcome.committedEventIds.push(context.eventId);
      }
      for (const space of contribution.spaces) {
        const home = space.space === this.#space;
        const seq = home ? homeSeq : foreignSeqs.get(
          this.#foreignBatchKeyFor(space.space, context),
        ) ?? homeSeq;
        const accepted = acceptedBySpace.get(space.space) ?? [];
        accepted.push({
          contribution: space,
          seq,
          ...(home && dropped !== undefined ? { dropped } : {}),
        });
        acceptedBySpace.set(space.space, accepted);
      }
    }
    // Foreign batches group by actor and grant, so their server order can
    // differ from contribution order. Each replica promotes accepted
    // batches in server order, preserving seal order within one batch.
    for (const accepted of acceptedBySpace.values()) {
      accepted.sort((a, b) => a.seq - b.seq);
      for (const { contribution, seq, dropped } of accepted) {
        contribution.resolveVerdict({
          committed: { seq, ...(dropped === undefined ? {} : { dropped }) },
        });
      }
    }
  }

  /**
   * Withdraws every contribution because the lease tenure ended before the
   * home commit landed (serving-loop.md §2's stop-committing MUST).
   */
  #abortForLostLease(outcome: WaveCommitOutcome): WaveCommitOutcome {
    return this.#abortWithdrawingAll(
      outcome,
      "lease-lost",
      "lease lost mid-wave; the in-flight wave aborts (serving-loop.md §2)",
    );
  }

  /**
   * Withdraws every contribution because the home commit was refused for
   * the space's deletion (serving-loop.md, "A deleted space"). The events
   * stay unconsequenced, in a store no tenure serves again.
   */
  #abortForDeletedSpace(outcome: WaveCommitOutcome): WaveCommitOutcome {
    return this.#abortWithdrawingAll(
      outcome,
      "space-deleted",
      "the space is deleted; the wave aborts and the tenure ends " +
        '(serving-loop.md, "A deleted space")',
    );
  }

  /**
   * Helper for {@link #abortForLostLease} and {@link #abortForDeletedSpace},
   * which withdraws every contribution for `reason`, requeueing each event
   * handler's and dropping every other, and marks `outcome` `aborted`.
   */
  #abortWithdrawingAll(
    outcome: WaveCommitOutcome,
    aborted: "lease-lost" | "space-deleted",
    reason: string,
  ): WaveCommitOutcome {
    for (const contribution of this.#contributions) {
      this.#withdraw(contribution, reason);
      outcome.dispositions[contribution.index] =
        contribution.context.kind === "event-handler"
          ? { kind: "requeued" }
          : { kind: "dropped" };
    }
    this.#reportRequeuedEvents(outcome, () => true);
    outcome.aborted = aborted;
    return outcome;
  }

  #abortAfterForeignFailure(outcome: WaveCommitOutcome): void {
    for (const contribution of this.#contributions) {
      const idx = contribution.index;
      const message =
        "foreign provisioning commit failed; home commit withheld — the " +
        "event stays unconsequenced and replays (protocol.md §2b)";
      if (contribution.context.kind !== "event-handler") {
        // The event-handler arm requeues (at-least-once); everything else
        // drops with nothing to re-run it — say so (see #warnDropped).
        this.#warnDropped(contribution, message);
      }
      this.#withdraw(contribution, message);
      outcome.dispositions[idx] = contribution.context.kind === "event-handler"
        ? { kind: "requeued" }
        : { kind: "dropped" };
    }
    this.#reportRequeuedEvents(outcome, () => true);
  }

  /**
   * Report requeued events for the serving loop to retry — SURVIVING
   * requeues only, matching the model's C8d rollback closure: a
   * same-wave cascade child of a requeued parent never got a durable
   * stream entry, so it has nothing to retry — the parent's re-run
   * re-mints it with a fresh id. Reporting it would make the loop retry
   * an event that does not exist.
   */
  #reportRequeuedEvents(
    outcome: WaveCommitOutcome,
    isRequeued: (index: number) => boolean,
  ): void {
    for (const contribution of this.#contributions) {
      const context = contribution.context;
      if (
        context.kind !== "event-handler" || context.eventId === undefined ||
        !isRequeued(contribution.index)
      ) {
        continue;
      }
      const parentAlsoRequeued = context.parentEventId !== undefined &&
        this.#contributions.some((c) =>
          c.context.eventId === context.parentEventId &&
          isRequeued(c.index)
        );
      if (
        !parentAlsoRequeued &&
        // One entry per EVENT: an event can requeue through several
        // contributions (the handler run + the served navigateTo's
        // intent tx — the per-event fold in resolveConflicts), and the
        // loop's re-arm keys on the event, not the contribution.
        !outcome.requeuedEventIds.includes(context.eventId)
      ) {
        outcome.requeuedEventIds.push(context.eventId);
      }
    }
  }
}
