/**
 * Rebaseable client optimism (`RebaseableOptimisticClient`) and causal server
 * predecessor coordination (`ServerPredecessorCoordinator`) (§5.3).
 */

import type { SeqNo } from "../types.ts";

/** Single optimistic operation inside an unacknowledged client intent. */
export type OptimisticDeltaOp<Row> =
  | {
    readonly kind: "insert";
    readonly key: string;
    readonly row: Row;
  }
  | {
    readonly kind: "upsert";
    readonly key: string;
    readonly row: Row;
  }
  | {
    readonly kind: "delete";
    readonly key: string;
  }
  | {
    readonly kind: "update";
    readonly key: string;
    readonly patch: (current: Row) => Row;
  };

/** Optimistic client intent queued in `pending_ring` with causal tags. */
export interface OptimisticIntent<Row> {
  /** Unique client intent identifier. */
  readonly intentId: string;

  /** Authoritative `confirmedSeq` at the moment this intent was created. */
  readonly confirmedBaseSeq: SeqNo;

  /** Causal predecessors already in `pending_ring` when submitted. */
  readonly predecessorIntentIds: readonly string[];

  /** Ordered local delta operations to rebase over `ConfirmedViewState`. */
  readonly ops: readonly OptimisticDeltaOp<Row>[];
}

/** Authoritative Z-set delta delivered by the server at `seq`. */
export interface ServerConfirmedDelta<Row> {
  /** Primary key of the modified row. */
  readonly key: string;

  /** Multiplicative Z-set weight (`+1` insert/upsert, `-1` retract). */
  readonly weight: 1 | -1;

  /** Authoritative row value when `weight === 1`. */
  readonly row?: Row;
}

/** Authoritative server delta frame applied to `ConfirmedViewState`. */
export interface ServerDeltaFrame<Row> {
  /** Monotonic server commit sequence number. */
  readonly seq: SeqNo;

  /** Signed Z-set deltas committed at `seq` (may be empty on no-op/ack seq). */
  readonly deltas: readonly ServerConfirmedDelta<Row>[];

  /** Intent IDs settled/acknowledged at `seq` (dropped from `pending_ring`). */
  readonly ackIntentIds?: readonly string[];

  /** Intent IDs explicitly rejected at `seq` (dropped without `-Δ(I)`). */
  readonly rejectedIntentIds?: readonly string[];
}

/** Visible row entry paired with its Z-set multiplicity (`>= 0`). */
export interface VisibleRowEntry<Row> {
  /** Row primary key. */
  readonly key: string;

  /** Effective row payload. */
  readonly row: Row;

  /** Current multiplicity (`>= 1` for visible entries). */
  readonly multiplicity: number;
}

interface ConfirmedSlot<Row> {
  row: Row;
  multiplicity: number;
}

/**
 * Rebaseable client view maintaining `ConfirmedViewState` strictly from
 * authoritative server `seq` deltas while computing `visibleRows()` as
 * `ConfirmedViewState ⊕ Rebase(pending_ring)` synchronously (`< 1 ms`).
 *
 * Dropping rejected intents from `pending_ring` never subtracts `-Δ(I)` from
 * `ConfirmedViewState`, preventing negative multiplicities under concurrent
 * foreign retractions.
 */
export class RebaseableOptimisticClient<Row> {
  readonly #confirmed = new Map<string, ConfirmedSlot<Row>>();
  readonly #pendingRing: OptimisticIntent<Row>[] = [];
  #confirmedSeq: SeqNo;

  /** Constructs a client initialized at `initialSeq` and optional rows. */
  constructor(
    initialSeq: SeqNo = 0,
    initialRows: readonly { readonly key: string; readonly row: Row }[] = [],
  ) {
    this.#confirmedSeq = initialSeq;
    for (const entry of initialRows) {
      this.#confirmed.set(entry.key, { row: entry.row, multiplicity: 1 });
    }
  }

  //
  // Instance members
  //

