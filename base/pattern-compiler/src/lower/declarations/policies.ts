/** Converts resolved authoring metadata to portable policy declarations. */

import ts from "typescript";

import { utf8Compare } from "@commonfabric/text/utf8";

import {
  constInitializer,
  resolveValue,
  symbolAt,
  type Symbols,
  unwrap,
} from "../../check/symbols.ts";
import type {
  AtomParameter,
  Confidentiality,
  IntegrityExpr,
  PolicyAtom,
  PolicyDef,
} from "../../plan/schema.ts";
import {
  alternatives,
  bigintLiteral,
  brand,
  member,
  propertyNode,
  type SourceType,
  typeArguments,
} from "./source.ts";

export type PolicyRole =
  | "floor"
  | "ceiling"
  | "requirement"
  | "authorship"
  | "representedPrincipal"
  | "authorizedWriters";

export interface PolicySource {
  readonly role: PolicyRole;
  readonly values: readonly ts.Type[];
}

/** A policy diagnostic with an optional source location more precise than its field. */
export class PolicyError extends Error {
  readonly #node: ts.Node | undefined;

  constructor(message: string, node?: ts.Node) {
    super(message);
    this.#node = node;
  }

  /** The authored atom or type query that caused the error. */
  get node(): ts.Node | undefined {
    return this.#node;
  }
}

/** Portable atom IDs from the plan IR registry in runtime/core/ir/src/plan/policy.rs. */
const atomKinds = {
  User: 0,
  Service: 1,
  DisplayableToUser: 2,
  Expires: 3,
  TTL: 4,
} as const;

/** A structural key for interning plan records, whose maps and sets are unordered. */
export function canonicalKey(value: unknown): string {
  return JSON.stringify(value, (_key, item: unknown) => {
    if (item instanceof Map) {
      return [...item].sort(([a], [b]) =>
        typeof a === "number" && typeof b === "number"
          ? a - b
          : utf8Compare(canonicalKey(a), canonicalKey(b))
      );
    }
    if (item instanceof Set) {
      return [...item].map(canonicalKey).sort(utf8Compare);
    }
    if (item instanceof Uint8Array) return { bytes: item.toHex() };
    if (typeof item === "bigint") return { int: item.toString() };
    if (
      typeof item === "number" &&
      (!Number.isFinite(item) || Object.is(item, -0))
    ) {
      return { number: Object.is(item, -0) ? "-0" : String(item) };
    }
    return item;
  });
}

/** Follows the stamps through intersections and optional branches. */
export function policySources(type: ts.Type, symbols: Symbols): PolicySource[] {
  const roles = new Map<PolicyRole, Set<ts.Type>>();
  const add = (role: PolicyRole, type: ts.Type) => {
    const values = roles.get(role) ?? new Set<ts.Type>();
    values.add(type);
    roles.set(role, values);
  };
  const visit = (part: ts.Type) => {
    if (part.isUnionOrIntersection()) {
      part.types.forEach(visit);
      return;
    }
    const stamp = brand(part, "__ct_cfc__", symbols);
    const meta = stamp && member(stamp, "meta", symbols.checker);
    if (!meta) return;
    for (const property of meta.getProperties()) {
      const value = symbols.checker.getTypeOfSymbol(property);
      switch (property.name) {
        case "confidentiality":
        case "integrity":
          add("floor", value);
          break;
        case "maxConfidentiality":
          add("ceiling", value);
          break;
        case "requiredIntegrity":
          add("requirement", value);
          break;
        case "writeAuthorizedBy":
          add("authorizedWriters", value);
          break;
        case "addIntegrity": {
          const [entry] = typeArguments(value, symbols.checker);
          const kind = entry && member(entry, "kind", symbols.checker);
          if (kind?.isStringLiteral() && kind.value === "authored-by") {
            add("authorship", value);
          } else if (
            kind?.isStringLiteral() && kind.value === "represents-principal"
          ) {
            add("representedPrincipal", value);
          } else {
            throw new Error("AddIntegrity is not portable at a declaration.");
          }
          break;
        }
        default:
          throw new Error(`Unsupported policy form \`${property.name}\`.`);
      }
    }
  };
  visit(type);
  return [...roles].sort(([a], [b]) => utf8Compare(a, b)).map(
    ([role, values]) => ({ role, values: [...values] }),
  );
}

