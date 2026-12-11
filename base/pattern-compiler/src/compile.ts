/** Checks authored row workload source without executing it. */

import ts from "typescript";
import { dirname, fromFileUrl, join } from "@std/path";
import type { TemplateNode } from "./template.ts";
import {
  childImport,
  permitted,
  prototype,
  search,
} from "./authoring-modules.ts";
import { type Collections, deriveAppendCollections } from "./collections.ts";
import { type InputDescriptor, Lowering, type Plan, Refusal } from "./lower.ts";
import {
  bindEffectSites,
  bindFieldLock,
  type FieldLock,
  FieldLockError,
} from "./field-lock.ts";

// The template lowerer checks the actual tags and attributes. Keep the
// permissive TypeScript declarations inside this compiler program.
const templateDeclaration = `
declare namespace JSX {
  type Element = object;
  interface IntrinsicElements {
    [name: string]: Record<string, unknown>;
  }
}
`;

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
    sourceModules?: Record<string, string>;
    template?: TemplateNode[];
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
export function compilePattern(
  path: string,
  lock?: FieldLock,
  draft = false,
): CompileResult {
  const options: ts.CompilerOptions = {
    strict: true,
    noEmit: true,
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    jsx: ts.JsxEmit.Preserve,
    types: [],
    resolveJsonModule: true,
  };
  const host = ts.createCompilerHost(options);
  const sourcePath = ts.sys.resolvePath(path);
  const canonical = (file: string) =>
    host.getCanonicalFileName(ts.sys.resolvePath(file));
  host.resolveModuleNames = (names, containingFile) =>
    names.map((name) => {
      if (
        canonical(containingFile) === canonical(sourcePath) &&
        childImport.test(name)
      ) {
        const directory = dirname(containingFile);
        const file = join(directory, name);
        if (!host.fileExists(file)) return undefined;
        const actual = ts.sys.realpath?.(file) ?? file;
        if (
          canonical(dirname(actual)) !==
            canonical(ts.sys.realpath?.(directory) ?? directory)
        ) {
          return undefined;
        }
        return { resolvedFileName: file, extension: ts.Extension.Tsx };
      }
      const origin = canonical(containingFile);
      const language = dirname(search);
      if (
        origin === canonical(prototype) && name === "./search.ts" ||
        origin === canonical(search) &&
          ["./search-log.ts", "./tokenizer.ts"].includes(name) ||
        origin === canonical(join(language, "tokenizer.ts")) &&
          name === "./unicode-data.json"
      ) {
        return {
          resolvedFileName: join(language, name),
          extension: name.endsWith(".json")
            ? ts.Extension.Json
            : ts.Extension.Ts,
        };
      }
      const target = permitted.get(name);
      return target &&
          (name !== "./authoring.ts" ||
            canonical(containingFile) === canonical(prototype))
        ? { resolvedFileName: target, extension: ts.Extension.Ts }
        : undefined;
    });
  const templateTypes = fromFileUrl(
    new URL("./template-jsx.d.ts", import.meta.url),
  );
  const readSource = host.getSourceFile;
  host.getSourceFile = (file, target, onError, fresh) =>
    canonical(file) === canonical(templateTypes)
      ? ts.createSourceFile(file, templateDeclaration, target)
      : readSource(file, target, onError, fresh);
  const program = ts.createProgram([sourcePath, templateTypes], options, host);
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
    const plan = bindEffectSites(
      lock ? bindFieldLock(raw, lock) : raw,
      lock,
      draft,
    );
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
      ...(Object.keys(compiler.sourceModules).length
        ? { sourceModules: compiler.sourceModules }
        : {}),
      ...(compiler.template ? { template: compiler.template } : {}),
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
