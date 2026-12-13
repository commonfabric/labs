/** Command-line entry point for the offline corpus and native loopback matrix. */

import { surfaces } from "./conformance.test.ts";
import {
  check,
  runMatrix,
  vectorChecks,
  type Verdict,
  withDeployment,
} from "./mod.ts";

/** Keeps diagnostics with their row in both machine and terminal output. */
export function report(rows: readonly Verdict[], json: boolean) {
  if (json) return JSON.stringify({ rows }, null, 2);
  return rows.map(({ row, status, count, detail }) =>
    [
      status.toUpperCase().padEnd(7),
      row,
      count === undefined ? "" : "(" + count + ")",
      detail,
    ].filter(Boolean).join(" ")
  ).join("\n");
}

if (import.meta.main) {
  if (Deno.args.some((arg) => !["--offline", "--json"].includes(arg))) {
    throw new Error("Usage: runner.ts [--offline] [--json]");
  }
  const rows: Verdict[] = [];
  for (const [name, run] of Object.entries(vectorChecks)) {
    rows.push(await check("vectors/" + name, run));
  }
  if (!Deno.args.includes("--offline")) {
    const deployment = await check("deployment", async () => {
      const live = await withDeployment((d) => runMatrix(d, surfaces));
      for (const result of live) rows.push(result);
    });
    if (deployment.status === "fail") rows.push(deployment);
  }
  console.log(report(rows, Deno.args.includes("--json")));
  if (rows.some((r) => r.status !== "pass")) Deno.exitCode = 1;
}
