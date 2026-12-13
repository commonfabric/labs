/** Symbol and syntax queries shared by the strict language checks. */

import ts from "typescript";

export function unwrap(expression: ts.Expression): ts.Expression {
  while (
    ts.isParenthesizedExpression(expression) ||
    ts.isSatisfiesExpression(expression) ||
    ts.isAsExpression(expression) ||
    ts.isTypeAssertionExpression(expression) ||
    ts.isNonNullExpression(expression)
  ) expression = expression.expression;
  return expression;
}

export function memberKey(
  node: ts.PropertyAccessExpression | ts.ElementAccessExpression,
  checker: ts.TypeChecker,
): string | undefined {
  if (ts.isPropertyAccessExpression(node)) return node.name.text;
  const type = checker.getTypeAtLocation(node.argumentExpression);
  return type.isStringLiteral() || type.isNumberLiteral()
    ? String(type.value)
    : undefined;
}

export function unalias(
  checker: ts.TypeChecker,
  symbol: ts.Symbol | undefined,
): ts.Symbol | undefined {
  return symbol && symbol.flags & ts.SymbolFlags.Alias
    ? checker.getAliasedSymbol(symbol)
    : symbol;
}

export function symbolAt(
  checker: ts.TypeChecker,
  node: ts.Node,
): ts.Symbol | undefined {
  if (ts.isElementAccessExpression(node)) {
    const key = memberKey(node, checker);
    if (key !== undefined) {
      return unalias(
        checker,
        checker.getTypeAtLocation(node.expression).getProperty(key),
      );
    }
  }
  if (
    ts.isIdentifier(node) && node.parent &&
    ts.isShorthandPropertyAssignment(node.parent) && node === node.parent.name
  ) {
    return unalias(
      checker,
      checker.getShorthandAssignmentValueSymbol(node.parent),
    );
  }
  if (ts.isBindingElement(node) && ts.isIdentifier(node.name)) {
    return unalias(checker, checker.getSymbolAtLocation(node.name));
  }
  return unalias(checker, checker.getSymbolAtLocation(node));
}

export function constInitializer(
  declaration: ts.Declaration | undefined,
): ts.Expression | undefined {
  if (
    declaration && ts.isVariableDeclaration(declaration) &&
    (declaration.parent.flags & ts.NodeFlags.BlockScoped) === ts.NodeFlags.Const
  ) return declaration.initializer;
}

