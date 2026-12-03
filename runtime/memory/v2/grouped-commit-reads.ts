/** Lossless transport grouping for the ordered read lists of a transact request. */

import {
  deepFreeze,
  type FabricPlainObject,
  type FabricValue,
  isFabricPlainObject,
  valueEqualByWalk,
} from "@commonfabric/data-model";
import {
  JsonCodecEngine,
  SlotLimitError,
} from "@commonfabric/data-model/codec-json";
import { utf8ByteLength } from "@commonfabric/text/utf8";

import { encodeMemoryBoundary, MAX_UNTRUSTED_MESSAGE_SLOTS } from "../v2.ts";

/** The maximum additional bytes of shared header and prefix expanded per request. */
const EXPANSION_BYTES = 16 * 1024 * 1024;

/** One wire group is a header, a common prefix and two or more tagged suffixes. */
const GROUP_WIDTH = 16;

function strings(value: FabricValue): value is string[] {
  return Array.isArray(value) &&
    Array.from(value).every((part) => typeof part === "string");
}

/** A sequence that occupies a single scalar slot on the wire. */
function plainSequence(value: FabricValue): boolean {
  return typeof value === "number" && Number.isSafeInteger(value) &&
    value >= 0 && !Object.is(value, -0);
}

/** A basis header holds only scalar read metadata and the pending layer list. */
function isHeader(header: FabricPlainObject): boolean {
  return typeof header.id === "string" &&
    Object.entries(header).every(([key, value]) => {
      switch (key) {
        case "id":
        case "scope":
        case "branch":
          return typeof value === "string";
        case "seq":
        case "basisSeq":
          return plainSequence(value);
        case "localSeq":
          return plainSequence(value) ||
            (Array.isArray(value) &&
              Array.from(value).every(plainSequence));
        default:
          return false;
      }
    });
}

/** Returns the parts a group shares, including the exact presence of optional fields. */
function partsOf(read: FabricValue) {
  if (!isFabricPlainObject(read) || !strings(read.path)) return;
  const { path, nonRecursive, ...header } = read;
  const mode = !Object.hasOwn(read, "nonRecursive")
    ? 0
    : nonRecursive === true
    ? 1
    : nonRecursive === false
    ? 2
    : undefined;
  if (mode === undefined || !isHeader(header)) return;
  return { header, path, mode };
}

/**
 * Slots restored by repeating a header and prefix, including each explicit
 * nonRecursive member. The group adds three container slots.
 */
function addedSlots(
  header: FabricPlainObject,
  prefix: readonly string[],
  width: number,
  explicitModes: number,
): number {
  const shared = Object.keys(header).length + prefix.length +
    (Array.isArray(header.localSeq) ? header.localSeq.length : 0);
  return (width - 1) * shared - 3 + explicitModes;
}

/** Charges the logical read list to the endpoint's slot budget. */
function assertReadExpansionFits(
  payload: string,
  extraSlots: number,
  limit: number,
): void {
  if (extraSlots > limit) throw new SlotLimitError(limit, "");
  JsonCodecEngine.assertSlotLimit(payload, limit - Math.max(0, extraSlots));
}

/**
 * Packs consecutive reads of one basis in place. A new frame can always be
 * encoded from the original request after a reconnect.
 */
