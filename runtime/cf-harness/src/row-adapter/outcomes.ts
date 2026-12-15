/** Derives retry identities and formats checked results for model consumption. */

import { sha256 } from "@commonfabric/content-hash";
import {
  type EventOutcome,
  FrameWriter,
  type ResultValue,
} from "@commonfabric/row-client/protocol";

import { TurnHandleTable } from "./handles.ts";

/** Hashes an unambiguous length-prefixed response ID and unsigned ordinal. */
export function deriveToolCallEventId(responseId: string, callOrdinal: number) {
  if (
    typeof responseId !== "string" || !responseId ||
    !Number.isSafeInteger(callOrdinal) || callOrdinal < 0
  ) {
    throw new TypeError("Invalid tool call identity");
  }
  const w = new FrameWriter("payload");
  w.bytes(new TextEncoder().encode("cf-row/agent-tool-call\0"));
  w.text(responseId);
  w.u64(BigInt(callOrdinal));
  return sha256(w.finish());
}

/** Converts typed results to JSON data without exposing reference identifiers. */
export function modelValue(
  value: ResultValue,
  mint: (id: string) => string,
): unknown {
  switch (value.kind) {
    case "unit":
      return null;
    case "ref":
      return mint(value.value);
    case "int":
      return value.value.toString();
    case "decimal":
      return { coefficient: value.coefficient.toString(), scale: value.scale };
    case "array":
      return value.items.map((v) => v && modelValue(v, mint));
    case "record":
      return Object.fromEntries(
        [...value.fields].map(([id, v]) => [id, modelValue(v, mint)]),
      );
    case "union":
      return {
        tag: value.tag,
        value: value.value && modelValue(value.value, mint),
      };
    case "vector":
      return value.bits;
    case "blob":
      return { type: value.mediaType, size: value.size.toString() };
    case "opaque":
    case "bytes":
      return [...value.value];
    default:
      return value.value;
  }
}

/** Releases only the delivered disposition. Neither hidden result invites retry. */
export function formatToolOutcomeForModel(
  outcome: EventOutcome,
  table = new TurnHandleTable(),
) {
  switch (outcome.kind) {
    case "committed": {
      const handles = new Set<string>();
      const mint = (id: string) => {
        const handle = table.mint(id);
        handles.add(handle);
        return handle;
      };
      for (const row of outcome.minted) mint(row.id);
      if (outcome.result.kind === "withheld") {
        return {
          status: "withheld",
          message:
            "The action was taken, and its result is not available to this session.",
          retryable: false,
          ...(handles.size ? { handles: [...handles] } : {}),
        } as const;
      }
      const value = modelValue(outcome.result.value, mint);
      return { status: "committed", value, handles: [...handles] } as const;
    }
    case "undisclosed":
      return {
        status: "undisclosed",
        message:
          "The action was received, and its result is not available to this session.",
        retryable: false,
      } as const;
    case "rejected":
    case "refused": {
      const { class: reasonClass, detail } = outcome.reason;
      return {
        status: outcome.kind,
        reasonClass,
        detail: reasonClass === "guard" && detail !== undefined
          ? table.mint(detail)
          : typeof detail === "bigint"
          ? detail.toString()
          : detail,
        retryable: false,
      } as const;
    }
    case "busy":
      return {
        status: "busy",
        retryAfterMs: outcome.retryAfterMs,
        retryable: false,
      } as const;
    case "fault":
      return { status: "fault", retryable: false } as const;
    case "plan-changed":
      return {
        status: "plan-changed",
        retryable: false,
        requiresRedescribe: true,
      } as const;
  }
}
