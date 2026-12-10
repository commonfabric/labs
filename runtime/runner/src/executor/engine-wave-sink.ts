// The co-hosted reference implementation of the wave commit sink
// (server-execution v2 stage D, serving-loop.md §3d): commits wave batches
// directly against the space's engine, on the process the memory server
// runs in. This is the store half of plane (a)'s loopback path —
// the wave's ONE derived commit, its basis rows, and its per-doc
// re-verification all inside one engine transaction (`applyWaveCommit`) —
// with stage B's derived-class lease admission enforced by the engine
// itself. Stage F's SpaceServer wires this sink under the serving loop.
// The foreign arm is `commitForeignWaveBatch` below, which the owner's
// served-request handler runs too for a batch that reached it over the
// route (protocol.md §2b), so a foreign batch is
// admitted the same way whichever process commits it.
//
// Stage D's three documented bounds are all discharged:
// - DISCHARGED (stage F): foreign provisioning batches now apply WITH
//   protocol.md §2's delegated-identity admission row — the batch's
//   `delegated` carriage (originating chain actor + capabilityRef) rides
//   the commit metadata, admission validates completeness, and scoped
//   foreign writes key from the CARRIED identity. A foreign batch with
//   scoped ops and NO delegated carriage is still refused
//   (`commitForeignWaveBatch` below) — that path would silently key from
//   the sink's own principal, the empty-instance trap, cross-space edition.
// - DISCHARGED (stage F): the seal handoff carries read-only spaces'
//   read sets (ITransactionSealSink.sealSpaceReads), and the
//   accumulator's withdrawn-read closure folds them by doc identity.
// - DISCHARGED (stage G): sqlite ops in HOME wave batches attach their
//   cell-db file(s) through the `sqliteAttachmentsFor` hook (the memory
//   server's attachWaveCommitSqliteDbs — same validations and ≤1-db
//   rule as the transact path, keyed by the accumulator's per-RUN scope
//   keys), attached before and detached after the synchronous apply. A
//   sink constructed WITHOUT the hook still refuses such a batch
//   loudly. Sqlite ops in FOREIGN batches stay refused — Phase 5 KEPT
//   this refusal deliberately: no sanctioned producer folds sqlite into
//   provisioning, and the foreign attachment identity rides the
//   grant-scoped read design (protocol.md §2).
//
// Stage G also forwards the wave's durable outbound-append rows
// (serving-loop.md §5, FP1): `batch.outboxAppends` land INSIDE the same
// engine transaction as the wave commit, via applyWaveCommit.
//
// No batch this sink commits writes a space's ACL document, in any memory
// ACL mode (INV-12 on the served plane, serving-loop.md §3d): the wave's
// seal refuses the run that writes one, the engine's derived admission
// refuses one in a home batch, and `commitWave` below refuses one in a
// foreign batch, each naming the operation. A served run's access-list
// change goes through `commitSpaceAccessChange` instead, which hands it to
// the memory server to admit and commit on its own.

import { aclDocId } from "@commonfabric/memory/acl";
import type { Engine, SessionOverwrite } from "@commonfabric/memory/v2/engine";
import {
  applyCommit,
  applyWaveCommit,
  createHandlerReadCheck,
  DerivedAclDocumentWriteError,
  hasIntrusionSince,
  readState,
  RowLabelCommitError,
  selectCommitsSince,
  selectDocHead,
  selectSessionOverwritePathsSince,
  selectWritePathsSince,
  serverSeq,
  SpaceDeletedError,
  UnencodableOperationError,
  WaveCommitConflictError,
  WavePreconditionError,
  WaveStaleReadError,
} from "@commonfabric/memory/v2/engine";
import type { CellScope } from "@commonfabric/api";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import type { Operation } from "@commonfabric/memory/v2";
import type {
  AdmittedCommitNotice,
  ServedAclChange,
  ServedAclChangeVerdict,
} from "@commonfabric/memory/v2/server";
import { getLogger } from "@commonfabric/logger";
import type { MemorySpace, Result } from "../storage/interface.ts";
import {
  warmWritesOf,
  type WaveCommitRejection,
  type WaveCommitSink,
  type WaveReadQuery,
  type WaveSpaceCommit,
} from "./wave.ts";

