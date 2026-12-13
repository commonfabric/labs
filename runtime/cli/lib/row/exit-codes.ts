/** Process statuses and caller-visible receipts for LIFE-75. */

import type {
  Disposition,
  EventOutcome,
  ReasonClass,
} from "@commonfabric/row-client/protocol";

import { type RowAddress, rowName } from "./address.ts";

/** Stable statuses shared by admission rejections and settled refusals. */
export const reasonCodes = {
  invalid: 20,
  "not-found": 21,
  expired: 22,
  dependency: 23,
  handler: 24,
  policy: 25,
  guard: 26,
  evidence: 27,
  budget: 28,
  unavailable: 29,
} as const satisfies Record<ReasonClass, number>;

/** Includes local states where no final receipt has arrived. */
type Status = Disposition | EventOutcome | { kind: "admitted" | "unsettled" };

/** A withheld result is still a commit. */
export function exitCode(outcome: Status) {
  switch (outcome.kind) {
    case "committed":
      return 0;
    case "undisclosed":
      return 10;
    case "busy":
    case "admitted":
    case "unsettled":
      return 11;
    case "plan-changed":
      return 12;
    case "fault":
      return 13;
    case "refused":
    case "rejected":
      return reasonCodes[outcome.reason.class];
  }
}

/** Preserves integer precision and typed references in nested CRAB values. */
export function rowJson(value: unknown, base?: RowAddress, pretty = false) {
  return JSON.stringify(value, (_key, item) => {
    if (typeof item === "bigint") return String(item);
    if (item instanceof Uint8Array) return item.toHex();
    if (item instanceof Map) return Object.fromEntries(item);
    if (base && item?.kind === "ref" && typeof item.value === "string") {
      return { kind: "ref", address: rowName(base, item.value) };
    }
    return item;
  }, pretty ? 2 : undefined);
}

/** Reports what the caller may learn, retaining visible positions and mints. */
export function receipt(outcome: Status, base: RowAddress) {
  if (outcome.kind === "undisclosed") {
    return {
      kind: outcome.kind,
      message: "Action received; result is not available to this principal.",
    };
  }
  if (outcome.kind !== "committed") return outcome;
  return {
    ...outcome,
    ...(outcome.result.kind === "withheld" && { message: "[withheld]" }),
    minted: outcome.minted.map(({ id, ...mint }) => ({
      ...mint,
      address: rowName(base, id),
    })),
  };
}
