/** Drives a space action from its Home row. Only the current client holds proofs. */

import { deriveProtocolEventId } from "@commonfabric/pattern-language/home-steps";

/** Durable reads and acknowledgments on the acting principal's Home. */
export interface RunJournal {
  receipts(runId: string): Promise<ReadonlySet<string>>;
  acknowledge(runId: string, step: string, event: string): Promise<unknown>;
}

/** Each delivery has its own event ID even when several share one gesture. */
export interface RoomCreation {
  create(): Promise<void>;
  install(id: (step: string) => string): Promise<string>;
  remaining(): Promise<string[]>;
  review(subjects: readonly string[]): Promise<void>;
  grant(subject: string, event: string): Promise<void>;
  record(event: string): Promise<void>;
  offer(subject: string, root: string, event: string): Promise<void>;
  callback(root: string, event: string): Promise<void>;
}

/** Replays an interrupted step with exactly the same client event identifier. */
export async function spaceRun(journal: RunJournal, runId: string) {
  const receipts = await journal.receipts(runId);
  const id = (step: string) =>
    deriveProtocolEventId(Uint8Array.fromHex(runId), step).toHex();
  async function once(step: string, send: (event: string) => Promise<unknown>) {
    if (receipts.has(step)) return;
    await send(id(step));
    await journal.acknowledge(runId, step, id("ack/" + step));
  }
  return {
    id,
    once,
    receipts,
    complete: () => journal.acknowledge(runId, "complete", id("complete")),
  };
}

/** SHARE-24 starts with a signed genesis already saved in the private run row. */
export async function createRoom(
  journal: RunJournal,
  runId: string,
  subjects: readonly string[],
  room: RoomCreation,
) {
  const run = await spaceRun(journal, runId);
  await run.once("create", () => room.create());
  const root = await room.install(run.id);
  const pending = subjects.length ? await room.remaining() : [];
  const remaining = pending.filter((s) => !run.receipts.has("grant/" + s));
  if (remaining.length) await room.review(remaining);
  for (const s of remaining) {
    await run.once("grant/" + s, (event) => room.grant(s, event));
  }
  await run.once("record-space", (event) => room.record(event));
  for (const s of subjects) {
    // Only an individual principal has a Home to receive an offer.
    if (s === "everyone") continue;
    await run.once("offer/" + s, (event) => room.offer(s, root, event));
  }
  await run.once("callback", (event) => room.callback(root, event));
  await run.complete();
}
