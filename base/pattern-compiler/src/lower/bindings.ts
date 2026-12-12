/** Traces state and ambient context by their authored parameter declarations. */

import ts from "typescript";

import {
  constInitializer,
  memberKey,
  symbolAt,
  unwrap,
} from "../check/symbols.ts";

/** Finds the member path from a particular parameter through immutable aliases. */
export function parameterPath(
  checker: ts.TypeChecker,
  node: ts.Expression | ts.Symbol,
  parameter: ts.ParameterDeclaration | undefined,
): readonly string[] | undefined {
  if (!parameter) return;
  const seen = new Set<ts.Node>();
  const visit = (raw: ts.Expression): readonly string[] | undefined => {
    const value = unwrap(raw);
    if (
      ts.isPropertyAccessExpression(value) ||
      ts.isElementAccessExpression(value)
    ) {
      const parent = visit(value.expression);
      const key = memberKey(value, checker);
      if (parent && key !== undefined) return [...parent, key];
    }
    if (ts.isIdentifier(value)) {
      return declaration(symbolAt(checker, value)?.valueDeclaration);
    }
  };
  const declaration = (
    binding: ts.Declaration | undefined,
  ): readonly string[] | undefined => {
    if (!binding || seen.has(binding)) return;
    seen.add(binding);
    if (binding === parameter) return [];
    if (
      ts.isBindingElement(binding) &&
      ts.isObjectBindingPattern(binding.parent) &&
      !binding.dotDotDotToken && !binding.initializer
    ) {
      const key = binding.propertyName ?? binding.name;
      if (ts.isIdentifier(key) || ts.isStringLiteralLike(key)) {
        const parent = declaration(binding.parent.parent);
        if (parent) return [...parent, key.text];
      }
    }
    const value = constInitializer(binding);
    if (value) return visit(value);
  };
  return "getName" in node ? declaration(node.valueDeclaration) : visit(node);
}