  /** Current authoritative server sequence reflected in `ConfirmedViewState`. */
  get confirmedSeq(): SeqNo {
    return this.#confirmedSeq;
  }

  /** Number of unacknowledged intents currently in `pending_ring`. */
  get pendingCount(): number {
    return this.#pendingRing.length;
  }

  /** Immutable snapshot of queued intents in `pending_ring`. */
  get pendingIntents(): readonly OptimisticIntent<Row>[] {
    return this.#pendingRing.slice();
  }

  /** Returns the authoritative `ConfirmedViewState` multiplicity for `key`. */
  confirmedMultiplicity(key: string): number {
    return this.#confirmed.get(key)?.multiplicity ?? 0;
  }

  /** Returns all authoritative rows currently in `ConfirmedViewState`. */
  confirmedRows(): readonly Row[] {
    const out: Row[] = [];
    for (const slot of this.#confirmed.values()) {
      if (slot.multiplicity > 0) {
        out.push(slot.row);
      }
    }
    return out;
  }

  /**
   * Submits an optimistic intent into `pending_ring`, tagging it with
   * `confirmedBaseSeq` and any currently pending `predecessorIntentIds`.
   */
  submitIntent(input: {
    readonly intentId: string;
    readonly ops: readonly OptimisticDeltaOp<Row>[];
  }): OptimisticIntent<Row> {
    if (this.#pendingRing.some((i) => i.intentId === input.intentId)) {
      throw new Error(`Duplicate pending intentId ${input.intentId}`);
    }
    const predecessorIntentIds = this.#pendingRing.map((i) => i.intentId);
    const tagged: OptimisticIntent<Row> = {
      intentId: input.intentId,
      confirmedBaseSeq: this.#confirmedSeq,
      predecessorIntentIds,
      ops: input.ops,
    };
    this.#pendingRing.push(tagged);
    return tagged;
  }