/** Lowers a declaration to the exact portable policy shape for its role. */
export function lowerPolicy(
  source: PolicySource,
  owner: SourceType,
  symbols: Symbols,
): PolicyDef {
  const checker = symbols.checker;
  const fail = (type: ts.Type): never => {
    throw new PolicyError(
      `Unresolved policy constant or non-portable value \`${
        checker.typeToString(type)
      }\`.`,
    );
  };
  const none: IntegrityExpr = { variant: "None" };
  const empty: PolicyDef = {
    confidentiality: { clauses: new Set() },
    integrity: none,
    authorship: undefined,
    representedPrincipal: undefined,
    authorizedWriters: undefined,
  };

  const tuple = (type: ts.Type): readonly ts.Type[] =>
    checker.isTupleType(type) &&
      !type.getProperties().some((property) =>
        !!(property.flags & ts.SymbolFlags.Optional)
      )
      ? typeArguments(type, checker)
      : fail(type);

  const makeAtom = (kind: number, parameter: AtomParameter): PolicyAtom => ({
    kind,
    parameters: [parameter],
    guards: new Map(),
    evidence: new Map(),
  });

  const principal = (type: ts.Type): AtomParameter | undefined => {
    if (type.isStringLiteral()) {
      return { variant: "Principal", value: type.value };
    }
    if (symbols.isType(type, "CurrentPrincipal")) {
      return { variant: "Context", value: { variant: "Principal" } };
    }
  };

  const unsignedInteger = (type: ts.Type): bigint | undefined => {
    const value = type.isNumberLiteral() && Number.isSafeInteger(type.value)
      ? BigInt(type.value)
      : bigintLiteral(type);
    return value !== undefined && value >= 0n &&
        BigInt.asIntN(64, value) === value
      ? value
      : undefined;
  };

  const parameter = (
    name: string,
    type: ts.Type,
  ): AtomParameter | undefined => {
    switch (name) {
      case "User":
        return principal(type);
      case "Service":
      case "DisplayableToUser":
        return type.isStringLiteral() ? principal(type) : undefined;
      case "Expires": {
        const ticks = unsignedInteger(type);
        return ticks === undefined ? undefined : { variant: "Time", ticks };
      }
      case "TTL": {
        const value = unsignedInteger(type);
        return value === undefined ? undefined : { variant: "Int", value };
      }
    }
  };

  // The constructor returns a widened parameter type. Read the checked
  // argument of a constant constructor call to recover its exact value.
  const constants = new Map<ts.Type, PolicyAtom>();
  for (const query of policyQueries(owner.node, symbols, false)) {
    const value = constInitializer(
      symbolAt(checker, query.exprName)?.valueDeclaration,
    );
    const call = value && resolveValue(checker, value);
    if (
      !call || !ts.isCallExpression(call) ||
      !ts.isPropertyAccessExpression(call.expression) ||
      !symbols.isNamed(
        symbolAt(checker, call.expression.expression),
        "cfcAtom",
      ) ||
      call.arguments.length !== 1
    ) continue;
    const name = call.expression.name.text === "expires"
      ? "Expires"
      : call.expression.name.text === "user"
      ? "User"
      : undefined;
    if (!name) continue;
    const argument = checker.getTypeAtLocation(
      resolveValue(checker, call.arguments[0]),
    );
    const exact = parameter(name, argument);
    if (!exact) {
      throw new PolicyError(
        `Unresolved \`${name}\` policy atom parameter.`,
        query,
      );
    }
    const type = checker.getTypeFromTypeNode(query);
    const atom = makeAtom(atomKinds[name], exact);
    const previous = constants.get(type);
    if (previous && canonicalKey(previous) !== canonicalKey(atom)) {
      throw new PolicyError(
        `Ambiguous widened \`${name}\` constants. Use literal atom types.`,
        query,
      );
    }
    constants.set(type, atom);
  }

  const atom = (type: ts.Type): PolicyAtom => {
    const key = type.getProperty("type") ? "type" : "kind";
    const discriminator = type.getProperty(key);
    const name = discriminator &&
      !(discriminator.flags & ts.SymbolFlags.Optional) &&
      checker.getTypeOfSymbol(discriminator);
    if (!name || !name.isStringLiteral()) return fail(type);
    const prefix = "https://commonfabric.org/cfc/atom/";
    const kind = name.value.startsWith(prefix)
      ? name.value.slice(prefix.length)
      : undefined;
    const location = type.getSymbol()?.declarations?.find(ts.isTypeLiteralNode);
    if (!kind || !Object.hasOwn(atomKinds, kind)) {
      throw new PolicyError(
        `Policy atom \`${name.value}\` has no registered portable representation.`,
        location,
      );
    }
    const constant = constants.get(type);
    if (constant?.kind === atomKinds[kind as keyof typeof atomKinds]) {
      return constant;
    }
    const field = kind === "Expires"
      ? "timestamp"
      : kind === "TTL"
      ? "seconds"
      : "subject";
    const property = type.getProperty(field);
    const exact = property && !(property.flags & ts.SymbolFlags.Optional) &&
        type.getProperties().length === 2 &&
        !checker.getIndexInfosOfType(type).length
      ? parameter(kind, checker.getTypeOfSymbol(property))
      : undefined;
    if (!exact) {
      throw new PolicyError(
        `Policy atom \`${name.value}\` requires exactly one resolved \`${field}\` parameter.`,
        location,
      );
    }
    return makeAtom(atomKinds[kind as keyof typeof atomKinds], exact);
  };

  const unique = <T>(values: readonly T[]): T[] =>
    [...new Map(values.map((value) => [canonicalKey(value), value]))]
      .sort(([a], [b]) => utf8Compare(a, b)).map(([, value]) => value);
  const any = (type: ts.Type): readonly ts.Type[] | undefined => {
    const property = type.getProperty("__ct_cfc_any_of__");
    if (
      !property?.declarations?.some((decl) =>
        symbols.isAuthoringDeclaration(decl)
      )
    ) {
      return undefined;
    }
    return tuple(checker.getNonNullableType(checker.getTypeOfSymbol(property)));
  };
  const clauses = (
    types: readonly ts.Type[],
    convert = atom,
  ): Confidentiality => ({
    clauses: new Set(unique(types.map((type) => ({
      alternatives: new Set(unique((any(type) ?? [type]).map(convert))),
    })))),
  });
  const combine = (
    variant: "All" | "Any",
    terms: IntegrityExpr[],
  ): IntegrityExpr =>
    terms.length === 0
      ? none
      : terms.length === 1
      ? terms[0]
      : { variant, terms: unique(terms) };
  const requirement = (type: ts.Type): IntegrityExpr => {
    const parts = any(type);
    if (!parts) return { variant: "Atom", atom: atom(type) };
    if (!parts.length) return fail(type);
    return combine("Any", parts.map(requirement));
  };
  if (source.role === "authorship" || source.role === "representedPrincipal") {
    const [entry, ...rest] = source.values.flatMap(tuple);
    if (!entry || rest.length || entry.getProperties().length !== 2) {
      return fail(owner.type);
    }
    const subject = entry.getProperty("subject");
    const parameter = subject && !(subject.flags & ts.SymbolFlags.Optional) &&
      principal(checker.getTypeOfSymbol(subject));
    if (!parameter) return fail(entry);
    // The policy slot distinguishes what this user principal attests.
    return { ...empty, [source.role]: makeAtom(atomKinds.User, parameter) };
  }
  if (source.role === "authorizedWriters") {
    const query = policyQueries(owner.node, symbols, true)[0];
    const target = query?.exprName.getText() ??
      source.values.map((value) => checker.typeToString(value)).join(", ");
    throw new PolicyError(
      `Policy atom \`WriteAuthorizedBy\` has no registered portable representation for writer \`${target}\`.`,
      query,
    );
  }
  if (source.role === "requirement") {
    return {
      ...empty,
      integrity: combine("All", source.values.flatMap(tuple).map(requirement)),
    };
  }
  if (source.role === "ceiling") {
    return { ...empty, confidentiality: clauses(source.values.flatMap(tuple)) };
  }
  const confidentiality: ts.Type[] = [];
  const integrity: IntegrityExpr[] = [];
  const values = new Set(source.values);
  const visit = (type: ts.Type) => {
    if (type.isIntersection()) {
      type.types.forEach(visit);
      return;
    }
    const stamp = brand(type, "__ct_cfc__", symbols);
    const meta = stamp && member(stamp, "meta", checker);
    if (!meta) return;
    for (const key of ["confidentiality", "integrity"]) {
      const property = meta.getProperty(key);
      if (!property) continue;
      const value = checker.getTypeOfSymbol(property);
      if (!values.has(value)) continue;
      for (const entry of tuple(value)) {
        if (key === "confidentiality") confidentiality.push(entry);
        else integrity.push(requirement(entry));
      }
    }
  };
  alternatives(owner.type).forEach(visit);
  return {
    ...empty,
    confidentiality: clauses(confidentiality),
    integrity: combine("All", integrity),
  };
}

