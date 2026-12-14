/** Runs the harness CLI with the process arguments. */

import { runCfHarnessCli } from "./cli.ts";

if (import.meta.main) {
  Deno.exit(await runCfHarnessCli(Deno.args));
}