  /**
   * Applies an authoritative server `seq` frame to `ConfirmedViewState` and
   * drops acknowledged or rejected `intentId`s from `pending_ring` (including
   * empty-delta `seq` advances).
   */
  applyServerDelta(frame: ServerDeltaFrame<Row>): void {
    if (frame.seq > this.#confirmedSeq) {
      this.#confirmedSeq = frame.seq;
    }

    for (const d of frame.deltas) {
      if (d.weight === 1) {
        if (d.row === undefined) {
          throw new Error(`Server insert delta for ${d.key} missing row`);
        }
        const existing = this.#confirmed.get(d.key);
        if (existing === undefined) {
          this.#confirmed.set(d.key, { row: d.row, multiplicity: 1 });
        } else {
          existing.row = d.row;
          existing.multiplicity += 1;
        }
      } else {
        const existing = this.#confirmed.get(d.key);
        if (existing !== undefined) {
          existing.multiplicity = Math.max(0, existing.multiplicity - 1);
          if (existing.multiplicity === 0) {
            this.#confirmed.delete(d.key);
          }
        }
      }
    }

    const dropSet = new Set<string>();
    for (const id of frame.ackIntentIds ?? []) {
      dropSet.add(id);
    }
    for (const id of frame.rejectedIntentIds ?? []) {
      dropSet.add(id);
    }
    if (dropSet.size > 0) {
      for (let i = this.#pendingRing.length - 1; i >= 0; i--) {
        if (dropSet.has(this.#pendingRing[i].intentId)) {
          this.#pendingRing.splice(i, 1);
        }
      }
    }
  }

  /**
   * Drops a rejected intent from `pending_ring` without subtracting `-Δ(I)`
   * from `ConfirmedViewState`.
   */
  rejectIntent(intentId: string): boolean {
    const idx = this.#pendingRing.findIndex((i) => i.intentId === intentId);
    if (idx === -1) {
      return false;
    }
    this.#pendingRing.splice(idx, 1);
    return true;
  }

  /**
   * Synchronously computes `ConfirmedViewState ⊕ Rebase(pending_ring)`,
   * clamping multiplicities at `>= 0`.
   */
  visibleEntries(): readonly VisibleRowEntry<Row>[] {
    const working = new Map<string, ConfirmedSlot<Row>>();
    for (const [k, slot] of this.#confirmed) {
      if (slot.multiplicity > 0) {
        working.set(k, { row: slot.row, multiplicity: slot.multiplicity });
      }
    }

    for (const intent of this.#pendingRing) {
      for (const op of intent.ops) {
        if (op.kind === "insert") {
          const cur = working.get(op.key);
          if (cur === undefined) {
            working.set(op.key, { row: op.row, multiplicity: 1 });
          } else {
            cur.row = op.row;
            cur.multiplicity += 1;
          }
        } else if (op.kind === "upsert") {
          const cur = working.get(op.key);
          if (cur === undefined) {
            working.set(op.key, { row: op.row, multiplicity: 1 });
          } else {
            cur.row = op.row;
          }
        } else if (op.kind === "delete") {
          const cur = working.get(op.key);
          if (cur !== undefined) {
            cur.multiplicity = Math.max(0, cur.multiplicity - 1);
            if (cur.multiplicity === 0) {
              working.delete(op.key);
            }
          }
        } else {
          const cur = working.get(op.key);
          if (cur !== undefined && cur.multiplicity > 0) {
            cur.row = op.patch(cur.row);
          }
        }
      }
    }

    const out: VisibleRowEntry<Row>[] = [];
    for (const [key, slot] of working) {
      if (slot.multiplicity > 0) {
        out.push({ key, row: slot.row, multiplicity: slot.multiplicity });
      }
    }
    return out;
  }

  /** Synchronously returns visible row payloads after rebasing `pending_ring`. */
  visibleRows(): readonly Row[] {
    return this.visibleEntries().map((entry) => entry.row);
  }
}

/** Execution result returned by a coordinated command callback. */
export type CoordinatedExecutionResult =
  | {
    readonly status: "committed";
    readonly alteredExpectedLabels?: boolean;
    readonly result?: unknown;
  }
  | {
    readonly status: "refused";
    readonly reason: string;
    readonly alteredExpectedLabels?: boolean;
  };

/** Incoming client command scheduled by {@link ServerPredecessorCoordinator}. */
export interface CoordinatedClientCommand {
  /** Client-assigned command intent identifier. */
  readonly intentId: string;

  /** Causal predecessors that must commit before `execute()` may run. */
  readonly predecessorIntentIds: readonly string[];

  /** Authoritative handler callback executed once predecessors settle. */
  readonly execute: () => CoordinatedExecutionResult;
}

/** Recorded final or buffered status for an intent in the coordinator. */
export interface CoordinatedCommandStatus {
  /** Command intent identifier. */
  readonly intentId: string;

  /** Current lifecycle status. */
  readonly status:
    | "buffered"
    | "committed"
    | "refused"
    | "canceled-predecessor-failed";

  /** Optional result payload when `status === "committed"`. */
  readonly result?: unknown;

  /** Failure or cancellation reason when refused or canceled. */
  readonly reason?: string;

  /** Whether execution altered expected observed labels or values. */
  readonly alteredExpectedLabels?: boolean;
}

/**
 * Server-side predecessor coordinator enforcing causal ordering over incoming
 * optimistic client commands: executes immediately when predecessors committed,
 * buffers out-of-order arrivals until in-flight predecessors commit, and
 * automatically cancels dependents (`canceled-predecessor-failed`) if a
 * predecessor refuses or alters expected observed labels.
 */
export class ServerPredecessorCoordinator {
  readonly #settled = new Map<string, CoordinatedCommandStatus>();
  readonly #buffered: CoordinatedClientCommand[] = [];

  //
  // Instance members
  //

  /** Number of out-of-order commands currently waiting for predecessors. */
  get bufferedCount(): number {
    return this.#buffered.length;
  }

