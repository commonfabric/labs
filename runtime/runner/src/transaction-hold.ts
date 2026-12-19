/**
 * What cells and frames keep of the transaction they were made in, once that
 * transaction has committed.
 *
 * A cell made in a transaction reads and writes through it, and a frame
 * carries the transaction of the run it belongs to. Both outlive the
 * transaction: a runner keeps the result cell of every piece it runs, and a
 * cell keeps the frame it was made under. A transaction that has committed
 * admits no reads or writes, so every later read of such a cell already opens
 * a fresh transaction of its own, as a read of a cell made outside any
 * transaction does. What a cell still asks of the committed transaction is
 * small: the scope identity it loads documents as, whether its reads are
 * restricted to local state, and, for a send, how the run it belonged to was
 * stamped. Keeping the transaction for that keeps everything the runtime holds
 * under it for as long as any one of its cells lives. So once a transaction
 * commits, its cells and frames release it here and keep only those answers.
 */

import type { ScopeKeyIdentity } from "@commonfabric/memory/v2";

import type { Frame } from "./builder/types.ts";
import { waveRunContextOf, waveSettlementOf } from "./executor/wave.ts";
import type { ServerRunInfo } from "./runtime.ts";
import { speculationRunContextOf } from "./speculation/overlay-destination.ts";
import { usesLocalReads } from "./storage/local-read-policy.ts";
import type { IExtendedStorageTransaction } from "./storage/interface.ts";

/** What a send reads of the speculation stamp of a cell's run. */
export type SpeculationRunStamp = Pick<ServerRunInfo, "kind" | "eventId">;

// The hold's changes of state, which only this module makes. A cell's caller
// can reach its hold, so no member of the hold makes them; the class's static
// block assigns these functions instead.
let addFrameTo: (hold: TransactionHold, frame: Frame) => void;
let keep: (hold: TransactionHold) => void;
let release: (hold: TransactionHold) => void;
let retain: (hold: TransactionHold) => () => void;

/**
 * A transaction as the cells made in it hold it, which every cell bound to
 * that transaction shares. Until the transaction commits, {@link tx} is the
 * transaction. Once it has committed, {@link tx} is `undefined`, and the hold
 * keeps only what a cell asks of the transaction after its commit.
 */
export class TransactionHold {
  #tx: IExtendedStorageTransaction | undefined;
  #scopeKeyIdentity: ScopeKeyIdentity | undefined;
  #localReads = false;
  #speculationRun: SpeculationRunStamp | undefined;
  #servedRun = false;

  /**
   * The frames carrying the transaction, which release it with the hold, or
   * `undefined` once the hold takes no more.
   */
  #frames: Frame[] | undefined = [];

  /** How many callers of {@link retainTransaction} still need the transaction. */
  #retainers = 0;

  /** Whether the transaction committed while a caller still retained it. */
  #releaseAfterRetainers = false;

  /** Constructs a hold on `tx`, which is open. */
  constructor(tx: IExtendedStorageTransaction) {
    this.#tx = tx;
  }

  static {
    addFrameTo = (hold, frame) => {
      hold.#frames?.push(frame);
    };
    keep = (hold) => {
      hold.#frames = undefined;
    };
    release = (hold) => {
      if (hold.#retainers > 0) {
        hold.#releaseAfterRetainers = true;
        return;
      }
      const tx = hold.#tx;
      if (tx === undefined) return;
      hold.#scopeKeyIdentity = tx.tx.scopeKeyIdentity;
      hold.#localReads = usesLocalReads(tx);
      hold.#speculationRun = speculationRunStampOf(tx);
      hold.#servedRun = waveRunContextOf(tx) !== undefined;
      hold.#tx = undefined;
      for (const frame of hold.#frames ?? []) {
        if (frame.tx === tx) frame.tx = undefined;
        const binding = frame.unsafe_binding;
        if (binding?.tx === tx) binding.tx = undefined;
      }
      hold.#frames = undefined;
    };
    retain = (hold) => {
      hold.#retainers++;
      let done = false;
      return () => {
        if (done) return;
        done = true;
        hold.#retainers--;
        if (hold.#retainers === 0 && hold.#releaseAfterRetainers) {
          release(hold);
        }
      };
    };
  }

  //
  // Instance members
  //

  /** The transaction, until it commits. */
  get tx(): IExtendedStorageTransaction | undefined {
    return this.#tx;
  }

  /** Whether the transaction has committed and the hold has released it. */
  get released(): boolean {
    return this.#tx === undefined;
  }

  /** The scope identity the transaction reads as. */
  get scopeKeyIdentity(): ScopeKeyIdentity | undefined {
    return this.#tx === undefined
      ? this.#scopeKeyIdentity
      : this.#tx.tx.scopeKeyIdentity;
  }