const logger = getLogger("engine-wave-sink", {
  enabled: true,
  level: "warn",
});
export function waveCommitFailureResult(
  error: unknown,
): { error: WaveCommitRejection } {
  if (error instanceof WaveCommitConflictError) {
    return {
      error: {
        name: "WaveCommitRejected",
        message: error.message,
        conflictedDocs: error.conflictedDocs,
      },
    };
  }
  if (error instanceof WavePreconditionError) {
    return {
      error: {
        name: "WaveCommitRejected",
        message: error.message,
        failedPreconditions: error.failedPreconditions,
      },
    };
  }
  if (error instanceof WaveStaleReadError) {
    return {
      error: {
        name: "WaveCommitRejected",
        message: error.message,
        staleReads: error.staleReads,
      },
    };
  }
  if (error instanceof SpaceDeletedError) {
    return {
      error: { name: "SpaceDeleted", message: error.message },
    };
  }
  if (error instanceof DerivedAclDocumentWriteError) {
    return {
      error: {
        name: "AclDocumentWriteRefused",
        message: error.message,
        failedOperation: error.operationIndex,
      },
    };
  }
  if (
    error instanceof RowLabelCommitError && error.operationIndex !== undefined
  ) {
    return {
      error: {
        name: "RowLabelCommitError",
        message: error.message,
        failedOperation: error.operationIndex,
      },
    };
  }
  if (error instanceof UnencodableOperationError) {
    return {
      error: {
        name: "UnencodableValueError",
        message: error.message,
        failedOperation: error.operationIndex,
      },
    };
  }
  return {
    error: {
      name: "WaveCommitRejected",
      message: describeFailure(error),
    },
  };
}

/** The commit `batch` makes, numbered `localSeq` on the sink's session. */
const waveBatchCommit = (batch: WaveSpaceCommit, localSeq: number) => ({
  localSeq,
  reads: { confirmed: [...(batch.confirmedReads ?? [])], pending: [] },
  operations: [...batch.operations],
  ...(batch.preconditions.length > 0
    ? { preconditions: [...batch.preconditions] }
    : {}),
  // Same-space emitted event entries (LT1): declared so admission
  // stamps their stream seqs (events.md §2's wave carriage).
  ...(batch.eventAppends !== undefined && batch.eventAppends.length > 0
    ? { eventAppends: [...batch.eventAppends] }
    : {}),
});

/**
 * Commits `batch`, a foreign provisioning batch (protocol.md §2b), against
 * `engine`, the store of its space, as an authored-class commit under the
 * DELEGATED admission row: the batch's carried acting identity and
 * capabilityRef ride the commit metadata, admission validates completeness,
 * and scoped writes key from the CARRIED identity. Idempotent by
 * deterministic destination ids, so no wave-basis re-verification and no
 * basis rows. The commit is keyed by `envelope`, the committing session and
 * its number for it. Four batches are refused before anything is applied,
 * each deterministically: one carrying sqlite operations, one into a fresh
 * store with no genesis, one writing the space's ACL document, and one with
 * scoped writes and no delegated carriage. The process that serves the
 * space's loop calls this for its own waves' foreign batches, and for the
 * ones another process sends it as the space's owner.
 */