  /** Returns the current settled or buffered status for `intentId`, if known. */
  statusOf(intentId: string): CoordinatedCommandStatus | undefined {
    const settled = this.#settled.get(intentId);
    if (settled !== undefined) {
      return settled;
    }
    if (this.#buffered.some((cmd) => cmd.intentId === intentId)) {
      return { intentId, status: "buffered" };
    }
    return undefined;
  }

  /**
   * Submits `command` for causal execution, buffering out-of-order arrivals or
   * canceling immediately if any predecessor failed or altered labels.
   */
  submitCommand(command: CoordinatedClientCommand): CoordinatedCommandStatus {
    const readiness = this.#evaluatePredecessors(command.predecessorIntentIds);
    if (readiness.kind === "failed") {
      const canceled: CoordinatedCommandStatus = {
        intentId: command.intentId,
        status: "canceled-predecessor-failed",
        reason: readiness.reason,
      };
      this.#settled.set(command.intentId, canceled);
      this.#drainBuffered();
      return canceled;
    }
    if (readiness.kind === "waiting") {
      this.#buffered.push(command);
      return { intentId: command.intentId, status: "buffered" };
    }
    const outcome = this.#runCommand(command);
    this.#drainBuffered();
    return outcome;
  }

  /** Helper evaluating whether predecessors are committed, waiting, or failed. */
  #evaluatePredecessors(
    predecessorIntentIds: readonly string[],
  ):
    | { readonly kind: "ready" }
    | { readonly kind: "waiting" }
    | { readonly kind: "failed"; readonly reason: string } {
    let waiting = false;
    for (const predId of predecessorIntentIds) {
      const pred = this.#settled.get(predId);
      if (pred === undefined) {
        waiting = true;
        continue;
      }
      if (pred.status !== "committed" || pred.alteredExpectedLabels === true) {
        return {
          kind: "failed",
          reason: pred.alteredExpectedLabels === true
            ? `predecessor ${predId} altered expected observed labels`
            : `predecessor ${predId} settled with ${pred.status}`,
        };
      }
    }
    return waiting ? { kind: "waiting" } : { kind: "ready" };
  }

  /** Helper executing one ready command and recording its settled status. */
  #runCommand(command: CoordinatedClientCommand): CoordinatedCommandStatus {
    const execRes = command.execute();
    const recorded: CoordinatedCommandStatus = execRes.status === "committed"
      ? {
        intentId: command.intentId,
        status: "committed",
        ...(execRes.result !== undefined ? { result: execRes.result } : {}),
        ...(execRes.alteredExpectedLabels !== undefined
          ? { alteredExpectedLabels: execRes.alteredExpectedLabels }
          : {}),
      }
      : {
        intentId: command.intentId,
        status: "refused",
        reason: execRes.reason,
        ...(execRes.alteredExpectedLabels !== undefined
          ? { alteredExpectedLabels: execRes.alteredExpectedLabels }
          : {}),
      };
    this.#settled.set(command.intentId, recorded);
    return recorded;
  }

  /**
   * Helper iteratively draining all buffered commands whose predecessors have
   * settled in causal order until a fixed point is reached.
   */
  #drainBuffered(): void {
    let progressed = true;
    while (progressed && this.#buffered.length > 0) {
      progressed = false;
      for (let i = 0; i < this.#buffered.length; i++) {
        const cmd = this.#buffered[i];
        const readiness = this.#evaluatePredecessors(cmd.predecessorIntentIds);
        if (readiness.kind === "waiting") {
          continue;
        }
        this.#buffered.splice(i, 1);
        if (readiness.kind === "failed") {
          this.#settled.set(cmd.intentId, {
            intentId: cmd.intentId,
            status: "canceled-predecessor-failed",
            reason: readiness.reason,
          });
        } else {
          this.#runCommand(cmd);
        }
        progressed = true;
        break;
      }
    }
  }
}
