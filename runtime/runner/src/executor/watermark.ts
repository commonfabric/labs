// The watermark surface (server-execution v2 stage F, protocol.md §4;
// testing.md §3): W(space) is ONE integer per space — the highest seq
// such that every authored commit ≤ W has all handler consequences
// committed AND all DEMANDED derivations current through W. It rides
// every derived commit's metadata (`derivedThrough`) and one well-known
// SPACE-scoped doc per space, updated inside the same transaction as
// derived commits — never its own commit. `waitForSettled` is the
// polling replacement testing.md §3 binds integration tests to:
// "settled" for a client = W ≥ seq(its last authored commit).

import {
  SERVER_EXECUTION_WATERMARK_DOC_ID,
  type WatermarkDocValue,
} from "@commonfabric/memory/v2";
import type { Runtime } from "../runtime.ts";
import type { Cell } from "../cell.ts";
import type { MemorySpace } from "../storage/interface.ts";
import type { NormalizedFullLink } from "../link-utils.ts";

export { SERVER_EXECUTION_WATERMARK_DOC_ID };

/** The watermark doc's normalized link: the well-known id, the space
 * instance (`scope_key = "space"` — protocol.md §4 states it so no one
 * infers it), the whole-document path. */
export const watermarkDocLink = (space: MemorySpace): NormalizedFullLink => ({
  space,
  id: SERVER_EXECUTION_WATERMARK_DOC_ID as NormalizedFullLink["id"],
  scope: "space",
  path: [],
});

export const watermarkCell = (
  runtime: Runtime,
  space: MemorySpace,
): Cell<WatermarkDocValue> =>
  runtime.getCellFromLink<WatermarkDocValue>(watermarkDocLink(space));

/**
 * Resolve when the space's watermark reaches `seq` (testing.md §3's
 * `waitForSettled(space, seq)`): the poll-loop replacement — integration
 * tests MUST use this instead of text-polling for "server done". Rides
 * the ordinary subscription path: the helper subscribes to the watermark
 * doc and resolves on the first value with `W ≥ seq`.
 *
 * @throws The reason of `signal` once it aborts, as a served read's does
 * when no serving loop serves the space and so nothing will advance its
 * watermark; the subscription is cancelled then.
 */
export const waitForSettled = (
  runtime: Runtime,
  space: MemorySpace,
  seq: number,
  signal?: AbortSignal,
): Promise<number> => {
  if (signal?.aborted) return Promise.reject(signal.reason);
  const cell = watermarkCell(runtime, space);
  return new Promise<number>((resolve, reject) => {
    // `cell.sink` invokes the callback with the current value before
    // returning, so a W that already satisfies `seq` settles before the
    // sink's cancel exists. The callback reads the cancel through this
    // holder, and the cancellation is made right after it is assigned, or
    // the subscription would stay live (and keep triggering scheduler work)
    // after every already-settled wait.
    const subscription: { cancel?: () => void; settled?: true } = {};
    const aborted = () => {
      subscription.settled = true;
      subscription.cancel?.();
      reject(signal!.reason);
    };
    const cancel = cell.sink((value) => {
      if (subscription.settled) return;
      const current = typeof value?.seq === "number" ? value.seq : 0;
      if (current < seq) return;
      subscription.settled = true;
      subscription.cancel?.();
      signal?.removeEventListener("abort", aborted);
      resolve(current);
    });
    subscription.cancel = cancel;
    if (subscription.settled) cancel();
    else signal?.addEventListener("abort", aborted, { once: true });
  });
};

/**
 * Resolve once the serving runtime has covered every authored commit at or
 * below a captured store head. The server identifies the last authored commit
 * in that interval; a watermark document's own revision is not a coverage
 * proof. Bookkeeping tails therefore require no successor watermark write.
 * Servers that do not advertise server execution need no serving wait.
 *
 * @throws The reason of `signal` once it aborts, as {@link waitForSettled}
 * does.
 */
export const waitForSettledThroughHead = async (
  runtime: Runtime,
  space: MemorySpace,
  head: number,
  signal?: AbortSignal,
): Promise<void> => {
  const authoredSeq = await runtime.storageManager.open(space)
    .serverAuthoredSeq?.(head);
  if (authoredSeq === undefined) return;
  await waitForSettled(runtime, space, authoredSeq, signal);
};
