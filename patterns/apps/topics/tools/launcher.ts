/** Selects the Topics client for this task. */

import { join, resolve } from "@std/path";

const target = Deno.env.get("TOPICS_LABS_ROOT");
if (target) {
  const original = Deno.env.get("INIT_CWD") ?? Deno.cwd();
  const root = resolve(original, target);
  let config: string | undefined;
  for (const name of ["deno.jsonc", "deno.json"]) {
    const path = join(root, name);
    try {
      if ((await Deno.stat(path)).isFile) {
        config = path;
        break;
      }
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
    }
  }
  if (config === undefined) {
    console.error(`TOPICS_LABS_ROOT has no Deno config: ${root}`);
    Deno.exit(1);
  }
  const child = new Deno.Command(Deno.execPath(), {
    args: [
      "task",
      "-q",
      "--config",
      config,
      "--cwd",
      root,
      "topics",
      ...Deno.args,
    ],
    cwd: original,
    env: { TOPICS_LABS_ROOT: "" },
    stdin: "inherit",
    stdout: "inherit",
    stderr: "inherit",
  }).spawn();
  Deno.exit((await child.status).code);
}
// deno-lint-ignore cf-imports/no-inline-module-import -- A redirect does not load the local client.
const { runCli } = await import("./topics.ts");
await runCli();
