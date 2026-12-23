/** Confidentiality on the private browsing wire. Disjunctions compare as sets. */
import {
  CFC_ATOM_TYPE,
  CFC_SYSTEM_STRING_ATOMS,
  type CfcAtom,
  type CfcJsonValue,
} from "@commonfabric/api/cfc";
import { hashStringOf } from "@commonfabric/data-model";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { isObjectNotArray } from "@commonfabric/js-values/types";

/** One alternative suffices within a clause. All clauses apply together. */
export type CfcConfClause = CfcAtom | { readonly anyOf: readonly CfcAtom[] };
export type CfcObservedConfidentiality = readonly CfcConfClause[];

/** The evidence stays with the private record. */
export interface IFCLabel {
  confidentiality?: CfcConfClause[];
  integrity?: CfcAtom[];
}

export const isOrClause = (
  value: unknown,
): value is { readonly anyOf: readonly CfcAtom[] } =>
  isObjectNotArray(value) && Object.keys(value).length === 1 &&
  Array.isArray(value.anyOf);

/** A bare atom is its own single alternative. */
export const clauseAlternatives = (clause: CfcConfClause): readonly CfcAtom[] =>
  isOrClause(clause) ? clause.anyOf : [clause];

/** A nested disjunction in atom position stays opaque. */
export function normalizeClause(clause: CfcConfClause): CfcConfClause {
  if (!isOrClause(clause)) return clause;
  const atoms = new Map(clause.anyOf.map((atom) => [hashStringOf(atom), atom]));
  const anyOf = [...atoms.keys()].sort().map((key) => atoms.get(key)!);
  return anyOf.length === 1 && !isOrClause(anyOf[0]) ? anyOf[0] : { anyOf };
}

/** Stable identity for the per-scope join. */
export const cfcCanonicalClauseDigest = (clause: CfcConfClause): string =>
  hashStringOf(normalizeClause(clause));

/** Alternative order and duplicates carry no authority. */
export const clausesEqual = (a: CfcConfClause, b: CfcConfClause): boolean =>
  deepEqual(normalizeClause(a), normalizeClause(b));

/** Caveats and expiration constraints apply to every alternative. */
export const isForbiddenOrClauseAlternativeType = (type: string): boolean =>
  type === CFC_ATOM_TYPE.Caveat || type === CFC_ATOM_TYPE.Expires;

const encodePointer = (path: readonly string[]) =>
  path.map((part) => "/" + part.replaceAll("~", "~0").replaceAll("/", "~1"))
    .join("");
const LABEL_KEYS = new Set(["confidentiality", "integrity"]);

/** Refusal produced when an untrusted value is not an IFC label. */
export class InvalidIfcLabelError extends Error {
  #path: string;
  #reason: string;

  /** Constructs a refusal at the JSON-pointer-like `path`. */
  constructor(path: string, reason: string) {
    super(`Invalid IFC label at ${path}: ${reason}`);
    this.#path = path;
    this.#reason = reason;
    Object.defineProperty(this, "name", {
      configurable: true,
      value: "InvalidIfcLabelError",
    });
  }

  /** Path of the refused value. `/` denotes the label root. */
  get path(): string {
    return this.#path;
  }

  /** Stable explanation of why the value was refused. */
  get reason(): string {
    return this.#reason;
  }
}

/** Throws an {@link InvalidIfcLabelError} for `path`. */
const invalid = (path: readonly string[], reason: string): never => {
  throw new InvalidIfcLabelError(encodePointer(path) || "/", reason);
};

type DataProperty = readonly [key: string, value: unknown];

/** Returns inert JSON object properties without evaluating an accessor. */
const objectProperties = (
  value: unknown,
  path: readonly string[],
): DataProperty[] => {
  if (
    value === null || typeof value !== "object" || Array.isArray(value) ||
    Object.getPrototypeOf(value) !== Object.prototype
  ) {
    return invalid(path, "expected a JSON object");
  }

  const properties: DataProperty[] = [];
  for (const key of Reflect.ownKeys(value)) {
    if (typeof key !== "string") {
      return invalid(path, "JSON objects cannot contain symbol properties");
    }
    const memberPath = [...path, key];
    const descriptor = Object.getOwnPropertyDescriptor(value, key)!;
    if (!descriptor.enumerable) {
      return invalid(memberPath, "JSON object properties must be enumerable");
    }
    if (!("value" in descriptor)) {
      return invalid(
        memberPath,
        "JSON object properties must not be accessors",
      );
    }
    properties.push([key, descriptor.value]);
  }
  return properties;
};

/**
 * Returns the inert items of a dense JSON array without evaluating an
 * accessor.
 */