export function commitForeignWaveBatch(
  engine: Engine,
  batch: WaveSpaceCommit,
  envelope: { sessionId: string; principal?: string; localSeq: number },
): Result<{ seq: number }, WaveCommitRejection> {
  try {
    // Built inside the guard: a batch another process sent has the shape
    // its sender gave it, and one that does not read is a refusal, which
    // the sender replays, never a failure of the owner's handler.
    const commit = waveBatchCommit(batch, envelope.localSeq);
    if (batch.operations.some((op) => op.op === "sqlite")) {
      // No Phase-1 producer folds sqlite into a foreign provisioning
      // batch, and the attachment identity for a foreign run is
      // Phase 5's cross-space design — refused, never silently
      // applied against a mis-keyed file.
      return {
        error: {
          name: "WaveCommitRejected",
          message: "sqlite ops in a FOREIGN wave batch are refused: " +
            "no sanctioned producer folds sqlite into provisioning, " +
            "and the foreign attachment identity rides the " +
            "grant-scoped read design (protocol.md §2, §2b; the " +
            "stage-G discharge covers home batches only — Phase 5 " +
            "kept this refusal deliberately)",
        },
      };
    }
    // INV-13 mirrored on the engine-direct plane (OW31 B4, RULED
    // 2026-08-18; protocol.md §2's genesis clause): a foreign batch
    // never lands in a FRESH store ahead of its genesis ACL — the
    // space's commit #1 is the ACL, signed by the space's own keys
    // and naming the acting user OWNER. The session plane enforces
    // this in `#validateAclCommit`'s precedence clause, in the
    // `observe` and `enforce` memory ACL modes; this mirror holds in
    // every mode, `off` included. Of the two
    // other engine-direct committers, this sink is the one that
    // writes provisioning DATA batches (the third,
    // `Server.commitDelegatedAppend`, appends outbox-carried events
    // to stream sidecars and never writes an `of:<space>` ACL doc —
    // no genesis-bypass vector; review F7 on #6156), and before
    // this refusal the sink silently
    // bypassed the invariant (a served `.inSpace()` create whose
    // data commit won the race with the provider mount's genesis
    // minted an ACL-less space). A served `.inSpace()` target is
    // created, genesis included, before its handler re-runs, and the
    // accept gate refuses a write into a space no store holds, so
    // hitting this refusal means a write aimed at a space nobody
    // created got past the gate — foreign failure ⇒ home withheld ⇒
    // replay (§2b's existing failure semantics). Populated ACL-less legacy
    // spaces (serverSeq > 0) are not this refusal's subject — the
    // accept gate already fails closed on them.
    if (
      serverSeq(engine) === 0 &&
      readState(engine, { id: `of:${batch.space}` }) === null
    ) {
      return {
        error: {
          name: "WaveCommitRejected",
          message: `foreign wave batch into fresh space ` +
            `${batch.space} refused: the space requires its genesis ` +
            "ACL commit — signed by the space identity, naming the " +
            "acting user OWNER — before any data commit (INV-13 " +
            "mirrored at the sink; OW31, protocol.md §2's genesis " +
            "clause, §2b)",
        },
      };
    }
    // No foreign batch writes the target space's ACL document: the
    // delegated admission checks carriage and nothing of INV-12's shape
    // or of the carried actor's level, so it is refused here, naming the
    // operation, in every memory ACL mode. The engine refuses the same
    // write in a derived (home) batch.
    const aclId = aclDocId(batch.space);
    const aclOperation = batch.operations.findIndex((op) =>
      op.op !== "sqlite" && op.id === aclId
    );
    if (aclOperation !== -1) {
      return {
        error: {
          name: "AclDocumentWriteRefused",
          message: `foreign wave batch into ${batch.space} refused: ` +
            `operation ${aclOperation} writes ${aclId}, the space ACL ` +
            "document, which no wave batch may write (INV-12)",
          failedOperation: aclOperation,
        },
      };
    }
    //
    // A scoped write with NO delegated carriage is still REFUSED,
    // not silently mis-keyed: the plain path would key it from the
    // sink's own principal — the empty-instance trap, cross-space
    // edition (protocol.md §1, §2).
    if (batch.delegated === undefined) {
      for (const op of batch.operations) {
        if (
          op.op === "sqlite" || op.scope === undefined ||
          op.scope === "space"
        ) {
          continue;
        }
        return {
          error: {
            name: "WaveCommitRejected",
            message: "scoped write in a foreign wave batch refused " +
              `(op ${op.id}, scope "${op.scope}"): without delegated ` +
              "carriage the row would silently key from the sink's " +
              "own principal; scoped foreign admission requires the " +
              "acting-identity + capabilityRef delegated row " +
              "(protocol.md §2, §2b)",
          },
        };
      }
    }
    const applied = applyCommit(engine, {
      sessionId: envelope.sessionId,
      space: batch.space,
      principal: envelope.principal,
      commit,
      ...(batch.delegated === undefined ? {} : { delegated: batch.delegated }),
    });
    return { ok: { seq: applied.seq } };
  } catch (error) {
    return waveCommitFailureResult(error);
  }
}