  /** Whether the transaction's reads are restricted to local state. */
  get localReads(): boolean {
    return this.#tx === undefined ? this.#localReads : usesLocalReads(this.#tx);
  }

  /**
   * The speculation stamp of the transaction's run, as far as a send reads it
   * (`speculationRunContextOf()`).
   */
  get speculationRun(): SpeculationRunStamp | undefined {
    return this.#tx === undefined
      ? this.#speculationRun
      : speculationRunStampOf(this.#tx);
  }

  /**
   * Whether the transaction belongs to a served run, one a serving loop
   * stamped with a wave run context (`waveRunContextOf()`).
   */
  get servedRun(): boolean {
    return this.#tx === undefined
      ? this.#servedRun
      : waveRunContextOf(this.#tx) !== undefined;
  }
}

/**
 * What a cell is bound to: the hold on its transaction, or the transaction
 * itself where it has no hold.
 */
export type CellTransaction = IExtendedStorageTransaction | TransactionHold;

/** The hold on each transaction that has one. */
const holds = new WeakMap<IExtendedStorageTransaction, TransactionHold>();

/**
 * Returns the hold on `tx`, which every cell bound to `tx` shares, making one
 * the first time. Returns `undefined` for a transaction whose cells keep it
 * for good: a read-only one, which takes no commit callback; one marked for
 * lazy materialization, whose views keep it on purpose; and one whose commit
 * failed, whose failure later operations still report.
 *
 * The hold releases `tx` once it has committed and reports itself done, and
 * on a serving runtime, once the wave it was sealed into has settled. A
 * transaction sealed into a destination can still report itself open after
 * its commit settles, and while it does, a cell still reads through it; the
 * hold then keeps it.
 */
export function holdTransaction(
  tx: IExtendedStorageTransaction,
): TransactionHold | undefined {
  const existing = holds.get(tx);
  if (existing !== undefined) return existing;
  if (tx.isReadOnly?.() === true || tx.isLazyMaterialize()) return undefined;
  const settled = tx.settledOutcome();
  if (settled === "failed") return undefined;
  const hold = new TransactionHold(tx);
  holds.set(tx, hold);
  if (settled === "committed") {
    releaseOnceDone(hold, tx);
  } else {
    tx.addCommitCallback((committed, result) => {
      if (result.error === undefined) releaseOnceDone(hold, tx, committed);
      else keep(hold);
    });
  }
  return hold;
}

/**
 * Returns the transaction `binding` stands for: the held transaction until it
 * commits, and `undefined` after.
 */
export function transactionOf(
  binding: CellTransaction | undefined,
): IExtendedStorageTransaction | undefined {
  return binding instanceof TransactionHold ? binding.tx : binding;
}

/**
 * Has `frame`, which carries a transaction, release it when it commits, as
 * the transaction's cells do, both as the frame's own and as its
 * `unsafe_binding`'s. The frame keeps everything else it carries.
 */
export function releaseFrameTransactionOnCommit(frame: Frame): void {
  if (frame.tx === undefined) return;
  const hold = holdTransaction(frame.tx);
  if (hold !== undefined) addFrameTo(hold, frame);
}

/**
 * Has the cells and frames bound to `tx` keep it past its commit until the
 * returned function is called, for state keyed by the transaction that its
 * owner settles after the commit. Does nothing for a transaction with no
 * hold, which its cells keep anyway.
 */
export function retainTransaction(
  tx: IExtendedStorageTransaction,
): () => void {
  const hold = holdTransaction(tx);
  return hold === undefined ? () => {} : retain(hold);
}

/**
 * Helper for {@link holdTransaction}, which releases `hold` on `tx`, whose
 * commit succeeded, if `tx` reports itself done and was not marked for lazy
 * materialization after the hold was made, and otherwise keeps it.
 * `committed` is the transaction the commit reported settled, which for a
 * transaction wrapping another is the wrapped one.
 */
function releaseOnceDone(
  hold: TransactionHold,
  tx: IExtendedStorageTransaction,
  committed: IExtendedStorageTransaction = tx,
): void {
  if (tx.status().status !== "done" || tx.isLazyMaterialize()) {
    keep(hold);
    return;
  }
  const settlement = waveSettlementOf(committed) ?? waveSettlementOf(tx);
  if (settlement === undefined) {
    release(hold);
  } else {
    const releaseHold = () => release(hold);
    settlement.then(releaseHold, releaseHold);
  }
}

/** Helper for {@link TransactionHold}, which reads `tx`'s speculation stamp. */
function speculationRunStampOf(
  tx: IExtendedStorageTransaction,
): SpeculationRunStamp | undefined {
  const speculation = speculationRunContextOf(tx);
  return speculation === undefined
    ? undefined
    : { kind: speculation.kind, eventId: speculation.eventId };
}
