/** Builds diagnostic-only label pairs for the portable flow checker. */

import type ts from "typescript";
import {
  type Expr,
  type Instruction,
  type Lowering,
  type Plan,
  Refusal,
} from "../lower.ts";
import type { Clauses } from "./policies.ts";

export type Verdict = "allowed" | "refused" | "not_static";
export type CheckFlows = (frame: Uint8Array) => Uint8Array;

type Term = { kind: "declared"; policy: number } | { kind: "dynamic" };
type Part =
  | "value"
  | "destination"
  | "control"
  | "membership"
  | "order"
  | "count";

interface Location {
  file: string;
  line: number;
  column: number;
}

export interface Influence extends Location {
  kind: Part;
  read: string;
  declaredFloor?: Clauses;
}

export interface FlowSite extends Location {
  event: string;
  instruction: string;
  target: string;
  influences: Influence[];
  declaredVerdict: Verdict;
  verdict: Verdict;
}

export interface FlowDiagnostic extends Location {
  code: "DeclaredFlowRefused";
  severity: "notice" | "error";
  message: string;
}

interface Pair {
  source: Term[];
  destination: Term[];
}

interface Site {
  node: ts.Node;
  event: string;
  instruction: string;
  target: string;
  output?: true;
  influences: Influence[];
  ceiling?: Clauses;
  declared: Pair;
  effective: Pair;
}

function location(node: ts.Node): Location {
  const file = node.getSourceFile();
  const pos = file.getLineAndCharacterOfPosition(node.getStart());
  return { file: file.fileName, line: pos.line + 1, column: pos.character + 1 };
}

function verdicts(
  sites: Site[],
  labels: Clauses[],
  check: CheckFlows,
): Verdict[] {
  const local = new Map<number, number>();
  function side(terms: Term[]): Term[] {
    const ids = new Set<number>();
    const result: Term[] = [];
    for (const term of terms) {
      if (term.kind === "dynamic") {
        result.push(term);
      } else if (!ids.has(term.policy)) {
        ids.add(term.policy);
        if (!local.has(term.policy)) local.set(term.policy, local.size);
        result.push({ kind: "declared", policy: local.get(term.policy)! });
      }
    }
    return result;
  }
  const pairs = sites.flatMap((site) =>
    [site.declared, site.effective].map((pair) => ({
      source: side(pair.source),
      destination: side(pair.destination),
    }))
  );
  const frame = new TextEncoder().encode(JSON.stringify({
    version: 1,
    policies: [...local.keys()].map((id) => ({
      kind: "confidentiality_only",
      confidentiality: labels[id],
    })),
    pairs,
  }));
  // Split on the portable checker's own budget. Its work limit also depends
  // on the size of each audience, so counting policies alone is insufficient.
  const reply = frame.length <= 64 * 1024
    ? JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(check(frame)))
    : { ok: false, error: { code: "request_too_large" } };
  if (reply?.ok === false && reply.error?.code === "request_too_large") {
    if (sites.length === 1) {
      const [site] = sites;
      throw new Refusal(
        site.node,
        "FlowBudget",
        `The flow check at ${site.event} → ${site.target} exceeds the portable checker budget`,
      );
    }
    const middle = Math.floor(sites.length / 2);
    return [
      ...verdicts(sites.slice(0, middle), labels, check),
      ...verdicts(sites.slice(middle), labels, check),
    ];
  }
  if (
    reply?.ok !== true || !Array.isArray(reply.verdicts) ||
    reply.verdicts.length !== pairs.length ||
    reply.verdicts.some((value: unknown) =>
      value !== "allowed" && value !== "refused" && value !== "not_static"
    )
  ) {
    throw new Error(
      `Portable flow checker rejected the batch: ${
        reply?.error?.code ?? "invalid_reply"
      }`,
    );
  }
  return reply.verdicts;
}

