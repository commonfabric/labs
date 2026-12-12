/** Inventories direct dependencies on cell runtime packages in production code. */

import { walk } from "@std/fs/walk";
import { fromFileUrl, relative } from "@std/path";

import { extractSpecifiers } from "../../../tasks/check-package-cycles.ts";

const root = fromFileUrl(new URL("../../../", import.meta.url));
const migrated = new Set([
  "cf-button",
  "cf-drag-source",
  "cf-drop-zone",
  "cf-checkbox",
  "cf-input",
  "cf-select",
  "cf-textarea",
  "cf-vstack",
  "cf-hstack",
  "cf-iframe",
  "cf-markdown",
]);
const removal =
  /\/(?:cf-(?:cell-link|cell-context|piece-menu|render)\/|(?:cell-controller|legacy-(?:fields|iframe|markdown)|cell-event-target|PieceList)\.ts$)/;
/** Lists every matching source file, failing on a workload regression. */
export async function inventory() {
  const result: Record<string, string[]> = {};
  const errors: string[] = [];
  for (const pkg of ["ui", "shell"]) {
    const remove: string[] = [];
    const remaining: string[] = [];
    for await (
      const file of walk(root + "/runtime/" + pkg + "/src", {
        includeDirs: false,
        exts: [".ts", ".tsx", ".js", ".jsx", ".mjs"],
      })
    ) {
      const path = relative(root, file.path);
      if (/\.test\.|\/(?:test|test-utils|fixtures)\//.test(path)) continue;
      const source = await Deno.readTextFile(file.path);
      const findings = extractSpecifiers(source).filter((specifier) =>
        /(?:^|\/)(?:runner|runtime-client|html)(?:\/|$)/.test(specifier)
      );
      if (!findings.length) continue;
      if (path.split("/").some((name) => migrated.has(name))) {
        errors.push(path + " imports " + findings.join(", "));
      }
      (removal.test(path) ? remove : remaining).push(path);
    }
    result[pkg + " cell-only for M11 removal"] = remove.sort();
    result[pkg + " remaining to migrate"] = remaining.sort();
  }
  if (errors.length) throw new Error(errors.join("\n"));
  return result;
}

if (import.meta.main) {
  const result = await inventory();
  console.log("Workload components checked", ...migrated);
  for (const [group, files] of Object.entries(result)) {
    console.log(group, files.length);
    for (const path of files) console.log(" ", path);
  }
}
