/** Applies LANG-75 ordering to authored expressions for plain evaluation. */

import ts from "typescript";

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

/** Helper for the ordering transform, which identifies direct array sort calls. */
function isSortCall(call: ts.CallExpression): boolean {
  let callee: ts.Expression = call.expression;
  while (ts.isParenthesizedExpression(callee)) callee = callee.expression;
  const name = ts.isPropertyAccessExpression(callee)
    ? callee.name.text
    : ts.isElementAccessExpression(callee) &&
        ts.isStringLiteralLike(callee.argumentExpression)
    ? callee.argumentExpression.text
    : undefined;
  return name === "sort" || name === "toSorted";
}

/** Lowers relational operations and default sorts in a fixture function. */
const transformOrdering: ts.TransformerFactory<ts.SourceFile> =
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
      if (ts.isCallExpression(visited) && isSortCall(visited)) {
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
  integrityGuard?: (value: unknown) => boolean,
): unknown {
  return evaluatePlain(inputs, (...values) => {
    const { outputText, diagnostics } = ts.transpileModule(`(\n${source}\n);`, {
      compilerOptions: { target: ts.ScriptTarget.ESNext },
      transformers: { before: [transformOrdering] },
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
    const expression = bindHelpers({ compare, sortArguments });
    if (typeof expression !== "function") {
      throw new TypeError("Expected a plain evaluation function expression");
    }
    return expression(...values);
  }, integrityGuard);
}