export function encodeGroupedCommitReads(
  message: FabricPlainObject,
  slotLimit?: number,
): string | undefined {
  const commit = message.commit;
  if (
    message.type !== "transact" || !isFabricPlainObject(commit) ||
    !isFabricPlainObject(commit.reads) || Object.hasOwn(message, "groupedReads")
  ) return;
  const reads = commit.reads;
  if (!Array.isArray(reads.confirmed) || !Array.isArray(reads.pending)) {
    return;
  }
  let changed = false;
  let extraSlots = -1;
  let remaining = EXPANSION_BYTES;
  function pack(
    list: readonly FabricValue[],
  ): FabricValue[] | readonly FabricValue[] {
    if (list.length < 2) return list;
    const out: FabricValue[] = [];
    let at = 0;
    while (at < list.length) {
      const current = list[at];
      const nextRead = list[at + 1];
      if (!Object.hasOwn(list, at)) {
        out.length++;
        at++;
        continue;
      }
      if (
        !isFabricPlainObject(current) || !isFabricPlainObject(nextRead) ||
        current.id !== nextRead.id
      ) {
        out.push(current);
        at++;
        continue;
      }
      const first = partsOf(current);
      if (first === undefined) {
        out.push(list[at++]);
        continue;
      }
      const run = [first];
      let length = first.path.length;
      for (
        let next = at + 1;
        next < list.length && run.length < GROUP_WIDTH;
        next++
      ) {
        const part = partsOf(list[next]);
        if (
          part === undefined || !valueEqualByWalk(part.header, first.header)
        ) break;
        let common = 0;
        while (common < length && first.path[common] === part.path[common]) {
          common++;
        }
        length = common;
        run.push(part);
      }
      if (run.length === 1) {
        out.push(list[at++]);
        continue;
      }
      const prefix = first.path.slice(0, length);
      const weight = (utf8ByteLength(encodeMemoryBoundary(first.header)) +
        utf8ByteLength(encodeMemoryBoundary(prefix))) * run.length;
      if (weight <= remaining) {
        remaining -= weight;
        extraSlots += addedSlots(
          first.header,
          prefix,
          run.length,
          run.reduce((count, part) => count + Number(part.mode !== 0), 0),
        );
        out.push([
          first.header,
          prefix,
          ...run.map(({ mode, path }) => [mode, ...path.slice(length)]),
        ]);
        changed = true;
      } else {
        for (let i = at; i < at + run.length; i++) out.push(list[i]);
      }
      at += run.length;
    }
    return out;
  }
  const confirmed = pack(reads.confirmed);
  const pending = pack(reads.pending);
  if (!changed) return;
  const encoded = encodeMemoryBoundary({
    ...message,
    groupedReads: true,
    commit: { ...commit, reads: { ...reads, confirmed, pending } },
  });
  // When the endpoint limit is unknown, it still admits at least the default.
  // Prefer inline if grouping alone could push the frame past that minimum.
  const knownLimit = slotLimit ??
    (extraSlots < 0 ? MAX_UNTRUSTED_MESSAGE_SLOTS : undefined);
  if (knownLimit !== undefined) {
    try {
      assertReadExpansionFits(encoded, extraSlots, knownLimit);
    } catch (error) {
      // A small group can cost more slots than its inline reads.
      if (error instanceof SlotLimitError && extraSlots < 0) return;
      throw error;
    }
  }
  return encoded;
}

/** Expands only marked transact requests, before the store validates or hashes them. */
export function expandCommitReads(
  message: FabricPlainObject,
  payload: string,
  slotLimit: number,
): FabricPlainObject {
  const { groupedReads, commit, ...envelope } = message;
  if (
    groupedReads !== true || message.type !== "transact" ||
    !isFabricPlainObject(commit) || !isFabricPlainObject(commit.reads)
  ) throw new Error("Invalid grouped commit reads");
  let remainingBytes = EXPANSION_BYTES;
  // Removing the envelope marker releases one record member.
  let extraSlots = -1;
  const expand = (list: FabricValue): FabricValue[] => {
    if (!Array.isArray(list)) throw new Error("Invalid grouped read list");
    const result: FabricValue[] = [];
    for (let i = 0; i < list.length; i++) {
      if (!Object.hasOwn(list, i)) {
        result.length++;
        continue;
      }
      const group = list[i];
      if (!Array.isArray(group)) {
        result.push(group);
        continue;
      }
      if (group.length < 4 || group.length > GROUP_WIDTH + 2) {
        throw new Error("Invalid read group width");
      }
      const [header, prefix, ...suffixes] = group;
      if (
        !isFabricPlainObject(header) || !isHeader(header) || !strings(prefix)
      ) throw new Error("Invalid read group header");
      remainingBytes -= (utf8ByteLength(encodeMemoryBoundary(header)) +
        utf8ByteLength(encodeMemoryBoundary(prefix))) * suffixes.length;
      if (remainingBytes < 0) {
        throw new Error("Grouped commit reads exceed the expansion byte bound");
      }
      extraSlots += addedSlots(header, prefix, suffixes.length, 0);
      if (extraSlots > slotLimit) throw new SlotLimitError(slotLimit, "");
      for (const suffix of suffixes) {
        if (!Array.isArray(suffix)) {
          throw new Error("Invalid grouped read suffix");
        }
        const [mode, ...path] = suffix;
        if ((mode !== 0 && mode !== 1 && mode !== 2) || !strings(path)) {
          throw new Error("Invalid grouped read suffix");
        }
        if (mode !== 0) extraSlots++;
        result.push({
          ...header,
          path: [...prefix, ...path],
          ...(mode === 0 ? {} : { nonRecursive: mode === 1 }),
        });
      }
    }
    return result;
  };
  const confirmed = expand(commit.reads.confirmed);
  const pending = expand(commit.reads.pending);
  if (extraSlots > 0) assertReadExpansionFits(payload, extraSlots, slotLimit);
  return deepFreeze({
    ...envelope,
    commit: { ...commit, reads: { ...commit.reads, confirmed, pending } },
  });
}
