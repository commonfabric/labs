/** Runs trusted authored fixture modules through the plain JavaScript oracle. */

import ts from "typescript";

import * as language from "@commonfabric/pattern-language";
import { createEmbedForTestingOnly } from "@commonfabric/pattern-language/for-testing-only";
import type { PlainEvalIntegrityGuard } from "@commonfabric/pattern-language/plain-eval";

import { evaluatePlain, evaluatePlainSource } from "../../src/mod.ts";

type Exports = Readonly<Record<string, unknown>>;
type FixtureRecord = Record<PropertyKey, unknown>;
type Context = Readonly<Record<string, unknown>>;
type Callback = (...args: unknown[]) => unknown;
type EmbeddingResponse = NonNullable<
  ReturnType<Parameters<typeof createEmbedForTestingOnly>[0]>
>;

/** Fresh arguments and the viewer's optional integrity decision for one run. */
export interface ProbeInputs {
  readonly args: readonly unknown[];
  readonly integrityGuard?: PlainEvalIntegrityGuard;
  readonly embeddings?: readonly (language.EmbeddingRequest<string> & {
    readonly response: EmbeddingResponse;
  })[];
}

/** One source observation and the name an executor uses to reproduce it. */
export interface Probe {
  readonly name: string;
  readonly inputs?: () => ProbeInputs;
  readonly observe?: (exports: Exports, ...args: unknown[]) => unknown;
}

const ui = Symbol("fixture UI");
const fragment = Symbol("fixture fragment");

/** Builds ordinary pattern functions and copies inputs supplied by bind. */
function pattern(
  body: (state: FixtureRecord, context: Context) => unknown,
  bound: FixtureRecord = {},
): Callback {
  return Object.assign(
    (state: FixtureRecord, context: Context = {}) =>
      body(Object.assign(state, bound), context),
    {
      bind: (more: FixtureRecord) => pattern(body, { ...bound, ...more }),
    },
  ) as Callback;
}

/** Records intrinsic views as data and evaluates sub-patterns over their inputs. */
function jsx(tag: unknown, props: FixtureRecord): unknown {
  if (typeof tag === "function") {
    return tag(props)?.[ui];
  }
  return { tag: tag === fragment ? "fragment" : tag, props };
}

const authoring = {
  ...language,
  UI: ui,
  pattern,
  handler:
    (body: Callback) =>
    (state: unknown, context: Context = {}) =>
    (event: unknown, eventContext: Context = context) =>
      body(event, state, eventContext),
};

const jsxRuntime = { jsx, jsxs: jsx, Fragment: fragment };

/**
 * Emits named imports as local values so the plain oracle can recognize calls
 * to integrity guards even when the author renamed the import.
 */
function localImports(file: ts.SourceFile): string {
  let source = file.text;
  const imports: string[] = [];
  for (const statement of [...file.statements].reverse()) {
    if (!ts.isImportDeclaration(statement)) continue;
    const clause = statement.importClause;
    const specifier = statement.moduleSpecifier.getText(file);
    let replacement = "";
    if (clause === undefined) {
      replacement = `require(${specifier});`;
    } else if (!clause.isTypeOnly) {
      const bindings = clause.namedBindings;
      const locals: string[] = [];
      if (clause.name) locals.push(`default: ${clause.name.text}`);
      if (bindings && ts.isNamedImports(bindings)) {
        for (const binding of bindings.elements) {
          if (binding.isTypeOnly) continue;
          const local = binding.name.text;
          const imported = binding.propertyName?.text ?? local;
          locals.push(`${JSON.stringify(imported)}: ${local}`);
        }
      }
      if (locals.length) {
        replacement += `const { ${
          locals.join(", ")
        } } = require(${specifier});`;
      }
      if (bindings && ts.isNamespaceImport(bindings)) {
        replacement += `const ${bindings.name.text} = require(${specifier});`;
      }
    }
    imports.unshift(replacement);
    source = source.slice(0, statement.getStart(file)) +
      source.slice(statement.end);
  }
  return `${imports.join("\n")}\n${source}`;
}

/** Evaluates an authored module graph with only the supplied fixture modules. */
function loadModules(
  program: ts.Program,
  entry: string,
  embeddings: ProbeInputs["embeddings"],
): Exports {
  const authoringBindings = embeddings === undefined ? authoring : {
    ...authoring,
    embed: createEmbedForTestingOnly((request) =>
      embeddings.find(({ sink, text }) =>
        sink === request.sink && text === request.text
      )?.response
    ),
  };
  const evaluated = new Map<string, Record<string, unknown>>();
  const checker = program.getTypeChecker();
  const load = (file: ts.SourceFile): Exports => {
    const previous = evaluated.get(file.fileName);
    if (previous) return previous;
    const exports: Record<string, unknown> = {};
    evaluated.set(file.fileName, exports);
    const require = (specifier: string): Exports => {
      if (specifier === "@commonfabric/pattern-language") {
        return authoringBindings;
      }
      if (specifier === "@commonfabric/pattern-language/jsx-runtime") {
        return jsxRuntime;
      }
      for (const statement of file.statements) {
        if (
          !ts.isImportDeclaration(statement) &&
          !ts.isExportDeclaration(statement)
        ) {
          continue;
        }
        const name = statement.moduleSpecifier;
        if (!name || !ts.isStringLiteral(name) || name.text !== specifier) {
          continue;
        }
        const target = checker.getSymbolAtLocation(name)?.declarations?.find(
          ts.isSourceFile,
        );
        if (target && !target.isDeclarationFile && specifier.startsWith(".")) {
          return load(target);
        }
      }
      throw new Error(
        `No plain-evaluation binding for ${specifier} from ${file.fileName}`,
      );
    };
    const { outputText, diagnostics } = ts.transpileModule(localImports(file), {
      fileName: file.fileName,
      compilerOptions: {
        target: ts.ScriptTarget.ESNext,
        module: ts.ModuleKind.CommonJS,
        jsx: ts.JsxEmit.ReactJSX,
        jsxImportSource: "@commonfabric/pattern-language",
      },
      reportDiagnostics: true,
    });
    const problem = diagnostics?.find(({ category }) =>
      category === ts.DiagnosticCategory.Error
    );
    if (problem) {
      throw new Error(
        ts.flattenDiagnosticMessageText(problem.messageText, "\n"),
      );
    }
    evaluatePlainSource(
      [require, exports],
      `(require, exports) => {\n${outputText}\n}`,
    );
    return exports;
  };
  const file = program.getSourceFile(entry);
  if (!file) throw new Error(`Missing plain-evaluation entry ${entry}`);
  return load(file);
}

/** Evaluates a fixture export, or an observation of its state, events, and view. */
export function runPlainProbe(
  program: ts.Program,
  entry: string,
  probe: Probe,
): unknown {
  const { args, integrityGuard, embeddings } = probe.inputs?.() ?? { args: [] };
  const exports = loadModules(program, entry, embeddings);
  return evaluatePlain(args, (...values) => {
    if (probe.observe) return probe.observe(exports, ...values);
    const target = exports[probe.name];
    if (typeof target !== "function") {
      throw new Error(`No plain-evaluation function exported as ${probe.name}`);
    }
    return target(...values);
  }, integrityGuard);
}

/** Reads the view slot produced by an authored pattern. */
export function fixtureView(result: unknown): unknown {
  if (typeof result === "object" && result !== null && ui in result) {
    return result[ui];
  }
  throw new Error("The plain fixture pattern returned no view");
}
