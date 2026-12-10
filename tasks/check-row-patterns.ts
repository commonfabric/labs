/** Checks the runnable row-pattern source tree with the row compiler. */

import { compilePattern } from "@commonfabric/pattern-compiler";
import { join } from "@std/path";
import { REPO_ROOT, ROW_PATTERNS_DIR } from "./pattern-files.ts";

const directory = join(REPO_ROOT, ROW_PATTERNS_DIR, "playable");
const files = [...Deno.readDirSync(directory)]
  .filter((entry) => entry.isFile && entry.name.endsWith(".ts"))
  .map((entry) => join(directory, entry.name)).sort();
if (!files.length) throw new Error(`No playable row sources in ${directory}`);

let failures = 0;
for (const file of files) {
  const result = compilePattern(file);
  if (result.ok) continue;
  failures++;
  for (const diagnostic of result.diagnostics) {
    console.error(
      `${diagnostic.file}:${diagnostic.line}:${diagnostic.column} ${diagnostic.code} ${diagnostic.message}`,
    );
  }
}
console.log(
  `Compiled ${files.length - failures}/${files.length} sources in ${directory}`,
);
if (failures) Deno.exit(1);
