/** Checks stored shapes and statically declared policies. */

import ts from "typescript";

import type { Report } from "./diagnostic.ts";
import {
  bodyOf,
  constInitializer,
  containingBody,
  resolveValue,
  symbolAt,
  type Symbols,
  unwrap,
} from "./symbols.ts";

const policyArguments = new Map<string, number[]>([
  ["Confidential", [1]],
  ["Cfc", [1]],
  ["Integrity", [1]],
  ["AddIntegrity", [1]],
  ["RequiresIntegrity", [1]],
  ["MaxConfidentiality", [1]],
  ["AnyOf", [0]],
  ["ExactCopy", [1]],
  ["WriteAuthorizedBy", [1]],
  ["WritePolicyAnyOf", [1]],
  ["TrustedActionWrite", [1, 2, 3]],
  ["TrustedActionWriteWithIntegrity", [1, 2, 3, 4]],
  ["TrustedActionUiContract", [1, 2, 3]],
  ["PolicyOf", [0]],
  ["Reclassified", [1]],
  ["hasIntegrity", [0]],
]);

const atomLists = new Set([
  "AddIntegrity",
  "AnyOf",
  "Confidential",
  "Integrity",
  "MaxConfidentiality",
  "RequiresIntegrity",
  "hasIntegrity",
]);

const scopes = ["PerSpace", "PerUser", "PerSession"];
const referenceTypes = [
  "Pattern",
  "PatternRef",
  "PerRowRef",
  "Writable",
  "Verb",
  "Members",
  "InstanceRef",
  "Collection",
  "PatternState",
];
const storedWrappers = [...scopes, ...referenceTypes, "Default"];

type TypeBindings = ReadonlyMap<ts.Symbol, ts.TypeNode>;
type TypeApplication = ts.TypeReferenceNode | ts.ExpressionWithTypeArguments;

export class SchemaChecks {
  readonly #symbols: Symbols;
  readonly #report: Report;
  readonly #checker: ts.TypeChecker;
  readonly #authored: ReadonlySet<ts.SourceFile>;
  readonly #eventTypes: { type: ts.Type; location: ts.Node }[] = [];
  readonly #policyConstants = new Set<ts.VariableDeclaration>();
  readonly #checkedSyntax = new Map<string, Set<ts.TypeNode>>();
  readonly #rowTypes = new Set<ts.Type>();
  readonly #rowSymbols = new Set<ts.Symbol>();

  constructor(
    symbols: Symbols,
    report: Report,
    authored: ReadonlySet<ts.SourceFile>,
  ) {
    this.#symbols = symbols;
    this.#checker = symbols.checker;
    this.#report = report;
    this.#authored = authored;
  }

  typeReference(node: TypeApplication): void {
    this.#visitTypeReference(node, new Map(), new Set(), true);
  }

