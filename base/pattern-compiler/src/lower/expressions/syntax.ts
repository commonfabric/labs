/** Recognizes typed source forms shared by function and query lowering. */

import ts from "typescript";

import {
  bodyOf,
  memberKey,
  symbolAt,
  type Symbols,
  unwrap,
  writtenTarget,
} from "../../check/symbols.ts";
import type { UnavailableReason } from "../../plan/schema.ts";
import type { ExpressionLowerContext } from "./context.ts";
import { library } from "./profile.ts";

/** A static property or index expression. */
export type Member = ts.PropertyAccessExpression | ts.ElementAccessExpression;

/** Tests for a member expression with an inspectable receiver. */
export function isMember(node: ts.Node): node is Member {
  return ts.isPropertyAccessExpression(node) ||
    ts.isElementAccessExpression(node);
}

/** Identifies a library member by its declaration and receiver type. */
export function method(
  context: ExpressionLowerContext,
  member: Member,
): string | undefined {
  const symbol = symbolAt(
    context.checker,
    ts.isPropertyAccessExpression(member) ? member.name : member,
  );
  const authoring = context.symbols.authoringMember(symbol);
  if (authoring) return authoring;
  const library = context.symbols.libraryMember(symbol);
  if (!library) return;
  const [owner, name] = library.split(".");
  const receiver = context.checker.getNonNullableType(
    context.checker.getTypeAtLocation(member.expression),
  );
  if (
    ["Math", "NumberConstructor", "ObjectConstructor", "ArrayConstructor"]
      .includes(owner)
  ) {
    const receiver = unwrap(member.expression);
    const name = owner.replace("Constructor", "");
    if (
      !ts.isIdentifier(receiver) || receiver.text !== name ||
      !context.symbols.librarySymbol(symbolAt(context.checker, receiver))
    ) return;
  }
  if (owner === "Array" || owner === "ReadonlyArray") {
    if (
      context.checker.isArrayType(receiver) ||
      context.checker.isTupleType(receiver) ||
      receiver.isIntersection() &&
        receiver.types.some((part) => context.checker.isArrayType(part))
    ) return `Array.${name}`;
    return;
  }
  return library;
}

/** Alias target for immutable declarations and destructured state fields. */
export function initializer(
  context: ExpressionLowerContext,
  node: ts.Expression,
): ts.Expression | undefined {
  if (!ts.isIdentifier(node)) return;
  const declaration = symbolAt(context.checker, node)?.valueDeclaration;
  if (
    declaration && ts.isVariableDeclaration(declaration) &&
    (declaration.parent.flags & ts.NodeFlags.BlockScoped) === ts.NodeFlags.Const
  ) {
    return declaration.initializer;
  }
}

/** Returns a literal member name as written, including computed string keys. */
export function nameOf(name: ts.PropertyName): string | undefined {
  if (
    ts.isIdentifier(name) || ts.isStringLiteralLike(name) ||
    ts.isNumericLiteral(name)
  ) return name.text;
  if (
    ts.isComputedPropertyName(name) && ts.isStringLiteralLike(name.expression)
  ) return name.expression.text;
}

/** Matches a field accessed directly on a named parameter. */
export function parameterField(
  context: ExpressionLowerContext,
  node: ts.Expression,
  parameter: ts.BindingName,
): string | undefined {
  node = unwrap(node);
  if (
    !isMember(node) || !ts.isIdentifier(parameter) ||
    !ts.isIdentifier(node.expression)
  ) return;
  if (
    symbolAt(context.checker, node.expression) ===
      symbolAt(context.checker, parameter)
  ) return memberKey(node, context.checker);
}

/** Finds a simple arrow result or the single return of a helper body. */
export function singleResult(body: ts.ConciseBody): ts.Expression | undefined {
  if (!ts.isBlock(body)) return unwrap(body);
  const [statement] = body.statements;
  if (
    body.statements.length === 1 && ts.isReturnStatement(statement) &&
    statement.expression
  ) return unwrap(statement.expression);
}