const arrayItems = (
  value: unknown,
  path: readonly string[],
): unknown[] => {
  if (
    !Array.isArray(value) || Object.getPrototypeOf(value) !== Array.prototype
  ) {
    return invalid(path, "expected a JSON array");
  }

  const keys = Reflect.ownKeys(value);
  for (const key of keys) {
    if (key === "length") continue;
    if (typeof key !== "string") {
      return invalid(path, "JSON arrays cannot contain symbol properties");
    }
    const index = Number(key);
    if (
      !Number.isInteger(index) || index < 0 || index >= value.length ||
      String(index) !== key
    ) {
      return invalid(
        [...path, key],
        "JSON arrays cannot contain named properties",
      );
    }
  }

  const items: unknown[] = [];
  for (let index = 0; index < value.length; index++) {
    const itemPath = [...path, String(index)];
    const descriptor = Object.getOwnPropertyDescriptor(value, String(index));
    if (descriptor === undefined) {
      return invalid(itemPath, "JSON arrays must not be sparse");
    }
    if (!("value" in descriptor)) {
      return invalid(itemPath, "JSON array items must not be accessors");
    }
    items.push(descriptor.value);
  }
  return items;
};

/** Deep-validates and detaches an arbitrary JSON value. */
const cloneJsonValue = (
  value: unknown,
  path: readonly string[],
  ancestors: Set<object>,
): CfcJsonValue => {
  if (
    value === null || typeof value === "string" ||
    typeof value === "boolean"
  ) {
    return value;
  }
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      return invalid(path, "JSON numbers must be finite");
    }
    return value;
  }
  if (typeof value !== "object") {
    return invalid(path, "expected a JSON value");
  }
  if (ancestors.has(value)) {
    return invalid(path, "JSON values must not contain cycles");
  }

  ancestors.add(value);
  try {
    if (Array.isArray(value)) {
      return arrayItems(value, path).map((item, index) =>
        cloneJsonValue(item, [...path, String(index)], ancestors)
      );
    }
    return Object.fromEntries(
      objectProperties(value, path).map(([key, member]) => [
        key,
        cloneJsonValue(member, [...path, key], ancestors),
      ]),
    );
  } finally {
    ancestors.delete(value);
  }
};

/** Whether `value` is an absolute URI usable as an atom type identifier. */
const isAtomTypeUri = (value: string): boolean => {
  try {
    return value.trim() === value && new URL(value).protocol !== "";
  } catch {
    return false;
  }
};

const systemAtoms: ReadonlySet<string> = new Set(CFC_SYSTEM_STRING_ATOMS);

/** Validates and detaches an atom at `path`. */
const parseAtom = (
  value: unknown,
  path: readonly string[],
): CfcAtom => {
  const properties = objectProperties(value, path);
  if (properties.some(([key]) => key === "anyOf")) {
    return invalid(path, "nested or malformed `anyOf` clause");
  }
  const type = properties.find(([key]) => key === "type")?.[1];
  if (typeof type !== "string" || !isAtomTypeUri(type)) {
    return invalid([...path, "type"], "atom `type` must be an absolute URI");
  }
  const ancestors = new Set<object>([value as object]);
  return Object.fromEntries(
    properties.map(([key, member]) => [
      key,
      cloneJsonValue(member, [...path, key], ancestors),
    ]),
  );
};

/** Validates and detaches one confidentiality clause. */
const parseConfidentialityClause = (
  value: unknown,
  path: readonly string[],
): CfcConfClause => {
  const properties = objectProperties(value, path);
  const anyOf = properties.find(([key]) => key === "anyOf");
  if (anyOf === undefined) return parseAtom(value, path);
  if (properties.length !== 1) {
    return invalid(path, "an `anyOf` clause must contain no other properties");
  }
  const alternatives = arrayItems(anyOf[1], [...path, "anyOf"]);
  const atoms = alternatives.map((alternative, index) =>
    parseAtom(alternative, [...path, "anyOf", String(index)])
  );
  // Observed labels can carry screening tiers together (CFC §10.1).
  // No principal may discharge a caveat by identity (CFC §3.1.8).
  const caveatsOnly = atoms.every((atom) =>
    isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Caveat
  );
  if (
    !caveatsOnly &&
    atoms.some((atom) =>
      isObjectNotArray(atom) && typeof atom.type === "string" &&
      isForbiddenOrClauseAlternativeType(atom.type)
    )
  ) {
    return invalid(
      path,
      "an expiration or a group of caveats must be a separate clause",
    );
  }
  return { anyOf: atoms };
};

/**
 * Parses a standalone IFC label received from an untrusted JSON boundary.
 * The returned label shares no object or array identity with `value`.
 *
 * @throws {InvalidIfcLabelError} If `value` is not a canonical label.
 */
export const parseIfcLabel = (value: unknown): IFCLabel => {
  const properties = objectProperties(value, []);
  const label: IFCLabel = {};

  for (const [key, member] of properties) {
    if (!LABEL_KEYS.has(key)) {
      return invalid([key], "unknown label property");
    }
    const items = arrayItems(member, [key]);
    if (key === "confidentiality") {
      label.confidentiality = items.map((item, index) =>
        parseConfidentialityClause(item, [key, String(index)])
      );
    } else {
      label.integrity = items.map((item, index) => {
        const path = [key, String(index)];
        if (typeof item === "string" && systemAtoms.has(item)) return item;
        return parseAtom(item, path);
      });
    }
  }

  return label;
};
