/** Runs trusted authored fixture modules through the plain JavaScript oracle. */

import ts from "typescript";

import * as language from "@commonfabric/pattern-language";
import { createEmbedForTestingOnly } from "@commonfabric/pattern-language/for-testing-only";
import type { PlainEvalIntegrityGuard } from "@commonfabric/pattern-language/plain-eval";

import { evaluatePlain } from "../plain-eval/evaluate.ts";
import { evaluatePlainSource } from "../plain-eval/source.ts";
import {
  decodeBoundary,
  encodeBoundary,
  isJsonMethod,
  jsonBoundaryType,
} from "./json-boundary.ts";
import { callTarget, integrityGuardSymbol } from "./symbols.ts";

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
  /** Authenticated context for UI callbacks that call a bound handler. */
  readonly eventContext?: Context;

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
  __esModule: true,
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
 * Prepares typed boundaries while the authored type information is available.
 * TypeScript's module emitter preserves the imported bindings for later reads.
 */
function prepareModule(
  file: ts.SourceFile,
  program: ts.Program,
  integrityGuard: ts.Symbol | undefined,
): {
  readonly source: string;
  readonly bindings: Exports;
} {
  const boundaries: ((value: unknown) => unknown)[] = [];
  const checker = program.getTypeChecker();
  const transform: ts.TransformerFactory<ts.SourceFile> = (context) => {
    const { factory } = context;
    const helpers = factory.createUniqueName("__fixtureOracle");
    const guard = factory.createUniqueName("__fixtureGuard");
    let needsGuard = false;
    const visit: ts.Visitor = (node) => {
      const visited = ts.visitEachChild(node, visit, context);
      if (!ts.isCallExpression(node) || !ts.isCallExpression(visited)) {
        return visited;
      }
      const target = callTarget(checker, node);
      const boundary = jsonBoundaryType(node, program, target);
      if (boundary || isJsonMethod("stringify", program, target)) {
        const index = boundaries.length;
        boundaries.push(
          boundary
            ? (value) => decodeBoundary(String(value), boundary, checker, node)
            : encodeBoundary,
        );
        return factory.createCallExpression(
          factory.createElementAccessExpression(helpers, index),
          undefined,
          visited.arguments,
        );
      }
      if (
        target && target === integrityGuard
      ) {
        // The plain evaluator captures a field's origin at calls to the guard.
        needsGuard = true;
        return factory.updateCallExpression(
          visited,
          guard,
          visited.typeArguments,
          visited.arguments,
        );
      }
      return visited;
    };

    return (source) => {
      const visited = ts.visitEachChild(source, visit, context);
      const dependencies = visited.statements.filter((statement) =>
        ts.isImportDeclaration(statement) ||
        (ts.isExportDeclaration(statement) && statement.moduleSpecifier)
      );
      const dependencySet = new Set(dependencies);
      const bindings: [ts.Identifier, string][] = [];
      if (boundaries.length) bindings.push([helpers, "json"]);
      if (needsGuard) bindings.push([guard, "hasIntegrity"]);
      const declarations = bindings.map(([name, key]) =>
        factory.createVariableStatement(
          undefined,
          factory.createVariableDeclarationList([
            factory.createVariableDeclaration(
              name,
              undefined,
              undefined,
              factory.createPropertyAccessExpression(
                factory.createCallExpression(
                  factory.createIdentifier("require"),
                  undefined,
                  [factory.createStringLiteral("fixture:oracle")],
                ),
                key,
              ),
            ),
          ], ts.NodeFlags.Const),
        )
      );
      return factory.updateSourceFile(visited, [
        ...dependencies,
        ...declarations,
        ...visited.statements.filter((statement) =>
          !dependencySet.has(statement)
        ),
      ]);
    };
  };
  const transformed = ts.transform(file, [transform]);
  try {
    return {
      source: ts.createPrinter().printFile(transformed.transformed[0]),
      bindings: { json: boundaries, hasIntegrity: language.hasIntegrity },
    };
  } finally {
    transformed.dispose();
  }
}

/** Evaluates an authored module graph with only the supplied fixture modules. */
function loadModules(
  program: ts.Program,
  entry: string,
  embeddings: ProbeInputs["embeddings"],
  eventContext: Context = {},
): Exports {
  const authoringBindings = {
    ...authoring,
    handler:
      (body: Callback) => (state: unknown, context: Context = eventContext) =>
        authoring.handler(body)(state, context),
    embed: embeddings === undefined
      ? authoring.embed
      : createEmbedForTestingOnly((request) =>
        embeddings.find(({ sink, text }) =>
          sink === request.sink && text === request.text
        )?.response
      ),
  };
  const evaluated = new Map<string, Record<string, unknown>>();
  const guardSymbol = integrityGuardSymbol(program);
  const checker = program.getTypeChecker();
  const load = (file: ts.SourceFile): Exports => {
    const previous = evaluated.get(file.fileName);
    if (previous) return previous;
    const exports: Record<string, unknown> = {};
    evaluated.set(file.fileName, exports);
    const prepared = prepareModule(file, program, guardSymbol);
    const require = (specifier: string): Exports => {
      if (specifier === "fixture:oracle") return prepared.bindings;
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
    const { outputText, diagnostics } = ts.transpileModule(prepared.source, {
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
  const { args, integrityGuard, embeddings, eventContext } = probe.inputs?.() ??
    { args: [] };
  const exports = loadModules(program, entry, embeddings, eventContext);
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
