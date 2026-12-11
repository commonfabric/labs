/** Derives local ordered membership from verified append and view expressions. */

import type { Expr, Instruction, Plan } from "./lower.ts";

export type Collections = Record<
  string,
  { orderField: string; parentField?: string }
>;

function record(value: Expr): Record<string, Expr> | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value
    : undefined;
}

function operation(value: Expr, tag: string): Record<string, Expr> | undefined {
  const item = record(value);
  return item?.$ === tag ? item : undefined;
}

type Write = Extract<Instruction, { op: "put" | "delete" }>;

function* writes(instructions: Instruction[]): Generator<Write> {
  for (const step of instructions) {
    if (step.op === "put" || step.op === "delete") yield step;
    if (step.op === "each" || step.op === "eachInput") {
      yield* writes(step.steps);
    }
    if (step.op === "if") {
      yield* writes(step.then);
      yield* writes(step.else);
    }
  }
}

function appendField(
  step: Extract<Instruction, { op: "put" }>,
  plan: Plan,
): string | undefined {
  const key = operation(step.key, "key");
  const parts = key?.parts;
  if (
    !Array.isArray(parts) || parts.length !== 2 ||
    !operation(parts[0], "actor") || !operation(parts[1], "eventId")
  ) {
    return undefined;
  }
  const fields = Object.entries(step.fields).filter(([name, expression]) => {
    if (plan.tables[step.table].fields[name] !== "integer") return false;
    const add = operation(expression, "add");
    if (!add || add.right !== 1) return false;
    const max = operation(add.left, "max");
    const rows = max && operation(max.rows, "rows");
    return max?.field === name && rows?.table === step.table &&
      Object.keys(rows).length === 2;
  });
  return fields.length === 1 ? fields[0][0] : undefined;
}

/** Locks the order of appends and updates that preserve the same row's position. */
export function deriveAppendCollections(
  plan: Plan,
  rowLinks: ReadonlyMap<string, string> = new Map(),
): Collections {
  const candidates = new Map<string, Write[]>();
  for (const instructions of Object.values(plan.events)) {
    for (const step of writes(instructions)) {
      const steps = candidates.get(step.table) ?? [];
      steps.push(step);
      candidates.set(step.table, steps);
    }
  }
  const collections: [string, { orderField: string; parentField?: string }][] =
    [];
  for (const [table, steps] of candidates) {
    const field = steps.flatMap((step) => {
      const order = step.op === "put" ? appendField(step, plan) : undefined;
      return order ? [order] : [];
    })[0];
    if (Object.keys(plan.initial[table] ?? {}).length || field === undefined) {
      continue;
    }
    const parentField = rowLinks.get(table);
    const retainsPosition = steps.every((step) => {
      if (step.op !== "put") return false;
      if (appendField(step, plan) === field) return true;
      const key = operation(step.key, "arg");
      return !!key &&
        [field, ...(parentField ? [parentField] : [])].every((name) => {
          const previous = operation(step.fields[name], "get");
          return previous?.table === table && previous.field === name &&
            operation(previous.key, "arg")?.name === key.name;
        });
    });
    if (!retainsPosition) continue;
    const observed = Object.values(plan.view).some((part) => {
      const view = operation(part, "rows");
      if (
        view?.table !== table || !Array.isArray(view.sort) ||
        view.sort.length !== 1
      ) return false;
      const order = record(view.sort[0]);
      return order?.field === field && !order.desc;
    });
    if (observed) {
      collections.push([
        table,
        { orderField: field, ...(parentField ? { parentField } : {}) },
      ]);
    }
  }
  return Object.fromEntries(collections);
}
