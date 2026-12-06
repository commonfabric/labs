import type { ScopeKeyIdentity } from "@commonfabric/memory/v2";
import { isDeletedSpaceError } from "@commonfabric/memory/v2/client";

import type { NormalizedFullLink } from "../link-types.ts";
import type { Runtime } from "../runtime.ts";
import type {
  IExtendedStorageTransaction,
  IMemorySpaceAddress,
  MemorySpace,
} from "../storage/interface.ts";
import {
  isLinkResolutionProbe,
  isReadIgnoredForScheduling,
} from "../storage/reactivity-log.ts";
import { entityKey } from "./keys.ts";

/**
 * Withdraws the handler running in `tx` when the replica has no local basis
 * for the document `link` names, not even a confirmed absence, and that
 * document's load is in flight. What the handler read of the document then
 * reflects only that it has not arrived, which is not the document's state,
 * and a handler runs once per event: the scheduler runs a withdrawn one again
 * once the load lands (`dispatchedHandlerNotRun`), and `reason` is what the
 * withdrawal reports. A withdrawal therefore always has a load to wait on,
 * and a document that does not exist withdraws the handler at most until its
 * absence is confirmed. A reactive computation needs none of this: the
 * load's arrival runs it again, and a served run that read the document
 * before then is withdrawn at its commit (`loadingReadsIn()`).
 *
 * A document in a deleted space withdraws no handler that only reads it: its
 * load never lands. With `write`, when the handler is about to write through
 * `link`, it does, since the target's stream marker is unknowable and a write
 * would replace the link. A space refused for any other reason may admit the
 * runtime again.
 */
export function withdrawHandlerWhileLoading(
  runtime: Runtime,
  tx: IExtendedStorageTransaction,
  link: NormalizedFullLink,
  reason: string,
  { write = false }: { write?: boolean } = {},
): void {
  // The instance a scoped read reaches is the one the transaction demands,
  // as a served run's is its actor's, so the load and the local basis are
  // looked up for that instance.
  const identity = tx.tx.scopeKeyIdentity ?? runtime.scopeKeyIdentity;
  if (
    !write &&
    isDeletedSpaceError(runtime.storageManager.spaceAccessError?.(link.space))
  ) return;
  if (!isLoadingWithoutLocalBasis(runtime, link, identity)) return;
  tx.dispatchedHandlerNotRun ??= { reason };
}

/**
 * The keys (`entityKey()`) of the documents the handler that ran in `tx` read
 * that `withdrawHandlerWhileLoading()` would have withdrawn it for: each one's
 * load is in flight and the replica has no local basis for it. A read the run
 * makes through a link it resolves while it runs reaches a document no
 * dependency of the event names, so nothing parked the event on that load
 * before the run, and the read returned the schema's default, or nothing, in
 * place of what the document holds. The reads that count are the ones the run
 * consumed the document's data with (`consumedReadsOf()`), in a space for
 * which `validated` returns `false`, and not in a space whose access the
 * runtime has authoritatively lost (`spaceAccessError()`), which it reads as
 * lost, whether or not a retry of that access is in flight. A read in a space
 * the run's commit carries its reads to is held to the store's head there, and
 * a stale one is refused at that commit; a read in any other space is held to
 * nothing.
 *
 * Returns none, having read nothing of the run, while no load is in flight.
 */
export function loadingReadKeysIn(
  runtime: Runtime,
  tx: IExtendedStorageTransaction,
  validated: (space: MemorySpace) => boolean,
): string[] {
  return [...loadingReadsIn(runtime, tx, validated).keys()];
}

/**
 * The documents `loadingReadKeysIn()` returns the keys of, each by its key:
 * those the run in `tx` consumed the data of while the document's load was in
 * flight and the replica had no local basis for it. A served reactive run
 * that read one is withdrawn for it as a handler is, and runs again once the
 * loads settle (`finalizeReactiveActionCommit()` in `run.ts`).
 */
export function loadingReadsIn(
  runtime: Runtime,
  tx: IExtendedStorageTransaction,
  validated: (space: MemorySpace) => boolean,
): Map<string, LoadingRead> {
  const { storageManager } = runtime;
  const reads = new Map<string, LoadingRead>();
  if ((storageManager.pendingLoadAddresses?.() ?? []).length === 0) {
    return reads;
  }
  const identity = tx.tx.scopeKeyIdentity ?? runtime.scopeKeyIdentity;
  for (const read of consumedReadsOf(tx.tx)) {
    if (
      validated(read.space) ||
      storageManager.spaceAccessError?.(read.space) !== undefined ||
      !isLoadingWithoutLocalBasis(runtime, read, identity)
    ) continue;
    reads.set(entityKey(read, identity), {
      space: read.space,
      id: read.id,
      scope: read.scope,
    });
  }
  return reads;
}

/** A document a run read while it was loading (`loadingReadsIn()`). */
export type LoadingRead = Pick<IMemorySpaceAddress, "space" | "id" | "scope">;

/**
 * The reads `tx` records natively that consume a document's data. A read of
 * the document's root counts, as a read of its value does. Three kinds of
 * read do not count: a read of its CFC metadata, which a run passing a link
 * to the document along makes; a read the transaction records as a
 * link-resolution probe, which resolving a link through the document makes;
 * and a read it records as ignored for scheduling, which writing into the
 * document makes. A transaction that records no reads yields none.
 */
export function* consumedReadsOf(
  tx: Pick<IExtendedStorageTransaction["tx"], "getReadActivities">,
): Generator<
  Pick<IMemorySpaceAddress, "space" | "id" | "scope" | "path">
> {
  for (const read of tx.getReadActivities?.() ?? []) {
    if (
      isLinkResolutionProbe(read.meta) ||
      isReadIgnoredForScheduling(read.meta)
    ) {
      continue;
    }
    if (read.path.length > 0 && read.path[0] !== "value") continue;
    yield read;
  }
}

/**
 * Whether the document `address` names, as the instance `identity` reaches,
 * has a load in flight and no local basis in the replica, not even a
 * confirmed absence.
 */
function isLoadingWithoutLocalBasis(
  runtime: Runtime,
  address: Pick<IMemorySpaceAddress, "space" | "id" | "scope">,
  identity: ScopeKeyIdentity,
): boolean {
  const key = entityKey(address, identity);
  return runtime.storageManager.pendingLoadGeneration?.(key) !== undefined &&
    !hasLocalBasis(runtime, address, identity);
}

/**
 * Whether the replica has a local basis for the document `address` names, as
 * the instance `identity` reaches: a revision of it, or a confirmed absence.
 */
export function hasLocalBasis(
  runtime: Runtime,
  address: Pick<IMemorySpaceAddress, "space" | "id" | "scope">,
  identity: ScopeKeyIdentity,
): boolean {
  const { replica } = runtime.storageManager.open(address.space);
  return replica.hasLocalDocumentCoverage?.(
    address.id,
    address.scope,
    identity,
  ) === true;
}
