/** Extracts supported policy annotations from the real authoring aliases. */

import ts from "typescript";
import { fromFileUrl } from "@std/path";
import { isWellFormedDID } from "@commonfabric/identity/did";

export const cfcSource = fromFileUrl(
  new URL("../../../api/cfc.ts", import.meta.url),
);
export const cfcEntry = fromFileUrl(
  new URL("../../../api/cfc-authoring.ts", import.meta.url),
);
export const freezeTypes = fromFileUrl(
  new URL("./cfc-checker-types.d.ts", import.meta.url),
);

export type Clauses = { user: string }[][];
export interface FieldPolicy {
  floor: Clauses;
  ceiling?: Clauses;
}

export class UnsupportedPolicy extends Error {
  constructor(readonly node: ts.Node, message: string) {
    super(message);
  }
}

function alias(node: ts.EntityName, checker: ts.TypeChecker) {
  const found = checker.getSymbolAtLocation(node);
  return found && found.flags & ts.SymbolFlags.Alias
    ? checker.getAliasedSymbol(found)
    : found;
}

function standard(
  node: ts.EntityName,
  checker: ts.TypeChecker,
  name: string,
): boolean {
  const symbol = alias(node, checker);
  return symbol?.name === name &&
    !!symbol.declarations?.some((declaration) =>
      ts.sys.resolvePath(declaration.getSourceFile().fileName) === cfcSource
    );
}

function tuple(node: ts.TypeNode): readonly ts.TypeNode[] {
  if (
    ts.isTypeOperatorNode(node) &&
    node.operator === ts.SyntaxKind.ReadonlyKeyword
  ) return tuple(node.type);
  if (ts.isTupleTypeNode(node)) return node.elements;
  throw new UnsupportedPolicy(node, "Use a literal policy tuple");
}

function atom(node: ts.TypeNode, checker: ts.TypeChecker): { user: string } {
  const type = checker.getTypeFromTypeNode(node);
  const kind = type.getProperty("type");
  const subject = type.getProperty("subject");
  const kindType = kind && checker.getTypeOfSymbolAtLocation(kind, node);
  const subjectType = subject &&
    checker.getTypeOfSymbolAtLocation(subject, node);
  if (
    kindType?.isStringLiteral() &&
    kindType.value === "https://commonfabric.org/cfc/atom/User" &&
    subjectType?.isStringLiteral() &&
    isWellFormedDID(subjectType.value)
  ) {
    return { user: subjectType.value };
  }
  throw new UnsupportedPolicy(
    node,
    "The flow report supports User atoms with literal DIDs",
  );
}

function clauses(node: ts.TypeNode, checker: ts.TypeChecker): Clauses {
  return tuple(node).map((item) => {
    if (
      ts.isTypeReferenceNode(item) &&
      standard(item.typeName, checker, "AnyOf") &&
      item.typeArguments?.length === 1
    ) {
      const alternatives = tuple(item.typeArguments[0]);
      if (!alternatives.length) {
        throw new UnsupportedPolicy(
          item,
          "Declare a nonempty reader alternative",
        );
      }
      return alternatives.map((alternative) => atom(alternative, checker));
    }
    return [atom(item, checker)];
  });
}

export function fieldPolicy(node: ts.TypeNode, checker: ts.TypeChecker): {
  scalar: ts.TypeNode;
  policy?: FieldPolicy;
} {
  let scalar = node;
  let floor: Clauses | undefined;
  let ceiling: Clauses | undefined;
  while (ts.isTypeReferenceNode(scalar)) {
    const isFloor = standard(scalar.typeName, checker, "Confidential");
    const isCeiling = standard(scalar.typeName, checker, "MaxConfidentiality");
    if (!isFloor && !isCeiling) break;
    if (
      scalar.typeArguments?.length !== 2 ||
      (isFloor ? floor !== undefined : ceiling !== undefined)
    ) {
      throw new UnsupportedPolicy(scalar, "Declare each field policy once");
    }
    const [inner, declared] = scalar.typeArguments;
    if (isFloor) floor = clauses(declared, checker);
    else ceiling = clauses(declared, checker);
    scalar = inner;
  }
  return {
    scalar,
    ...(floor !== undefined || ceiling !== undefined
      ? { policy: { floor: floor ?? [], ceiling } }
      : {}),
  };
}