export function resolveValue(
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

export type Body =
  & (
    | ts.ArrowFunction
    | ts.FunctionExpression
    | ts.FunctionDeclaration
    | ts.MethodDeclaration
  )
  & { readonly body: ts.ConciseBody };

export function isBody(node: ts.Node): node is Body {
  return (ts.isArrowFunction(node) || ts.isFunctionExpression(node) ||
    ts.isFunctionDeclaration(node) || ts.isMethodDeclaration(node)) &&
    node.body !== undefined;
}

export function bodyOf(
  checker: ts.TypeChecker,
  expression: ts.Expression,
): Body | undefined {
  const value = resolveValue(checker, expression);
  if (isBody(value)) return value;
  const symbol = symbolAt(checker, value);
  return symbol?.declarations?.find(isBody) ??
    symbol?.declarations?.flatMap((declaration) =>
      ts.isPropertyAssignment(declaration) &&
        isBody(unwrap(declaration.initializer))
        ? [unwrap(declaration.initializer) as Body]
        : []
    )[0];
}

export function containingBody(node: ts.Node): Body | undefined {
  for (let parent = node.parent; parent; parent = parent.parent) {
    if (isBody(parent)) return parent;
  }
}

/** Visits the callable's own return expressions, including an arrow body. */
export function forEachReturnExpression(
  body: Body,
  visit: (expression: ts.Expression) => void,
): void {
  if (!ts.isBlock(body.body)) {
    visit(body.body);
    return;
  }
  const visitStatement = (node: ts.Node): void => {
    if (ts.isFunctionLike(node)) return;
    if (ts.isReturnStatement(node) && node.expression) {
      visit(node.expression);
      return;
    }
    ts.forEachChild(node, visitStatement);
  };
  visitStatement(body.body);
}

export function walk(node: ts.Node, visit: (node: ts.Node) => void): void {
  visit(node);
  ts.forEachChild(node, (child) => walk(child, visit));
}

export function isAssignment(node: ts.BinaryExpression): boolean {
  return node.operatorToken.kind >= ts.SyntaxKind.FirstAssignment &&
    node.operatorToken.kind <= ts.SyntaxKind.LastAssignment;
}

export function writtenTarget(node: ts.Node): ts.Expression | undefined {
  if (ts.isBinaryExpression(node) && isAssignment(node)) return node.left;
  if (
    (ts.isForOfStatement(node) || ts.isForInStatement(node)) &&
    !ts.isVariableDeclarationList(node.initializer)
  ) return node.initializer;
  if (ts.isDeleteExpression(node)) return node.expression;
  if (
    (ts.isPrefixUnaryExpression(node) || ts.isPostfixUnaryExpression(node)) &&
    (node.operator === ts.SyntaxKind.PlusPlusToken ||
      node.operator === ts.SyntaxKind.MinusMinusToken)
  ) return node.operand;
}

/** Pairs a resolved signature's type parameters with its inferred or explicit arguments. */
export function signatureTypeBindings(
  checker: ts.TypeChecker,
  signature: ts.Signature | undefined,
  outer: ReadonlyMap<ts.Symbol, ts.Type>,
): ReadonlyMap<ts.Symbol, ts.Type> {
  const parameters = signature?.declaration?.typeParameters;
  if (!signature || !parameters?.length) return outer;
  const args = checker.getTypeArgumentsForResolvedSignature(signature);
  if (!args?.length) return outer;
  const bindings = new Map(outer);
  parameters.forEach((parameter, index) => {
    if (!ts.isTypeParameterDeclaration(parameter)) return;
    const symbol = symbolAt(checker, parameter.name);
    const argument = args[index];
    if (symbol && argument) {
      bindings.set(symbol, boundType(argument, outer));
    }
  });
  return bindings;
}

/** Resolves a type parameter through the bindings in scope. */
export function boundType(
  type: ts.Type,
  bindings: ReadonlyMap<ts.Symbol, ts.Type>,
): ts.Type {
  const seen = new Set<ts.Type>();
  while (type.flags & ts.TypeFlags.TypeParameter && !seen.has(type)) {
    const symbol = type.getSymbol();
    const argument = symbol && bindings.get(symbol);
    if (!argument) break;
    seen.add(type);
    type = argument;
  }
  return type;
}

const authoringPackage = "@commonfabric/pattern-language";

export class Symbols {
  readonly checker: ts.TypeChecker;
  readonly #exports = new Map<string, ts.Symbol>();
  readonly #legacyWrappers = new Map<ts.Symbol, string>();
  readonly #authoringFiles = new Set<ts.SourceFile>();
  readonly #program: ts.Program;

  constructor(program: ts.Program) {
    this.#program = program;
    this.checker = program.getTypeChecker();
    for (const file of program.getSourceFiles()) {
      for (const statement of file.statements) {
        if (
          !ts.isImportDeclaration(statement) &&
          !ts.isExportDeclaration(statement)
        ) continue;
        const specifier = statement.moduleSpecifier;
        if (!specifier || !ts.isStringLiteral(specifier)) continue;
        if (
          specifier.text !== authoringPackage &&
          specifier.text !== "commonfabric" &&
          specifier.text !== "@commonfabric/api"
        ) continue;
        const module = this.checker.getSymbolAtLocation(specifier);
        if (!module) continue;
        if (specifier.text !== authoringPackage) {
          for (const exported of this.checker.getExportsOfModule(module)) {
            if (!["computed", "lift", "derive"].includes(exported.name)) {
              continue;
            }
            const symbol = unalias(this.checker, exported);
            if (symbol) this.#legacyWrappers.set(symbol, exported.name);
          }
          continue;
        }
        for (const exported of this.checker.getExportsOfModule(module)) {
          const symbol = unalias(this.checker, exported);
          if (!symbol) continue;
          this.#exports.set(exported.name, symbol);
          for (const declaration of symbol.declarations ?? []) {
            this.#authoringFiles.add(declaration.getSourceFile());
          }
        }
      }
    }
  }

  authoringSymbol(name: string): ts.Symbol | undefined {
    return this.#exports.get(name);
  }

  isAuthoringDeclaration(declaration: ts.Node | undefined): boolean {
    return !!declaration &&
      this.#authoringFiles.has(declaration.getSourceFile());
  }

  isLibraryDeclaration(declaration: ts.Node): boolean {
    return this.#program.isSourceFileDefaultLibrary(
      declaration.getSourceFile(),
    );
  }

  isNamed(symbol: ts.Symbol | undefined, name: string): boolean {
    return symbol !== undefined && symbol === this.#exports.get(name);
  }

  /** Follows outer type aliases before TypeScript erases `AdmitsSender<T>`. */
  admitsSender(node: ts.Node | undefined): boolean {
    const seen = new Set<ts.Symbol>();
    while (node) {
      if (ts.isParenthesizedTypeNode(node)) {
        node = node.type;
        continue;
      }
      const name = ts.isTypeReferenceNode(node)
        ? node.typeName
        : ts.isExpressionWithTypeArguments(node)
        ? node.expression
        : undefined;
      if (!name) return false;
      const symbol = symbolAt(this.checker, name);
      if (!symbol || seen.has(symbol)) return false;
      if (this.isNamed(symbol, "AdmitsSender")) return true;
      seen.add(symbol);
      node = symbol.declarations?.find(ts.isTypeAliasDeclaration)?.type;
    }
    return false;
  }

  callName(call: ts.CallExpression): string | undefined {
    const symbol = symbolAt(
      this.checker,
      resolveValue(this.checker, call.expression),
    );
    for (const [name, exported] of this.#exports) {
      if (symbol === exported) return name;
    }
  }

  legacyWrapper(symbol: ts.Symbol | undefined): string | undefined {
    return symbol && this.#legacyWrappers.get(symbol);
  }

  isType(type: ts.Type, name: string, seen = new Set<ts.Type>()): boolean {
    if (seen.has(type)) return false;
    seen.add(type);
    if (
      this.isNamed(type.aliasSymbol, name) ||
      this.isNamed(type.getSymbol(), name)
    ) return true;
    if (type.isUnionOrIntersection()) {
      return type.types.some((part) => this.isType(part, name, seen));
    }
    return type.getBaseTypes()?.some((base) => this.isType(base, name, seen)) ??
      false;
  }

  isJsxEvent(attribute: ts.JsxAttribute): boolean {
    const tag = attribute.parent.parent.tagName;
    if (
      ts.isIdentifier(tag) && /^[a-z]/u.test(tag.text) &&
      ts.isIdentifier(attribute.name) && /^on[A-Z]/u.test(attribute.name.text)
    ) return true;
    const initializer = attribute.initializer;
    if (
      initializer && ts.isJsxExpression(initializer) && initializer.expression
    ) {
      const type = this.checker.getContextualType(initializer.expression);
      return !!type &&
        (this.isType(type, "Verb") || this.isType(type, "Writable"));
    }
    return false;
  }

  librarySymbol(symbol: ts.Symbol | undefined): boolean {
    return !!symbol?.declarations?.some((decl) =>
      this.isLibraryDeclaration(decl)
    );
  }

  libraryMember(symbol: ts.Symbol | undefined): string | undefined {
    for (const declaration of symbol?.declarations ?? []) {
      if (!this.isLibraryDeclaration(declaration)) continue;
      const parent = declaration.parent;
      if (ts.isInterfaceDeclaration(parent) || ts.isModuleDeclaration(parent)) {
        return `${parent.name.text}.${symbol!.name}`;
      }
    }
  }

  authoringMember(symbol: ts.Symbol | undefined): string | undefined {
    for (const declaration of symbol?.declarations ?? []) {
      if (!this.isAuthoringDeclaration(declaration)) continue;
      for (let parent = declaration.parent; parent; parent = parent.parent) {
        if (
          ts.isInterfaceDeclaration(parent) || ts.isTypeAliasDeclaration(parent)
        ) {
          const owner = symbolAt(this.checker, parent.name);
          for (const name of ["Writable", "Collection", "PatternRef"]) {
            if (this.isNamed(owner, name)) return `${name}.${symbol!.name}`;
          }
          break;
        }
      }
    }
  }
}
