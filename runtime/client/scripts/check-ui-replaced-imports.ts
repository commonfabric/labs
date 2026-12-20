/** Inventories direct dependencies on cell runtime packages in production code. */

import { walk } from "@std/fs/walk";
import { fromFileUrl, relative } from "@std/path";

import { extractSpecifiers } from "../../../tasks/check-package-cycles.ts";

const root = fromFileUrl(new URL("../../../", import.meta.url));
/** Fails on any direct import of a Cell runtime package in a row host. */
export async function inventory() {
  const errors: string[] = [];
  for (const pkg of ["ui/src", "shell/src", "lib-shell/src", "fuse"]) {
    for await (
      const file of walk(root + "/runtime/" + pkg, {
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
      if (findings.length) {
        errors.push(path + " imports " + findings.join(", "));
      }
    }
  }
  if (errors.length) throw new Error(errors.join("\n"));
}

if (import.meta.main) {
  await inventory();
  console.log("No Cell runtime imports in the row hosts.");
}
