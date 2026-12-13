/** Selects a delegated row run before starting any legacy session. */

import { runCfHarnessCli } from "./cli.ts";
import { runRowHarness } from "./row-adapter/cli.ts";

if (import.meta.main) {
  if (Deno.args[0] === "--backend" && Deno.args[1] === "row") {
    if (Deno.args.length !== 3) {
      throw new Error("Usage: --backend row <run.json>");
    }
    await runRowHarness(Deno.args[2]);
  } else {
    Deno.exit(await runCfHarnessCli(Deno.args));
  }
}