export function flowReport(
  plan: Plan,
  compiler: Lowering,
  fallback: ts.Node,
  check: CheckFlows,
): { sites: FlowSite[]; diagnostics: FlowDiagnostic[] } {
  const labels: Clauses[] = [];
  const byLabel = new Map<string, number>();
  const sites: Site[] = [];
  const dynamic: Term = { kind: "dynamic" };

  function declare(clauses: Clauses): Term {
    const key = JSON.stringify(clauses);
    let policy = byLabel.get(key);
    if (policy === undefined) {
      policy = labels.length;
      byLabel.set(key, policy);
      labels.push(clauses);
    }
    return { kind: "declared", policy };
  }

  function fieldRead(
    table: string,
    field: string,
    kind: Part,
    node: ts.Node,
    declared: Term[],
    influences: Influence[],
  ) {
    const floor = compiler.fieldPolicies.get(table)?.get(field)?.floor;
    if (!floor?.length) return;
    declared.push(declare(floor));
    influences.push({
      ...location(node),
      kind,
      read: `${table}.${field}`,
      declaredFloor: floor,
    });
  }

  function inspect(
    expr: Expr,
    kind: Part,
    fallback: ts.Node,
    declared: Term[],
    influences: Influence[],
    locals: readonly Expr[],
    iteration?: string,
    rowUse: "projection" | "count" | "aggregate" = "projection",
  ) {
    if (!expr || typeof expr !== "object") return;
    if (!Array.isArray(expr) && typeof expr.$ === "string") {
      if (expr.$ === "local" && typeof expr.slot === "number") {
        inspect(
          locals[expr.slot],
          kind,
          fallback,
          declared,
          influences,
          locals,
          iteration,
        );
        return;
      }
      if (expr.$ === "item" && iteration && typeof expr.field === "string") {
        inspect(
          { $: "get", table: iteration, field: expr.field },
          kind,
          fallback,
          declared,
          influences,
          locals,
        );
        return;
      }
      if (
        ["count", "groupCount", "max", "numberSum", "rollup"].includes(expr.$)
      ) {
        const rows = expr.rows;
        if (
          rows && typeof rows === "object" && !Array.isArray(rows) &&
          rows.$ === "rows" && typeof rows.table === "string"
        ) {
          const node = compiler.flowReads.get(expr) ?? fallback;
          const counting = expr.$ === "count" || expr.$ === "groupCount";
          inspect(
            rows,
            kind,
            node,
            declared,
            influences,
            locals,
            iteration,
            counting ? "count" : "aggregate",
          );
          const fields = expr.$ === "rollup"
            ? [
              expr.key,
              expr.tie,
              ...(Array.isArray(expr.totals) ? expr.totals : []),
            ]
            : [expr.field];
          for (const field of fields) {
            if (typeof field === "string") {
              fieldRead(
                rows.table,
                field,
                counting ? "count" : kind,
                node,
                declared,
                influences,
              );
            }
          }
          return;
        }
      }
      if (expr.$ === "rows" && typeof expr.table === "string") {
        const name = expr.table;
        const origin = compiler.flowReads.get(expr) ?? fallback;
        const membership = rowUse === "count" ? "count" : "membership";
        if (
          expr.where && typeof expr.where === "object" &&
          !Array.isArray(expr.where)
        ) {
          for (const field of Object.keys(expr.where)) {
            const node = compiler.flowPredicates.get(expr.where)?.get(field) ??
              origin;
            fieldRead(name, field, membership, node, declared, influences);
          }
        }
        const ref = expr.requireKey;
        if (
          ref && typeof ref === "object" && !Array.isArray(ref) &&
          typeof ref.field === "string"
        ) {
          const node = compiler.flowReferences.get(ref) ?? origin;
          fieldRead(name, ref.field, membership, node, declared, influences);
          if (typeof ref.table === "string") {
            influences.push({
              ...location(node),
              kind: membership,
              read: ref.table,
            });
          }
        }
        if (rowUse === "projection" || expr.limit !== undefined) {
          for (const column of Array.isArray(expr.sort) ? expr.sort : []) {
            if (
              column && typeof column === "object" && !Array.isArray(column) &&
              typeof column.field === "string"
            ) {
              fieldRead(
                name,
                column.field,
                "order",
                compiler.flowOrderKeys.get(column) ?? origin,
                declared,
                influences,
              );
            }
          }
        }
        if (rowUse === "projection") {
          const fields = Array.isArray(expr.project)
            ? expr.project
            : Object.keys(plan.tables[name]?.fields ?? {});
          for (const field of fields) {
            if (typeof field === "string") {
              fieldRead(name, field, kind, origin, declared, influences);
            }
          }
        }
      }
      const knownRead = typeof expr.table === "string";
      const field = knownRead && typeof expr.field === "string"
        ? expr.field
        : undefined;
      const floor = typeof expr.table === "string" && field
        ? compiler.fieldPolicies.get(expr.table)?.get(field)?.floor
        : undefined;
      switch (expr.$) {
        case "count":
        case "groupCount":
        case "numberSum":
        case "add":
        case "sub":
        case "mul":
        case "rem":
        case "lt":
        case "eq":
        case "not":
        case "if":
        case "key":
        case "max":
        case "map":
        case "item":
        case "sort":
        case "stringLength":
        case "stringMatch":
          break;
        case "arrayIncludes": {
          // The membership opcode stores its source inline, without an input or local child.
          const source: Expr = typeof expr.slot === "number"
            ? { $: "local", slot: expr.slot }
            : { $: "input", path: expr.path };
          inspect(
            source,
            kind,
            fallback,
            declared,
            influences,
            locals,
            iteration,
          );
          break;
        }
        case "arrayJoin":
        case "stringSplit":
        case "arrayLength":
        case "arrayIndex":
        case "arraySome":
        case "arrayMap":
        case "arrayFilter":
        case "arrayEvery":
        case "stringSlice":
        case "stringSubstring":
        case "numberBits":
        case "numberMath":
        case "stringAccess":
        case "trimStart":
        case "trimEnd":
        case "textJoin":
        case "trim":
          break;
        default: {
          const position = location(compiler.flowReads.get(expr) ?? fallback);
          influences.push({
            ...position,
            kind: expr.$ === "quantify" ? "membership" : kind,
            read: knownRead
              ? [expr.table, field].filter(Boolean).join(".")
              : expr.$ === "arg"
              ? `argument ${expr.name}`
              : expr.$,
            ...(floor?.length ? { declaredFloor: floor } : {}),
          });
          if (floor?.length) declared.push(declare(floor));
          break;
        }
      }
    }
    for (const value of Object.values(expr)) {
      inspect(value, kind, fallback, declared, influences, locals, iteration);
    }
  }

  function stepList(
    event: string,
    instructions: Instruction[],
    inherited: Expr[],
    path: string,
    outerLocals: readonly Expr[] = [],
    iteration?: string,
  ) {
    const guards = [...inherited];
    const locals = [...outerLocals];
    for (const [index, instruction] of instructions.entries()) {
      const id = `${path}${index}`;
      if (instruction.op === "eachInput") {
        stepList(
          event,
          instruction.steps,
          [...guards, instruction.source],
          `${id}/each/`,
          locals,
        );
        guards.push(instruction.source);
        continue;
      }
      if (instruction.op === "each") {
        const source = {
          $: "count",
          rows: { $: "rows", table: instruction.table },
        };
        stepList(
          event,
          instruction.steps,
          [...guards, source],
          `${id}/each/`,
          locals,
          instruction.table,
        );
        guards.push(source);
        continue;
      }
      if (instruction.op === "capture") {
        // Reaching a later write also observes that this initializer succeeded.
        guards.push(instruction.value);
        locals.push(instruction.value);
        continue;
      }
      if (instruction.op === "require") {
        guards.push(instruction.test);
        continue;
      }
      if (instruction.op === "if") {
        const nested = [...guards, instruction.test];
        stepList(
          event,
          instruction.then,
          nested,
          `${id}/then/`,
          locals,
          iteration,
        );
        stepList(
          event,
          instruction.else,
          nested,
          `${id}/else/`,
          locals,
          iteration,
        );
        // A branch can refuse before control reaches a later statement.
        guards.push(instruction.test);
        continue;
      }
      const node = compiler.flowSites.get(instruction) ?? fallback;
      const write = instruction.op === "put";
      const fields = write
        ? Object.entries(instruction.fields)
        : [["", null]] as const;
      for (const [field, value] of fields) {
        const declared: Term[] = [];
        const influences: Influence[] = [];
        const table = instruction.op === "schedule"
          ? instruction.sink
          : instruction.table;
        const target = field ? `${table}.${field}` : table;
        if (write) {
          inspect(
            value,
            "value",
            node,
            declared,
            influences,
            locals,
            iteration,
          );
        }
        if (instruction.op === "schedule") {
          inspect(
            instruction.payload,
            "value",
            node,
            declared,
            influences,
            locals,
            iteration,
          );
        } else {
          inspect(
            instruction.key,
            "destination",
            node,
            declared,
            influences,
            locals,
            iteration,
          );
          if (instruction.when !== undefined) {
            inspect(
              instruction.when,
              "control",
              node,
              declared,
              influences,
              locals,
              iteration,
            );
          }
        }
        for (const guard of guards) {
          inspect(
            guard,
            "control",
            node,
            declared,
            influences,
            locals,
            iteration,
          );
        }
        const policy = write
          ? compiler.fieldPolicies.get(table)?.get(field)
          : undefined;
        const destination = policy?.ceiling !== undefined
          ? [declare(policy.floor), declare(policy.ceiling)]
          : [dynamic];
        const runtimeDestination = write &&
          (plan.tables[table].read !== "all" ||
            plan.tables[table].write !== "writer");
        sites.push({
          node,
          event,
          instruction: id,
          target,
          influences,
          ceiling: policy?.ceiling === undefined
            ? undefined
            : [...policy.floor, ...policy.ceiling],
          declared: { source: declared, destination },
          effective: {
            source: influences.length ? [...declared, dynamic] : declared,
            destination: runtimeDestination
              ? [...destination, dynamic]
              : destination,
          },
        });
      }
      const prior = { $: "preceding write completion" };
      compiler.flowReads.set(prior, node);
      guards.push(prior);
    }
  }
  for (const [event, instructions] of Object.entries(plan.events)) {
    stepList(event, instructions, [], "");
  }
  const view = plan.view as Record<string, Expr>;
  for (const [name, { node, policy }] of compiler.flowOutputs) {
    const declared: Term[] = [];
    const influences: Influence[] = [];
    inspect(view[name], "value", node, declared, influences, []);
    const ceiling = policy.ceiling === undefined
      ? undefined
      : [...policy.floor, ...policy.ceiling];
    const sink = ceiling === undefined ? [dynamic] : [declare(ceiling)];
    sites.push({
      node,
      event: "view",
      instruction: name,
      target: `output.${name}`,
      output: true,
      influences,
      ceiling,
      declared: { source: declared, destination: sink },
      effective: {
        source: influences.length ? [...declared, dynamic] : declared,
        destination: sink,
      },
    });
  }
  const output: FlowSite[] = [];
  const diagnostics: FlowDiagnostic[] = [];
  for (let start = 0; start < sites.length; start += 64) {
    const batch = sites.slice(start, start + 64);
    const results = verdicts(batch, labels, check);
    for (const [index, site] of batch.entries()) {
      const declaredVerdict = results[2 * index];
      const verdict = results[2 * index + 1];
      output.push({
        ...location(site.node),
        event: site.event,
        instruction: site.instruction,
        target: site.target,
        influences: site.influences,
        declaredVerdict,
        verdict,
      });
      if (declaredVerdict === "refused") {
        const floor = site.influences.flatMap(({ declaredFloor }) =>
          declaredFloor ?? []
        );
        const describe = (clauses: Clauses) =>
          clauses.length
            ? clauses.map((clause) =>
              "(" + clause.map((atom) => atom.user).join(" or ") + ")"
            ).join(" and ")
            : "public";
        const read = site.influences.find(({ declaredFloor }) => declaredFloor);
        diagnostics.push({
          ...location(site.node),
          code: "DeclaredFlowRefused",
          severity: verdict === "refused" ? "error" : "notice",
          message: `The declared flow to ${site.target} is refused` +
            (read
              ? ` from ${
                site.output ? read.kind + " reading " : ""
              }${read.read} at ${read.file}:${read.line}:${read.column}`
              : "") +
            (site.ceiling
              ? ` (source audience ${describe(floor)}, ${
                site.output ? "output" : "write"
              } ceiling ${describe(site.ceiling)})`
              : "") +
            (site.output
              ? ". Compute the output from inputs its readers can see."
              : ". Use a write ceiling with the source's reader constraints, or compute the write from public inputs."),
        });
      }
    }
  }
  return { sites: output, diagnostics };
}
