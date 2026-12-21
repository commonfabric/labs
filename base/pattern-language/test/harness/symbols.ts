/** Identifies the two calls that need type information during plain evaluation. */

import ts from "typescript";

function unwrap(expression: ts.Expression): ts.Expression {
  while (
    ts.isParenthesizedExpression(expression) ||
    ts.isSatisfiesExpression(expression) ||
    ts.isAsExpression(expression) ||
    ts.isTypeAssertionExpression(expression) ||
    ts.isNonNullExpression(expression)
  ) expression = expression.expression;
  return expression;
}

function unalias(
  checker: ts.TypeChecker,
  symbol: ts.Symbol | undefined,
): ts.Symbol | undefined {
  return symbol && symbol.flags & ts.SymbolFlags.Alias
    ? checker.getAliasedSymbol(symbol)
    : symbol;
}

/** Resolves a call target through imports and literal property keys. */
function symbolAt(checker: ts.TypeChecker, node: ts.Expression) {
  if (ts.isElementAccessExpression(node)) {
    const key = checker.getTypeAtLocation(node.argumentExpression);
    if (key.isStringLiteral() || key.isNumberLiteral()) {
      return unalias(
        checker,
        checker.getTypeAtLocation(node.expression).getProperty(
          String(key.value),
        ),
      );
    }
  }
  return unalias(checker, checker.getSymbolAtLocation(node));
}

function constInitializer(
  declaration: ts.Declaration | undefined,
): ts.Expression | undefined {
  if (
    declaration && ts.isVariableDeclaration(declaration) &&
    (declaration.parent.flags & ts.NodeFlags.BlockScoped) === ts.NodeFlags.Const
  ) return declaration.initializer;
}

/** Follows constant aliases before identifying a call target. */
function resolveValue(
  checker: ts.TypeChecker,
  expression: ts.Expression,
): ts.Expression {
  const seen = new Set<ts.Expression>();
  let value = unwrap(expression);
  while (ts.isIdentifier(value) && !seen.has(value)) {
    seen.add(value);
    const initializer = constInitializer(
      symbolAt(checker, value)?.valueDeclaration,
    );
    if (!initializer) break;
    value = unwrap(initializer);
  }
  return value;
}

/** Resolves the original guard export even when a fixture aliases it. */
export function integrityGuardSymbol(
  program: ts.Program,
): ts.Symbol | undefined {
  const checker = program.getTypeChecker();
  for (const file of program.getSourceFiles()) {
    for (const statement of file.statements) {
      if (
        !ts.isImportDeclaration(statement) && !ts.isExportDeclaration(statement)
      ) continue;
      const specifier = statement.moduleSpecifier;
      if (
        !specifier || !ts.isStringLiteral(specifier) ||
        specifier.text !== "@commonfabric/pattern-language"
      ) continue;
      const module = checker.getSymbolAtLocation(specifier);
      if (module) {
        return unalias(
          checker,
          checker.getExportsOfModule(module).find((item) =>
            item.name === "hasIntegrity"
          ),
        );
      }
    }
  }
}

/** Returns the declaration reached by a call through a constant or import. */
export function callTarget(checker: ts.TypeChecker, call: ts.CallExpression) {
  return symbolAt(checker, resolveValue(checker, call.expression));
}