  integrityGuard(node: ts.CallExpression): void {
    const requirement = node.typeArguments?.[0];
    if (requirement) {
      this.#policy(requirement, new Map(), false, requirement, true);
    } else {this.#report(
        node,
        "LANG-27",
        "The integrity guard requires a statically declared requirement.",
        "Supply a concrete requirement, as in `hasIntegrity<readonly [Evidence]>(value)`.",
      );}
  }

  boundary(node: ts.CallExpression, kind: "pattern" | "handler"): void {
    const body = node.arguments[0] && bodyOf(this.#checker, node.arguments[0]);
    const signature = body && this.#checker.getSignatureFromDeclaration(body);
    for (const index of [0, 1]) {
      const argument = node.typeArguments?.[index];
      const parameter = body?.parameters[index];
      if (kind === "pattern" && index === 1) {
        if (argument) this.#storedNode(argument, "LANG-97");
        if (signature && body) {
          if (body.type) this.#storedNode(body.type, "LANG-97");
          else {
            this.#stored(
              this.#checker.getReturnTypeOfSignature(signature),
              body.body,
              "LANG-97",
              new Set(),
            );
          }
        }
      } else {
        const rule = kind === "handler" && index === 0 ? "LANG-98" : "LANG-96";
        const type = argument
          ? this.#checker.getTypeFromTypeNode(argument)
          : parameter && this.#checker.getTypeAtLocation(parameter);
        const annotation = argument ?? parameter?.type;
        const location = annotation ?? parameter;
        if (type && location) {
          if (annotation) this.#storedNode(annotation, rule);
          else this.#stored(type, location, rule, new Set());
          if (rule === "LANG-98") this.#eventTypes.push({ type, location });
        }
      }
    }
  }

  finish(): void {
    for (const { type, location } of this.#eventTypes) {
      this.#eventAuthority(type, location, new Set());
    }
  }

  isPolicyConstant(declaration: ts.VariableDeclaration): boolean {
    return this.#policyConstants.has(declaration);
  }

  isRow(type: ts.Type): boolean {
    return this.#rowTypes.has(type) ||
      [type.aliasSymbol, type.getSymbol()].some((symbol) =>
        !!symbol && this.#rowSymbols.has(symbol)
      ) ||
      this.#symbols.isType(type, "Statement") ||
      this.#symbols.isType(type, "InstanceRef") ||
      (type.isUnionOrIntersection() &&
        type.types.some((part) => this.isRow(part)));
  }

  statementDeclaration(node: ts.Node): void {
    if (
      (ts.isInterfaceDeclaration(node) || ts.isTypeAliasDeclaration(node)) &&
      this.#symbols.isType(
        this.#checker.getTypeAtLocation(node.name),
        "Statement",
      )
    ) {
      this.#stored(
        this.#checker.getTypeAtLocation(node.name),
        node.name,
        "LANG-96",
        new Set(),
      );
    }
  }

  kept(node: ts.VariableDeclaration): boolean {
    const type = node.type;
    if (!type || !this.#isKept(type, new Set())) return false;
    const value = node.initializer;
    const resolved = value && this.#checker.getTypeAtLocation(value);
    if (!resolved || !this.#array(resolved)) {
      this.#report(
        type,
        "LANG-83",
        "`Kept` requires a derived collection.",
        "Declare a derived array, as in `const rows: Kept<Row[]> = source.filter(predicate)`.",
      );
    } else if (!(node.parent.flags & ts.NodeFlags.Const)) {
      this.#report(
        type,
        "LANG-83",
        "`Kept` requires a constant declaration.",
        "Declare the collection with `const rows: Kept<Row[]> = source.filter(predicate)`.",
      );
    }
    return true;
  }

  #isKept(node: ts.TypeNode, seen: Set<ts.Symbol>): boolean {
    if (ts.isParenthesizedTypeNode(node)) return this.#isKept(node.type, seen);
    if (!ts.isTypeReferenceNode(node)) return false;
    const symbol = symbolAt(this.#checker, node.typeName);
    if (this.#symbols.isNamed(symbol, "Kept")) return true;
    if (!symbol || seen.has(symbol)) return false;
    seen.add(symbol);
    const alias = symbol.declarations?.find(ts.isTypeAliasDeclaration);
    return !!alias && this.#isKept(alias.type, seen);
  }

  #array(type: ts.Type): boolean {
    return this.#checker.isArrayType(type) || this.#checker.isTupleType(type) ||
      (type.isIntersection() && type.types.some((part) => this.#array(part)));
  }

  #visitTypeReference(
    node: TypeApplication,
    bindings: TypeBindings,
    seen: Set<ts.Symbol>,
    generic: boolean,
    use: ts.Node = node,
  ): void {
    const symbol = this.#typeSymbol(node);
    if (!symbol || seen.has(symbol)) return;
    for (const [name, indices] of policyArguments) {
      if (!this.#symbols.isNamed(symbol, name)) continue;
      for (const index of indices) {
        const parameter = node.typeArguments?.[index];
        if (parameter) {
          this.#policy(
            parameter,
            bindings,
            generic,
            use === node ? parameter : use,
            atomLists.has(name),
          );
        }
      }
      return;
    }

    if (this.#symbols.isNamed(symbol, "Default")) {
      const value = node.typeArguments?.[1];
      if (value && !this.#constantType(value, bindings, new Set(), generic)) {
        this.#report(
          use === node ? value : use,
          "LANG-14",
          "A default requires a single statically known value.",
          "Supply a literal default such as `Default<number, 0>` or `Default<Row[], []>`.",
        );
      }
    }
    if (scopes.some((name) => this.#symbols.isNamed(symbol, name))) {
      const inner = node.typeArguments?.[0];
      if (
        inner &&
        scopes.some((name) => this.#scopeIn(inner, name, bindings, new Set()))
      ) {
        this.#report(
          use,
          "LANG-12",
          "A field has more than one scope wrapper.",
          "Give the field one scope, for example `PerSession<Value>`.",
        );
      }
    }
    seen.add(symbol);
    for (const declaration of this.#typeDeclarations(symbol)) {
      const nested = this.#bindTypes(declaration, node, bindings);
      const visit = (child: ts.Node): void => {
        if (
          ts.isTypeReferenceNode(child) ||
          ts.isExpressionWithTypeArguments(child)
        ) {
          this.#visitTypeReference(child, nested, seen, generic, use);
        }
        ts.forEachChild(child, visit);
      };
      visit(declaration);
    }
    seen.delete(symbol);
  }

  #typeSymbol(node: TypeApplication): ts.Symbol | undefined {
    return symbolAt(
      this.#checker,
      ts.isTypeReferenceNode(node) ? node.typeName : node.expression,
    );
  }

  #typeDeclarations(
    symbol: ts.Symbol,
  ): (ts.TypeAliasDeclaration | ts.InterfaceDeclaration)[] {
    return symbol.declarations?.filter((
      declaration,
    ): declaration is ts.TypeAliasDeclaration | ts.InterfaceDeclaration =>
      (ts.isTypeAliasDeclaration(declaration) ||
        ts.isInterfaceDeclaration(declaration)) &&
      this.#authored.has(declaration.getSourceFile())
    ) ?? [];
  }

  #bindTypes(
    declaration: ts.TypeAliasDeclaration | ts.InterfaceDeclaration,
    node: TypeApplication,
    bindings: TypeBindings,
  ): TypeBindings {
    const nested = new Map(bindings);
    declaration.typeParameters?.forEach((parameter, index) => {
      const key = symbolAt(this.#checker, parameter.name);
      const argument = node.typeArguments?.[index];
      const value = argument
        ? this.#substitution(argument, bindings)
        : parameter.default && this.#substitution(parameter.default, nested);
      if (key && value) nested.set(key, value);
    });
    return nested;
  }

  #substitution(node: ts.TypeNode, bindings: TypeBindings): ts.TypeNode {
    if (!ts.isTypeReferenceNode(node)) return node;
    const symbol = symbolAt(this.#checker, node.typeName);
    return (symbol && bindings.get(symbol)) ?? node;
  }

  #scopeIn(
    initial: ts.TypeNode,
    name: string,
    bindings: TypeBindings,
    seen: Set<ts.Symbol>,
  ): boolean {
    const node = this.#substitution(initial, bindings);
    if (ts.isParenthesizedTypeNode(node)) {
      return this.#scopeIn(node.type, name, bindings, seen);
    }
    if (ts.isIntersectionTypeNode(node) || ts.isUnionTypeNode(node)) {
      return node.types.some((part) =>
        this.#scopeIn(part, name, bindings, seen)
      );
    }
    if (!ts.isTypeReferenceNode(node)) return false;
    const symbol = symbolAt(this.#checker, node.typeName);
    if (this.#symbols.isNamed(symbol, name)) return true;
    if (!symbol || seen.has(symbol)) return false;
    if (
      this.#symbols.isNamed(symbol, "Default") ||
      [...policyArguments.keys()].some((policy) =>
        this.#symbols.isNamed(symbol, policy)
      )
    ) {
      const value = node.typeArguments?.[0];
      return !!value && this.#scopeIn(value, name, bindings, seen);
    }
    const alias = symbol.declarations?.find(ts.isTypeAliasDeclaration);
    if (!alias || !this.#authored.has(alias.getSourceFile())) return false;
    const nested = new Map(bindings);
    alias.typeParameters?.forEach((parameter, index) => {
      const key = symbolAt(this.#checker, parameter.name);
      const argument = node.typeArguments?.[index] ?? parameter.default;
      if (key && argument) {
        nested.set(key, this.#substitution(argument, bindings));
      }
    });
    return this.#scopeIn(alias.type, name, nested, new Set(seen).add(symbol));
  }

  #policy(
    node: ts.TypeNode,
    bindings: TypeBindings,
    generic = false,
    location: ts.Node = node,
    structured = false,
  ): void {
    const dependencies = new Set<ts.VariableDeclaration>();
    if (this.#constantType(node, bindings, new Set(), generic, dependencies)) {
      for (const constant of dependencies) this.#policyConstants.add(constant);
      if (
        structured &&
        !this.#atomList(
          this.#checker.getTypeFromTypeNode(this.#substitution(node, bindings)),
          generic,
        )
      ) {
        this.#report(
          location,
          "LANG-23",
          "A policy clause requires structured atoms in a tuple.",
          "Declare atom parameters in a record type and place the atoms in a tuple, as in `readonly [ReaderAtom]`.",
        );
      }
      return;
    }
    this.#report(
      location,
      "LANG-27",
      "The policy argument does not resolve to a compile-time constant.",
      "Declare exact atom parameters in a literal tuple type, such as `readonly [Atom]`, or use `typeof atoms` with a statically initialized `as const` tuple.",
    );
  }

  #atomList(type: ts.Type, generic: boolean): boolean {
    if (type.flags & ts.TypeFlags.TypeParameter) return generic;
    if (!this.#checker.isTupleType(type)) return false;
    const atom = (element: ts.Type): boolean =>
      this.#checker.isTupleType(element)
        ? this.#atomList(element, generic)
        : element.isIntersection()
        ? element.types.every(atom)
        : !!(element.flags & ts.TypeFlags.Object) ||
          (generic && !!(element.flags & ts.TypeFlags.TypeParameter));
    return this.#checker.getTypeArguments(type as ts.TypeReference).every(atom);
  }

  #constantType(
    initial: ts.TypeNode,
    bindings: TypeBindings,
    seen: Set<ts.Symbol>,
    generic: boolean,
    dependencies = new Set<ts.VariableDeclaration>(),
  ): boolean {
    const node = this.#substitution(initial, bindings);
    if (ts.isTypeQueryNode(node)) {
      const declaration = symbolAt(this.#checker, node.exprName)
        ?.valueDeclaration;
      return this.#constantBinding(declaration, new Set(), dependencies);
    }
    if (
      ts.isParenthesizedTypeNode(node) || ts.isTypeOperatorNode(node) ||
      ts.isNamedTupleMember(node)
    ) {
      return this.#constantType(
        node.type,
        bindings,
        seen,
        generic,
        dependencies,
      );
    }
    if (ts.isTupleTypeNode(node)) {
      return node.elements.every((item) =>
        this.#constantType(item, bindings, seen, generic, dependencies)
      );
    }
    if (ts.isTypeLiteralNode(node)) {
      return node.members.every((member) =>
        ts.isPropertySignature(member) && !member.questionToken &&
        !!member.type &&
        !ts.isComputedPropertyName(member.name) &&
        this.#constantType(member.type, bindings, seen, generic, dependencies)
      );
    }
    if (ts.isIntersectionTypeNode(node)) {
      return node.types.every((part) =>
        this.#constantType(part, bindings, seen, generic, dependencies)
      );
    }
    if (ts.isLiteralTypeNode(node)) return true;
    if (ts.isTypeReferenceNode(node)) {
      const symbol = symbolAt(this.#checker, node.typeName);
      if (this.#symbols.isNamed(symbol, "CurrentPrincipal")) return true;
      if (!symbol || seen.has(symbol)) return false;
      if (symbol.flags & ts.SymbolFlags.TypeParameter) return generic;
      const alias = symbol.declarations?.find(ts.isTypeAliasDeclaration);
      if (alias) {
        const nested = new Map(bindings);
        alias.typeParameters?.forEach((parameter, index) => {
          const key = symbolAt(this.#checker, parameter.name);
          const argument = node.typeArguments?.[index] ?? parameter.default;
          if (key && argument) {
            nested.set(key, this.#substitution(argument, bindings));
          }
        });
        return this.#constantType(
          alias.type,
          nested,
          new Set(seen).add(symbol),
          generic,
          dependencies,
        );
      }
    }
    const type = this.#checker.getTypeFromTypeNode(node);
    return this.#literalShape(type, node, new Set());
  }

  #literalShape(type: ts.Type, node: ts.Node, seen: Set<ts.Type>): boolean {
    if (
      type.flags &
      (ts.TypeFlags.Literal | ts.TypeFlags.Null | ts.TypeFlags.Undefined)
    ) return true;
    if (
      seen.has(type) || type.isUnion() || !type.getProperties().length ||
      !(type.flags & ts.TypeFlags.Object) || type.getCallSignatures().length ||
      this.#checker.getIndexInfosOfType(type).length
    ) return false;
    const path = new Set(seen).add(type);
    return type.getProperties().every((property) =>
      !(property.flags & ts.SymbolFlags.Optional) &&
      this.#literalShape(
        this.#checker.getTypeOfSymbolAtLocation(property, node),
        node,
        path,
      )
    );
  }

  #constantExpression(
    initial: ts.Expression,
    seen: Set<ts.Expression>,
    dependencies: Set<ts.VariableDeclaration>,
  ): boolean {
    const node = unwrap(initial);
    if (seen.has(node)) return false;
    const path = new Set(seen).add(node);
    const constant = (value: ts.Expression) =>
      this.#constantExpression(value, path, dependencies);
    if (
      ts.isLiteralExpression(node) ||
      node.kind === ts.SyntaxKind.TrueKeyword ||
      node.kind === ts.SyntaxKind.FalseKeyword ||
      node.kind === ts.SyntaxKind.NullKeyword
    ) return true;
    if (ts.isPrefixUnaryExpression(node)) {
      return (node.operator === ts.SyntaxKind.MinusToken ||
        node.operator === ts.SyntaxKind.PlusToken) &&
        ts.isNumericLiteral(node.operand);
    }
    if (ts.isArrayLiteralExpression(node)) {
      return node.elements.every((element) =>
        ts.isSpreadElement(element)
          ? constant(element.expression)
          : constant(element)
      );
    }
    if (ts.isObjectLiteralExpression(node)) {
      return node.properties.every((property) => {
        if (ts.isPropertyAssignment(property)) {
          return !ts.isComputedPropertyName(property.name) &&
            constant(property.initializer);
        }
        if (ts.isShorthandPropertyAssignment(property)) {
          return this.#constantBinding(
            this.#checker.getShorthandAssignmentValueSymbol(property)
              ?.valueDeclaration,
            path,
            dependencies,
          );
        }
        return ts.isSpreadAssignment(property) && constant(property.expression);
      });
    }
    if (ts.isCallExpression(node)) {
      const target = resolveValue(this.#checker, node.expression);
      if (this.#symbols.callName(node) === "handler") {
        return !!node.arguments[0] &&
          !!bodyOf(this.#checker, node.arguments[0]);
      }
      if (
        ts.isPropertyAccessExpression(target) ||
        ts.isElementAccessExpression(target)
      ) {
        const root = resolveValue(this.#checker, target.expression);
        return this.#symbols.isNamed(
          symbolAt(this.#checker, root),
          "cfcAtom",
        ) &&
          !!symbolAt(this.#checker, target) &&
          node.arguments.every(constant);
      }
    }
    const declaration = symbolAt(this.#checker, node)?.valueDeclaration;
    if (declaration && ts.isPropertyAssignment(declaration)) {
      return (ts.isPropertyAccessExpression(node) ||
        ts.isElementAccessExpression(node)) &&
        constant(node.expression) && constant(declaration.initializer);
    }
    return this.#constantBinding(declaration, path, dependencies);
  }

  #constantBinding(
    declaration: ts.Declaration | undefined,
    seen: Set<ts.Expression>,
    dependencies: Set<ts.VariableDeclaration>,
  ): boolean {
    if (
      !declaration || !ts.isVariableDeclaration(declaration) ||
      containingBody(declaration)
    ) return false;
    const initializer = constInitializer(declaration);
    if (!initializer) return false;
    dependencies.add(declaration);
    return this.#constantExpression(initializer, seen, dependencies);
  }

  #storedNode(node: ts.TypeNode, rule: string): void {
    this.#stored(
      this.#checker.getTypeFromTypeNode(node),
      node,
      rule,
      new Set(),
    );
    this.#checkStoredSyntax(node, rule);
  }

  #checkStoredSyntax(node: ts.TypeNode, rule: string): void {
    const checked = this.#checkedSyntax.get(rule) ?? new Set<ts.TypeNode>();
    if (checked.has(node)) return;
    checked.add(node);
    this.#checkedSyntax.set(rule, checked);
    this.#storedSyntax(node, rule, new Map(), new Set());
  }

  #valueAnnotation(node: ts.Node): ts.TypeNode | undefined {
    if (ts.isTypeNode(node)) return node;
    if (!ts.isExpression(node)) return undefined;
    const value = unwrap(node);
    if (ts.isCallExpression(value)) {
      const type = this.#checker.getResolvedSignature(value)?.declaration?.type;
      if (type && ts.isTypeNode(type)) return type;
      return undefined;
    }
    const declaration = symbolAt(this.#checker, value)?.valueDeclaration;
    if (
      declaration &&
      (ts.isVariableDeclaration(declaration) || ts.isParameter(declaration) ||
        ts.isPropertySignature(declaration))
    ) return declaration.type;
  }

  // A wrapper can erase its argument before TypeScript exposes the stored type.
  #storedSyntax(
    node: ts.Node,
    rule: string,
    bindings: TypeBindings,
    seen: Set<ts.Node | ts.Symbol>,
    insideWrapper = false,
  ): void {
    if (seen.has(node)) return;
    const path = new Set(seen).add(node);
    if (
      ts.isPropertySignature(node) &&
      this.#metadata(symbolAt(this.#checker, node.name))
    ) return;
    if (ts.isFunctionTypeNode(node) || ts.isMethodSignature(node)) {
      for (const parameter of node.parameters) {
        if (parameter.type) {
          this.#storedSyntax(parameter.type, "LANG-98", bindings, path);
        }
      }
      if (rule === "LANG-97" && node.type) {
        this.#storedSyntax(node.type, rule, bindings, path, insideWrapper);
      }
      return;
    }
    if (ts.isTypeParameterDeclaration(node)) return;
    if (
      ts.isConditionalTypeNode(node) || ts.isIndexedAccessTypeNode(node) ||
      ts.isTypeQueryNode(node) ||
      ts.isTypeOperatorNode(node) &&
        node.operator !== ts.SyntaxKind.ReadonlyKeyword
    ) {
      if (insideWrapper) {
        this.#stored(
          this.#checker.getTypeAtLocation(node),
          node,
          rule,
          new Set(),
        );
      }
      return;
    }
    if (
      ts.isTypeReferenceNode(node) || ts.isExpressionWithTypeArguments(node)
    ) {
      const symbol = this.#typeSymbol(node);
      const bound = symbol && bindings.get(symbol);
      if (bound) {
        this.#storedSyntax(bound, rule, bindings, path, insideWrapper);
        return;
      }
      if (symbol && path.has(symbol)) return;
      if (
        [...policyArguments.keys()].some((name) =>
          this.#symbols.isNamed(symbol, name)
        )
      ) {
        const value = node.typeArguments?.[0];
        if (value) {
          this.#storedSyntax(value, rule, bindings, path, insideWrapper);
        }
        return;
      }
      if (storedWrappers.some((name) => this.#symbols.isNamed(symbol, name))) {
        node.typeArguments?.forEach((argument, index) => {
          const argumentRule = this.#symbols.isNamed(symbol, "Verb")
            ? "LANG-98"
            : index === 1 && symbol &&
                ["Pattern", "PatternRef", "PerRowRef"].includes(symbol!.name)
            ? "LANG-97"
            : rule;
          this.#stored(
            this.#checker.getTypeFromTypeNode(
              this.#substitution(argument, bindings),
            ),
            argument,
            argumentRule,
            new Set(),
          );
          this.#storedSyntax(argument, argumentRule, bindings, path, true);
        });
        return;
      }
      if (symbol) {
        path.add(symbol);
        const declarations = this.#typeDeclarations(symbol);
        for (const declaration of declarations) {
          const nested = this.#bindTypes(declaration, node, bindings);
          const children = ts.isTypeAliasDeclaration(declaration)
            ? [declaration.type]
            : [...declaration.heritageClauses ?? [], ...declaration.members];
          for (const child of children) {
            this.#storedSyntax(child, rule, nested, path, insideWrapper);
          }
        }
        if (declarations.length) return;
      }
    }
    if (
      insideWrapper &&
      ts.isLiteralTypeNode(node) &&
      node.literal.kind === ts.SyntaxKind.NullKeyword
    ) {
      this.#stored(
        this.#checker.getTypeAtLocation(node),
        node.parent,
        rule,
        new Set(),
      );
    }
    ts.forEachChild(node, (child) => {
      this.#storedSyntax(child, rule, bindings, path, insideWrapper);
    });
  }

  #stored(
    type: ts.Type,
    node: ts.Node,
    rule: string,
    seen: Set<ts.Type>,
  ): void {
    const verb = this.#symbols.authoringSymbol("Verb")?.declarations?.find(
      ts.isTypeAliasDeclaration,
    );
    const invalidVerb = verb && ts.isConditionalTypeNode(verb.type) &&
      this.#checker.getTypeFromTypeNode(verb.type.falseType);
    if (type === invalidVerb) {
      this.#report(
        node,
        "LANG-98",
        "A verb event type includes `null`.",
        "Use an optional field or `T | undefined` in the event type.",
      );
      return;
    }
    if (seen.has(type)) return;
    seen = new Set(seen).add(type);
    if (type.flags & ts.TypeFlags.Never) {
      const annotation = this.#valueAnnotation(node);
      if (annotation && this.#authored.has(annotation.getSourceFile())) {
        this.#checkStoredSyntax(annotation, rule);
      }
      return;
    }
    if (type.flags & ts.TypeFlags.Null) {
      this.#report(
        node,
        rule,
        "Stored state and boundary data use `undefined` for absence. This type includes `null`.",
        "Use `T | undefined` or an optional field, and map decoded values with `value ?? undefined` before passing or storing them.",
      );
      return;
    }

    if (ts.isTypeReferenceNode(node)) {
      const symbol = symbolAt(this.#checker, node.typeName);
      if (
        this.#symbols.isNamed(symbol, "Kept") || this.#isKept(node, new Set())
      ) {
        this.#report(
          node,
          "LANG-83",
          "A stored field or collection input cannot be `Kept`.",
          "Keep the field typed as `Row[]`; apply `Kept<Row[]>` to a derived collection declaration.",
        );
      }
    }
    if (
      !type.isUnion() &&
      (this.#symbols.isType(type, "Principal") ||
        this.#symbols.isType(type, "Vector"))
    ) return;
    if (type.isUnionOrIntersection()) {
      for (const part of type.types) this.#stored(part, node, rule, seen);
      return;
    }

    if (
      type.flags &
      (ts.TypeFlags.Any | ts.TypeFlags.Unknown |
        ts.TypeFlags.TypeParameter | ts.TypeFlags.StringLike |
        ts.TypeFlags.NumberLike |
        ts.TypeFlags.BigIntLike | ts.TypeFlags.BooleanLike |
        ts.TypeFlags.VoidLike |
        ts.TypeFlags.Undefined)
    ) return;

    if (
      this.#symbols.isType(type, "PatternRef") &&
      type.flags & ts.TypeFlags.Object &&
      (type as ts.ObjectType).objectFlags & ts.ObjectFlags.Reference
    ) {
      const [input, output] = this.#checker.getTypeArguments(
        type as ts.TypeReference,
      );
      if (input) this.#stored(input, node, "LANG-96", seen);
      if (output) this.#stored(output, node, "LANG-97", seen);
      return;
    }

    const typeSymbol = type.getSymbol();
    if (
      this.#symbols.librarySymbol(typeSymbol) &&
      [
        "Map",
        "Set",
        "ReadonlyMap",
        "ReadonlySet",
        "WeakMap",
        "WeakSet",
        "Date",
        "Promise",
        "RegExp",
      ].includes(typeSymbol!.name)
    ) {
      this.#report(
        node,
        "LANG-9",
        "This library object is not a stored field type.",
        "Store a typed record, an array of entries, or a scalar; construct function-local library values when needed.",
      );
      return;
    }
    if (
      typeSymbol && this.#symbols.librarySymbol(typeSymbol) &&
      ["Uint8Array", "ArrayBuffer"].includes(typeSymbol.name)
    ) return;

    if (this.#array(type)) {
      const element = this.#checker.getIndexTypeOfType(
        type,
        ts.IndexKind.Number,
      );
      if (element) {
        for (const part of element.isUnion() ? element.types : [element]) {
          if (
            rule === "LANG-96" &&
            (part.flags & ts.TypeFlags.Object || part.isIntersection()) &&
            !this.#symbols.isType(part, "Principal")
          ) {
            this.#rowTypes.add(part);
            const symbol = part.aliasSymbol ?? part.getSymbol();
            if (symbol) this.#rowSymbols.add(symbol);
          }
        }
        this.#stored(element, node, rule, seen);
      }
      return;
    }

    if (this.#symbols.isType(type, "Writable")) {
      for (
        const getter of type.getProperty("get")
          ? [type.getProperty("get")!]
          : []
      ) {
        for (
          const signature of this.#checker.getTypeOfSymbolAtLocation(
            getter,
            node,
          ).getCallSignatures()
        ) {
          this.#stored(
            this.#checker.getReturnTypeOfSignature(signature),
            node,
            rule,
            seen,
          );
        }
      }
      return;
    }

    if (type.getCallSignatures().length) {
      for (const signature of type.getCallSignatures()) {
        for (const parameter of signature.parameters) {
          this.#stored(
            this.#checker.getTypeOfSymbolAtLocation(parameter, node),
            this.#location(parameter, node),
            "LANG-98",
            seen,
          );
        }
        if (rule === "LANG-97" && !this.#symbols.isType(type, "Verb")) {
          this.#stored(
            this.#checker.getReturnTypeOfSignature(signature),
            signature.declaration?.type ?? node,
            rule,
            seen,
          );
        }
      }
      return;
    }

    for (const property of type.getProperties()) {
      if (this.#metadata(property)) continue;
      this.#stored(
        this.#checker.getTypeOfSymbolAtLocation(property, node),
        this.#location(property, node),
        rule,
        seen,
      );
    }
    for (const index of this.#checker.getIndexInfosOfType(type)) {
      this.#stored(index.type, node, rule, seen);
    }
  }

  #metadata(property: ts.Symbol | undefined): boolean {
    return property?.declarations?.some((declaration) => {
      if (!("name" in declaration) || !declaration.name) return false;
      const name = declaration.name as ts.Node;
      if (ts.isComputedPropertyName(name)) {
        return this.#symbols.isNamed(
          symbolAt(this.#checker, name.expression),
          "UI",
        ) ||
          this.#symbols.isAuthoringDeclaration(declaration);
      }
      return ts.isIdentifier(name) && name.text === "__ct_cfc__" &&
        this.#symbols.isAuthoringDeclaration(declaration);
    }) ?? false;
  }

  #location(property: ts.Symbol, fallback: ts.Node): ts.Node {
    const declaration = property.valueDeclaration ?? property.declarations?.[0];
    if (!declaration || !this.#authored.has(declaration.getSourceFile())) {
      return fallback;
    }
    if (ts.isPropertySignature(declaration) || ts.isParameter(declaration)) {
      return declaration.type ?? declaration;
    }
    if (ts.isPropertyAssignment(declaration)) return declaration.initializer;
    return declaration;
  }

  #contextTypeNode(node: ts.Node, seen = new Set<ts.Symbol>()): boolean {
    if (ts.isIndexedAccessTypeNode(node)) {
      const type = this.#checker.getTypeFromTypeNode(node.objectType);
      return this.#symbols.isType(type, "HandlerContext") ||
        this.#symbols.isType(type, "PatternContext");
    }
    if (ts.isParenthesizedTypeNode(node)) {
      return this.#contextTypeNode(node.type, seen);
    }
    if (ts.isUnionTypeNode(node) || ts.isIntersectionTypeNode(node)) {
      return node.types.some((part) => this.#contextTypeNode(part, seen));
    }
    if (!ts.isTypeReferenceNode(node)) return false;
    const symbol = symbolAt(this.#checker, node.typeName);
    if (!symbol || seen.has(symbol)) return false;
    seen.add(symbol);
    const alias = symbol.declarations?.find(ts.isTypeAliasDeclaration);
    return !!alias && this.#contextTypeNode(alias.type, seen);
  }

  #eventAuthority(type: ts.Type, node: ts.Node, seen: Set<ts.Type>): void {
    if (seen.has(type)) return;
    seen = new Set(seen).add(type);
    if (
      this.#symbols.isType(type, "Principal") ||
      this.#symbols.isType(type, "HandlerContext") ||
      this.#symbols.isType(type, "PatternContext") ||
      this.#contextTypeNode(node)
    ) {
      this.#report(
        node,
        "LANG-32",
        "An event cannot supply a principal or runtime context.",
        "Pass a row reference or business value in the event and obtain authority from `(event, state, context) => context.issuer`.",
      );
      return;
    }
    if (this.isRow(type)) return;
    if (type.isUnionOrIntersection()) {
      for (const part of type.types) this.#eventAuthority(part, node, seen);
      if (type.isUnion()) return;
    }
    if (this.#array(type)) {
      const element = this.#checker.getIndexTypeOfType(
        type,
        ts.IndexKind.Number,
      );
      if (element) this.#eventAuthority(element, node, seen);
      return;
    }
    if (
      !(type.flags & ts.TypeFlags.Object) || type.getCallSignatures().length
    ) return;
    for (const property of type.getProperties()) {
      if (!this.#metadata(property)) {
        this.#eventAuthority(
          this.#checker.getTypeOfSymbolAtLocation(property, node),
          this.#location(property, node),
          seen,
        );
      }
    }
  }
}
