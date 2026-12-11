/** Lowers authored ordering and integrity reads for plain evaluation. */

import ts from "typescript";

import { hasIntegrity } from "@commonfabric/pattern-language";
import {
  checkPlainEvalIntegrity,
  type PlainEvalIntegrityGuard,
} from "@commonfabric/pattern-language/plain-eval";
import { utf8Compare } from "@commonfabric/text/utf8";

import { evaluatePlain, type InputsWithAvailability } from "./evaluate.ts";

/** Operands admitted by the language for relational comparison. */
type OrderedValue = string | number | bigint;

/** Relational operators whose string operands use code-point ordering. */
type Relation = "<" | "<=" | ">" | ">=";

/** Compares strings by code point and uses JavaScript ordering for other operands. */
function compare(
  left: OrderedValue,
  op: Relation,
  right: OrderedValue,
): boolean {
  if (typeof left === "string" && typeof right === "string") {
    left = utf8Compare(left, right);
    right = 0;
  }
  switch (op) {
    case "<":
      return left < right;
    case "<=":
      return left <= right;
    case ">":
      return left > right;
    case ">=":
      return left >= right;
  }
}

/** Supplies the default comparator while preserving an explicit comparator. */
function sortArguments(...args: unknown[]): unknown[] {
  if (args[0] === undefined) {
    args[0] = (left: unknown, right: unknown) =>
      utf8Compare(`${left}`, `${right}`);
  }
  return args;
}

/** Steps through wrappers that preserve the underlying expression. */
function unwrapExpression(expression: ts.Expression): ts.Expression {
  while (
    ts.isParenthesizedExpression(expression) ||
    ts.isSatisfiesExpression(expression) ||
    ts.isAsExpression(expression) ||
    ts.isTypeAssertionExpression(expression)
  ) {
    expression = expression.expression;
  }
  return expression;
}

/** Returns the statically named field of a member expression. */
function memberName(expression: ts.Expression): string | undefined {
  if (
    ts.isPropertyAccessExpression(expression) &&
    ts.isIdentifier(expression.name)
  ) return expression.name.text;
  if (ts.isElementAccessExpression(expression)) {
    const key = unwrapExpression(expression.argumentExpression);
    if (ts.isStringLiteralLike(key)) return key.text;
  }
}

/** Finds the row expression and the static field path read from it. */
function fieldRead(
  expression: ts.Expression,
): { row: ts.Expression; path: string[] } | undefined {
  const path: string[] = [];
  let row = unwrapExpression(expression);
  while (
    (ts.isPropertyAccessExpression(row) || ts.isElementAccessExpression(row)) &&
    !ts.isOptionalChain(row)
  ) {
    const name = memberName(row);
    if (name === undefined) break;
    path.unshift(name);
    row = unwrapExpression(row.expression);
  }
  return path.length === 0 ? undefined : { row, path };
}

/** Reads a field once and passes its row and path to the fixture's guard. */
function checkFieldIntegrity(row: unknown, path: readonly string[]): boolean {
  let value = row;
  for (const name of path) {
    value = (value as Record<string, unknown>)[name];
  }
  const field = path.map((name) => name.replaceAll(/([.\\])/g, "\\$1")).join(
    ".",
  );
  return checkPlainEvalIntegrity(value, { row, field });
}

/** Lowers ordering and guarded field reads in a fixture function. */
const transformExpression: ts.TransformerFactory<ts.SourceFile> =
  (context) => (file) => {
    const { factory } = context;
    const helpers = factory.createUniqueName("__plainEval");
    const {
      LessThanToken,
      LessThanEqualsToken,
      GreaterThanToken,
      GreaterThanEqualsToken,
    } = ts.SyntaxKind;
    const visit = (node: ts.Node): ts.VisitResult<ts.Node> => {
      const visited = ts.visitEachChild(node, visit, context);
      if (ts.isBinaryExpression(visited)) {
        const kind = visited.operatorToken.kind;
        if (
          kind === LessThanToken || kind === LessThanEqualsToken ||
          kind === GreaterThanToken || kind === GreaterThanEqualsToken
        ) {
          return factory.createCallExpression(
            factory.createPropertyAccessExpression(helpers, "compare"),
            undefined,
            [
              visited.left,
              factory.createStringLiteral(ts.tokenToString(kind)!),
              visited.right,
            ],
          );
        }
      }
      if (!ts.isCallExpression(visited)) return visited;
      const callee = unwrapExpression(visited.expression);
      const name = memberName(callee);
      if (name === "sort" || name === "toSorted") {
        return factory.updateCallExpression(
          visited,
          visited.expression,
          visited.typeArguments,
          [factory.createSpreadElement(factory.createCallExpression(
            factory.createPropertyAccessExpression(helpers, "sortArguments"),
            undefined,
            visited.arguments,
          ))],
        );
      }
      if (ts.isIdentifier(callee) && visited.arguments.length === 1) {
        const read = fieldRead(visited.arguments[0]);
        if (read !== undefined) {
          return factory.createConditionalExpression(
            factory.createStrictEquality(
              callee,
              factory.createPropertyAccessExpression(helpers, "hasIntegrity"),
            ),
            undefined,
            factory.createCallExpression(
              factory.createPropertyAccessExpression(
                helpers,
                "checkFieldIntegrity",
              ),
              undefined,
              [
                read.row,
                factory.createArrayLiteralExpression(
                  read.path.map((name) => factory.createStringLiteral(name)),
                ),
              ],
            ),
            undefined,
            visited,
          );
        }
      }
      return visited;
    };

    const statement = file.statements[0];
    if (file.statements.length !== 1 || !ts.isExpressionStatement(statement)) {
      throw new SyntaxError("Expected a plain evaluation function expression");
    }
    const expression = ts.visitNode(
      statement.expression,
      visit,
      ts.isExpression,
    );
    const wrapper = factory.createArrowFunction(
      undefined,
      undefined,
      [factory.createParameterDeclaration(undefined, undefined, helpers)],
      undefined,
      undefined,
      expression!,
    );
    return factory.updateSourceFile(file, [
      factory.createReturnStatement(wrapper),
    ]);
  };

/**
 * Runs a trusted fixture's JavaScript or TypeScript function expression with
 * LANG-75 ordering. The function receives the available inputs as arguments.
 */
export function evaluatePlainSource<Inputs extends readonly unknown[]>(
  inputs: InputsWithAvailability<Inputs>,
  source: string,
  integrityGuard?: PlainEvalIntegrityGuard,
): unknown {
  return evaluatePlain(inputs, (...values) => {
    const { outputText, diagnostics } = ts.transpileModule(`(\n${source}\n);`, {
      compilerOptions: { target: ts.ScriptTarget.ESNext },
      transformers: { before: [transformExpression] },
      reportDiagnostics: true,
    });
    const error = diagnostics?.find(({ category }) =>
      category === ts.DiagnosticCategory.Error
    );
    if (error !== undefined) {
      throw new SyntaxError(
        ts.flattenDiagnosticMessageText(error.messageText, "\n"),
      );
    }
    const bindHelpers = new Function(`"use strict";\n${outputText}`)();
    const expression = bindHelpers({
      compare,
      sortArguments,
      hasIntegrity,
      checkFieldIntegrity,
    });
    if (typeof expression !== "function") {
      throw new TypeError("Expected a plain evaluation function expression");
    }
    return expression(...values);
  }, integrityGuard);
}
