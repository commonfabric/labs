/** Lowers authored ordering and integrity reads for plain evaluation. */

import ts from "typescript";

import {
  hasIntegrity,
  myRole,
  principalOf,
} from "@commonfabric/pattern-language";
import {
  checkPlainEvalIntegrity,
  type PlainEvalIntegrityGuard,
  type PlainFieldRead,
  readPlainPrincipal,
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

/** Evaluates addition with the language's checked signed 64-bit bigint result. */
function add(left: unknown, right: unknown): unknown {
  if (typeof left === "bigint" && typeof right === "bigint") {
    const sum = left + right;
    if (BigInt.asIntN(64, sum) !== sum) {
      throw new RangeError("IntegerOverflow");
    }
    return sum;
  }
  // The native operator handles string concatenation and JavaScript coercions.
  return (left as number) + (right as number);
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
  return path.length === 0 || row.kind === ts.SyntaxKind.SuperKeyword
    ? undefined
    : { row, path };
}

interface FieldValue {
  readonly value: unknown;
  readonly origin: PlainFieldRead;
}

/** Captures the field's value and its origin at the point of the read. */
function readField(row: unknown, path: readonly string[]): FieldValue {
  let value = row;
  for (const name of path) {
    value = (value as Record<string, unknown>)[name];
  }
  const field = path.map((name) => name.replaceAll(/([.\\])/g, "\\$1")).join(
    ".",
  );
  return { value, origin: { row, field } };
}

/** Checks the captured value against the fixture's guard. */
function checkFieldIntegrity({ value, origin }: FieldValue): boolean {
  return checkPlainEvalIntegrity(value, origin);
}

/** Resolves lexical bindings within a single fixture source file. */
function bindingChecker(file: ts.SourceFile): ts.TypeChecker {
  const options = { noLib: true, noResolve: true };
  return ts.createProgram([file.fileName], options, {
    getSourceFile: (name) => name === file.fileName ? file : undefined,
    getDefaultLibFileName: () => "",
    writeFile: () => {},
    getCurrentDirectory: () => "/",
    getCanonicalFileName: (name) => name,
    useCaseSensitiveFileNames: () => true,
    getNewLine: () => "\n",
    fileExists: (name) => name === file.fileName,
    readFile: (name) => name === file.fileName ? file.text : undefined,
  }).getTypeChecker();
}

/** Finds the constant whose value came directly from a statically named field. */
function localFieldRead(
  argument: ts.Identifier,
  checker: ts.TypeChecker,
): ts.VariableDeclaration | undefined {
  const declaration = checker.getSymbolAtLocation(argument)?.valueDeclaration;
  if (
    declaration && ts.isVariableDeclaration(declaration) &&
    ts.isIdentifier(declaration.name) && declaration.initializer &&
    ts.isVariableDeclarationList(declaration.parent) &&
    (declaration.parent.flags & ts.NodeFlags.BlockScoped) ===
      ts.NodeFlags.Const &&
    fieldRead(declaration.initializer)
  ) return declaration;
}

/** Lowers ordering and guarded field reads in a fixture function. */
const transformExpression: ts.TransformerFactory<ts.SourceFile> =
  (context) => (file) => {
    const statement = file.statements[0];
    if (file.statements.length !== 1 || !ts.isExpressionStatement(statement)) {
      throw new SyntaxError("Expected a plain evaluation function expression");
    }

    const { factory } = context;
    const helpers = factory.createUniqueName("__plainEval");
    const localReads = new Map<ts.VariableDeclaration, ts.Identifier>();
    const localChecks = new Map<ts.CallExpression, ts.Identifier>();
    let checker: ts.TypeChecker | undefined;
    const collectLocalChecks = (node: ts.Node): void => {
      if (
        ts.isCallExpression(node) && [1, 2].includes(node.arguments.length) &&
        ts.isIdentifier(unwrapExpression(node.expression))
      ) {
        const argument = unwrapExpression(node.arguments[0]);
        if (ts.isIdentifier(argument)) {
          const declaration = localFieldRead(
            argument,
            checker ??= bindingChecker(file),
          );
          if (declaration) {
            const capture = localReads.get(declaration) ??
              factory.createUniqueName("__fieldRead");
            localReads.set(declaration, capture);
            localChecks.set(node, capture);
          }
        }
      }
      ts.forEachChild(node, collectLocalChecks);
    };
    collectLocalChecks(statement.expression);

    const captureRead = (
      { row, path }: NonNullable<ReturnType<typeof fieldRead>>,
    ) =>
      factory.createCallExpression(
        factory.createPropertyAccessExpression(helpers, "readField"),
        undefined,
        [
          row,
          factory.createArrayLiteralExpression(
            path.map((name) => factory.createStringLiteral(name)),
          ),
        ],
      );

    const {
      LessThanToken,
      LessThanEqualsToken,
      GreaterThanToken,
      GreaterThanEqualsToken,
    } = ts.SyntaxKind;
    const visit = (node: ts.Node): ts.VisitResult<ts.Node> => {
      const visited = ts.visitEachChild(node, visit, context);
      if (
        ts.isVariableDeclarationList(node) &&
        ts.isVariableDeclarationList(visited)
      ) {
        return factory.updateVariableDeclarationList(
          visited,
          visited.declarations.flatMap((declaration, index) => {
            const capture = localReads.get(node.declarations[index]);
            if (!capture) return [declaration];
            const read = fieldRead(declaration.initializer!)!;
            return [
              factory.createVariableDeclaration(
                capture,
                undefined,
                undefined,
                captureRead(read),
              ),
              factory.updateVariableDeclaration(
                declaration,
                declaration.name,
                declaration.exclamationToken,
                declaration.type,
                factory.createPropertyAccessExpression(capture, "value"),
              ),
            ];
          }),
        );
      }
      if (ts.isBinaryExpression(visited)) {
        const kind = visited.operatorToken.kind;
        if (kind === ts.SyntaxKind.PlusToken) {
          return factory.createCallExpression(
            factory.createPropertyAccessExpression(helpers, "add"),
            undefined,
            [visited.left, visited.right],
          );
        }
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
      if (
        ts.isIdentifier(callee) && [1, 2].includes(visited.arguments.length)
      ) {
        const read = fieldRead(visited.arguments[0]);
        const capture = ts.isCallExpression(node)
          ? localChecks.get(node)
          : undefined;
        const source = read === undefined ? capture : captureRead(read);
        if (source !== undefined) {
          const principal = visited.arguments.length === 2;
          return factory.createConditionalExpression(
            factory.createStrictEquality(
              callee,
              factory.createPropertyAccessExpression(
                helpers,
                principal ? "principalOf" : "hasIntegrity",
              ),
            ),
            undefined,
            factory.createCallExpression(
              factory.createPropertyAccessExpression(
                helpers,
                principal ? "fieldPrincipal" : "checkFieldIntegrity",
              ),
              undefined,
              principal ? [source, visited.arguments[1]] : [source],
            ),
            undefined,
            visited,
          );
        }
      }
      return visited;
    };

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
      add,
      compare,
      sortArguments,
      myRole,
      principalOf,
      fieldPrincipal: (
        { value, origin }: FieldValue,
        kind: Parameters<typeof principalOf>[1],
      ) => readPlainPrincipal(value, kind, origin),
      hasIntegrity,
      readField,
      checkFieldIntegrity,
    });
    if (typeof expression !== "function") {
      throw new TypeError("Expected a plain evaluation function expression");
    }
    return expression(...values);
  }, integrityGuard);
}
