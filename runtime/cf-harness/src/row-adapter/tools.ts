/** Projects the session's structural interface into the model's tool catalog. */

import type {
  Described,
  InterfaceExport,
  StructuralType,
} from "@commonfabric/row-client/protocol";

import type { Scope } from "../../../row-client/src/identity/mod.ts";
import { requiresGesture } from "./delegation.ts";

/** The CRAB description, including its lineage and executable hash. */
export type DescribedInterface = Described;

/** A public declaration with the input shape and the decision for this run. */
export type RowTool = InterfaceExport & {
  /** Schema for model arguments, including nested reference positions. */
  readonly input: StructuralType;

  /** The most restrictive declared effect. */
  readonly toolClass: "read" | "write" | "effect" | "proposal-required";
};

/** The space DID is required for finite space scopes. */
export interface ToolOptions {
  /** Session authority after narrowing. */
  readonly scope?: Scope;

  /** Selected space in the deployment. */
  readonly space?: string;
}

/** Keeps external effects and human review distinct from ordinary row writes. */
function classify(entry: InterfaceExport): RowTool["toolClass"] {
  if (entry.kind !== "verb") return "read";
  if (
    entry.needsPerson || requiresGesture(entry.name) ||
    [...entry.requirements, ...entry.effects].some((item) =>
      /^(?:review(?:ed)?|(?:owner-|human-)?gesture|evidence|proposal-required)(?:$|\()/
        .test(item)
    )
  ) return "proposal-required";
  return entry.effects.some((effect) =>
      !["read", "write", "create", "remove"].includes(effect)
    )
    ? "effect"
    : "write";
}

/** Filters only static denials. Event-dependent requirements stay with admission. */
export function buildToolsFromDescribed(
  described: DescribedInterface,
  { scope, space }: ToolOptions = {},
): RowTool[] {
  if (
    scope && scope.spaces !== "all" &&
    (!space || !scope.spaces.includes(space))
  ) return [];
  const tools: RowTool[] = [];
  for (const entry of described.exports) {
    if (entry.kind === "verb") {
      if (entry.callable === "doesNotMeet") continue;
      if (scope) {
        if (scope.role !== "writer" && scope.role !== "owner") continue;
        if (entry.requirements.includes("owner") && scope.role !== "owner") {
          continue;
        }
        if (
          scope.verbs !== "all" &&
          !scope.verbs.some(([lineage, name]) =>
            lineage.toHex() === described.lineage && name === entry.name
          )
        ) continue;
      }
    } else if (scope?.role === "sender") continue;
    tools.push({
      ...entry,
      input: entry.kind === "verb"
        ? entry.event
        : { kind: "record", fields: entry.parameters },
      toolClass: classify(entry),
    });
  }
  return tools;
}
