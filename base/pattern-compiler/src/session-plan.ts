/** Splits a compiled pattern into durable and tab-local stages. */

import type { Expr, Instruction, Plan } from "./lower.ts";
import { FieldLockError } from "./field-lock.ts";

interface Transfer {
  relation: string;
  fallback: string;
}

type Stages = {
  host: object;
  client: Plan;
  inputs: string[];
  transfers?: Record<string, Transfer>;
};

export function splitSessionPlan(
  plan: Plan,
  relations: readonly string[],
): Stages | undefined {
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
  const transfers: Record<string, Transfer> = Object.create(null);
  for (const [name, steps] of Object.entries(plan.events)) {
    const affected = writes(steps);
    const local = affected.some((name) => sessionTables.has(name));
    const durable = affected.some((name) => !sessionTables.has(name));
    if (local && durable) {
      const clear = steps.at(-1);
      if (
        !clear || clear.op !== "put" || clear.when !== undefined ||
        !sessionTables.has(clear.table) ||
        plan.tables[clear.table].fields.value !== "string" ||
        clear.fields.value !== "" || Object.keys(clear.fields).length !== 1 ||
        plan.eventInputs?.[name]
      ) {
        return fail("End a mixed send with one unconditional text-draft clear");
      }
      let fallback: string | undefined;
      const replaceRead = (value: unknown): unknown => {
        if (Array.isArray(value)) return value.map(replaceRead);
        if (value === null || typeof value !== "object") return value;
        const record = value as Record<string, unknown>;
        if (record.$ === "arg") {
          return fail(
            "Use only the declared session draft as input to this send",
          );
        }
        if (
          record.$ === "if" && typeof record.else === "string" &&
          JSON.stringify(record.test) === JSON.stringify({
              $: "exists",
              table: clear.table,
              key: { $: "actor" },
            }) &&
          JSON.stringify(record.then) === JSON.stringify({
              $: "get",
              table: clear.table,
              key: { $: "actor" },
              field: "value",
            })
        ) {
          if (fallback !== undefined && fallback !== record.else) {
            return fail("Use one default for a submitted session draft");
          }
          fallback = record.else;
          return { $: "arg", name: "$session" };
        }
        return Object.fromEntries(
          Object.entries(record).map(([key, value]) => [
            key,
            replaceRead(value),
          ]),
        );
      };
      const effects = replaceRead(steps.slice(0, -1)) as Instruction[];
      if (
        fallback === undefined || mentions(effects, (table) =>
          sessionTables.has(table)) ||
        JSON.stringify(clear.key) !== '{"$":"actor"}'
      ) {
        return fail("Read and clear one session draft in the mixed send");
      }
      transfers[name] = { relation: clear.table, fallback };
      localEvents[name] = [clear];
      durableEvents[name] = effects;
      continue;
    }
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
    ...(Object.keys(transfers).length ? { transfers } : {}),
  };
}

function fail(message: string): never {
  throw new FieldLockError(message);
}