/** Maps authored availability guards to the reasons they test. */
export const availabilityGuards = new Map<
  string,
  readonly UnavailableReason["variant"][]
>([
  ["isPending", ["Pending"]],
  ["isSyncing", ["Syncing"]],
  ["isRefused", ["Refused"]],
  ["hasError", ["Error"]],
  ["isObsolete", ["Obsolete"]],
  ["isUnavailable", ["Pending", "Syncing", "Refused", "Error", "Obsolete"]],
  ["isReady", ["Pending", "Syncing", "Refused", "Error", "Obsolete"]],
]);

/** Matches a strict row-identity test against a stable, independent reference. */
export function identityTarget(
  context: ExpressionLowerContext,
  call: ts.CallExpression,
  member: Member,
): ts.Expression | undefined {
  if (call.arguments.length !== 1) return;
  const name = method(context, member);
  if (name === "Array.includes") return call.arguments[0];
  if (name !== "Array.find") return;
  const predicate = bodyOf(context.checker, call.arguments[0]);
  if (!predicate || predicate.parameters.length !== 1) return;
  const [parameter] = predicate.parameters;
  if (
    !ts.isIdentifier(parameter.name) || parameter.initializer ||
    parameter.dotDotDotToken
  ) return;
  const result = singleResult(predicate.body);
  if (
    !result || !ts.isBinaryExpression(result) ||
    result.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken
  ) return;
  const row = symbolAt(context.checker, parameter.name);
  const isRow = (expr: ts.Expression) =>
    ts.isIdentifier(expr) && symbolAt(context.checker, expr) === row;
  const left = unwrap(result.left), right = unwrap(result.right);
  const target = isRow(left) ? right : isRow(right) ? left : undefined;
  if (!target) return;
  let root = target;
  while (ts.isPropertyAccessExpression(root) && !root.questionDotToken) {
    root = root.expression;
  }
  if (ts.isIdentifier(root) && !isRow(root)) return target;
}

/** Recognizes a projection with one result and no observable local effects. */
export function projectionResult(
  body: ts.ConciseBody,
  symbols: Symbols,
): ts.Expression | undefined {
  if (!ts.isBlock(body)) return body;
  const statement = body.statements.at(-1);
  if (
    statement && ts.isReturnStatement(statement) &&
    body.statements.slice(0, -1).every((local) => pureBinding(local, symbols))
  ) {
    return statement.expression;
  }
}

/** Accepts immutable aliases that the projection can evaluate at their use sites. */
function pureBinding(
  statement: ts.Statement,
  symbols: Symbols,
): boolean {
  const { checker } = symbols;
  const seen = new Set<ts.Node>();
  function impure(node: ts.Node): boolean {
    if (
      writtenTarget(node) || ts.isNewExpression(node) ||
      ts.isThrowStatement(node)
    ) return true;
    if (ts.isCallExpression(node)) {
      const target = unwrap(node.expression);
      const helper = bodyOf(checker, target);
      if (helper) {
        if (!seen.has(helper)) {
          seen.add(helper);
          if (impure(helper.body)) return true;
        }
      } else {
        const method = symbols.libraryMember(symbolAt(checker, target))
          ?.replace(/^ReadonlyArray\./, "Array.");
        if (
          !method || method === "ObjectConstructor.assign" ||
          !(library.has(method) ||
            /^Array\.(filter|find|some|every|map|reduce)$/.test(method))
        ) return true;
      }
    }
    return !!ts.forEachChild(node, impure);
  }
  return ts.isVariableStatement(statement) &&
    (statement.declarationList.flags & ts.NodeFlags.BlockScoped) ===
      ts.NodeFlags.Const &&
    statement.declarationList.declarations.every((d) =>
      ts.isIdentifier(d.name) &&
      !!d.initializer && !impure(d.initializer)
    );
}
