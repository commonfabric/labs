/**
 * A one-shot read under server execution. Reading a derived value from a client
 * that runs nothing takes what a client rendering it takes: the server has to
 * be asked for the value, since a value nobody demands stays stale in the store,
 * and it has to say when it has answered — or that no serving loop serves the
 * space, so nothing will answer.
 */

import type { UnservedReason } from "@commonfabric/memory/v2";

import { COMPONENT_READ_CONTRACT_VERSION } from "./component-read-contract.ts";
import type { Cell } from "./cell.ts";
import type { Runtime } from "./runtime.ts";
import { ContextualFlowControl } from "./cfc.ts";

/** How a served read ended. */
export type ServedRead =
  /**
   * The serving loop settled with the read's demand included, so the
   * documents that arrived ahead of its plan hold what it derived.
   */
  | { readonly outcome: "settled" }
  /**
   * The server was not asked: it has no view protocol, a reconnect found it
   * no longer offers one, it refused a `read` view because it predates them,
   * or the registration was not current. A read that follows gets what the
   * server has stored.
   */
  | { readonly outcome: "unasked" }
  /**
   * The server said no serving loop serves the space, and why
   * (`ViewPlan.unserved`). A read that follows gets what the server has
   * stored, which may be stale.
   */
  | { readonly outcome: "unserved"; readonly reason: UnservedReason };

/**
 * The reason a served read's `unserved` signal aborts with: the server said no
 * serving loop serves the space the read is of.
 */
export class SpaceUnservedError extends Error {
  readonly #unservedReason: UnservedReason;

  /** Constructs an instance for a space unserved for `unservedReason`. */
  constructor(unservedReason: UnservedReason) {
    super(`No serving loop serves the space (\`${unservedReason}\`)`);
    this.name = "SpaceUnservedError";
    this.#unservedReason = unservedReason;
  }

  /** Why no serving loop serves the space, as the server said. */
  get unservedReason(): UnservedReason {
    return this.#unservedReason;
  }
}

/** A `read` view registered over one cell, held until `release()`. */
export type ServedReadView = {
  /**
   * Aborts, with a {@link SpaceUnservedError}, once a plan of the view says
   * no serving loop serves the cell's space: in the plan the registration
   * returns, or in one sent later, when the loop stops serving it. A wait
   * that would otherwise wait for that loop, such as for the space's
   * watermark, takes it to stop waiting. It stays aborted whatever later
   * plans say.
   */
  readonly unserved: AbortSignal;

  /**
   * Settles with how the read ended once the view's plans say: `unserved`
   * once any plan has said so, which wins over a `settled` plan before or
   * after it; `settled` for a plan marked so; `unasked` once a reconnect
   * finds the view protocol gone.
   *
   * @throws Error when another view owner replaces this one on the replica.
   */
  outcome(): Promise<ServedRead>;

  /** Releases the view and stops following its plans. */
  release(): void;
};

/** The outcome of a read the server was not asked for. */
const UNASKED: ServedRead = { outcome: "unasked" };

/**
 * Registers a `read` view over `cell`, which makes its value and whatever a
 * read of it reaches demand on the serving loop, and returns the view, whose
 * plans say when the loop has settled with that demand included or that no
 * loop serves the space. The caller releases it.
 *
 * @returns `undefined`, with nothing held, against a server with no view
 * protocol, one that refuses a `read` view because it predates them, or when
 * the registration is not current.
 */
export async function registerServedRead(
  runtime: Runtime,
  cell: Cell<unknown>,
): Promise<ServedReadView | undefined> {
  const { space, id, scope, schema } = cell.getAsNormalizedFullLink();
  const replica = runtime.storageManager.open(space).replica;
  if (
    await replica.supportsViewReplication?.() !== true ||
    replica.acquireViewInterests === undefined ||
    replica.subscribeViewPlans === undefined
  ) return undefined;
  const viewId = `read:${crypto.randomUUID()}`;
  const unserved = new AbortController();
  let settled = false;
  let unasked = false;
  let replaced: Error | undefined;
  // What `outcome()` waits for: the next plan or owner change that can
  // decide it.
  let changed = Promise.withResolvers<void>();
  const change = () => {
    changed.resolve();
    changed = Promise.withResolvers<void>();
  };
  const lease = replica.acquireViewInterests(() => {
    replaced = new Error("Another view owner replaced this read");
    change();
  });
  const revision = lease.nextRevision();
  const cancelPlans = replica.subscribeViewPlans((plans) => {
    if (replica.viewReplicationSupported?.() === false) unasked = true;
    const own = plans.find((plan) =>
      plan.id === viewId && plan.revision === revision
    );
    if (own?.unserved !== undefined && !unserved.signal.aborted) {
      unserved.abort(new SpaceUnservedError(own.unserved));
    }
    if (own?.settled === true) settled = true;
    change();
  });
  const release = () => {
    cancelPlans();
    lease.release();
  };
  let registered: boolean;
  try {
    registered = await lease.set([{
      id: viewId,
      revision,
      query: {
        roots: [{
          id,
          scope,
          selector: {
            path: cell.path.map((segment) => segment.toString()),
            // A stream's document holds no value a read uses, as for a sync.
            schema: ContextualFlowControl.declaresStream(schema)
              ? false
              : schema ?? false,
          },
        }],
      },
      mode: "read",
      componentContractVersion: COMPONENT_READ_CONTRACT_VERSION,
    }]);
  } catch (error) {
    release();
    // A server that predates `read` views cannot parse the message naming one.
    if (error instanceof Error && error.name === "InvalidMessageError") {
      return undefined;
    }
    throw error;
  }
  if (!registered) {
    release();
    return undefined;
  }
  return {
    unserved: unserved.signal,
    outcome: async () => {
      for (;;) {
        const reason = unserved.signal.reason;
        if (reason instanceof SpaceUnservedError) {
          return { outcome: "unserved", reason: reason.unservedReason };
        }
        if (replaced !== undefined) throw replaced;
        if (unasked) return UNASKED;
        if (settled) return { outcome: "settled" };
        await changed.promise;
      }
    },
    release,
  };
}

/**
 * Registers a `read` view over `cell` (`registerServedRead()`) and waits for
 * its plans to say how the read ended, then releases it. When this returns
 * `settled`, the documents the settlement committed have arrived in this
 * runtime's replica, so a read of `cell` that follows sees what the server
 * derived for it; on any other outcome such a read sees what the server has
 * stored.
 *
 * @throws Error when another view owner replaces this one on the replica.
 */
export async function pullFromServer(
  runtime: Runtime,
  cell: Cell<unknown>,
): Promise<ServedRead> {
  const view = await registerServedRead(runtime, cell);
  if (view === undefined) return UNASKED;
  try {
    return await view.outcome();
  } finally {
    view.release();
  }
}
