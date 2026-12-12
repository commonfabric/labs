/** Collects and compiles source for the TypeScript build mode. */

import { dirname, resolve } from "@std/path";

import {
  collectImportSpecifiers,
  TARGET,
} from "@commonfabric/js-compiler/typescript";
import {
  compilePatternSource,
  serializePlanLock,
} from "@commonfabric/pattern-compiler";

import type { BrowserArtifact } from "./browser-artifact.ts";

/** Reads local dependencies using the compiler's source file candidates. */
function sources(entry: string) {
  const files = new Map<string, string>();
  function visit(path: string) {
    if (files.has(path)) return;
    const source = Deno.readTextFileSync(path);
    files.set(path, source);
    for (
      const specifier of collectImportSpecifiers({
        name: path,
        contents: source,
      }, TARGET)
    ) {
      if (!specifier.startsWith(".")) continue;
      const base = resolve(dirname(path), specifier);
      for (const suffix of ["", ".ts", ".tsx", "/index.ts", "/index.tsx"]) {
        const file = base + suffix;
        try {
          if (!Deno.statSync(file).isFile) continue;
        } catch (error) {
          if (error instanceof Deno.errors.NotFound) continue;
          throw error;
        }
        visit(file);
        break;
      }
    }
  }
  visit(entry);
  return Object.fromEntries(files);
}

/** Emits the root lock and debug frame for a module and its dependencies. */
export async function compileTypescript(
  entry: string,
  output: string,
  pattern?: string,
) {
  const path = resolve(entry);
  const result = compilePatternSource(sources(path), path, { pattern });
  for (const { file, start, severity, rule, message } of result.diagnostics) {
    console.error(
      `${file}:${start.line}:${start.column} ${severity} ${rule}: ${message}`,
    );
  }
  if (!result.accepted) throw new Error("Pattern compilation failed");
  await Deno.writeFile(resolve(output, "instance.debug"), result.debugBytes);
  await Deno.writeTextFile(
    resolve(output, "instance.lock"),
    serializePlanLock(result.lock),
  );
  return result satisfies BrowserArtifact;
}
