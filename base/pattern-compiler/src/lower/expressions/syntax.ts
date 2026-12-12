/** Recognizes typed source forms shared by function and query lowering. */

import ts from "typescript";

import { memberKey, symbolAt, unwrap } from "../../check/symbols.ts";
import type { ExpressionLowerContext } from "./context.ts";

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
  if (owner === "Array" || owner === "ReadonlyArray") {
    if (
      context.checker.isArrayType(receiver) ||
      context.checker.isTupleType(receiver)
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