/** Returns source type queries used within an authoring policy argument. */
function policyQueries(
  node: ts.Node,
  symbols: Symbols,
  writerOnly: boolean,
): ts.TypeQueryNode[] {
  const checker = symbols.checker;
  const queries = new Set<ts.TypeQueryNode>();
  const visit = (
    node: ts.Node,
    bindings: ReadonlyMap<ts.Symbol, ts.TypeNode>,
    active: ReadonlySet<ts.Symbol>,
    inPolicy: boolean,
  ): void => {
    if (ts.isTypeQueryNode(node)) {
      if (inPolicy) queries.add(node);
      return;
    }
    if (ts.isIndexedAccessTypeNode(node)) {
      const key = checker.getTypeFromTypeNode(node.indexType);
      if (key.isStringLiteral() || key.isNumberLiteral()) {
        const property = checker.getTypeFromTypeNode(node.objectType)
          .getProperty(String(key.value));
        if (property) {
          visit(
            propertyNode(property, node.objectType),
            bindings,
            active,
            inPolicy,
          );
        }
      }
      return;
    }
    if (ts.isTypeReferenceNode(node)) {
      const symbol = symbolAt(checker, node.typeName);
      if (!symbol || active.has(symbol)) return;
      const path = new Set(active).add(symbol);
      const bound = bindings.get(symbol);
      if (bound) {
        visit(bound, bindings, path, inPolicy);
        return;
      }
      const wrappers = writerOnly ? ["WriteAuthorizedBy"] : [
        "Confidential",
        "Integrity",
        "RequiresIntegrity",
        "MaxConfidentiality",
      ];
      if (wrappers.some((name) => symbols.isNamed(symbol, name))) {
        const [value, writer] = node.typeArguments ?? [];
        if (value) visit(value, bindings, path, false);
        if (writer) visit(writer, bindings, path, true);
        return;
      }
      const alias = symbol.declarations?.find(ts.isTypeAliasDeclaration);
      if (
        alias && !symbols.isAuthoringDeclaration(alias) &&
        !symbols.isLibraryDeclaration(alias)
      ) {
        const scope = new Map(bindings);
        alias.typeParameters?.forEach((parameter, index) => {
          const key = symbolAt(checker, parameter.name);
          const actual = node.typeArguments?.[index] ?? parameter.default;
          if (key && actual) scope.set(key, actual);
        });
        visit(alias.type, scope, path, inPolicy);
        return;
      }
      node.typeArguments?.forEach((argument) =>
        visit(argument, bindings, path, inPolicy)
      );
      return;
    }
    ts.forEachChild(node, (child) => visit(child, bindings, active, inPolicy));
  };
  visit(node, new Map(), new Set(), false);
  return [...queries];
}

