/** Splits a compiled pattern into durable and tab-local stages. */

import type { Expr, Instruction, Plan } from "./lower.ts";
import { FieldLockError } from "./field-lock.ts";

export function splitSessionPlan(
  plan: Plan,
  relations: readonly string[],
): { host: object; client: Plan; inputs: string[] } | undefined {
  if (!relations.length) return undefined;
  const sessionTables = new Set(relations);
  const publicTables = Object.fromEntries(
    Object.entries(plan.tables).filter(([name]) => !sessionTables.has(name)),
  );
  const inputs = Object.keys(publicTables).sort();
  if (!inputs.length) {
    return { host: { tables: {}, events: {}, view: {} }, client: plan, inputs };
  }
  if (
    inputs.some((name) =>
      publicTables[name].read !== "all" || publicTables[name].appendOrder ||
      name === "sessionDigest"
    )
  ) {
    return fail("Give the tab a plain public keyed relation");
  }
  if (relations.some((name) => Object.hasOwn(plan.initial, name))) {
    return fail("Declare a tab-local scalar default in its type");
  }
  const localEvents: Plan["events"] = Object.create(null);
  const durableEvents: Plan["events"] = Object.create(null);
  function writes(steps: Instruction[]): string[] {
    return steps.flatMap((step) => {
      switch (step.op) {
        case "put":
        case "delete":
          return [step.table];
        case "if":
          return [...writes(step.then), ...writes(step.else)];
        case "require":
        case "capture":
          return [];
        default:
          return fail("Use an ordinary row handler with a tab-local view");
      }
    });
  }
  function mentions(value: unknown, test: (table: string) => boolean): boolean {
    if (Array.isArray(value)) return value.some((item) => mentions(item, test));
    if (value === null || typeof value !== "object") return false;
    const record = value as Record<string, unknown>;
    return (typeof record.table === "string" && test(record.table)) ||
      Object.values(record).some((part) => mentions(part, test));
  }
  for (const [name, steps] of Object.entries(plan.events)) {
    const affected = writes(steps);
    const local = affected.some((name) => sessionTables.has(name));
    if (
      affected.length === 0 ||
      mentions(steps, (table) => sessionTables.has(table) !== local)
    ) {
      return fail(`Keep handler ${name} entirely in its declared scope`);
    }
    (local ? localEvents : durableEvents)[name] = steps;
  }
  const view: Record<string, Expr> = Object.fromEntries(inputs.map((table) => [
    table,
    { $: "rows", table, sort: [{ field: "$key" }], limit: 101 },
  ]));
  const eventInputs = Object.entries(plan.eventInputs ?? {});
  return {
    host: {
      tables: publicTables,
      initial: plan.initial,
      events: durableEvents,
      ...(plan.eventInputs
        ? {
          eventInputs: Object.fromEntries(
            eventInputs.filter(([key]) => Object.hasOwn(durableEvents, key)),
          ),
        }
        : {}),
      view,
    },
    client: {
      ...plan,
      initial: {},
      events: localEvents,
      ...(plan.eventInputs
        ? {
          eventInputs: Object.fromEntries(
            eventInputs.filter(([key]) => Object.hasOwn(localEvents, key)),
          ),
        }
        : {}),
    },
    inputs,
  };
}

function fail(message: string): never {
  throw new FieldLockError(message);
}
