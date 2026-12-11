/** Collects source-language diagnostics before lowering starts. */
import ts from "typescript";
import type { Diagnostic } from "../compile.ts";

const clockRewrite =
  "Read the handler's context.time or the pattern's context.utcDay.";
const laterEvent =
  "Request an effect and handle its response in a later event.";

const excludedMethods = new Map([
  ["String.localeCompare", "Compare the strings with < and >."],
  [
    "String.toLocaleLowerCase",
    "Use toLowerCase() for locale-independent casing.",
  ],
  [
    "String.toLocaleUpperCase",
    "Use toUpperCase() for locale-independent casing.",
  ],
  ["String.substr", "Use slice(start, end) with explicit bounds."],
  [
    "Number.toLocaleString",
    "Use String(value) for a locale-independent result.",
  ],
  [
    "Number.toPrecision",
    "Use toFixed(digits) for a fixed number of decimal places.",
  ],
  ["Number.toExponential", "Use String(value) for decimal text."],
]);

/** Identifies built-ins by their selected library declaration, including aliases. */
function libraryCall(
  program: ts.Program,
  node: ts.CallExpression | ts.NewExpression,
) {
  const declaration = program.getTypeChecker().getResolvedSignature(node)
    ?.declaration;
  if (
    !declaration ||
    !program.isSourceFileDefaultLibrary(declaration.getSourceFile())
  ) {
    return;
  }
  const owner = declaration.parent;
  if (ts.isInterfaceDeclaration(owner)) {
    if (
      owner.name.text === "DateConstructor" &&
      (ts.isCallSignatureDeclaration(declaration) ||
        ts.isConstructSignatureDeclaration(declaration) &&
          !node.arguments?.length)
    ) {
      return "Date";
    }
    if (
      ts.isMethodSignature(declaration) && ts.isIdentifier(declaration.name)
    ) {
      return owner.name.text + "." + declaration.name.text;
    }
  }
  if (ts.isFunctionDeclaration(declaration)) return declaration.name?.text;
}

/** Visits nested bodies even if another site or import prevents plan emission. */
export function checkLanguage(
  program: ts.Program,
  source: ts.SourceFile,
): Diagnostic[] {
  const diagnostics: Diagnostic[] = [];
  function report(
    node: ts.Node,
    code: string,
    construct: string,
    rewrite: string,
  ) {
    const point = source.getLineAndCharacterOfPosition(node.getStart(source));
    diagnostics.push({
      file: source.fileName,
      line: point.line + 1,
      column: point.character + 1,
      code,
      construct,
      message: `${construct} is outside the row language. ${rewrite}`,
    });
  }
  function visit(node: ts.Node): void {
    if (ts.isTypeNode(node)) return;
    if (ts.isTryStatement(node)) {
      report(
        node,
        "OutsideLanguage",
        "try",
        "Test the condition before the operation or throw to refuse the event.",
      );
    } else if (
      ts.isAwaitExpression(node) || node.kind === ts.SyntaxKind.AsyncKeyword
    ) {
      report(
        node,
        "OutsideLanguage",
        ts.isAwaitExpression(node) ? "await" : "async",
        laterEvent,
      );
    } else if (ts.isCallExpression(node) || ts.isNewExpression(node)) {
      if (node.expression.kind === ts.SyntaxKind.ImportKeyword) {
        report(
          node,
          "OutsideLanguage",
          "import()",
          "Import a named helper or child pattern statically.",
        );
      } else {
        const name = libraryCall(program, node);
        if (name === "Date" || name === "DateConstructor.now") {
          report(
            node,
            "ClockOrRandomness",
            name === "Date" ? "Date()" : "Date.now",
            clockRewrite,
          );
        } else if (name === "Math.random") {
          report(
            node,
            "ClockOrRandomness",
            name,
            "Use the handler's context.random() for replayable randomness.",
          );
        } else if (
          name === "setTimeout" || name === "setInterval" ||
          name === "WindowOrWorkerGlobalScope.setTimeout" ||
          name === "WindowOrWorkerGlobalScope.setInterval"
        ) {
          report(
            node,
            "ClockOrRandomness",
            name.split(".").at(-1)!,
            "Use a time bucket from the context or handle a later event.",
          );
        } else if (name) {
          const rewrite = excludedMethods.get(name);
          if (rewrite) report(node, "UnsupportedMethod", name, rewrite);
        }
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
  return diagnostics;
}
