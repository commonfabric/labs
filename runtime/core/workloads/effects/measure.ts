/**
 * Runs the native effects workload and prints its JSON record before checking
 * the physical SQLite limit. Run with `deno run --allow-run=cargo measure.ts`.
 */

import { isPlainObject } from "@commonfabric/js-values/types";

const command = new Deno.Command("cargo", {
  cwd: import.meta.dirname,
  args: [
    "test",
    "--locked",
    "-p",
    "commonfabric-core-workloads",
    "--test",
    "effects-workload",
    "--",
    "--nocapture",
  ],
  stderr: "inherit",
});
const { success, stdout } = await command.output();
const output = new TextDecoder().decode(stdout);
const record = output.match(/^\{[\s\S]*?^\}$/m)?.[0];
if (!success || !record) {
  console.error(output);
  throw new Error("The effects workload did not produce a successful run");
}
console.log(record);
const report: unknown = JSON.parse(record);
if (!isPlainObject(report) || !isPlainObject(report.dialog)) {
  throw new Error("Missing dialog figures");
}
for (const name of ["stream", "restart"]) {
  const response = report.dialog[name];
  if (!isPlainObject(response) || response.commits_per_response !== 1) {
    throw new Error("Expected one SQLite transaction per streaming response");
  }
}
