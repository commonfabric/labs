/** Converts resolved authoring metadata to portable policy declarations. */

import ts from "typescript";

import { utf8Compare } from "@commonfabric/text/utf8";

import {
  constInitializer,
  forEachReturnExpression,
  isBody,
  resolveValue,
  symbolAt,
  type Symbols,
  unwrap,
} from "../../check/symbols.ts";
import {
  atomKinds,
  type AtomParameter,
  type Confidentiality,
  type IntegrityExpr,
  integrityExpr,
  type PolicyAtom,
  policyAtom,
  policyClause,
  type PolicyDef,
  type VerbId,
} from "../../plan/schema.ts";
import { type Codec, Writer } from "../../plan/wire.ts";
import {
  alternatives,
  bigintLiteral,
  brand,
  member,
  outputPolicyNode,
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

const noIntegrity: IntegrityExpr = { variant: "None" };
const emptyPolicy: PolicyDef = {
  confidentiality: { clauses: new Set() },
  integrity: noIntegrity,
  authorship: undefined,
  representedPrincipal: undefined,
  authorizedWriters: undefined,
};

/** Deduplicates policy values by their complete encoded key. */
function wireSet<T>(values: readonly T[], codec: Codec<T>): T[] {
  const entries = new Map<string, T>();
  for (const value of values) {
    const writer = new Writer();
    codec.write(writer, value);
    entries.set(writer.view().toHex(), value);
  }
  return [...entries].sort(([a], [b]) => utf8Compare(a, b)).map(([, value]) =>
    value
  );
}

/** Combines requirements and flattens a conjunction of conjunctions. */
function combineIntegrity(
  variant: "All" | "Any",
  terms: readonly IntegrityExpr[],
): IntegrityExpr {
  const unique = wireSet(
    terms.flatMap((term) => term.variant === variant ? term.terms : [term]),
    integrityExpr,
  );
  if (!unique.length) return noIntegrity;
  return unique.length === 1 ? unique[0] : { variant, terms: unique };
}

/** Joins policies for a field shared by several output alternatives. */
export function joinPolicies(definitions: readonly PolicyDef[]): PolicyDef {
  if (definitions.length === 1) return definitions[0];
  const attestation = (role: "authorship" | "representedPrincipal") => {
    const atoms = wireSet(
      definitions.flatMap((definition) => {
        const atom = definition[role];
        return atom ? [atom] : [];
      }),
      policyAtom,
    );
    if (atoms.length > 1) {
      throw new PolicyError(`Conflicting output ${role} declarations.`);
    }
    return atoms[0];
  };
  const joinClauses = (
    values: readonly Confidentiality[],
  ): Confidentiality => ({
    clauses: new Set(wireSet(
      values.flatMap(({ clauses }) => [...clauses]),
      policyClause,
    )),
  });
  const writers = definitions.flatMap(({ authorizedWriters }) =>
    authorizedWriters ? [authorizedWriters] : []
  );
  return {
    confidentiality: joinClauses(
      definitions.map((policy) => policy.confidentiality),
    ),
    integrity: combineIntegrity(
      "All",
      definitions.map(({ integrity }) => integrity).filter(({ variant }) =>
        variant !== "None"
      ),
    ),
    authorship: attestation("authorship"),
    representedPrincipal: attestation("representedPrincipal"),
    authorizedWriters: writers.length ? joinClauses(writers) : undefined,
  };
}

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
  resolveHandler: (query: ts.TypeQueryNode) => VerbId | undefined,
): PolicyDef {
  const checker = symbols.checker;
  const fail = (type: ts.Type): never => {
    throw new PolicyError(
      `Unresolved policy constant or non-portable value \`${
        checker.typeToString(type)
      }\`.`,
    );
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

  if (source.role === "authorizedWriters") {
    const queries = policyQueries(owner.node, symbols, true);
    if (!queries.length) {
      throw new PolicyError(
        "WriteAuthorizedBy requires a resolved handler type query.",
      );
    }
    const atoms = queries.map((query) => {
      const id = resolveHandler(query);
      if (id === undefined) {
        throw new PolicyError(
          `Unresolved WriteAuthorizedBy handler \`${query.exprName.getText()}\`.`,
          query,
        );
      }
      return makeAtom(atomKinds.Handler, { variant: "Int", value: BigInt(id) });
    });
    return {
      ...emptyPolicy,
      authorizedWriters: {
        clauses: new Set(
          wireSet(atoms, policyAtom).map((atom) => ({
            alternatives: new Set([atom]),
          })),
        ),
      },
    };
  }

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
      case "AuthoredBy":
      case "RepresentsPrincipal":
        return symbols.isType(type, "Principal")
          ? { variant: "Context", value: { variant: "Principal" } }
          : principal(type);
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
  type ConstantPolicy = PolicyAtom | readonly (PolicyAtom | undefined)[];
  const constants = new Map<ts.Type, ConstantPolicy>();
  const readConstant = (
    call: ts.Expression,
    query: ts.TypeQueryNode,
  ): ConstantPolicy | undefined => {
    if (ts.isArrayLiteralExpression(call)) {
      const items: (PolicyAtom | undefined)[] = [];
      for (const entry of call.elements) {
        if (ts.isSpreadElement(entry)) {
          const spread = readConstant(
            resolveValue(checker, entry.expression),
            query,
          );
          if (spread && !("kind" in spread)) {
            for (const item of spread) items.push(item);
          } else {
            const type = checker.getTypeAtLocation(entry.expression);
            if (!checker.isTupleType(type)) return;
            for (const _ of typeArguments(type, checker)) items.push(undefined);
          }
        } else {
          const atom = readConstant(resolveValue(checker, entry), query);
          items.push(atom && "kind" in atom ? atom : undefined);
        }
      }
      return items;
    }
    if (
      !ts.isCallExpression(call) ||
      !ts.isPropertyAccessExpression(call.expression) ||
      !symbols.isNamed(
        symbolAt(checker, call.expression.expression),
        "cfcAtom",
      ) ||
      call.arguments.length !== 1
    ) return;
    const name = call.expression.name.text === "expires"
      ? "Expires"
      : call.expression.name.text === "user"
      ? "User"
      : undefined;
    if (!name) return;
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
    return makeAtom(atomKinds[name], exact);
  };
  for (const query of policyQueries(owner.node, symbols, false)) {
    const value = constInitializer(
      symbolAt(checker, query.exprName)?.valueDeclaration,
    );
    const constant = value && readConstant(resolveValue(checker, value), query);
    if (!constant) continue;
    const type = checker.getTypeFromTypeNode(query);
    const previous = constants.get(type);
    if (previous && canonicalKey(previous) !== canonicalKey(constant)) {
      throw new PolicyError(
        "Ambiguous widened policy constants. Use literal atom types.",
        query,
      );
    }
    constants.set(type, constant);
  }

  interface AtomSource {
    readonly type: ts.Type;
    readonly constant?: PolicyAtom;
  }
  const entries = (type: ts.Type): AtomSource[] => {
    const constantsInTuple = constants.get(type);
    return tuple(type).map((type, index) => ({
      type,
      constant: Array.isArray(constantsInTuple)
        ? constantsInTuple[index]
        : undefined,
    }));
  };
  const atom = ({ type, constant }: AtomSource): PolicyAtom => {
    const key = type.getProperty("type") ? "type" : "kind";
    const discriminator = type.getProperty(key);
    const name = discriminator &&
      !(discriminator.flags & ts.SymbolFlags.Optional) &&
      checker.getTypeOfSymbol(discriminator);
    if (!name || !name.isStringLiteral()) return fail(type);
    const prefix = "https://commonfabric.org/cfc/atom/";
    const kind = key === "kind" && name.value === "authored-by"
      ? "AuthoredBy"
      : key === "kind" && name.value === "represents-principal"
      ? "RepresentsPrincipal"
      : name.value.startsWith(prefix)
      ? name.value.slice(prefix.length)
      : undefined;
    const location = type.getSymbol()?.declarations?.find(ts.isTypeLiteralNode);
    if (!kind || !Object.hasOwn(atomKinds, kind)) {
      throw new PolicyError(
        `Policy atom \`${name.value}\` has no registered portable representation.`,
        location,
      );
    }
    const resolved = constant ?? constants.get(type);
    if (
      resolved && "kind" in resolved &&
      resolved.kind === atomKinds[kind as keyof typeof atomKinds]
    ) {
      return resolved;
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

  const any = (type: ts.Type): readonly AtomSource[] | undefined => {
    const property = type.getProperty("__ct_cfc_any_of__");
    if (
      !property?.declarations?.some((decl) =>
        symbols.isAuthoringDeclaration(decl)
      )
    ) {
      return undefined;
    }
    return entries(
      checker.getNonNullableType(checker.getTypeOfSymbol(property)),
    );
  };
  const clauses = (items: readonly AtomSource[]): Confidentiality => ({
    clauses: new Set(wireSet(
      items.map((item) => ({
        alternatives: new Set(
          wireSet((any(item.type) ?? [item]).map(atom), policyAtom),
        ),
      })),
      policyClause,
    )),
  });
  const requirement = (item: AtomSource): IntegrityExpr => {
    const parts = any(item.type);
    if (!parts) return { variant: "Atom", atom: atom(item) };
    if (!parts.length) return fail(item.type);
    return combineIntegrity("Any", parts.map(requirement));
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
    return {
      ...emptyPolicy,
      [source.role]: makeAtom(
        source.role === "authorship"
          ? atomKinds.AuthoredBy
          : atomKinds.RepresentsPrincipal,
        parameter,
      ),
    };
  }
  if (source.role === "requirement") {
    return {
      ...emptyPolicy,
      integrity: combineIntegrity(
        "All",
        source.values.flatMap(entries).map(requirement),
      ),
    };
  }
  if (source.role === "ceiling") {
    return {
      ...emptyPolicy,
      confidentiality: clauses(source.values.flatMap(entries)),
    };
  }
  const confidentiality: AtomSource[] = [];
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
      for (const entry of entries(value)) {
        if (key === "confidentiality") confidentiality.push(entry);
        else integrity.push(requirement(entry));
      }
    }
  };
  alternatives(owner.type).forEach(visit);
  return {
    ...emptyPolicy,
    confidentiality: clauses(confidentiality),
    integrity: combineIntegrity("All", integrity),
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
    active: ReadonlySet<ts.Symbol | ts.SignatureDeclaration>,
    inPolicy: boolean,
  ): void => {
    if (ts.isCallExpression(node)) {
      const signature = checker.getResolvedSignature(node)?.declaration;
      if (
        !signature || ts.isJSDocSignature(signature) || active.has(signature)
      ) {
        return;
      }
      const scope = new Map(bindings);
      signature.typeParameters?.forEach((parameter, index) => {
        const key = symbolAt(checker, parameter.name);
        const argument = node.typeArguments?.[index] ?? parameter.default;
        if (key && argument) scope.set(key, argument);
      });
      const path = new Set(active).add(signature);
      if (signature.type) {
        visit(signature.type, scope, path, inPolicy);
      } else if (isBody(signature)) {
        forEachReturnExpression(
          signature,
          (expression) =>
            visit(outputPolicyNode(checker, expression), scope, path, inPolicy),
        );
      }
      return;
    }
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
