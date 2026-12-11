/** Checks the runnable row-pattern source tree with the row compiler. */

import { createPatternBatch } from "@commonfabric/pattern-compiler";
import { parseFieldLock } from "@commonfabric/pattern-compiler/field-lock";
import { dirname, join } from "@std/path";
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

const compile = createPatternBatch();
let failures = 0;
const missingLocks: string[] = [];
const modules = new Set<string>();
for (const file of files) {
  const lockPath = file.replace(/\.tsx?$/, ".lock.json");
  let lockText: string;
  try {
    lockText = Deno.readTextFileSync(lockPath);
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
    missingLocks.push(file);
    continue;
  }
  const lock = parseFieldLock(JSON.parse(lockText));
  const result = compile(file, lock);
  if (result.ok) {
    for (const name of Object.keys(result.sourceModules ?? {})) {
      modules.add(join(dirname(file), name));
    }
    continue;
  }
  failures++;
  for (const diagnostic of result.diagnostics) {
    console.error(
      `${diagnostic.file}:${diagnostic.line}:${diagnostic.column} ${diagnostic.code} ${diagnostic.message}`,
    );
  }
}
let bundled = 0;
for (const file of missingLocks) {
  if (modules.has(file)) {
    bundled++;
    continue;
  }
  failures++;
  console.error(`Missing field lock for ${file}`);
}
const entries = files.length - bundled;
console.log(`Compiled ${entries - failures}/${entries} sources in ${root}`);
if (failures) Deno.exit(1);
