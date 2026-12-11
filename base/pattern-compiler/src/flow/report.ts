/** Builds diagnostic-only label pairs for the portable flow checker. */

import type ts from "typescript";
import type { Expr, Instruction, Lowering, Plan } from "../lower.ts";
import type { Clauses } from "./policies.ts";

export type Verdict = "allowed" | "refused" | "not_static";
export type CheckFlows = (frame: Uint8Array) => Uint8Array;

type Term = { kind: "declared"; policy: number } | { kind: "dynamic" };
type Part = "value" | "destination" | "control";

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
  severity: "warning" | "error";
  message: string;
}

interface Pair {
  source: Term[];
  destination: Term[];
}

interface Site {
  location: Location;
  event: string;
  instruction: string;
  target: string;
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
  pairs: Pair[],
  labels: Clauses[],
  check: CheckFlows,
): Verdict[] {
  const request = JSON.stringify({
    version: 1,
    policies: labels.map((confidentiality) => ({
      kind: "confidentiality_only",
      confidentiality,
    })),
    pairs,
  });
  const reply = JSON.parse(
    new TextDecoder("utf-8", { fatal: true }).decode(
      check(new TextEncoder().encode(request)),
    ),
  );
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

  function inspect(
    expr: Expr,
    kind: Part,
    fallback: ts.Node,
    declared: Term[],
    influences: Influence[],
  ) {
    if (!expr || typeof expr !== "object") return;
    if (!Array.isArray(expr) && typeof expr.$ === "string") {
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
        case "add":
        case "eq":
        case "not":
        case "if":
        case "key":
        case "max":
        case "map":
        case "item":
        case "sort":
        case "trim":
          break;
        default: {
          const position = location(compiler.flowReads.get(expr) ?? fallback);
          influences.push({
            ...position,
            kind,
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
      inspect(value, kind, fallback, declared, influences);
    }
  }

  function stepList(
    event: string,
    instructions: Instruction[],
    inherited: Expr[],
    path: string,
  ) {
    const guards = [...inherited];
    for (const [index, instruction] of instructions.entries()) {
      const id = `${path}${index}`;
      if (instruction.op === "require") {
        guards.push(instruction.test);
        continue;
      }
      if (instruction.op === "if") {
        const nested = [...guards, instruction.test];
        stepList(event, instruction.then, nested, `${id}/then/`);
        stepList(event, instruction.else, nested, `${id}/else/`);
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
        if (write) inspect(value, "value", node, declared, influences);
        if (instruction.op === "schedule") {
          inspect(instruction.payload, "value", node, declared, influences);
        } else {
          inspect(instruction.key, "destination", node, declared, influences);
          if (instruction.when !== undefined) {
            inspect(instruction.when, "control", node, declared, influences);
          }
        }
        for (const guard of guards) {
          inspect(guard, "control", node, declared, influences);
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
          location: location(node),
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
  const output: FlowSite[] = [];
  const diagnostics: FlowDiagnostic[] = [];
  for (let start = 0; start < sites.length; start += 64) {
    const batch = sites.slice(start, start + 64);
    const results = verdicts(
      batch.flatMap((site) => [site.declared, site.effective]),
      labels,
      check,
    );
    for (const [index, site] of batch.entries()) {
      const declaredVerdict = results[2 * index];
      const verdict = results[2 * index + 1];
      output.push({
        ...site.location,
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
          ...site.location,
          code: "DeclaredFlowRefused",
          severity: verdict === "refused" ? "error" : "warning",
          message: `The declared flow to ${site.target} is refused` +
            (read
              ? ` from ${read.read} at ${read.file}:${read.line}:${read.column}`
              : "") +
            (site.ceiling
              ? ` (source audience ${describe(floor)}, write ceiling ${
                describe(site.ceiling)
              })`
              : "") +
            ". Use a write ceiling with the source's reader constraints, or compute the write from public inputs.",
        });
      }
    }
  }
  return { sites: output, diagnostics };
}
