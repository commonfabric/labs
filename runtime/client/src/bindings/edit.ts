/** Batches sequential DOM replacements and delegates concurrent edits to the core. */

import { FrameReader, FrameWriter, readCoreReply } from "../protocol/binary.ts";
import {
  readChanges,
  type Replacement,
  writeChanges,
} from "../protocol/collaborative.ts";
import type { CoreBridge } from "../worker/mod.ts";

/** Applies disjoint replacements to one confirmed or displayed string. */
export function apply(text: string, changes: readonly Replacement[]) {
  let at = 0, result = "";
  for (const { from, to, insert } of changes) {
    if (from < at || to > text.length || to < from) {
      throw new RangeError("Invalid edit range");
    }
    result += text.slice(at, from) + insert;
    at = to;
  }
  return result + text.slice(at);
}

/** Finds the changed span, using the native caret to disambiguate repeated runs. */
export function splice(
  before: string,
  after: string,
  caret: number,
): Replacement {
  let end = after.length, to = before.length;
  while (end > caret && to && after[end - 1] === before[to - 1]) {
    end--;
    to--;
  }
  let from = 0;
  while (from < end && from < to && before[from] === after[from]) from++;
  while (end > from && to > from && after[end - 1] === before[to - 1]) {
    end--;
    to--;
  }
  return { from, to, insert: after.slice(from, end) };
}

/**
 * Adds one sequential keystroke to the unsent batch. Keep disjoint edits
 * separate so unchanged text between them never becomes a replacement.
 */
export function batch(
  buffer: readonly Replacement[],
  next: Replacement,
): Replacement[] {
  let shift = 0;
  let first = 0;
  for (const change of buffer) {
    if (change.from + shift + change.insert.length >= next.from) break;
    shift += change.insert.length - (change.to - change.from);
    first++;
  }
  let from = next.from - shift, insert = next.insert;
  let last = first;
  for (; last < buffer.length; last++) {
    const change = buffer[last]!;
    const start = change.from + shift;
    if (start > next.to) break;
    if (start < next.from) {
      insert = change.insert.slice(0, next.from - start) + insert;
    }
    if (start + change.insert.length > next.to) {
      insert += change.insert.slice(next.to - start);
    }
    from = Math.min(from, change.from);
    shift += change.insert.length - (change.to - change.from);
  }
  const tail = buffer[last - 1];
  const to = last === first
    ? next.to - shift
    : Math.max(tail!.to, next.to - shift);
  const changes = buffer.slice(0, first);
  if (from !== to || insert) changes.push({ from, to, insert });
  return changes.concat(buffer.slice(last));
}

/** Calls the browser core's shared DATA-82 mapper through the worker. */
export async function mapEdit(
  core: CoreBridge,
  length: number,
  committed: readonly Replacement[],
  pending: readonly Replacement[],
  positions: readonly number[],
  right = false,
) {
  const w = new FrameWriter();
  w.u64(0xffff_ffff_ffff_ffffn);
  w.u32(length);
  writeChanges(w, committed);
  writeChanges(w, pending);
  w.list(positions, (offset) => {
    w.u32(offset);
    w.bool(right);
  });
  const response = await core.submit(w.finish(), 0, "mapping");
  const r = new FrameReader(readCoreReply(response), "payload");
  const remote = readChanges(r), local = readChanges(r);
  const offsets = r.list(() => r.u32());
  r.end();
  if (offsets.length !== positions.length) {
    throw new TypeError("Missing mapped offsets");
  }
  return { remote, local, offsets };
}