/**
 * The notice `Server.noteExecutorCommit()` takes for `batch`'s commit at
 * `seq` in `engine`, or `undefined` where the store holds no such commit: an
 * authored commit carrying the warm request (serving-loop.md §1), since the
 * batch durably staged setup into the space and its target should warm.
 */
export function foreignWaveCommitNotice(
  engine: Engine,
  batch: WaveSpaceCommit,
  seq: number,
): AdmittedCommitNotice | undefined {
  const record = selectCommitsSince(engine, { fromSeq: seq - 1, limit: 1 })
    .find((entry) => entry.seq === seq);
  if (record === undefined) return undefined;
  return {
    space: batch.space,
    seq,
    class: "authored",
    sessionId: record.sessionId,
    writes: warmWritesOf(batch),
    warm: true,
  };
}

export class EngineWaveCommitSink implements WaveCommitSink {
  readonly #engineFor: (space: MemorySpace) => Engine;
  readonly #sessionId: string;
  readonly #principal: string | undefined;
  readonly #localSeq: { value: number };
  readonly #sqliteAttachmentsFor:
    | ((
      space: MemorySpace,
      operations: readonly Operation[],
      scopeKeyByOpIndex: ReadonlyMap<number, string>,
    ) => { attachments: Map<string, string>; detach: () => void })
    | undefined;
  readonly #reportCommit: ((notice: AdmittedCommitNotice) => void) | undefined;
  readonly #commitServedAclChange:
    | ((
      change: ServedAclChange,
      envelope: { sessionId: string; localSeq: number },
    ) => Promise<ServedAclChangeVerdict>)
    | undefined;

