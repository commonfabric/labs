/** Checks authored row workload source without executing it. */

import ts from "typescript";
import { permitted, prototype } from "./authoring-modules.ts";
import { type Collections, deriveAppendCollections } from "./collections.ts";
import { type InputDescriptor, Lowering, type Plan, Refusal } from "./lower.ts";
import { bindFieldLock, type FieldLock, FieldLockError } from "./field-lock.ts";

export interface Diagnostic {
  file: string;
  line: number;
  column: number;
  code: string;
  message: string;
}

export type CompileResult =
  | {
    ok: true;
    plan: Plan;
    collections: Collections;
    verbInputs: Record<string, { args: Record<string, InputDescriptor> }>;
    source: string;
  }
  | { ok: false; diagnostics: Diagnostic[] };

function position(
  file: ts.SourceFile | undefined,
  start: number,
  code: string,
  message: string,
): Diagnostic {
  const location = file?.getLineAndCharacterOfPosition(start);
  return {
    file: file?.fileName ?? "<compiler>",
    line: (location?.line ?? 0) + 1,
    column: (location?.character ?? 0) + 1,
    code,
    message,
  };
}

/** Checks the source with TypeScript and emits no plan on any diagnostic. */
export function compilePattern(path: string, lock?: FieldLock): CompileResult {
  const options: ts.CompilerOptions = {
    strict: true,
    noEmit: true,
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    jsx: ts.JsxEmit.Preserve,
    types: [],
  };
  const host = ts.createCompilerHost(options);
  const sourcePath = ts.sys.resolvePath(path);
  host.resolveModuleNames = (names, containingFile) =>
    names.map((name) => {
      const target = permitted.get(name);
      return target &&
          (name !== "./authoring.ts" || containingFile === prototype)
        ? { resolvedFileName: target, extension: ts.Extension.Ts }
        : undefined;
    });
  const program = ts.createProgram([sourcePath], options, host);
  const errors = ts.getPreEmitDiagnostics(program).filter(
    (item) => item.category === ts.DiagnosticCategory.Error,
  );
  if (errors.length) {
    return {
      ok: false,
      diagnostics: errors.map((item) =>
        position(
          item.file,
          item.start ?? 0,
          `TS${item.code}`,
          ts.flattenDiagnosticMessageText(item.messageText, "\n"),
        )
      ),
    };
  }
  const source = program.getSourceFile(sourcePath);
  if (!source) {
    return {
      ok: false,
      diagnostics: [position(undefined, 0, "Source", `Cannot read ${path}`)],
    };
  }
  try {
    const compiler = new Lowering(program);
    const raw = compiler.module(source);
    const plan = lock ? bindFieldLock(raw, lock) : raw;
    const links = new Map([...compiler.rowLinks].map(([table, field]) => [
      table,
      lock?.relations.find((relation) => relation.name === table)?.fields
        .find((candidate) => !candidate.retired && candidate.name === field)
        ?.storage ?? field,
    ]));
    return {
      ok: true,
      plan,
      collections: deriveAppendCollections(plan, links),
      verbInputs: compiler.verbInputs,
      source: source.text,
    };
  } catch (error) {
    if (error instanceof FieldLockError) {
      return {
        ok: false,
        diagnostics: [position(source, 0, "FieldLock", error.message)],
      };
    }
    if (!(error instanceof Refusal)) throw error;
    return {
      ok: false,
      diagnostics: [
        position(
          error.node.getSourceFile(),
          error.node.getStart(),
          error.name,
          error.message,
        ),
      ],
    };
  }
}
