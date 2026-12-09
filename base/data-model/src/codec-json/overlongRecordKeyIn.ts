import { isWithinCodePointLimit } from "@/codec-common";
import { type JsonCodecValue, RECORD_KEY_LIMIT } from "./interface.ts";

/**
 * Returns the first key longer than {@link RECORD_KEY_LIMIT} that a record
 * within `tree` holds, with that record, or `undefined` if there is none.
 * Every object within `tree` is read as a record, so this is for a tree no
 * walk of a value descends: the literal a `/quote` holds, or the state a
 * terminal codec writes or reads. A key a record inherits is not its own, and
 * is not counted.
 *
 * The walk keeps its own stack rather than recursing, so that it reaches as
 * deep as the tree goes.
 */
export function overlongRecordKeyIn(
  tree: JsonCodecValue,
): { key: string; record: JsonCodecValue } | undefined {
  if (tree === null || typeof tree !== "object") {
    return undefined;
  }

  const pending: JsonCodecValue[] = [tree];
  while (pending.length > 0) {
    const value = pending.pop()!;
    if (Array.isArray(value)) {
      for (const entry of value) {
        pending.push(entry);
      }
    } else if (value !== null && typeof value === "object") {
      const record = value as Record<string, JsonCodecValue>;
      for (const key in record) {
        if (!Object.hasOwn(record, key)) continue;
        if (!isWithinCodePointLimit(key, RECORD_KEY_LIMIT)) {
          return { key, record };
        }
        pending.push(record[key]!);
      }
    }
  }
  return undefined;
}
