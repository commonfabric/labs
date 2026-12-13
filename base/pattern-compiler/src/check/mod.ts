/** Stage two of the compiled-row compiler. */

import ts from "typescript";

import { type CheckDiagnostic, diagnostic, type Report } from "./diagnostic.ts";
import type { FlowDecider } from "../flow/abi.ts";
import { checkFlows, type FlowSite } from "../flow/mod.ts";
import { EffectChecks } from "./effects.ts";
import { LanguageChecks } from "./language.ts";
import { SchemaChecks } from "./schema.ts";
import { isBody, Symbols, walk } from "./symbols.ts";

export type { CheckDiagnostic, CheckPosition } from "./diagnostic.ts";

/** The verdict and executable body count for a pattern's authored modules. */
export interface PatternCheckResult {
  readonly accepted: boolean;
  readonly diagnostics:
    readonly (CheckDiagnostic & { readonly severity?: "notice" | "error" })[];
  readonly bodyCount: number;

  /** Source verdicts, including those in modules with other diagnostics. */
  readonly flows: readonly FlowSite[];

  /** Whether a decision function was supplied for this check. */
  readonly flowAnalysis: "enabled" | "disabled";
}

/**
 * Checks the supplied authored modules in a TypeScript program, following their
 * relative imports if no explicit list is given. The program must use strict
 * null checking and resolve the authoring package and the standard libraries.
 */
export function checkPattern(
  program: ts.Program,
  modules?: readonly ts.SourceFile[],
  flowDecider?: FlowDecider,
  lineage: Uint8Array = new Uint8Array(32),
): PatternCheckResult {
  const options = program.getCompilerOptions();
  if (!(options.strictNullChecks ?? options.strict)) {
    throw new TypeError(
      "Pattern checking requires TypeScript strict null checking",
    );
  }

  const symbols = new Symbols(program);
  const authored = modules
    ? new Set(modules)
    : authoredModules(program, symbols.checker);
  const reports = new Map<string, PatternCheckResult["diagnostics"][number]>();
  const add = (value: PatternCheckResult["diagnostics"][number]): void => {
    reports.set(JSON.stringify(value), value);
  };
  const report: Report = (node, rule, message, rewrite) => {
    add(
      diagnostic(
        node.getSourceFile(),
        node.getStart(),
        node.getEnd(),
        rule,
        message,
        rewrite,
      ),
    );
  };
  const schema = new SchemaChecks(symbols, report, authored);
  const language = new LanguageChecks(symbols, schema, report, authored);
  const effects = new EffectChecks(symbols, schema, report);
  let bodyCount = 0;

  for (const file of authored) {
    walk(file, (node) => {
      if (isBody(node)) bodyCount++;
      if (
        ts.isTypeReferenceNode(node) ||
        ts.isExpressionWithTypeArguments(node)
      ) schema.typeReference(node);
      schema.statementDeclaration(node);
      if (ts.isCallExpression(node)) {
        const name = symbols.callName(node);
        if (name === "pattern" || name === "handler") {
          schema.boundary(node, name);
        }
        if (name === "hasIntegrity") schema.integrityGuard(node);
      }
    });
  }
  schema.finish();

  for (const file of authored) {
    walk(file, (node) => {
      language.visit(node);
      effects.visit(node);
    });
    for (
      const problem of [
        ...program.getSyntacticDiagnostics(file),
        ...program.getSemanticDiagnostics(file),
      ]
    ) {
      if (
        problem.category !== ts.DiagnosticCategory.Error ||
        problem.start === undefined
      ) continue;
      add(diagnostic(
        problem.file ?? file,
        problem.start,
        problem.start + (problem.length ?? 0),
        `TS${problem.code}`,
        ts.flattenDiagnosticMessageText(problem.messageText, "\n"),
        "Make the expression assignable to its declared type using a typed declaration, a compatible value, or control-flow narrowing.",
      ));
    }
  }
  const entries = new Set(program.getRootFileNames());
  effects.finish([...authored].filter((file) => entries.has(file.fileName)));

  const analysis = flowDecider &&
    checkFlows(program, [...authored], flowDecider, lineage);
  for (const diagnostic of analysis?.diagnostics ?? []) add(diagnostic);
  const diagnostics = [...reports.values()].sort((left, right) =>
    compare(left.file, right.file) || left.start.offset - right.start.offset ||
    left.end.offset - right.end.offset || compare(left.rule, right.rule) ||
    compare(left.message, right.message)
  );
  return {
    accepted: !diagnostics.some((d) => d.severity !== "notice"),
    diagnostics,
    bodyCount,
    flowAnalysis: flowDecider ? "enabled" : "disabled",
    flows: analysis?.flows ?? [],
  };
}

function compare(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

function authoredModules(
  program: ts.Program,
  checker: ts.TypeChecker,
): Set<ts.SourceFile> {
  const result = new Set<ts.SourceFile>();
  const visit = (file: ts.SourceFile): void => {
    if (file.isDeclarationFile || result.has(file)) return;
    result.add(file);
    for (const statement of file.statements) {
      if (
        !ts.isImportDeclaration(statement) && !ts.isExportDeclaration(statement)
      ) continue;
      const specifier = statement.moduleSpecifier;
      if (
        !specifier || !ts.isStringLiteral(specifier) ||
        !specifier.text.startsWith(".")
      ) continue;
      for (
        const declaration
          of checker.getSymbolAtLocation(specifier)?.declarations ?? []
      ) {
        if (ts.isSourceFile(declaration)) visit(declaration);
      }
    }
  };
  for (const name of program.getRootFileNames()) {
    const file = program.getSourceFile(name);
    if (file) visit(file);
  }
  return result;
}
