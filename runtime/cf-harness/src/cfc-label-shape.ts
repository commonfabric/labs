/**
 * Runtime shape checks for CFC labels received through harness-owned state or
 * host transports. The runner's TypeScript types do not validate decoded
 * values, so both ingress and resume use this one fail-closed rule.
 */

import type {
  CfcAtom,
  CfcAtomObject,
  CfcJsonValue,
} from "@commonfabric/api/cfc";
import type { CfcConfClause, IFCLabel } from "@commonfabric/runner/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";

/** Whether a decoded value has the supported shape of one CFC atom. */
export const isCfcAtomShape = (value: unknown): boolean =>
  typeof value === "string" ||
  (isObjectNotArray(value) && typeof value.type === "string" &&
    !Object.hasOwn(value, "anyOf"));

/** Whether a decoded value has the supported shape of one CFC clause. */
export const isCfcClauseShape = (
  value: unknown,
): value is CfcConfClause =>
  isCfcAtomShape(value) ||
  (isObjectNotArray(value) && Object.keys(value).length === 1 &&
    Array.isArray(value.anyOf) &&
    value.anyOf.length > 0 && value.anyOf.every(isCfcAtomShape));

/** Whether a decoded value is a label whose clauses and atoms are readable. */
export const isCfcLabelShape = (value: unknown): value is IFCLabel =>
  isObjectNotArray(value) &&
  Object.keys(value).every((key) =>
    key === "confidentiality" || key === "integrity"
  ) &&
  (value.confidentiality === undefined ||
    (Array.isArray(value.confidentiality) &&
      value.confidentiality.every(isCfcClauseShape))) &&
  (value.integrity === undefined ||
    (Array.isArray(value.integrity) &&
      value.integrity.every(isCfcAtomShape)));

/**
 * How deep an atom's value may nest. An atom is a few fields; a host's label
 * nested past this is refused rather than walked.
 */
export const CFC_ATOM_MAX_DEPTH = 16;

/**
 * A decoded JSON value rebuilt as a CFC JSON value, sharing nothing with the
 * input, or `undefined` when it holds anything JSON cannot (a function, a
 * non-finite number) or nests deeper than `CFC_ATOM_MAX_DEPTH`, as a cycle
 * does. The
 * rebuild is the parse: it is how the value gets its type without a cast,
 * which a clone (`structuredClone`) of an `unknown` would not give it.
 */
const parseCfcJsonValue = (
  value: unknown,
  depth = 0,
): CfcJsonValue | undefined => {
  // A cycle nests without end, so the depth bound refuses it too.
  if (depth > CFC_ATOM_MAX_DEPTH) return undefined;
  if (
    value === null || typeof value === "boolean" || typeof value === "string"
  ) {
    return value;
  }
  if (typeof value === "number") {
    return Number.isFinite(value) ? value : undefined;
  }
  if (typeof value !== "object") return undefined;
  if (Array.isArray(value)) {
    const items: CfcJsonValue[] = [];
    for (const item of value) {
      const parsed = parseCfcJsonValue(item, depth + 1);
      if (parsed === undefined) return undefined;
      items.push(parsed);
    }
    return items;
  }
  const entries: [string, CfcJsonValue][] = [];
  for (const [key, member] of Object.entries(value)) {
    const parsed = parseCfcJsonValue(member, depth + 1);
    if (parsed === undefined) return undefined;
    entries.push([key, parsed]);
  }
  const object: CfcAtomObject = Object.fromEntries(entries);
  return object;
};

/**
 * One decoded CFC atom, rebuilt, or `undefined` when it does not have the
 * supported shape (`isCfcAtomShape`).
 */
export const parseCfcAtom = (value: unknown): CfcAtom | undefined =>
  isCfcAtomShape(value) ? parseCfcJsonValue(value) : undefined;

/**
 * One decoded CFC confidentiality clause, rebuilt, or `undefined` when it
 * does not have the supported shape (`isCfcClauseShape`).
 */
export const parseCfcClause = (value: unknown): CfcConfClause | undefined => {
  if (isCfcAtomShape(value)) return parseCfcAtom(value);
  if (
    !isObjectNotArray(value) || Object.keys(value).length !== 1 ||
    !Array.isArray(value.anyOf) || value.anyOf.length === 0
  ) {
    return undefined;
  }
  const anyOf = parseCfcList(value.anyOf, parseCfcAtom);
  return anyOf === undefined ? undefined : { anyOf };
};

/**
 * Every item of a decoded list parsed by `parse`, or `undefined` when the
 * value is not a list or any item does not parse.
 */
export const parseCfcList = <T>(
  value: unknown,
  parse: (item: unknown) => T | undefined,
): T[] | undefined => {
  if (!Array.isArray(value)) return undefined;
  const items: T[] = [];
  for (const item of value) {
    const parsed = parse(item);
    if (parsed === undefined) return undefined;
    items.push(parsed);
  }
  return items;
};