/** Checks that policy type queries come from statically initialized constants. */
export function validatePolicyConstants(node: ts.Node, symbols: Symbols): void {
  const checker = symbols.checker;
  const staticValue = (
    expression: ts.Expression,
    seen: ReadonlySet<ts.Symbol>,
  ): boolean => {
    const value = unwrap(expression);
    if (
      ts.isStringLiteralLike(value) || ts.isNumericLiteral(value) ||
      ts.isBigIntLiteral(value) || value.kind === ts.SyntaxKind.TrueKeyword ||
      value.kind === ts.SyntaxKind.FalseKeyword
    ) return true;
    if (ts.isPrefixUnaryExpression(value)) {
      return (value.operator === ts.SyntaxKind.MinusToken ||
        value.operator === ts.SyntaxKind.PlusToken) &&
        staticValue(value.operand, seen);
    }
    if (ts.isArrayLiteralExpression(value)) {
      return value.elements.every((item) =>
        staticValue(
          ts.isSpreadElement(item) ? item.expression : item,
          seen,
        )
      );
    }
    if (ts.isObjectLiteralExpression(value)) {
      return value.properties.every((property) => {
        if (
          ts.isPropertyAssignment(property) &&
          !ts.isComputedPropertyName(property.name)
        ) {
          return staticValue(property.initializer, seen);
        }
        if (ts.isShorthandPropertyAssignment(property)) {
          return constant(
            checker.getShorthandAssignmentValueSymbol(property),
            seen,
          );
        }
        return ts.isSpreadAssignment(property) &&
          staticValue(property.expression, seen);
      });
    }
    if (
      ts.isCallExpression(value) &&
      ts.isPropertyAccessExpression(value.expression)
    ) {
      return symbols.isNamed(
        symbolAt(checker, value.expression.expression),
        "cfcAtom",
      ) &&
        value.arguments.every((argument) => staticValue(argument, seen));
    }
    if (
      ts.isPropertyAccessExpression(value) ||
      ts.isElementAccessExpression(value)
    ) {
      return staticValue(value.expression, seen) &&
        (!ts.isElementAccessExpression(value) ||
          staticValue(value.argumentExpression, seen));
    }
    return ts.isIdentifier(value) && constant(symbolAt(checker, value), seen);
  };
  const constant = (
    symbol: ts.Symbol | undefined,
    seen: ReadonlySet<ts.Symbol>,
  ): boolean => {
    if (!symbol || seen.has(symbol)) return false;
    const value = constInitializer(symbol.valueDeclaration);
    return !!value && staticValue(value, new Set(seen).add(symbol));
  };
  for (const query of policyQueries(node, symbols, false)) {
    const name = query.exprName;
    const symbol = symbolAt(checker, name);
    if (
      symbol?.declarations?.some((declaration) =>
        symbols.isAuthoringDeclaration(declaration)
      )
    ) continue;
    const alias = ts.isQualifiedName(name)
      ? symbolAt(checker, name.left)
      : symbol;
    const type = checker.getTypeFromTypeNode(query);
    if (type.flags & ts.TypeFlags.EnumLiteral) continue;
    if (!constant(alias, new Set())) {
      throw new PolicyError(
        `Unresolved policy constant \`${name.getText()}\`.`,
        query,
      );
    }
  }
}
