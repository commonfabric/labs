/** Explicit input declarations for newly authored plans. The native verifier
 * checks this declaration independently after lowering the wire operations. */

import type { Expr, Plan } from "./lower.ts";

export function viewInputs(plan: Plan) {
  const relations: Record<string, "public" | "issuer" | "actorKey"> = Object
    .create(null);
  let timeBucket = false;
  let request = false;
  let viewer = false;

  function add(table: Expr | undefined) {
    if (typeof table !== "string" || !Object.hasOwn(plan.tables, table)) {
      throw new Error("A view must read a declared relation");
    }
    const access = plan.tables[table].read;
    relations[table] = access === "all"
      ? "public"
      : access === "issuer"
      ? "issuer"
      : "actorKey";
    viewer ||= access !== "all";
  }

  function visit(expr: Expr) {
    if (Array.isArray(expr)) {
      expr.forEach(visit);
    } else if (expr && typeof expr === "object") {
      switch (expr.$) {
        case "summarizeRows":
        case "joinRows":
          for (const input of [expr.left, expr.right]) {
            if (input && typeof input === "object" && !Array.isArray(input)) {
              add(input.table);
            }
          }
          break;
        case "rows": {
          if (
            expr.requireKey && typeof expr.requireKey === "object" &&
            !Array.isArray(expr.requireKey)
          ) {
            add(expr.requireKey.table);
          }
          add(expr.table);
          break;
        }
        case "get":
        case "exists":
        case "findKey":
        case "nearest":
        case "quantify":
        case "flatMapRows":
          add(expr.table);
          break;
        case "utcDay":
          timeBucket = true;
          break;
        case "time":
        case "arg":
        case "eventId":
          request = true;
          break;
        case "actor":
          viewer = true;
          break;
      }
      Object.values(expr).forEach(visit);
    }
  }

  Object.values(plan.view).forEach(visit);
  return { relations, timeBucket, request, viewer };
}