  /**
   * Replay keying — the stage-F choice, made and enforced here: the
   * engine dedupes commits by UNIQUE (session_id, local_seq), returning
   * the STORED result for a byte-identical replay and throwing "commit
   * replay mismatch" for a different one. Every sink in the process
   * shares ONE long-lived counter — `localSeqRef`, owned by the
   * ExecutorHost, starting at 0 — and uses the DR1 HOLDER identity
   * as the `sessionId`, which is simultaneously what the
   * derived-envelope admission requires (protocol.md §2, RULED
   * 2026-08-05: the producing session must BE the holder's own service
   * session). The counter is process-global rather than per-space
   * because the session is: a home sink's FOREIGN provisioning batches
   * (protocol.md §2b) land in other spaces' engines under this same
   * session, so per-space counters re-mint pairs another writer already
   * consumed there and the engine kills the later wave as a replay
   * mismatch (the ExecutorHost's `#sinkLocalSeq` doc carries the
   * incident shape). Freshness is structural, not queried: the holder's
   * process-instance component makes a new process a NEW engine
   * session, so 0 never collides; a park/re-activate within one
   * process reuses the counter. (A holder scheme WITHOUT a process
   * component would need a stored-max floor instead; no such scheme
   * exists.) Tests that construct throwaway
   * sinks may omit `localSeqRef` and get a private counter from 0 —
   * sound for a fresh session id per test engine.
   */
  constructor(options: {
    /** The co-hosted engine per space (memory server's own engines). */
    engineFor: (space: MemorySpace) => Engine;

    /** The service session framing the wave's commits are recorded
     * under (replay detection keys on it — see the constructor doc).
     * The SpaceServer passes the DR1 holder identity. */
    sessionId: string;

    /** The identity that session acts as, where the caller names one. */
    principal?: string;

    /** The shared, process-lifetime localSeq counter (see the
     * constructor doc). Mutated in place. */
    localSeqRef?: { value: number };

    /** The sqlite attachment hook (stage G — the memory server's
     * `attachWaveCommitSqliteDbs`): attach the cell-db file(s) a home
     * batch's folded `sqlite` ops target, keyed by the accumulator's
     * per-run scope keys. The sink calls it synchronously around the
     * apply — attach, apply, detach, no await between — preserving the
     * ≤1-attached invariant. Without it, a batch carrying sqlite ops is
     * refused loudly (the pre-stage-G bound's behavior, now stated). */
    sqliteAttachmentsFor?: (
      space: MemorySpace,
      operations: readonly Operation[],
      scopeKeyByOpIndex: ReadonlyMap<number, string>,
    ) => { attachments: Map<string, string>; detach: () => void };

    /**
     * Called with each committed batch's admitted-commit notice, the one
     * `Server.noteExecutorCommit()` takes, as soon as the commit is in the
     * store and before `commitWave` returns. A sink given this reports its
     * commits itself ({@link EngineWaveCommitSink.reportsCommits}), which
     * is what keeps the server's fan-out of the derived rows ahead of
     * whatever the loop does next when the loop runs on another thread.
     */
    reportCommit?: (notice: AdmittedCommitNotice) => void;

    /**
     * The access-list hook (the memory server's `commitServedAclChange()`):
     * admit and commit a served run's access-list change under `envelope`,
     * this sink's session and the next number of its counter. Without it,
     * {@link commitSpaceAccessChange} refuses every change.
     */
    commitServedAclChange?: (
      change: ServedAclChange,
      envelope: { sessionId: string; localSeq: number },
    ) => Promise<ServedAclChangeVerdict>;
  }) {
    this.#engineFor = options.engineFor;
    this.#sessionId = options.sessionId;
    this.#principal = options.principal;
    this.#localSeq = options.localSeqRef ?? { value: 0 };
    this.#sqliteAttachmentsFor = options.sqliteAttachmentsFor;
    this.#reportCommit = options.reportCommit;
    this.#commitServedAclChange = options.commitServedAclChange;
  }

  /** @inheritDoc */
  get reportsCommits(): boolean {
    return this.#reportCommit !== undefined;
  }

  currentHeads(
    space: MemorySpace,
    docs: ReadonlyArray<{ id: string; scope?: CellScope; scopeKey: string }>,
  ): Promise<ReadonlyMap<string, number>> {
    const engine = this.#engineFor(space);
    const heads = new Map<string, number>();
    for (const doc of docs) {
      heads.set(
        `${doc.id} ${doc.scopeKey}`,
        selectDocHead(engine, { id: doc.id, scopeKey: doc.scopeKey }),
      );
    }
    return Promise.resolve(heads);
  }

