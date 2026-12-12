/** Lowers the server's analyzed virtual modules without resolving user paths on disk. */

import {
  compilePatternSource,
  parsePlanLock,
  serializePlanLock,
} from "@commonfabric/pattern-compiler";

interface Input {
  entry: string;
  modules: Record<string, string>;
  lock: unknown;
  lock_mode: "Check" | "Init" | "Update";
}

const input: Input = await new Response(Deno.stdin.readable).json();
const result = compilePatternSource(input.modules, input.entry, {
  lock: input.lock === null
    ? undefined
    : parsePlanLock(JSON.stringify(input.lock)),
  updateLock: input.lock_mode !== "Check",
});
if (!result.accepted) {
  console.log(
    JSON.stringify(
      result.diagnostics.filter((d) => d.severity === "error").map((d) => ({
        file: d.file.replace(/^\//, ""),
        line: d.start.line,
        column: d.start.column,
        rule: d.rule,
        severity: "Error",
        message: d.message,
      })),
    ),
  );
} else if (result.children.size) {
  // PlanEmitter installs one verified executable per offer.
  console.log(JSON.stringify([{
    file: input.entry,
    line: 1,
    column: 1,
    rule: "PLAN-7",
    severity: "Error",
    message: "This server requires a single executable per save.",
  }]));
} else {
  console.log(JSON.stringify(serializePlanLock(result.lock)));
  await new Response(result.planBytes).body!.pipeTo(Deno.stdout.writable);
}
