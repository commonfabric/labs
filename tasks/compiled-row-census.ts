/** Measures the row compiler against the same source set as cfcheck. */
import {
  compilePattern,
  createPatternBatch,
} from "@commonfabric/pattern-compiler";
import ts from "typescript";
import { resolve } from "@std/path";
import {
  collectAllPatternFiles,
  PATTERN_TREES,
  REPO_ROOT,
} from "./pattern-files.ts";

interface Body {
  start: number;
  end: number;
  codes: Set<string>;
}

export function assessModule(path: string, compile = compilePattern) {
  const file = resolve(REPO_ROOT, path);
  const source = ts.createSourceFile(
    file,
    Deno.readTextFileSync(file),
    ts.ScriptTarget.Latest,
    true,
  );
  const bodies: Body[] = [];
  function visit(node: ts.Node) {
    if (ts.isFunctionLike(node) && "body" in node && node.body) {
      bodies.push({
        start: node.getStart(source),
        end: node.end,
        codes: new Set(),
      });
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
  const result = compile(file);
  const codes: Record<string, number> = {};
  const constructs: Record<string, number> = {};
  if (!result.ok) {
    for (const diagnostic of result.diagnostics) {
      codes[diagnostic.code] = (codes[diagnostic.code] ?? 0) + 1;
      if (diagnostic.construct) {
        const name = diagnostic.construct;
        constructs[name] = (constructs[name] ?? 0) + 1;
      }
      if (resolve(diagnostic.file) !== file) continue;
      const offset = source.getPositionOfLineAndCharacter(
        diagnostic.line - 1,
        diagnostic.column - 1,
      );
      // Preorder places a nested body after its parent. Attribute a site once.
      const body = bodies.findLast(({ start, end }) =>
        start <= offset && offset < end
      );
      body?.codes.add(diagnostic.code);
    }
  }
  return {
    path,
    checkerAcceptedModule: result.ok,
    bodies: bodies.length,
    bodiesWithDiagnostics: bodies.filter((body) => body.codes.size > 0).length,
    diagnosticCounts: codes,
    reportedConstructs: constructs,
  };
}

export function measure(
  files: readonly string[],
  directories: readonly string[],
) {
  if (!files.length) {
    throw new Error(
      "The compiled row census requires at least one source module",
    );
  }
  const compile = createPatternBatch();
  const modules = files.map((path) => assessModule(path, compile));
  return {
    directories,
    modules,
    totals: {
      modules: modules.length,
      checkerAcceptedModules:
        modules.filter((module) => module.checkerAcceptedModule).length,
      bodies: modules.reduce((total, module) => total + module.bodies, 0),
      bodiesWithDiagnostics: modules.reduce(
        (total, module) => total + module.bodiesWithDiagnostics,
        0,
      ),
    },
  };
}

if (import.meta.main) {
  const files = await collectAllPatternFiles(REPO_ROOT);
  console.log(
    JSON.stringify(
      measure(
        files,
        PATTERN_TREES.map((tree) => tree.directory),
      ),
      null,
      2,
    ),
  );
}