  concurrentWritePaths(
    space: MemorySpace,
    doc: { id: string; scope?: CellScope; scopeKey: string },
    sinceSeq: number,
  ): Promise<ReadonlyArray<readonly string[]>> {
    return Promise.resolve(selectWritePathsSince(this.#engineFor(space), {
      id: doc.id,
      scopeKey: doc.scopeKey,
      sinceSeq,
    }));
  }

  intrusionSince(
    space: MemorySpace,
    doc: { id: string; scope?: CellScope; scopeKey: string },
    sinceSeq: number,
    holder: string | undefined,
  ): Promise<boolean> {
    return Promise.resolve(hasIntrusionSince(this.#engineFor(space), {
      id: doc.id,
      scopeKey: doc.scopeKey,
      sinceSeq,
      ...(holder === undefined ? {} : { holder }),
    }));
  }

  /** @inheritDoc */
  staleReads(
    space: MemorySpace,
    reads: ReadonlyArray<WaveReadQuery>,
    holder: string | undefined,
  ): Promise<ReadonlyArray<{ read: WaveReadQuery; seq: number }>> {
    const engine = this.#engineFor(space);
    const stale: Array<{ read: WaveReadQuery; seq: number }> = [];
    const checkRead = createHandlerReadCheck(engine, holder);
    for (const read of reads) {
      const seq = checkRead(read);
      if (seq !== null) stale.push({ read, seq });
    }
    return Promise.resolve(stale);
  }

  /** @inheritDoc */
  sessionOverwritePathsSince(
    space: MemorySpace,
    doc: { id: string; scope?: CellScope; scopeKey: string },
    sinceSeq: number,
    session: { principal: string; sessionId: string },
  ): Promise<ReadonlyArray<SessionOverwrite>> {
    return Promise.resolve(
      selectSessionOverwritePathsSince(this.#engineFor(space), {
        id: doc.id,
        scopeKey: doc.scopeKey,
        sinceSeq,
        principal: session.principal,
        sessionId: session.sessionId,
      }),
    );
  }

  /** @inheritDoc */
  async commitSpaceAccessChange(
    change: ServedAclChange,
  ): Promise<Result<{ seq?: number }, WaveCommitRejection>> {
    if (this.#commitServedAclChange === undefined) {
      return {
        error: {
          name: "AclDocumentWriteRefused",
          message: `access-list change to ${change.space} refused: this ` +
            "sink has no access-list hook (the memory server's " +
            "`commitServedAclChange()`)",
        },
      };
    }
    try {
      const verdict = await this.#commitServedAclChange(change, {
        sessionId: this.#sessionId,
        localSeq: ++this.#localSeq.value,
      });
      if ("refused" in verdict) {
        return {
          error: {
            name: verdict.deleted === true
              ? "SpaceDeleted"
              : "AclDocumentWriteRefused",
            message: `access-list change to ${change.space} refused: ` +
              verdict.refused,
          },
        };
      }
      return { ok: verdict.seq === undefined ? {} : { seq: verdict.seq } };
    } catch (error) {
      return waveCommitFailureResult(error);
    }
  }

  commitWave(
    batch: WaveSpaceCommit,
  ): Promise<Result<{ seq: number }, WaveCommitRejection>> {
    const engine = this.#engineFor(batch.space);
    const localSeq = ++this.#localSeq.value;
    if (!batch.home) {
      const result = commitForeignWaveBatch(engine, batch, {
        sessionId: this.#sessionId,
        principal: this.#principal,
        localSeq,
      });
      if (result.ok !== undefined) this.#report(engine, batch, result.ok.seq);
      return Promise.resolve(result);
    }
    const commit = waveBatchCommit(batch, localSeq);
    const hasSqliteOps = batch.operations.some((op) => op.op === "sqlite");
    try {
      // The sqlite bound's discharge (stage G): attach the cell-db
      // file(s) the batch's folded sqlite ops target BEFORE the engine
      // transaction (ATTACH cannot run inside one), detach in finally
      // — synchronously around the apply, no await between, so the
      // ≤1-attached invariant on the shared per-space connection holds.
      let sqliteAttachments: ReadonlyMap<string, string> | undefined;
      let detachSqlite: (() => void) | undefined;
      if (hasSqliteOps) {
        if (this.#sqliteAttachmentsFor === undefined) {
          return Promise.resolve({
            error: {
              name: "WaveCommitRejected",
              message: "wave batch carries sqlite ops but this sink has " +
                "no attachment hook: construct the sink with " +
                "sqliteAttachmentsFor (the memory server's " +
                "attachWaveCommitSqliteDbs) — the engine cannot execute " +
                "a folded sqlite op without its cell-db attached",
            },
          });
        }
        const scopeKeyByOpIndex = new Map<number, string>(
          (batch.sqliteScopeKeys ?? []).map((
            entry,
          ) => [entry.op, entry.scopeKey]),
        );
        const attached = this.#sqliteAttachmentsFor(
          batch.space,
          batch.operations,
          scopeKeyByOpIndex,
        );
        sqliteAttachments = attached.attachments;
        detachSqlite = attached.detach;
      }
      let applied;
      try {
        applied = applyWaveCommit(engine, {
          dependencyScopeIdentity: batch.dependencyScopeIdentity,
          sessionId: this.#sessionId,
          space: batch.space,
          principal: this.#principal,
          commit,
          ...(sqliteAttachments === undefined ? {} : { sqliteAttachments }),
          commitClass: "derived",
          holder: batch.holder,
          annotations: batch.annotations,
          consequenceOf: batch.consequenceOf,
          ...(batch.derivedThrough === undefined
            ? {}
            : { derivedThrough: batch.derivedThrough }),
          waveBasis: {
            basisSeq: batch.basisSeq,
            rebasedHeads: batch.rebasedHeads,
            ...(batch.handlerReads === undefined ? {} : {
              handlerReads: batch.handlerReads.map((entry) => ({
                contribution: entry.contribution,
                reads: entry.reads.map((read) => ({
                  id: read.id,
                  scopeKey: read.scopeKey,
                  path: read.path,
                  seq: read.seq,
                  ...(read.nonRecursive === undefined
                    ? {}
                    : { nonRecursive: read.nonRecursive }),
                })),
              })),
            }),
          },
          basisInstances: batch.basisInstances.map((instance) => ({
            action: instance.action,
            actionScopeKey: instance.actionScopeKey,
            rows: instance.rows.map((row) => ({
              entitySpace: row.entitySpace,
              entity: row.entity,
              entityScopeKey: row.entityScopeKey,
              seq: row.seq,
            })),
          })),
          ...(batch.outboxAppends === undefined
            ? {}
            : { outboxAppends: batch.outboxAppends }),
        });
      } finally {
        // Detach BEFORE any later await: applyWaveCommit is synchronous
        // and is the only step that needs the attachments (the same B1
        // discipline as the transact path).
        detachSqlite?.();
      }
      this.#report(engine, batch, applied.seq);
      return Promise.resolve({ ok: { seq: applied.seq } });
    } catch (error) {
      return Promise.resolve(waveCommitFailureResult(error));
    }
  }

  /**
   * Helper for `commitWave()`, which hands `reportCommit` the notice for
   * `batch`'s commit at `seq`, as the space server builds it for a commit it
   * reports itself: a home batch is a derived commit under the holder, a
   * foreign one an authored commit carrying the warm request.
   */
  #report(engine: Engine, batch: WaveSpaceCommit, seq: number): void {
    if (this.#reportCommit === undefined) return;
    try {
      if (!batch.home) {
        const notice = foreignWaveCommitNotice(engine, batch, seq);
        if (notice !== undefined) this.#reportCommit(notice);
        return;
      }
      const record = selectCommitsSince(engine, { fromSeq: seq - 1, limit: 1 })
        .find((entry) => entry.seq === seq);
      if (record === undefined) return;
      this.#reportCommit({
        space: batch.space,
        seq,
        class: "derived",
        // The lease holder the batch names, which is this sink's own
        // session: the loop commits under the holder's session.
        holder: batch.holder ?? this.#sessionId,
        sessionId: record.sessionId,
        writes: record.writes as AdmittedCommitNotice["writes"],
      });
    } catch (error) {
      // The commit is in the store whatever the report did, so a failure to
      // announce it is logged rather than returned as a failed commit, which
      // would send the wave back to commit the same writes again.
      logger.error("wave-commit-report-failed", () => [
        `reporting the wave commit at seq ${seq} in ${batch.space} failed`,
        error,
      ]);
    }
  }
}
