/** Checks the runnable row-pattern source tree with the row compiler. */

import { compilePattern } from "@commonfabric/pattern-compiler";
import { parseFieldLock } from "@commonfabric/pattern-compiler/field-lock";
import { join } from "@std/path";
import { REPO_ROOT, ROW_PATTERNS_DIR } from "./pattern-files.ts";

const root = join(REPO_ROOT, ROW_PATTERNS_DIR);
const files = ["playable", "samples"].flatMap((name) => {
  const directory = join(root, name);
  const sources = [...Deno.readDirSync(directory)]
    .filter((entry) =>
      entry.isFile && /\.tsx?$/.test(entry.name) &&
      !entry.name.endsWith(".child.tsx")
    )
    .map((entry) => join(directory, entry.name)).sort();
  if (!sources.length) {
    throw new Error(`No runnable row sources in ${directory}`);
  }
  return sources;
});

let failures = 0;
for (const file of files) {
  const lock = parseFieldLock(
    JSON.parse(Deno.readTextFileSync(file.replace(/\.tsx?$/, ".lock.json"))),
  );
  const result = compilePattern(file, lock);
  if (result.ok) continue;
  failures++;
  for (const diagnostic of result.diagnostics) {
    console.error(
      `${diagnostic.file}:${diagnostic.line}:${diagnostic.column} ${diagnostic.code} ${diagnostic.message}`,
    );
  }
}
console.log(
  `Compiled ${files.length - failures}/${files.length} sources in ${root}`,
);
if (failures) Deno.exit(1);
