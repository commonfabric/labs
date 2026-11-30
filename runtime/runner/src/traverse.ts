import type { JSONSchemaObj, SchemaPathSelector } from "@commonfabric/api";
import {
  FabricInstance,
  FabricPrimitive,
  type FabricValue,
  hashStringOf,
  isDeepFrozen,
  isFabricSpecialObject,
  isKeyableObjectOrArray,
  isWalkableObjectNotArray,
  toIndentedDebugString,
} from "@commonfabric/data-model";
import { linkRefFrom } from "@commonfabric/data-model/cell-rep";
import { isFabricPrimitiveSchemaType } from "@commonfabric/data-model/fabric-primitives";
import {
  DEFAULT_SELECTOR,
  hashSchema,
  internPathSelector,
  internSchema,
  internSchemaAsTaggedHashString,
  internSchemaPairAsKey,
  isInternedSchema,
  REJECTING_SELECTOR,
  schemaWithProperties,
} from "@commonfabric/data-model-schema";
import { walkSchemaDocumentClosure } from "@commonfabric/data-model-schema/schema-closure";
import {
  collectExternalSchemaRefHashes,
  containsExternalSchemaRef,
  isExternalSchemaRef,
} from "@commonfabric/data-model-schema/schema-refs";
import type { MemorySpace, Result, Unit } from "@commonfabric/memory/interface";
import {
  canResolveScopeKey,
  resolveScopeKey,
  type ScopeKey,
  type ScopeKeyIdentity,
} from "@commonfabric/memory/v2";
import { isArrayIndexPropertyName } from "@commonfabric/js-values/arrays";
import { BoundedKeyMap, LRUCache } from "@commonfabric/collections/cache";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { StagedMap } from "@commonfabric/collections/staged-map";

import { readStatsActive, recordLinkResolution } from "./read-stats.ts";
import { getLogger } from "../../../base/logger/src/logger.ts";
// TODO(@ubik2): Ideally this would import from "@commonfabric/js-values/types",
// but rollup has issues
import {
  type Immutable,
  isBoolean,
  isObjectNotArray,
  isObjectOrArray,
  isPrimitive,
  isString,
  type Primitive,
} from "../../../base/js-values/src/types.ts";
import {
  externalResolutionMissCount,
  lookupSchemaDocument,
  onSchemaRegistryClear,
  registerSchemaDocument,
} from "./schema-registry.ts";
import { getReaderSchemaPrecedenceConfig } from "./reader-schema-precedence-config.ts";
import { markIfcBearingLinkCrossing } from "./schema-ifc.ts";
import { schemaTypesAreDisjoint } from "./schema-type-disjointness.ts";
import type {
  CellScope,
  JSONObject,
  JSONSchema,
  JSONSchemaTypes,
  SchemaScope,
} from "./builder/types.ts";
import { isOpaqueReference, opaqueReference } from "./back-to-cell.ts";
import {
  ContextualFlowControl,
  resolveExternalRootRefForStructure,
  resolveRootRefForStructure,
} from "./cfc.ts";
import { cfcEnvelopeLabelDocumentHashes } from "./cfc/label-documents.ts";
import { cfcSchemaWithInheritedDefs } from "./cfc/schema-refs.ts";
import { FABRIC_SPECIAL_OBJECT_BRAND } from "./fabric-special-object-brand.ts";
import {
  immutableCellsFor,
  mintedFromUnstoredValue,
  pinImmutableCell,
} from "./immutable-cell.ts";
import { type LastNode, readMaybeLink } from "./link-resolution.ts";
import {
  assertStoredValuePath,
  type IMemorySpaceValueAddress,
  isSigilLink,
  isWriteRedirectLink,
  type StoredValuePath,
} from "./link-types.ts";
import {
  addressKey,
  declareStreamSchema,
  NormalizedFullLink,
  parseLink,
  schemaForSpaceCrossing,
} from "./link-utils.ts";
import {
  canFollowScopedLink,
  isCellScope,
  noteDeclaredReadScope,
  scopeRank,
} from "./scope.ts";
import type { CellLinkRefPayload, SigilLink, URI } from "./sigil-types.ts";
import {
  type Activity,
  createReadOnlyTransactionError,
  type IAttestation,
  type IExtendedStorageTransaction,
  type IMemoryAddress,
  type IMemorySpaceAddress,
  type InactiveTransactionError,
  type IReadOptions,
  type IStorageTransaction,
  type ITransactionJournal,
  type ReadError,
  type StorageTransactionStatus,
  type TransactionCommitReceipt,
  type TransactionReactivityLog,
  type WriteError,
  type WriterError,
} from "./storage/interface.ts";
import {
  excludeReadFromConflict,
  ignoreReadForScheduling,
  linkResolutionProbe,
  reactivityLogFromActivities,
} from "./storage/reactivity-log.ts";
import { resolve } from "./storage/transaction/attestation.ts";
import {
  recordTraverseInvocation,
  wrapTxForTraverseCapture,
} from "./traverse-recorder.ts";

const logger = getLogger("traverse", { enabled: true, level: "warn" });

type ScopedMemorySpaceValueAddress = IMemorySpaceValueAddress & {
  scope: CellScope;
};

const scopedAddressForKey = (
  address: IMemorySpaceValueAddress,
): ScopedMemorySpaceValueAddress => ({
  ...address,
  // Storage value addresses may omit scope on legacy/default-space paths.
  scope: address.scope ?? "space",
});

const READ_NON_RECURSIVE: IReadOptions = {
  nonRecursive: true,
};
const READ_FOR_SCHEDULING: IReadOptions = {
  trackReadWithoutLoad: true,
};
const READ_NON_RECURSIVE_FOR_SCHEDULING: IReadOptions = {
  nonRecursive: true,
  trackReadWithoutLoad: true,
};

export type { IAttestation, IMemoryAddress } from "./storage/interface.ts";
export type { SchemaPathSelector };

// An IAttestation where the address is an IMemorySpaceAddress
interface IMemorySpaceAttestation {
  readonly address: IMemorySpaceAddress;
  readonly value?: FabricValue;
}

// Only false is falsy
const enum TypeValidity {
  False = 0,
  True = 1,
  Unknown = 2,
}

export type IMemorySpaceValueAttestation = IMemorySpaceAttestation & {
  address: IMemorySpaceValueAddress;
};

// Schema operation intern caches: memoize merge/combine results so
// structurally-identical operations return the same object identity.
// The cached value is run through `internSchema`, which deep-freezes and
// dedups structurally-equal results — so downstream `hashSchema` calls
// on the cached output hit `internSchema`'s WeakMap in O(1) instead of
// re-walking the schema tree.
// Capped to prevent unbounded growth in long-running servers.
const INTERN_CACHE_MAX = 10_000;
const _mergeSchemaOptionCache = new BoundedKeyMap<string, JSONSchema>(
  INTERN_CACHE_MAX,
);
const _combineSchemaCache = new BoundedKeyMap<string, JSONSchema>(
  INTERN_CACHE_MAX,
);
// combineSchemaForLink's minting arms only (a carried `default` builds a new
// schema); its pass-through arms return existing references uncached.
const _combineLinkSchemaCache = new BoundedKeyMap<string, JSONSchema>(
  INTERN_CACHE_MAX,
);
const _mergeSchemaFlagsCache = new BoundedKeyMap<string, JSONSchema>(
  INTERN_CACHE_MAX,
);

function internSet(
  cache: BoundedKeyMap<string, JSONSchema>,
  key: string,
  value: JSONSchema,
): JSONSchema {
  const result = internSchema(value);
  cache.set(key, result);
  return result;
}

/**
 * True when a schema input can safely feed an identity-keyed memo: interned
 * (which covers `undefined` and boolean schemas) or deep-frozen. Frozen
 * suffices — the identity cannot go stale through later mutation. The
 * distinction matters on the server: doc values arrive deep-frozen from the
 * wire-decode boundary, so their embedded link schemas are frozen but never
 * interned, and an interned-only gate would bypass every seam memo there.
 */
function isMemoizableSchemaInput(schema: JSONSchema | undefined): boolean {
  return isInternedSchema(schema) || isDeepFrozen(schema);
}

/**
 * Injective string key for a path: each component is length-prefixed, so a
 * component containing a separator byte (e.g. a `"\0"`-bearing property
 * name) cannot collide with a differently-split path.
 */
function pathKey(path: readonly string[]): string {
  let key = "";
  for (const part of path) key += `${part.length}:${part}`;
  return key;
}

const keyComponent = (value: string): string => `${value.length}:${value}`;

/**
 * Longest document id a memo key spells out in full.
 *
 * An entity id runs to about fifty characters and a space DID to about sixty,
 * so every id that names a stored document stays well under this and reaches
 * a key directly.
 */
const MAX_SPELLED_OUT_ID_LENGTH = 128;

/**
 * Digests of the ids too long to spell out. See `memoIdComponent()`.
 *
 * Every key held here is one of those long ids, so the bound that matters is
 * a budget in characters rather than a count of entries.
 */
const _memoIdDigests = new LRUCache<string, string>({
  capacity: INTERN_CACHE_MAX,
  weigh: (id, digest) => id.length * 2 + digest.length + 64,
  maxWeight: 8 * 1024 * 1024,
});

/**
 * Fixed-size traversal key for a document identifier.
 *
 * A legacy data URI names the value it holds, so its id is as long
 * as the document — tens of thousands of characters for a component that
 * holds a list. A key built from that id costs a copy and a hash of every one
 * of those characters, and the traversal builds one key per node it visits
 * inside that same document, so the work becomes the node count multiplied by
 * the document size. Digesting the id keeps the key a fixed size. The digest
 * is computed once per id: the cache is keyed by the id, and every one of
 * those visits arrives holding the same string.
 */
function memoIdComponent(id: string): string {
  const cached = _memoIdDigests.get(id);
  if (cached !== undefined) return cached;
  const digest = `d${keyComponent(hashStringOf(id))}`;
  _memoIdDigests.put(id, digest);
  return digest;
}

/**
 * Full address identity for the shared schema-result memo.
 *
 * A document id is only unique within its space and scope. Omitting those
 * fields let a shared query memo return another partition's result when the
 * same id/path/schema appeared in both. Length prefixes keep the key
 * injective without paying for JSON serialization on every schema visit. A
 * spelled-out id and a digested one carry different tags, `i` and `d`, so an
 * id that reads like a digest still gets a key of its own.
 */
function schemaMemoAddressKey(address: IMemorySpaceAddress): string {
  return `${schemaMemoDocumentPrefix(address)}${
    keyComponent(address.type ?? "application/json")
  }p${pathKey(address.path)}`;
}

/**
 * The part every memo key for the document `address` names opens with,
 * whatever type, path and schema the key goes on to name: the space, the
 * scope and the id, each length-prefixed, through the `t` that starts the
 * type.
 */
function schemaMemoDocumentPrefix(
  address: { space: string; scope?: IMemorySpaceAddress["scope"]; id: string },
): string {
  return `s${keyComponent(address.space)}c${
    keyComponent(address.scope ?? "space")
  }${
    address.id.length > MAX_SPELLED_OUT_ID_LENGTH
      ? memoIdComponent(address.id)
      : `i${keyComponent(address.id)}`
  }t`;
}

/**
 * The `link` half of the read path's memo key.
 *
 * The query path keys on address plus schema alone, which is sound there
 * because `StandardObjectCreator` ignores the `link` argument. The read path's
 * `TransformObjectCreator` builds the value it returns OUT of that link — the
 * cell handle it mints, the back-to-cell annotation it attaches, the CFC label
 * view it rebases — so two visits to one address under one schema can answer
 * differently when they arrive by different links, and the link belongs in the
 * key.
 *
 * Every member that creator can reach is spelled out, not just the ones
 * `areNormalizedLinksSame` compares: that comparison decides which cell a link
 * NAMES, and this key decides what a traversal RETURNS, which the reading lens
 * and the follow caps both enter into.
 */
function schemaMemoLinkKey(link: NormalizedFullLink | undefined): string {
  if (link === undefined) return "-";
  const caps = link.scopeCaps === undefined || link.scopeCaps.length === 0
    ? ""
    : link.scopeCaps.map((cap) => `${cap.depth}:${cap.scope}`).join(",");
  return `s${keyComponent(link.space)}c${keyComponent(link.scope ?? "space")}i${
    keyComponent(link.id)
  }p${pathKey(link.path)}o${link.overwrite ?? "-"}h${
    link.schema === undefined ? "-" : hashSchema(link.schema)
  }k${caps}`;
}

/**
 * Memoized `narrowSchema()` + `combineOptionalSchema()` for link hops
 * (`followPointer` / `isLinkedDocumentCovered`).
 *
 * Without this, every pointer follow mints a fresh selector (and, for a
 * hop whose reader schema is agnostic, a fresh flag-merged schema), so
 * each downstream structural hash — the
 * schemaTracker `MapSet` add, coverage checks, `traverseWithSchema` memo
 * keys — re-walks a brand-new object. Memoizing returns one canonical
 * `internPathSelector`-interned (deep-frozen) selector per repeat hop, so
 * those hashes hit the existing identity-keyed `WeakMap` caches in O(1).
 * The output is structurally identical to the un-memoized computation
 * (interning only substitutes the canonical instance of an equal schema).
 *
 * Keyed on content (injective `pathKey()` encodings) plus cached schema
 * hashes (`hashSchema()`), in one module-level `BoundedKeyMap`: callers
 * like `#traversePointerWithSchema` mint a fresh selector object per call
 * (only its `schema` is identity-stable), so a cache rooted on selector
 * identity would never hit, and every miss would mint yet another distinct
 * frozen selector for downstream code to full-hash. Memoization requires
 * both schemas to be `isMemoizableSchemaInput` (immutable identities, hash
 * cached after first touch); otherwise the exact un-memoized computation
 * runs. The bounded string-keyed map follows the `_combineSchemaCache`
 * precedent for bounding growth.
 */
const _linkHopSelectorCache = new BoundedKeyMap<string, SchemaPathSelector>(
  INTERN_CACHE_MAX,
);

/** See `BaseObjectTraverser.#internCoverageSelector()`. */
const _coverageSelectorCache = new BoundedKeyMap<string, SchemaPathSelector>(
  INTERN_CACHE_MAX,
);

function narrowAndCombineSelectorForLink(
  docPath: readonly string[],
  selector: SchemaPathSelector,
  targetPath: readonly string[],
  linkSchema: JSONSchema | undefined,
): SchemaPathSelector {
  // The combine mode leads the key: the cached selector embeds
  // `combineOptionalSchema`'s output, which the `readerSchemaPrecedence`
  // flag changes, and the cache outlives a mid-process toggle (tests
  // exercise both arms).
  const key = isMemoizableSchemaInput(selector.schema) &&
      isMemoizableSchemaInput(linkSchema)
    ? `${getReaderSchemaPrecedenceConfig() ? "p" : "s"}|${
      pathKey(selector.path)
    }|${pathKey(docPath)}|${pathKey(targetPath)}|${
      hashSchema(selector.schema)
    }|${hashSchema(linkSchema)}`
    : undefined;
  if (key !== undefined) {
    const cached = _linkHopSelectorCache.get(key);
    if (cached !== undefined) return cached;
  }
  const narrowed = narrowSchema(docPath, selector, targetPath);
  // A link schema describes the value at the link's target path. If the
  // selector continues below the source link, narrow the link schema by that
  // source-relative suffix before combining it with the selector schema.
  // `targetPath` already accounts for the link's destination path, so applying
  // that path to the link schema here would narrow it twice.
  const linkSchemaPath = selector.path.length > docPath.length &&
      pathStartsWith(selector.path, docPath)
    ? selector.path.slice(docPath.length)
    : [];
  const narrowedLinkSchema = linkSchema !== undefined &&
      linkSchemaPath.length > 0
    // Match resolveLink(): if the link schema does not describe the remaining
    // path (for example, an array's synthetic `length` property), the link
    // stops contributing a schema rather than rejecting the traversal.
    ? ContextualFlowControl.getSchemaAtPath(linkSchema, linkSchemaPath)
    : linkSchema;
  narrowed.schema = combineOptionalSchema(
    narrowed.schema,
    narrowedLinkSchema,
  );
  const interned = internPathSelector(narrowed);
  if (key !== undefined) _linkHopSelectorCache.set(key, interned);
  return interned;
}

const EMPTY_PROPERTIES_MARKER: JSONSchema = Object.freeze(
  { $comment: "emptyProperties" },
);
const MISSING_PROPERTY_MARKER: JSONSchema = Object.freeze(
  { $comment: "missingProperty" },
);
/**
 * `ContextualFlowControl.schemaAtPath()` for the hot traversal seams (object
 * properties, array items). For a deep-frozen `schema` the core method keeps
 * one interned result per (schema identity, path, default pair), the marker
 * pair below included, so downstream identity-keyed hash caches (most notably
 * the `traverseWithSchema` memo) hit.
 *
 * `markers` selects the `$comment` marker pair `#traverseObjectWithSchema`
 * uses to detect properties it should not descend into.
 */
function schemaAtPathCanonical(
  schema: JSONSchema,
  path: readonly string[],
  markers = false,
): JSONSchema {
  return markers
    ? ContextualFlowControl.schemaAtPath(
      schema,
      path,
      undefined,
      EMPTY_PROPERTIES_MARKER,
      MISSING_PROPERTY_MARKER,
    )
    : ContextualFlowControl.schemaAtPath(schema, path);
}

type PlainPrimitiveType =
  | "undefined"
  | "null"
  | "string"
  | "number"
  | "boolean";

type PlainSchemaPlan =
  | {
    kind: "primitive";
    schema: JSONSchemaObj;
    type: PlainPrimitiveType;
  }
  | {
    kind: "array";
    schema: JSONSchemaObj;
    items: PlainSchemaPlan;
  }
  | {
    kind: "object";
    schema: JSONSchemaObj;
    properties: ReadonlyMap<string, PlainSchemaPlan>;
  };

type PlainSchemaReads = {
  address: Omit<IMemorySpaceValueAddress, "path">;
  paths: (readonly string[])[];
};

const _plainSchemaPlanCache = new WeakMap<
  JSONSchemaObj,
  PlainSchemaPlan | false
>();

/** Exact `{ type }` schemas have no traversal semantics beyond this check. */
function isPlainTypeSchema(schema: JSONSchemaObj, type: string): boolean {
  return schema.type === type && Object.keys(schema).length === 1;
}

/**
 * Whether `value` satisfies a plain-schema plan's primitive `type`: the type
 * `value` has, or `"number"` for a `bigint`, which is an integer and so a
 * number under schemaTypeMatchesValueType's subtype rule.
 */
function matchesPlainType(value: unknown, type: PlainPrimitiveType): boolean {
  const valueType = getPlainJsonType(value);
  return valueType === type || (type === "number" && valueType === "integer");
}

/**
 * Return direct children only when the parent has no keywords for
 * schemaAtPath() to propagate or interpret.
 */
function plainArrayItems(schema: JSONSchemaObj): JSONSchema | undefined {
  return schema.type === "array" && schema.items !== undefined &&
      Object.keys(schema).length === 2
    ? schema.items
    : undefined;
}

function plainObjectProperties(
  schema: JSONSchemaObj,
): Record<string, JSONSchema> | undefined {
  return schema.type === "object" && isObjectOrArray(schema.properties) &&
      Object.keys(schema).length === 2
    ? schema.properties as Record<string, JSONSchema>
    : undefined;
}

/**
 * Compile schemas made exclusively from `type`, `properties`, and `items`.
 * Any other keyword keeps the subtree on the general traversal path.
 */
function preparePlainSchemaPlan(
  schema: JSONSchema,
  seen: Set<JSONSchemaObj> = new Set(),
): PlainSchemaPlan | undefined {
  if (!isObjectOrArray(schema)) return undefined;

  const cacheable = isInternedSchema(schema);
  if (cacheable) {
    const cached = _plainSchemaPlanCache.get(schema);
    if (cached !== undefined) return cached || undefined;
  }
  if (seen.has(schema)) return undefined;
  seen.add(schema);

  let plan: PlainSchemaPlan | undefined;
  const keys = Object.keys(schema);
  if (keys.length === 1) {
    const type = schema.type;
    if (
      type === "undefined" || type === "null" || type === "string" ||
      type === "number" || type === "boolean"
    ) {
      plan = { kind: "primitive", schema, type };
    }
  } else if (keys.length === 2 && schema.type === "array") {
    const items = schema.items === undefined
      ? undefined
      : preparePlainSchemaPlan(schema.items, seen);
    if (items !== undefined) plan = { kind: "array", schema, items };
  } else if (
    keys.length === 2 && schema.type === "object" &&
    isObjectOrArray(schema.properties)
  ) {
    const properties = new Map<string, PlainSchemaPlan>();
    let valid = true;
    for (const [key, childSchema] of Object.entries(schema.properties)) {
      const child = preparePlainSchemaPlan(childSchema, seen);
      if (child === undefined) {
        valid = false;
        break;
      }
      properties.set(key, child);
    }
    if (valid) plan = { kind: "object", schema, properties };
  }

  seen.delete(schema);
  if (cacheable) _plainSchemaPlanCache.set(schema, plan ?? false);
  return plan;
}

/**
 * Returns `schema` minus the given combinator keyword, interned and memoized
 * per (schema identity, keyword). anyOf/oneOf/allOf handling destructures
 * `const { anyOf, ...restSchema } = resolved` on every visit; that fresh
 * `restSchema` made every `mergeSchemaOption()` cache lookup re-hash it from
 * scratch. Canonicalizing it once per resolved-schema identity lets those
 * lookups hit the interned-schema hash cache in O(1).
 *
 * Like the other seam memos, only a memoizable (interned or deep-frozen,
 * hence identity-stable) `schema` is memoized; otherwise this is exactly the
 * old inline destructure.
 */
const _restSchemaCache = new WeakMap<
  JSONSchemaObj,
  Map<string, JSONSchemaObj>
>();

function combinatorRestSchema(
  schema: JSONSchemaObj,
  keyword: "anyOf" | "oneOf" | "allOf",
): JSONSchemaObj {
  if (!isMemoizableSchemaInput(schema)) {
    const { [keyword]: _dropped, ...rest } = schema;
    return rest as JSONSchemaObj;
  }
  let byKeyword = _restSchemaCache.get(schema);
  if (byKeyword === undefined) {
    byKeyword = new Map();
    _restSchemaCache.set(schema, byKeyword);
  }
  const cached = byKeyword.get(keyword);
  if (cached !== undefined) return cached;
  const { [keyword]: _dropped, ...rest } = schema;
  const interned = internSchema(rest);
  byKeyword.set(keyword, interned);
  return interned;
}

/**
 * Per-branch precomputation for an anyOf schema. The per-node loop in
 * `#traverseWithSchemaInner` previously re-did, on EVERY visited node, work
 * that depends only on the schema: sorting branches (two `hasAsCell` filter
 * passes), merging rest+option per branch, and `canBranchMatch`'s static
 * derivations ($ref resolution, type-list normalization, required-props
 * applicability). Tail-latency motivated: anyOf-heavy vnode docs evaluate
 * thousands of branches per traversal, so the per-branch constant dominates
 * p99/max traversal time. Prepared once per identity, the per-node check
 * collapses to a few field reads.
 *
 * Semantics are exactly `canBranchMatch(mergeSchemaOption(rest, option))`
 * in the exact pre-existing branch order, including counter accounting for
 * `false` options.
 */
type PreparedAnyOfBranch = {
  /** Original option was the `false` schema: counted, never matched. */
  optionIsFalse: boolean;

  merged: JSONSchema;

  /** Prefilter verdict known statically (boolean merged / unresolved $ref). */
  constant: boolean | undefined;

  hasAsCell: boolean;

  /**
   * Whether the handle the option declares is one a walk that traverses
   * cells walks through to the value (`followsThroughCell()`).
   */
  throughCell: boolean;

  /**
   * Whether the option caps the scope of the links it follows, so that
   * following a link under it differs from following it under another.
   */
  capsFollowScope: boolean;

  /** Normalized type list of the resolved merged schema, if constrained. */
  types: readonly JSONSchemaTypes[] | undefined;

  /** Required property names, when the resolved type admits objects. */
  required: readonly string[] | undefined;
};

const _preparedAnyOfCache = new WeakMap<
  JSONSchemaObj,
  readonly PreparedAnyOfBranch[]
>();

function prepareAnyOfBranch(
  restSchema: JSONSchemaObj,
  option: JSONSchema,
): PreparedAnyOfBranch {
  const rejected: PreparedAnyOfBranch = {
    optionIsFalse: true,
    merged: false,
    constant: false,
    hasAsCell: false,
    throughCell: false,
    capsFollowScope: false,
    types: undefined,
    required: undefined,
  };
  if (ContextualFlowControl.isFalseSchema(option)) return rejected;
  const merged = mergeSchemaOption(restSchema, option);
  const hasAsCell = SchemaObjectTraverser.hasAsCell(merged);
  const throughCell = hasAsCell && followsThroughCell(merged);
  const capsFollowScope = isCellScope(schemaFollowScopeCap(merged));
  const resolved = typeof merged !== "boolean" && "$ref" in merged
    ? resolveSchemaRefsCanonical(merged)
    : merged;
  if (typeof resolved === "boolean") {
    // canBranchMatch's first check: boolean schemas decide immediately.
    return {
      optionIsFalse: false,
      merged,
      constant: resolved,
      hasAsCell,
      throughCell,
      capsFollowScope,
      types: undefined,
      required: undefined,
    };
  } else if (resolved === undefined) {
    // Unresolved $ref: pass the prefilter; traversal complains properly.
    return {
      optionIsFalse: false,
      merged,
      constant: true,
      hasAsCell,
      throughCell,
      capsFollowScope,
      types: undefined,
      required: undefined,
    };
  }
  const types = resolved.type !== undefined
    ? (Array.isArray(resolved.type) ? resolved.type : [resolved.type])
    : undefined;
  const required = requiredValueProperties(resolved);
  return {
    optionIsFalse: false,
    merged,
    constant: undefined,
    hasAsCell,
    throughCell,
    capsFollowScope,
    types,
    required,
  };
}

/**
 * Whether `value`, of JSON type `actualType`, can match the prepared `branch`
 * by its type and by the required properties it carries, the question
 * `canBranchMatch()` asks of a branch that is not prepared.
 */
function preparedBranchAdmits(
  branch: PreparedAnyOfBranch,
  value: unknown,
  actualType: JSONSchemaTypes | null,
  valueIsRecord: boolean,
): boolean {
  const { types, required } = branch;
  if (
    types !== undefined && actualType !== null &&
    !types.some((type) => schemaTypeMatchesValueType(type, actualType))
  ) {
    return false;
  }
  if (required === undefined || !valueIsRecord) return true;
  const record = value as Record<string, unknown>;
  // A `FabricSpecialObject`'s surface is class accessors, so its membership
  // test is prototype-chain `in`; the nominal brand key has no runtime
  // existence and is satisfied by construction (the `TODO` on
  // `FABRIC_SPECIAL_OBJECT_BRAND` says what removing that exemption takes).
  if (isFabricSpecialObject(value)) {
    return required.every((req) =>
      req === FABRIC_SPECIAL_OBJECT_BRAND || req in record
    );
  }
  // `Object.hasOwn`, not `in`: a required name is a schema-declared property
  // name and the value is data, and `in` walks the prototype chain, which
  // satisfies a required property called `toString` for every record.
  return required.every((req) => Object.hasOwn(record, req));
}

/**
 * The `required` property names of `resolved` that a value has to carry:
 * every required name except one whose property schema declares a stream or
 * a default. A stream position holds no value — its handle is minted from the
 * schema alone — and the object traversal fills an absent property that
 * declares a default before it checks what is required, so the absence of
 * either from a value says nothing about the value's shape. `undefined` when
 * the schema admits no object or requires nothing.
 *
 * The same exemption applies inside a union's branches, so a required stream
 * never tells two branches apart: branches that differ only by one all match,
 * `anyOf` merges them and mints a handle for each branch's stream, and
 * `oneOf` reports more than one match. Discriminating such branches by
 * whether the data names the stream is a follow-up.
 */
function requiredValueProperties(
  resolved: JSONSchemaObj,
): readonly string[] | undefined {
  if (
    !schemaTypeIncludesObject(resolved.type) ||
    !Array.isArray(resolved.required)
  ) {
    return undefined;
  }
  return (resolved.required as readonly string[]).filter((name) =>
    !propertyDeclaresStream(resolved, name) &&
    !propertyDeclaresDefault(resolved, name)
  );
}

/**
 * Whether the property `name` of `resolved` declares a default, read the way
 * the object traversal reads it when it fills an absent property: through
 * the property's `$ref` (`getPropertyDefaultSchema()`).
 */
function propertyDeclaresDefault(
  resolved: JSONSchemaObj,
  name: string,
): boolean {
  const property = isObjectNotArray(resolved.properties)
    ? resolved.properties[name] as JSONSchema | undefined
    : undefined;
  if (!isObjectNotArray(property)) return false;
  if (!("$ref" in property)) return property.default != undefined;
  return getPropertyDefaultSchema(resolved, name) !== undefined;
}

/**
 * Whether the property `name` of `resolved` declares a stream, read the way
 * the object traversal reads it when it mints an absent stream's handle: a
 * property written as a `$ref` into the schema's own `$defs` declares what
 * its definition declares. The two have to agree, or a branch requiring such
 * a stream is rejected for lacking a key the traversal would have supplied.
 */
function propertyDeclaresStream(
  resolved: JSONSchemaObj,
  name: string,
): boolean {
  const property = isObjectNotArray(resolved.properties)
    ? resolved.properties[name] as JSONSchema | undefined
    : undefined;
  // `resolved` is the document a `$ref` in the property resolves against.
  return ContextualFlowControl.declaredHandleKind(property, resolved) ===
    "stream";
}

/**
 * Callers must gate on `isMemoizableSchemaInput(resolved)`: for mutable
 * schemas the preparation cannot be cached, and rebuilding it per visited
 * node costs more than the legacy inline loop (a measured ~25% regression
 * on dynamic-schema patterns) — those take the legacy path instead.
 */
function prepareAnyOf(
  resolved: JSONSchemaObj,
  anyOf: readonly JSONSchema[],
): readonly PreparedAnyOfBranch[] {
  const cached = _preparedAnyOfCache.get(resolved);
  if (cached !== undefined) return cached;
  const restSchema = combinatorRestSchema(resolved, "anyOf");
  // Consider items without asCell or asStream first, since if we aren't
  // traversing cells, we consider them a match.
  const sortedAnyOf = [
    ...anyOf.filter((option) => !SchemaObjectTraverser.hasAsCell(option)),
    ...anyOf.filter(SchemaObjectTraverser.hasAsCell),
  ];
  const prepared = sortedAnyOf.map((option) =>
    prepareAnyOfBranch(restSchema, option)
  );
  _preparedAnyOfCache.set(resolved, prepared);
  return prepared;
}

/**
 * Wall time (ms) above which a traversal reports its stats. The threshold and
 * the report body live in `maybeReportSlowTraverse()` rather than inline at
 * the call site: a threshold on real elapsed time decided whether ~40 lines
 * ran, so leaving it inline made their coverage a function of how fast the
 * machine happened to be. That swung the `runtime/runner` coverage-debt
 * metric by 39 lines between otherwise identical CI runs, and the ratchet in
 * `docs/development/COVERAGE.md` then failed whichever pull requests landed on
 * the fast side of a baseline recorded on the slow side.
 */
const SLOW_TRAVERSE_MS = 100;

/**
 * Per-call doc-visit/unique-path diagnostics in `traverseWithSchema` build a
 * string and touch a Map+Set on EVERY schema visit — measurable in tail
 * traversals (thousands of visits each). They only feed the slow-traverse
 * log, so they are collected only when explicitly enabled.
 */
const TRAVERSE_DIAGNOSTICS: boolean = (() => {
  try {
    return typeof Deno !== "undefined" &&
      typeof Deno.env?.get === "function" &&
      Deno.env.get("CF_TRAVERSE_DIAGNOSTICS") === "1";
  } catch {
    return false;
  }
})();

let traverseDiagnosticsOverride: boolean | undefined;

/**
 * Sets doc-visit diagnostics for this process, above whatever
 * `CF_TRAVERSE_DIAGNOSTICS` said. Passing `undefined` hands the decision back
 * to the environment. A traversal reads the setting when it starts, so a
 * change applies from the next traversal on.
 */
export function setTraverseDiagnostics(enabled: boolean | undefined): void {
  traverseDiagnosticsOverride = enabled;
}

/** Whether doc-visit diagnostics are collected. */
export function traverseDiagnosticsEnabled(): boolean {
  return traverseDiagnosticsOverride ?? TRAVERSE_DIAGNOSTICS;
}

/**
 * Identity-memoized `ContextualFlowControl.resolveSchemaRefs()` with an
 * interned result. `$ref` resolution mints a fresh schema per call, which
 * de-canonicalizes the whole subtree below it: every identity-keyed hash
 * cache downstream (memo keys, cycle-tracker keys, pair-merge keys) misses
 * and re-walks. Only memoizes memoizable (interned or deep-frozen, hence
 * identity-stable) inputs; the un-memoized fallback is byte-identical to
 * the direct call.
 * `null` records a failed resolution (`undefined` result) — except when a
 * `cid:` resolution missed during the walk (the miss counter moved), which
 * is deliberately not memoized: the referenced schema document can arrive
 * after the first failed lookup, and a pinned `null` would outlive the
 * arrival.
 */
let _resolvedRefCache = new WeakMap<JSONSchemaObj, JSONSchema | null>();

// Successful resolutions embed registry content; the registry clear (last
// lease out) swaps the cache so an epoch's successes do not outlive it.
onSchemaRegistryClear(() => {
  _resolvedRefCache = new WeakMap();
});

export function resolveSchemaRefsCanonical(
  schema: JSONSchemaObj,
): JSONSchema | undefined {
  if (!isMemoizableSchemaInput(schema)) {
    return ContextualFlowControl.resolveSchemaRefs(schema);
  }
  let cached = _resolvedRefCache.get(schema);
  if (cached === undefined) {
    const missesBefore = externalResolutionMissCount();
    const resolved = ContextualFlowControl.resolveSchemaRefs(schema);
    if (externalResolutionMissCount() !== missesBefore) {
      // A `cid:` resolution missed during this walk; the document can
      // arrive later, so nothing from this run may be pinned.
      return resolved;
    }
    // `null` (not `undefined`) is the cache's "resolved to nothing" sentinel,
    // so it stays distinct from "absent" on `Map.get()`.
    cached = internSchema(resolved) ?? null;
    _resolvedRefCache.set(schema, cached);
  }
  return cached === null ? undefined : cached;
}

/**
 * A value for each option list and the definitions it is read against. One
 * list can be read against more than one set of definitions within a reading,
 * where a union with no definitions to hand its options holds options that
 * carry definitions of their own, and it means what those definitions make it
 * mean.
 */
type ByReading<T> = Map<readonly JSONSchema[], Map<unknown, T>>;

/** The value `map` holds for `options` read against `definitions`. */
function readingEntry<T>(
  map: ByReading<T>,
  options: readonly JSONSchema[],
  definitions: unknown,
): T | undefined {
  return map.get(options)?.get(definitions);
}

/** Sets the value `map` holds for `options` read against `definitions`. */
function setReadingEntry<T>(
  map: ByReading<T>,
  options: readonly JSONSchema[],
  definitions: unknown,
  value: T,
): void {
  const byDefinitions = map.get(options);
  if (byDefinitions === undefined) {
    map.set(options, new Map([[definitions, value]]));
  } else {
    byDefinitions.set(definitions, value);
  }
}

/** One reading of a schema's handle declaration by `declaresAsCell()`. */
interface HandleReading {
  /** The option lists being read further up. */
  readonly open: ByReading<true>;

  /** Whether every option of a list read so far declares a handle. */
  readonly verdicts: ByReading<boolean>;

  /**
   * The lists, each with the definitions it is read against, that a union
   * reached again while they were being read further up, and took there as
   * declaring no handle.
   */
  readonly assumed: [readonly JSONSchema[], unknown][];
}

/**
 * Helper for `SchemaObjectTraverser.hasAsCell()`, which reads the handle
 * declaration off `schema` with its root `$ref` resolved
 * ({@link resolveRootRefForStructure}): its own `asCell` entry, or one that
 * every `anyOf` or every `oneOf` option declares. An option is read the same
 * way, against the definitions of the schema it sits in, so a union of
 * references to handle definitions declares a handle as the same union with
 * `asCell` at each reference does.
 *
 * A reading reads each option list once for each set of definitions it is
 * read against, so definitions the lists share are read once however many
 * reach them. A union that reaches a list still being read further up
 * against the same definitions takes it as declaring no handle, since reading
 * it again proves nothing. Where a list taken that way turns out to declare a
 * handle after all, what was read through it may have fallen short, so the
 * reading runs again, keeping the lists found to declare one: those hold
 * however the lists further up read. A list is taken that way only while it
 * is open, so the same run reads it to a verdict, and a run that follows is
 * caused by a list the runs before it had not found to declare a handle and
 * reads that list from its verdict. So there are at most as many runs as
 * lists read, plus one.
 */
function declaresAsCell(schema: JSONSchema | undefined): boolean {
  const reading: HandleReading = {
    open: new Map(),
    verdicts: new Map(),
    assumed: [],
  };
  for (;;) {
    const declares = readsAsHandle(schema, reading);
    const settled = reading.assumed.every(([options, definitions]) =>
      readingEntry(reading.verdicts, options, definitions) !== true
    );
    if (settled) return declares;
    for (const byDefinitions of reading.verdicts.values()) {
      for (const [definitions, every] of byDefinitions) {
        if (!every) byDefinitions.delete(definitions);
      }
    }
    reading.assumed.length = 0;
  }
}

/** Whether `schema` declares a handle, within `reading`. */
function readsAsHandle(
  schema: JSONSchema | undefined,
  reading: HandleReading,
): boolean {
  if (schema === undefined || typeof schema === "boolean") {
    return false;
  }
  const declaring = resolveRootRefForStructure(schema);
  if (ContextualFlowControl.getAsCellValues(declaring).length > 0) {
    return true;
  }
  for (const options of [declaring.anyOf, declaring.oneOf]) {
    if (
      Array.isArray(options) &&
      everyOptionReadsAsHandle(options, declaring.$defs, reading)
    ) {
      return true;
    }
  }
  return false;
}

/**
 * Whether every option in `options` declares a handle, read against
 * `definitions`, within `reading`.
 */
function everyOptionReadsAsHandle(
  options: readonly JSONSchema[],
  definitions: JSONSchemaObj["$defs"],
  reading: HandleReading,
): boolean {
  const known = readingEntry(reading.verdicts, options, definitions);
  if (known !== undefined) return known;
  if (readingEntry(reading.open, options, definitions)) {
    reading.assumed.push([options, definitions]);
    return false;
  }
  setReadingEntry(reading.open, options, definitions, true);
  try {
    const every = options.every((option) =>
      readsAsHandle(cfcSchemaWithInheritedDefs(option, definitions), reading)
    );
    setReadingEntry(reading.verdicts, options, definitions, every);
    return every;
  } finally {
    reading.open.get(options)?.delete(definitions);
  }
}

/**
 * `SchemaObjectTraverser.hasAsCell()` verdicts for memoizable schemas that
 * take resolving to read — a root `$ref`, or `anyOf` or `oneOf` options — which
 * the traversal reads once for every property and every array element under
 * one. A verdict reached through an external reference embeds registry
 * content, so the registry clear swaps the cache.
 */
let _handleVerdicts = new WeakMap<JSONSchemaObj, boolean>();

onSchemaRegistryClear(() => {
  _handleVerdicts = new WeakMap();
});

/**
 * Like {@link declaresAsCell}, except that the verdict is kept per schema
 * identity where the schema is memoizable. A verdict reached while an external
 * resolution missed is not kept, since the document can still arrive.
 */
function declaresAsCellMemoized(schema: JSONSchemaObj): boolean {
  if (!isMemoizableSchemaInput(schema)) return declaresAsCell(schema);
  const cached = _handleVerdicts.get(schema);
  if (cached !== undefined) return cached;
  const missesBefore = externalResolutionMissCount();
  const verdict = declaresAsCell(schema);
  if (externalResolutionMissCount() === missesBefore) {
    _handleVerdicts.set(schema, verdict);
  }
  return verdict;
}

/**
 * Whether `schema` declares a handle (`SchemaObjectTraverser.hasAsCell()`) at
 * its root, itself or through the definition its root `$ref` names. A union
 * whose every option declares a handle is a handle as well, but which
 * option's handle turns on the value, so the union's branches are traversed
 * and their merge mints it.
 *
 * Every handle an eager read reaches is asked this, so a handle written at the
 * root is answered without resolving anything, and only a root `$ref` that
 * carries no handle of its own is read through.
 */
function declaresHandleAtRoot(schema: JSONSchema | undefined): boolean {
  if (
    !isObjectNotArray(schema) || !SchemaObjectTraverser.hasAsCell(schema)
  ) {
    return false;
  }
  if (ContextualFlowControl.getAsCellValues(schema).length > 0) return true;
  return typeof schema.$ref === "string" &&
    ContextualFlowControl.getAsCellValues(resolveRootRefForStructure(schema))
        .length > 0;
}

/**
 * A data structure that maps keys to sets of values, allowing multiple values
 * to be associated with a single key without duplication.
 *
 * When a `#hashFunction` is provided, values are deduped using hash-based
 * lookup for O(1) add/hasValue. Structurally-equal values (per the hash
 * function) are treated as duplicates.
 *
 * When no `#hashFunction` is provided, values are stored in a plain Set using
 * reference equality.
 *
 * @template K The type of keys in the map
 * @template V The type of values stored in the sets
 */
export class MapSet<K, V> {
  /**
   * The hash-based store, used when `#hashFunction` is set: key → (hash →
   * value).
   */
  #hashMap?: Map<K, Map<string, V>>;

  /** The plain-set store, used when no hash function is set: key → values. */
  #setMap?: Map<K, Set<V>>;

  #hashFunction?: (value: V) => string;

  // Instrumentation counters (kept for diagnostics)
  deepEqualCalls = 0;
  deepEqualMs = 0;

  constructor(hashFunction?: (value: V) => string) {
    if (hashFunction) {
      this.#hashFunction = hashFunction;
      this.#hashMap = new Map();
    } else {
      this.#setMap = new Map();
    }
  }

  /** Total number of keys in the map */
  public get size(): number {
    if (this.#hashMap) return this.#hashMap.size;
    return this.#setMap!.size;
  }

  /** Total number of values across all keys */
  public get totalValues(): number {
    let count = 0;
    if (this.#hashMap) {
      for (const m of this.#hashMap.values()) count += m.size;
    } else {
      for (const s of this.#setMap!.values()) count += s.size;
    }
    return count;
  }

  public get(key: K): Set<V> | undefined {
    if (this.#hashMap) {
      const m = this.#hashMap.get(key);
      return m ? new Set(m.values()) : undefined;
    }
    return this.#setMap!.get(key);
  }

  /** Iterates the keys, without materializing any key's values. */
  public *keys(): IterableIterator<K> {
    if (this.#hashMap) yield* this.#hashMap.keys();
    else yield* this.#setMap!.keys();
  }

  /**
   * Iterate the values for a key without materializing a `Set` (unlike
   * `get()`, which copies in hash mode). Yields nothing for an absent key.
   */
  public *values(key: K): IterableIterator<V> {
    if (this.#hashMap) {
      const m = this.#hashMap.get(key);
      if (m) yield* m.values();
    } else {
      const s = this.#setMap!.get(key);
      if (s) yield* s;
    }
  }

  public add(key: K, value: V) {
    if (this.#hashMap) {
      let m = this.#hashMap.get(key);
      if (m === undefined) {
        m = new Map<string, V>();
        this.#hashMap.set(key, m);
      }
      const hash = this.#hashFunction!(value);
      if (!m.has(hash)) {
        m.set(hash, value);
      }
      return;
    }
    // Non-hash path (no equalFn)
    const values = this.#setMap!.get(key);
    if (values === undefined) {
      this.#setMap!.set(key, new Set([value]));
    } else {
      values.add(value);
    }
  }

  public has(key: K): boolean {
    if (this.#hashMap) return this.#hashMap.has(key);
    return this.#setMap!.has(key);
  }

  public hasValue(key: K, value: V): boolean {
    if (this.#hashMap) {
      const m = this.#hashMap.get(key);
      if (!m) return false;
      return m.has(this.#hashFunction!(value));
    }
    const values = this.#setMap!.get(key);
    return values !== undefined && values.has(value);
  }

  public deleteValue(key: K, value: V): boolean {
    if (this.#hashMap) {
      const m = this.#hashMap.get(key);
      if (!m) return false;
      const hash = this.#hashFunction!(value);
      const rv = m.delete(hash);
      if (m.size === 0) this.#hashMap.delete(key);
      return rv;
    }
    const values = this.#setMap!.get(key);
    if (!values) return false;
    const rv = values.delete(value);
    if (values.size === 0) this.#setMap!.delete(key);
    return rv;
  }

  public delete(key: K) {
    if (this.#hashMap) {
      this.#hashMap.delete(key);
    } else {
      this.#setMap!.delete(key);
    }
  }

  protected isHashing(): boolean {
    return this.#hashMap !== undefined;
  }

  /**
   * Structurally copies `other`'s entries into this (empty) map: per-key
   * container copies, no re-hashing and no dedup checks. Both maps must
   * use the same hashing mode.
   */
  protected copyStateFrom(other: MapSet<K, V>): void {
    if (this.#hashMap !== undefined && other.#hashMap !== undefined) {
      for (const [key, values] of other.#hashMap) {
        this.#hashMap.set(key, new Map(values));
      }
      return;
    }
    if (this.#setMap !== undefined && other.#setMap !== undefined) {
      for (const [key, values] of other.#setMap) {
        this.#setMap.set(key, new Set(values));
      }
      return;
    }
    throw new Error("MapSet structural copy requires matching hashing modes");
  }

  /** Stages per-key containers while retaining the canonical value identity. */
  protected stageStateFrom(other: MapSet<K, V>): {
    commit: () => void;
    changedKeys: () => Iterable<K>;
  } {
    const staged = other.#hashMap !== undefined
      ? new StagedMap(other.#hashMap, (values) => new Map(values))
      : new StagedMap(other.#setMap!, (values) => new Set(values));
    if (other.#hashMap !== undefined) {
      this.#hashMap = staged as StagedMap<K, Map<string, V>>;
    } else {
      this.#setMap = staged as StagedMap<K, Set<V>>;
    }
    return {
      commit: () => staged.commit(),
      changedKeys: () => staged.changedKeys(),
    };
  }

  /**
   * iterable
   */
  *[Symbol.iterator](): IterableIterator<[K, Set<V>]> {
    if (this.#hashMap) {
      for (const [key, m] of this.#hashMap) {
        yield [key, new Set(m.values())];
      }
    } else {
      for (const [key, values] of this.#setMap!) {
        yield [key, values];
      }
    }
  }
}

/**
 * Convenience subclass of `MapSet` specialized for `string` keys and
 * `SchemaPathSelector` values — the common case throughout traverse/query
 * code. When `hashValues` is `true`, uses `hashStringOf()`.
 *
 * **Contract:** Callers must hand in selectors that have already been
 * interned via `internPathSelector` (from `@commonfabric/data-model-schema`).
 * That helper deep-freezes `v.path` and `v`, and interns `v.schema`, so the
 * `isDeepFrozen` guard in `hashOfModernInternal` is satisfied and repeat
 * hashes of the same selector reference hit the WeakMap cache. Selectors
 * constructed fresh at insertion sites should be wrapped with
 * `internPathSelector(...)` there; see
 * `coordination/docs/2026-04-16-modern-schema-hash-cache-audit.md` §4
 * Phase 2 "DEFEAT-8" for the motivating analysis.
 */
export class MapSetStringToPathSelectors extends MapSet<
  string,
  SchemaPathSelector
> {
  /**
   * Per-key index of selectors carrying a `true` schema — the only ones that
   * can grant prefix coverage in `schemaTrackerCoversSelector()`. Keeping
   * them separately turns each coverage check from a scan over every
   * selector for the key into a scan over the (typically tiny) permissive
   * subset. May hold structurally-equal duplicates under distinct
   * identities; that only costs a redundant scan step, never correctness.
   */
  #trueSchemaIndex = new Map<string, Set<SchemaPathSelector>>();

  constructor(hashValues: boolean = false) {
    super(hashValues ? (v) => hashStringOf(v) : undefined);
  }

  trueSchemaSelectors(key: string): Iterable<SchemaPathSelector> {
    return this.#trueSchemaIndex.get(key) ?? [];
  }

  #isIndexable(value: SchemaPathSelector): boolean {
    return value.schema !== undefined &&
      ContextualFlowControl.isTrueSchema(value.schema);
  }

  public override add(key: string, value: SchemaPathSelector) {
    super.add(key, value);
    if (this.#isIndexable(value)) {
      let indexed = this.#trueSchemaIndex.get(key);
      if (indexed === undefined) {
        indexed = new Set();
        this.#trueSchemaIndex.set(key, indexed);
      }
      indexed.add(value);
    }
  }

  public override deleteValue(
    key: string,
    value: SchemaPathSelector,
  ): boolean {
    const rv = super.deleteValue(key, value);
    // Dedup in the base map is structural while the index is by identity, so
    // a removal can't be mirrored directly; rebuild the (small) key's index.
    if (rv && this.#trueSchemaIndex.has(key)) {
      const rebuilt = new Set<SchemaPathSelector>();
      for (const existing of this.values(key)) {
        if (this.#isIndexable(existing)) rebuilt.add(existing);
      }
      if (rebuilt.size > 0) this.#trueSchemaIndex.set(key, rebuilt);
      else this.#trueSchemaIndex.delete(key);
    }
    return rv;
  }

  public override delete(key: string) {
    super.delete(key);
    this.#trueSchemaIndex.delete(key);
  }

  /**
   * A structural copy: per-key container copies of the base map and the
   * permissive index. Cloning through `add()` would re-hash every selector
   * and re-derive the index. Independent evaluation-cache states use these
   * copies; temporary additive evaluation uses `stage()`.
   */
  clone(): MapSetStringToPathSelectors {
    const cloned = new MapSetStringToPathSelectors(this.isHashing());
    cloned.copyStateFrom(this);
    for (const [key, values] of this.#trueSchemaIndex) {
      cloned.#trueSchemaIndex.set(key, new Set(values));
    }
    return cloned;
  }

  /**
   * Stages selector changes for synchronous evaluation under exclusive access
   * to this tracker. Discard on failure; commit only after all evaluation
   * succeeds. Neither the stage nor its mutable containers may escape.
   */
  stage(): {
    value: MapSetStringToPathSelectors;
    commit: () => void;
    changedKeys: () => Iterable<string>;
  } {
    const value = new MapSetStringToPathSelectors(this.isHashing());
    const entries = value.stageStateFrom(this);
    const index = new StagedMap(
      this.#trueSchemaIndex,
      (values) => new Set(values),
    );
    value.#trueSchemaIndex = index;
    return {
      value,
      commit: () => {
        entries.commit();
        index.commit();
      },
      changedKeys: entries.changedKeys,
    };
  }
}

/**
 * Convenience subclass of `MapSet` specialized for `string` keys and
 * `string` values. Uses reference equality (plain Set) for dedup.
 */
export class MapSetStringToStrings extends MapSet<string, string> {
  constructor() {
    super();
  }
}

const pathStartsWith = (
  path: readonly string[],
  prefix: readonly string[],
): boolean =>
  prefix.length <= path.length &&
  prefix.every((part, index) => path[index] === part);

/**
 * Determines whether `schemaTracker` already covers `selector` for the given
 * `key` — either by an exact (hash-equal) match, or by an existing permissive
 * (`true`-schema) selector whose path is a prefix of this selector's path.
 *
 * Most efficient when handed an already-interned selector: the
 * `internPathSelector()` call below is then a near-no-op that returns the same
 * reference. An un-interned selector is still handled correctly — it is simply
 * canonicalized (and deep-frozen) on the way in.
 *
 * A schema-less (`undefined`) selector is normalized to `false` ("reject") —
 * the opposite of the `undefined ≈ true` ("accept") convention used elsewhere
 * in this file.
 */
export const schemaTrackerCoversSelector = (
  schemaTracker: MapSet<string, SchemaPathSelector>,
  key: string,
  selector: SchemaPathSelector,
): boolean => coveringSelector(schemaTracker, key, selector) !== undefined;

/**
 * Like `schemaTrackerCoversSelector()`, except that it returns the tracked
 * selector that covers `selector` — the equal one, or a permissive one
 * whose path is a prefix — and `undefined` when none does.
 */
export const coveringSelector = (
  schemaTracker: MapSet<string, SchemaPathSelector>,
  key: string,
  selector: SchemaPathSelector,
): SchemaPathSelector | undefined => {
  const internedSelector = internPathSelector(
    selector.schema === undefined ? { ...selector, schema: false } : selector,
  );
  if (schemaTracker.hasValue(key, internedSelector)) {
    return internedSelector;
  }

  // Only true-schema selectors can grant prefix coverage; scan just those
  // when the tracker indexes them.
  const candidates = schemaTracker instanceof MapSetStringToPathSelectors
    ? schemaTracker.trueSchemaSelectors(key)
    : schemaTracker.values(key);
  for (const existing of candidates) {
    if (
      existing.schema !== undefined &&
      ContextualFlowControl.isTrueSchema(existing.schema) &&
      pathStartsWith(internedSelector.path, existing.path)
    ) {
      return existing;
    }
  }
  return undefined;
};

/**
 * A span of a traversal (`CompoundCycleTracker.openSpan()`): how many pairs
 * the tracker had admitted when it began, and the lowest cut of the span
 * enclosing it.
 */
export type CutSpan = { readonly admitted: number; readonly enclosing: number };

/**
 * Cycle tracker for more complex objects with multiple parts.
 *
 * Identity check on `partialKey`, structural check on `extraKey` via
 * the interned hash string of `extraKey`: the inner per-partialKey map
 * is keyed on `internSchemaAsTaggedHashString(extraKey ?? true)`, so repeat
 * calls with a structurally-equal schema re-lookup the same entry in
 * O(1) without re-hashing — the intern cache's WeakMap returns the
 * canonical hash string without invoking `hashStringOf()` on
 * already-interned inputs.
 *
 * By contract, an `undefined` `extraKey` is equivalent to `true` (JSON
 * Schema's "accept everything"): both are normalized to `true`, so they share
 * one cache entry.
 *
 * This will not work correctly if the key is modified after being
 * added.
 */
export class CompoundCycleTracker<
  EqualKey,
  ExtraKey extends JSONSchema | undefined,
  Value = unknown,
> {
  /** `partialKey` (identity) → `Map<interned extraKey hashString, Value?>`. */
  readonly #partial = new Map<EqualKey, Map<string, Value | undefined>>();

  /**
   * For a tracker that numbers the pairs it admits, the number of each pair
   * included, in `#partial`'s shape; `#admitted` numbers the next.
   */
  readonly #numbers: Map<EqualKey, Map<string, number>> | undefined;
  #admitted = 0;

  /** The lowest number of a pair a failed `include()` found included since
   * the latest span began (`openSpan()`), or `Infinity`. */
  #lowestCut = Infinity;

  /**
   * A tracker that numbers the pairs it admits tells a span of a traversal
   * whether it was cut short at a traversal that began outside the span
   * (`openSpan()`).
   */
  constructor(options: { numbered?: boolean } = {}) {
    this.#numbers = options.numbered ? new Map() : undefined;
  }

  /**
   * The partial-key table, which a test drives directly to watch entries
   * come and go.
   */
  get accessForTestingOnly(): {
    readonly partial: Map<EqualKey, Map<string, Value | undefined>>;
  } {
    return { partial: this.#partial };
  }

  /**
   * Begins a span of the traversal, which `closeSpan()` ends; spans nest. A
   * span keeps the lowest number of a pair a cut found within it, which
   * `cutOutside()` compares with the pairs admitted before it began.
   */
  openSpan(): CutSpan {
    const span = { admitted: this.#admitted, enclosing: this.#lowestCut };
    this.#lowestCut = Infinity;
    return span;
  }

  /** The lowest number of a pair a cut found within the current span so
   * far, or `Infinity`; below the span's `admitted`, the pair began outside
   * the span. */
  get lowestCut(): number {
    return this.#lowestCut;
  }

  /** Counts a cut at the pair numbered `number` within the current span, as
   * one made within a span the traversal stands for. */
  noteCut(number: number): void {
    this.#lowestCut = Math.min(this.#lowestCut, number);
  }

  /** Ends `span`, so that the span enclosing it holds its cuts too. */
  closeSpan(span: CutSpan): void {
    this.#lowestCut = Math.min(span.enclosing, this.#lowestCut);
  }

  include(
    partialKey: EqualKey,
    extraKey: ExtraKey,
    value?: Value,
    _context?: unknown,
  ): Disposable | null {
    let existing = this.#partial.get(partialKey);
    if (existing === undefined) {
      existing = new Map();
      this.#partial.set(partialKey, existing);
    }
    const hash = internSchemaAsTaggedHashString(extraKey ?? true);
    if (existing.has(hash)) {
      const number = this.#numbers?.get(partialKey)?.get(hash);
      if (number !== undefined) this.noteCut(number);
      return null;
    }
    existing.set(hash, value);
    if (this.#numbers !== undefined) {
      let numbers = this.#numbers.get(partialKey);
      if (numbers === undefined) {
        numbers = new Map();
        this.#numbers.set(partialKey, numbers);
      }
      numbers.set(hash, this.#admitted++);
    }
    return {
      [Symbol.dispose]: () => {
        const entries = this.#partial.get(partialKey);
        if (entries) {
          entries.delete(hash);
          if (entries.size === 0) {
            this.#partial.delete(partialKey);
          }
        }
        const numbers = this.#numbers;
        const pairNumbers = numbers?.get(partialKey);
        if (numbers !== undefined && pairNumbers !== undefined) {
          pairNumbers.delete(hash);
          if (pairNumbers.size === 0) numbers.delete(partialKey);
        }
      },
    };
  }

  /**
   * Returns the registered value for the pair, for use after a failed
   * `include()` (one that returned `null`).
   */
  getExisting(partialKey: EqualKey, extraKey: ExtraKey): Value | undefined {
    const existing = this.#partial.get(partialKey);
    if (existing === undefined) {
      return undefined;
    }
    const hash = internSchemaAsTaggedHashString(extraKey ?? true);
    return existing.get(hash);
  }
}

export type PointerCycleTracker = CompoundCycleTracker<
  FabricValue,
  JSONSchema | undefined,
  any
>;

/**
 * The route a traversal takes from its root to the position it is at, as the
 * links it followed on the way. An object creator that derives what it mints
 * from that route implements this, and the traversal keeps it up to date: a
 * read carries the stored label of every link slot it passed through (CFC
 * §8.2.4), and those labels live in the documents holding the links rather
 * than in the one a position is in.
 *
 * A traversal that moves a value to another address without following a
 * link, as an inline array item moves to an immutable document of its own,
 * records that as a copy.
 */
export interface LinkCrossingRoute {
  /**
   * Records that the traversal followed a link out of the slot at `source`
   * to `target`.
   */
  cross(source: NormalizedFullLink, target: NormalizedFullLink): void;

  /**
   * Records that the traversal moved the value at `source` into a document
   * of its own at `target`.
   */
  copy(source: NormalizedFullLink, target: NormalizedFullLink): void;

  /** Where the route stands now, for `restore()`. */
  mark(): number;

  /** Removes the crossings recorded since `mark()` returned `mark`. */
  restore(mark: number): void;

  /**
   * The part of a memo key that the route contributes at the current
   * position. Two arrivals at one position with the same key, under one
   * schema and one link, traverse to the same result.
   */
  memoKey(): string;
}

/**
 * What a traversal shares with a walk that attributes what it reaches by
 * record (`TraversalContext.records`).
 */
export type RecordWalk = {
  /**
   * One token per position being traversed, outermost first: a traversal
   * pushes one as it begins a position and removes it as it finishes. A
   * record the walk enters while a position is being traversed is walked for
   * as long as that position's token stays in place, so a link is followed
   * inside a position that ends when the walk of its target does: a schema
   * position, a DAG position, or an array element.
   */
  readonly positions: object[];

  /**
   * What the walk keeps of a position of `source`'s document: the instance of
   * the document the record walking it walks, where a visit names one rather
   * than the acting identity resolving it, and what positions of the
   * document have attributed in this visit to that record, in order: each
   * attribution made, and each memoized position a memo hit stood for. The
   * list only grows during the visit, so what a position stands for is the
   * range the list gained while the position was traversed. The position's
   * memoized result keeps that range, so that a record of the document
   * meeting the position later is attributed the same reach without
   * traversing it again (`replay()`), unless it is not `replayable`: the
   * first position of a record whose entry made attributions before the
   * position began, which the range therefore lacks. A memo key names a
   * document by its scope, so a position of a named instance is memoized
   * under its instance as well.
   */
  positionOf(source: { id: string; scope?: CellScope }): {
    made: readonly AttributionEntry[];
    instance: string | undefined;
    replayable: boolean;
  };

  /**
   * Stands for the position `memoized` keeps in the record now traversing
   * `source`'s document: adds it to that record's `positionOf()` list, and,
   * unless that record made it or stood for it in this visit, makes again
   * every attribution the position stands for that the record does not hold.
   * Makes none and returns `false` when one of them names a record the
   * tracker no longer holds, whose own reach went with it, so that the
   * position is traversed again.
   */
  replay(
    memoized: MemoizedAttributions,
    source: { id: string; scope?: CellScope },
  ): boolean;
};

/**
 * One attribution a position made (`RecordWalk.positionOf()`): a record
 * it reached, as `TraversalContext.onTrackedDoc` reported it, or a link whose
 * target was absent, as `TraversalContext.onMissingLinkTarget` reported it.
 */
export type RecordAttribution = TrackedAttribution | MissingAttribution;

/** A record a position reached (`RecordAttribution`). */
export type TrackedAttribution = {
  readonly kind: "walked" | "covered";
  readonly key: string;
  readonly selector: SchemaPathSelector;
};

/**
 * What a memoized position stands for (`RecordWalk.positionOf()`): the
 * entries `made` held from `start` to `end`, the memoized positions among
 * them included.
 */
export type MemoizedAttributions = {
  readonly kind: "memoized";
  readonly made: readonly AttributionEntry[];
  readonly start: number;
  readonly end: number;

  /**
   * The lowest number of a pair the cycle tracker found in progress within
   * the position's traversal (`CompoundCycleTracker.lowestCut`), or
   * `-Infinity` for a position its record attributed to from outside it.
   */
  readonly cut: number;

  /** Whether the range holds all the position stands for, so another
   * record can replay it: nothing cut it short from outside. */
  readonly replayable: boolean;
};

/** One entry of `RecordWalk.positionOf()`. */
export type AttributionEntry = RecordAttribution | MemoizedAttributions;

/** A link whose target a position found absent (`RecordAttribution`). */
export type MissingAttribution = {
  readonly kind: "missing";
  readonly link: NormalizedFullLink;
  readonly sourceSpace: MemorySpace;
};

/**
 * What each memoized position attributed, by memo and memo key, for a walk
 * that attributes by record (`TraversalContext.records`). It is a side table
 * so that a memo stays a plain Map.
 */
const memoAttributionTables = new WeakMap<
  object,
  Map<string, MemoizedAttributions>
>();

/**
 * One memoizable position of `source`'s document, in a walk that attributes
 * by record: the walk, the attributions it has made to the record walking
 * the document, how many there were when the position began, and the table
 * of what the memo's positions attributed.
 */
type AttributingPosition = {
  records: RecordWalk;
  source: IMemorySpaceValueAddress;
  made: readonly AttributionEntry[];
  start: number;
  instance: string | undefined;
  replayable: boolean;
  table: Map<string, MemoizedAttributions>;

  /** The traversal's cycle tracker, and the span of it the position is. */
  tracker: PointerCycleTracker;
  span: CutSpan;
};

/**
 * Whether `context`'s traversal leaves a link of `scope` unfollowed: it
 * counts such links (`TraversalContext.onUnresolvedLinkScope`) and acts as a
 * principal with no session, which has no instance of a session-scoped
 * document. A memory server's walk of a root naming a `user` instance is
 * one. Every other traversal whose identity resolves no instance of a scope
 * fails where it builds the target's key.
 */
function leavesLinkUnfollowed(
  context: TraversalContext,
  scope: CellScope | undefined,
): boolean {
  const identity = context.scopeKeyIdentity;
  return context.onUnresolvedLinkScope !== undefined &&
    !!identity.principal && !canResolveScopeKey(scope, identity);
}

/**
 * Begins the position of `doc` memoized in `memo`, in a walk that attributes
 * by record; nothing otherwise.
 */
function attributingPosition(
  context: TraversalContext,
  memo: object,
  doc: IMemorySpaceValueAttestation,
): AttributingPosition | undefined {
  const records = context.records;
  if (records === undefined) return undefined;
  // A document the walk left its link unfollowed for is absent, belongs to
  // no record, and attributes nothing.
  if (leavesLinkUnfollowed(context, doc.address.scope)) return undefined;
  let table = memoAttributionTables.get(memo);
  if (table === undefined) {
    table = new Map();
    memoAttributionTables.set(memo, table);
  }
  const { made, instance, replayable } = records.positionOf(doc.address);
  const { tracker } = context;
  return {
    records,
    source: doc.address,
    made,
    start: made.length,
    instance,
    replayable,
    table,
    tracker,
    span: tracker.openSpan(),
  };
}

/** Ends `position`'s span of the traversal (`attributingPosition()`). */
function closePosition(position: AttributingPosition | undefined): void {
  position?.tracker.closeSpan(position.span);
}

/**
 * Whether the result memoized under `key` stands for traversing `position`:
 * always, in a walk that attributes nothing, and otherwise once the record
 * walking it stands for what the position attributed when it was memoized
 * (`RecordWalk.replay()`). The record that memoized it, in the same visit,
 * stands for it whatever cut it short, and the position's cuts count as
 * this one's; another record stands for it only where nothing did.
 */
function replayed(
  position: AttributingPosition | undefined,
  key: string,
): boolean {
  if (position === undefined) return true;
  const memoizedAttributions = position.table.get(key);
  if (memoizedAttributions === undefined) return false;
  if (memoizedAttributions.made === position.made) {
    position.tracker.noteCut(memoizedAttributions.cut);
  } else if (!memoizedAttributions.replayable) {
    return false;
  }
  return position.records.replay(memoizedAttributions, position.source);
}

/**
 * Keeps what `position` stands for with its result memoized under `key`.
 * Its range holds all of that, so another record can replay it, unless the
 * position is not `replayable` (`RecordWalk.positionOf()`) or the cycle
 * tracker cut its traversal short at a traversal that began outside it,
 * which another record's traversal of the position may not meet.
 */
function memoized(
  position: AttributingPosition | undefined,
  key: string,
): void {
  if (position === undefined) return;
  const { made, start, span, tracker } = position;
  const cut = position.replayable ? tracker.lowestCut : -Infinity;
  position.table.set(key, {
    kind: "memoized",
    made,
    start,
    end: made.length,
    cut,
    replayable: cut >= span.admitted,
  });
}

/**
 * The part of a memo key naming the scope instance `position` walks, where
 * a visit names one (`RecordWalk.positionOf()`); empty otherwise.
 */
function memoInstanceKey(position: AttributingPosition | undefined): string {
  return position?.instance === undefined ? "" : "|" + position.instance;
}

export type TraversalContext = {
  /** Probe terminal payload only while constructing a held cell reference. */
  referenceOnly?: boolean;
  tracker: PointerCycleTracker;
  schemaTracker: MapSet<string, SchemaPathSelector>;

  /**
   * The acting identity this traversal's schema-tracker keys resolve
   * scoped addresses against (key-vocabulary.md §1 sites 5–6): coverage
   * proven for one scope INSTANCE is not coverage of another, so tracker
   * keys carry the shared scope_key, built from this identity. The
   * identity arrives with the work — a client traversal supplies its
   * runtime's own session (`Runtime.scopeKeyIdentity`); the memory
   * server's query path supplies the one it walks a graph's roots under.
   */
  scopeKeyIdentity: ScopeKeyIdentity;

  /**
   * Set by a traversal that leaves a session-scoped link unfollowed where it
   * acts as a principal with no session (`leavesLinkUnfollowed()`), and
   * called for each link it leaves. A traversal that sets none fails at such
   * a link, where it builds the target's key.
   */
  onUnresolvedLinkScope?: () => void;

  /**
   * Whether this is a query-shaped traversal. Such a traversal walks
   * through `asCell` positions instead of stopping at them, skips a
   * document already covered by a selector it tracks, takes no lazy-proxy
   * or plain-schema fast path, and loads, beside every document it reaches
   * through a link, the schema document that document's `cfc` envelope
   * names (`loadLabelSchemaDoc`).
   */
  traverseCells: boolean;

  /**
   * Whether an inline object or array held in an array is traversed at its
   * address in the document that stores it. Otherwise the traversal gives
   * such an element a `snapshot:` address naming its frozen value, which
   * is what gives the object a read returns its value identity. A walk that
   * selects documents for a storage engine sets this: it returns no object,
   * so the snapshot buys it nothing, and its storage holds no document at a
   * snapshot address, so those reads cannot select stored documents.
   */
  inlineArrayItemsInPlace: boolean;

  /**
   * Reports a followed link whose target document is absent from the local
   * replica. Cross-space targets (target space !== `sourceSpace`) can never
   * be covered by the source doc's per-space subscription; same-space
   * targets can still be absent when no selector ever walked them (the
   * fresh-replica read asymmetry). The receiver decides whether to fetch —
   * see `Runtime.ensureLinkedDocLoaded`. Optional: server-side schema
   * traversals have no replica gap.
   */
  onMissingLinkTarget?: (
    link: NormalizedFullLink,
    sourceSpace: MemorySpace,
    /** The document whose link dead-ended (the miss's referrer), when
     * the call site knows it — lets a server-side graph walk attribute
     * the miss so a referrer that changes away retires it. */
    source?: { id: string; scope?: CellScope },
  ) => void;

  /**
   * Reports each selector the traversal records in the schema tracker, or
   * finds the tracker already covering, with the document whose walk
   * needed it: the document holding the link that was followed, the
   * document whose schema or `cfc` envelope named a schema document, or
   * the traversal's own root (`trackedReferrer`). `walked` means the
   * selector was recorded for the referrer's walk, or that the tracker
   * already holds a record under the very selector the referrer needs
   * (`coverageKind`); `covered` means the referrer's own selector was
   * skipped because the reported one, already in the tracker and wider,
   * covers it. Optional: a server-side graph walk attributes the tracker
   * with it so a referrer re-walked without the link, or a watch removed,
   * retires what nothing else reaches.
   */
  onTrackedDoc?: (
    key: string,
    selector: SchemaPathSelector,
    source: { id: string; scope?: CellScope } | undefined,
    kind: "walked" | "covered",
  ) => void;

  /**
   * The referrer a traverser's root record attributes to, set by the walk
   * that constructs the traverser; `onTrackedDoc` receives it as the
   * source. Unset, a root record is reported with no source.
   */
  trackedReferrer?: { id: string; scope?: CellScope };

  /**
   * Set by a walk that attributes what it reaches to the record — one
   * document under one selector — whose walk reached it (see
   * `GraphQueryWalk`). The traversal tells it which positions are being
   * traversed, and keeps with each memoized result what the position
   * attributed, which a memo hit makes again.
   */
  records?: RecordWalk;

  /**
   * How many missing link targets this traversal has reported. A site that
   * stands a substitute in for a rejected subtree compares it around the
   * rejection to learn whether the subtree crossed one. A memo hit reports
   * nothing, so a subtree counts on its first visit only.
   */
  missingLinkTargets: number;

  /**
   * The documents those reports named, keyed by `missingTargetKey`. A site
   * that fills an absent value with a default asks whether the value's
   * document is one of them.
   */
  missingLinkTargetDocs: Set<string>;

  /**
   * Set once a substitute — an array item's `null` or `undefined`, a default
   * — stood in for what a missing link target hides. Nothing about that value
   * is known, so a reader that may not publish a stand-in for the unknown
   * refuses the traversal on seeing this, however the traversal ended.
   */
  substituteCoveredMissingTarget: boolean;

  /**
   * Schema-document tracker keys this traversal has already attempted to
   * load, so one traversal reads each referenced document at most once. A
   * failed attempt is not retried within the traversal; the next traversal
   * (triggered by the arrival) retries.
   */
  schemaDocsLoaded: Set<string>;

  /**
   * `\${space}/\${taggedHash}` keys for the schema documents this traversal
   * loaded AND verified, qualified by the space each was collected from —
   * one traversal can cross spaces through links, and a document collected
   * in one space must not satisfy a reference encountered in another.
   * `loadExternalSchemaDocs` records successes here and derives its
   * closure-collection verdict from it, so a schema admitted at a traversal
   * entry point (the selector, a link) is one whose whole closure the
   * encountering space holds — the query can deliver every document its
   * selection depended on.
   */
  schemaDocsAvailable: Set<string>;

  /**
   * The route to the position being traversed, present only when the object
   * creator derives what it mints from it. Each combinator branch, fixed-point
   * round, and array item removes the crossings it recorded when it is done,
   * so the route names the way to the current position and no other.
   */
  linkCrossingRoute?: LinkCrossingRoute;

  /**
   * Set while a link is being resolved only to learn what value it leads to
   * (`SchemaObjectTraverser.#landingOf()`): each link followed adds to it,
   * and reports nothing of a target it does not find, which the traversals
   * that follow the link for a result report themselves.
   */
  linkProbe?: LinkProbe;
};

/**
 * What following a chain of links found out about the chain
 * (`TraversalContext.linkProbe`).
 */
type LinkProbe = {
  /**
   * The schema each link carried, where it carried one, in the order the
   * links were followed.
   */
  readonly linkSchemas: JSONSchema[];

  /**
   * Whether every link followed stays in its space and was reached with the
   * selector at the link's own address, so that the schema a selector lands
   * with is its own schema combined with `linkSchemas` in turn.
   */
  plain: boolean;

  /**
   * The record each document of the chain would take in the schema tracker,
   * held back for whoever resolved the link to make once it knows the record
   * stands for a walk.
   */
  readonly reached: {
    readonly key: string;
    readonly selector: SchemaPathSelector;
    readonly source: IMemorySpaceAddress | undefined;
  }[];
};

/**
 * Records on `context`'s route that the traversal followed a link out of
 * `source` to `target`, when the context keeps a route.
 */
function noteLinkCrossing(
  context: TraversalContext,
  source: IMemorySpaceValueAddress,
  target: NormalizedFullLink,
): void {
  context.linkCrossingRoute?.cross(getNormalizedLink(source), target);
}

/**
 * Like `noteLinkCrossing()`, except that the traversal moved to the document
 * address `target`.
 */
function noteAddressCrossing(
  context: TraversalContext,
  source: IMemorySpaceValueAddress,
  target: IMemorySpaceValueAddress,
): void {
  context.linkCrossingRoute?.cross(
    getNormalizedLink(source),
    getNormalizedLink(target),
  );
}

/**
 * Marks where `context`'s route stands on entry to a position, for
 * `restoreLinkCrossings()` to return it to when the position is done.
 */
function markLinkCrossings(context: TraversalContext): number | undefined {
  return context.linkCrossingRoute?.mark();
}

/**
 * Removes the link crossings recorded on `context`'s route since `mark`,
 * which `markLinkCrossings()` returned.
 */
function restoreLinkCrossings(
  context: TraversalContext,
  mark: number | undefined,
): void {
  if (mark !== undefined) context.linkCrossingRoute?.restore(mark);
}

/**
 * The part of a memo key that `context`'s route contributes at the current
 * position, empty when the context keeps no route.
 */
function linkCrossingsMemoKey(context: TraversalContext): string {
  return context.linkCrossingRoute?.memoKey() ?? "";
}

export function createTraversalContext(
  tracker: PointerCycleTracker,
  schemaTracker: MapSet<string, SchemaPathSelector>,
  scopeKeyIdentity: ScopeKeyIdentity,
  traverseCells: boolean = false,
  onMissingLinkTarget?: (
    link: NormalizedFullLink,
    sourceSpace: MemorySpace,
    source?: { id: string; scope?: CellScope },
  ) => void,
  schemaDocsLoaded: Set<string> = new Set<string>(),
  schemaDocsAvailable: Set<string> = new Set<string>(),
  onTrackedDoc?: TraversalContext["onTrackedDoc"],
): TraversalContext {
  return {
    tracker,
    schemaTracker,
    scopeKeyIdentity,
    traverseCells,
    inlineArrayItemsInPlace: false,
    onMissingLinkTarget,
    onTrackedDoc,
    missingLinkTargets: 0,
    missingLinkTargetDocs: new Set<string>(),
    substituteCoveredMissingTarget: false,
    schemaDocsLoaded,
    schemaDocsAvailable,
  };
}

export function createDefaultTraversalContext(
  scopeKeyIdentity: ScopeKeyIdentity,
  traverseCells: boolean = true,
  schemaTracker: MapSet<string, SchemaPathSelector> =
    new MapSetStringToPathSelectors(true),
  onMissingLinkTarget?: (
    link: NormalizedFullLink,
    sourceSpace: MemorySpace,
    source?: { id: string; scope?: CellScope },
  ) => void,
): TraversalContext {
  return createTraversalContext(
    new CompoundCycleTracker<
      FabricValue,
      JSONSchema | undefined
    >(),
    schemaTracker,
    scopeKeyIdentity,
    traverseCells,
    onMissingLinkTarget,
  );
}

class ManagedStorageJournal implements ITransactionJournal {
  activity(): Iterable<Activity> {
    return [];
  }
  novelty(_space: MemorySpace): Iterable<IAttestation> {
    return [];
  }
  history(_space: MemorySpace): Iterable<IAttestation> {
    return [];
  }
}

/**
 * Implementation of IStorageTransaction that is backed by an ObjectManager
 * This is a read-only transaction, and is only used by the query traversal.
 */
export class ManagedStorageTransaction implements IStorageTransaction {
  #readOnlySource?: string;

  #manager: ObjectStorageManager;

  constructor(
    manager: ObjectStorageManager,
    public journal = new ManagedStorageJournal(),
  ) {
    this.#manager = manager;
  }

  setReadOnly(reason = "runtime.readTx()"): void {
    this.#readOnlySource = reason;
  }

  clearReadOnly(): void {
    this.#readOnlySource = undefined;
  }

  isReadOnly(): boolean {
    return this.#readOnlySource !== undefined;
  }

  #assertWritable(method: string): void {
    if (this.#readOnlySource === undefined) {
      return;
    }
    throw createReadOnlyTransactionError(method, this.#readOnlySource);
  }

  status(): StorageTransactionStatus {
    return { status: "ready", journal: this.journal };
  }

  getReactivityLog(): TransactionReactivityLog {
    return reactivityLogFromActivities(this.journal.activity());
  }

  read(
    address: IMemorySpaceAddress,
    options?: IReadOptions,
  ): Result<IAttestation, ReadError> {
    if (options?.trackReadWithoutLoad === true) {
      return { ok: { address, value: undefined } };
    }
    const source = this.#manager.load(address) ??
      { address: { ...address, path: [] } };
    return resolve(source, address);
  }
  write(
    _address: IMemorySpaceAddress,
    _value?: FabricValue,
  ): Result<IAttestation, WriterError | WriteError> {
    this.#assertWritable("write()");
    throw new Error("Method not implemented.");
  }
  abort(_reason?: unknown): Result<Unit, InactiveTransactionError> {
    this.#assertWritable("abort()");
    throw new Error("Method not implemented.");
  }
  commit(): TransactionCommitReceipt {
    this.#assertWritable("commit()");
    throw new Error("Method not implemented.");
  }
}

export type BaseMemoryAddress = Omit<IMemoryAddress, "path">;

// I've really got two different concepts here.
// A. How we traverse the object
//  1. For a schema query, we traverse the object, but avoid visiting branches that don't match our schema
//  2. For a normal traversal, we traverse the object, visiting all child nodes.
// B. How we interact with the objects
//  1. Loading objects from the DB (on the server)
//  2. Loading objects from our memory interface (on the client)

export interface ObjectStorageManager {
  // load the object for the specified key
  load(address: BaseMemoryAddress): IAttestation | null;
}

// Create objects based on the data and schema (in the link)
// I think this callback system is a bit of a kludge, but it lets me
// use the core traversal together with different object types for the runner.
export interface IObjectCreator<T> {
  // When we have multiple matches, we may need to do something special to
  // combine them (for example, merging properties)
  mergeMatches(
    matches: T[],
    schema: JSONSchemaObj,
  ): T | undefined;
  // In the SchemaObjectTraverser system, we'll copy the object's value into
  // the new version
  // In the validateAndTransform system, we'll skip these properties
  addOptionalProperty(
    obj: Record<string, unknown>,
    key: string,
    value: T,
  ): void;

  // In the SchemaObjectTraverser system, we don't need to apply defaults
  // In the validateAndTransform system, we apply defaults from the schema
  // This should also handle annotation of the default value if needed.
  applyDefault(
    link: NormalizedFullLink,
    defaultValue: T | undefined,
  ): T | undefined;

  // In the SchemaObjectTraverser system, we don't need to annotate the object
  // or even create a returned value.
  // In the validateAndTransform system, we may add the toCell and toReactive
  // functions or actualy create the cell.
  createObject(
    link: NormalizedFullLink,
    value: (T | undefined)[] | Record<string, (T | undefined)> | T | undefined,
  ): T;

  /**
   * The value an opaque (`type: "unknown"`) position projects to when the
   * traversal found something there. The traverser is the only place that
   * knows presence, since it deliberately does not descend. Query traversal
   * leaves this unimplemented and keeps projecting `undefined`.
   */
  createOpaquePresence?(link: NormalizedFullLink): T;

  /**
   * Whether the property at `slot`, which the traversal read as `value`, is a
   * verb its producer no longer publishes. An object leaves such a property
   * out where the schema does not require it, as it leaves out an optional
   * field the producer stopped publishing. Query traversal leaves this
   * unimplemented and keeps every handle.
   */
  isWithdrawnVerb?(slot: NormalizedFullLink, value: T): boolean;

  /**
   * Creates a value whose schema has already been proven to contain only exact
   * `type`, `properties`, and `items` keywords. Implementations may skip the
   * generic asCell/default/schema-shape checks; the result must otherwise have
   * the same observable wrapping and annotation as `createObject()`.
   */
  createPlainSchemaObject?(
    link: NormalizedFullLink,
    value: (T | undefined)[] | Record<string, (T | undefined)> | T | undefined,
  ): T;
}

/**
 * This is the ObjectCreator used by the SchemaObjectTraverser for processing
 * queries. We don't need to do anything special here.
 */
class StandardObjectCreator implements IObjectCreator<FabricValue> {
  mergeMatches(
    matches: FabricValue[],
    _schema: JSONSchemaObj,
  ): FabricValue {
    // These value objects should be merged. While this isn't JSONSchema
    // spec, when we have an anyOf with branches where name is set in one
    // schema, but the address is ignored, and a second option where
    // address is set, and name is ignored, we want to include both.
    return mergeAnyOfMatches(matches);
  }

  addOptionalProperty(
    obj: Record<string, unknown>,
    key: string,
    value: FabricValue,
  ) {
    // It's fine to include this non-matching data, since we're not returning
    // the final object to a user. This lets us see the contents better if we
    // need to debug things.
    obj[key] = value;
  }
  applyDefault(
    _link: NormalizedFullLink,
    defaultValue: FabricValue,
  ): FabricValue {
    return defaultValue;
  }

  /**
   * When processing queries, we want JSON, so we replace undefined with null.
   *
   * @param _link
   * @param value
   * @returns
   */
  createObject(
    _link: NormalizedFullLink,
    value: FabricValue,
  ): FabricValue {
    return value;
  }
}

/**
 * When we match on multiple clauses of an anyOf, we want to merge the results
 * If they aren't objects, we can't really do this, but if they are, we can
 * combine the properties from the various matches.
 *
 * This isn't perfectly aligned with JSONSchema spec, but it's generally useful.
 *
 * @param matches the list of matched values
 * @returns an object created by combining properties from the matches, or the first
 *  match if they aren't all objects, or undefined if there are no matches.
 */
export function mergeAnyOfMatches<T>(
  matches: T[],
): T | Record<string, T> | undefined {
  // These value objects should be merged. While this isn't JSONSchema
  // spec, when we have an anyOf with branches where name is set in one
  // schema, but the address is ignored, and a second option where
  // address is set, and name is ignored, we want to include both.
  if (matches.length > 1) {
    // If all our matches are non-array objects, merge the properties. A
    // special object among them sends the whole set to the first-match return
    // below: it has no properties for `Object.assign` to copy, so merging one
    // yields `{}` and the value is lost.
    if (matches.every((v) => isWalkableObjectNotArray(v))) {
      const unified: Record<string, T> = {};
      for (const match of matches) {
        for (const [key, value] of Object.entries(match as object)) {
          // A branch that declined to look never overrides one that looked.
          // An opaque position projects to a reference carrying nothing of
          // what it names, so letting it land on a key another branch
          // materialized would replace that branch's answer with silence —
          // which is what an `additionalProperties: {type: "unknown"}` branch
          // beside a branch declaring the same property used to do.
          if (
            isOpaqueReference(value) && Object.hasOwn(unified, key) &&
            !isOpaqueReference(unified[key])
          ) {
            continue;
          }
          unified[key] = value as T;
        }
      }
      // `Object.assign` copies enumerable string keys, so it leaves behind the
      // back-to-cell annotation each match carries — a non-enumerable symbol —
      // and the merged value stops naming the position it was read from:
      // `equals()` refuses it, and writing it back stores an inline copy where
      // a link belongs. Every match describes the same position, so the first
      // annotation is the one to carry, and the descriptor travels with it to
      // keep the symbol off `Object.keys` and out of a spread.
      for (const match of matches) {
        for (const key of Object.getOwnPropertySymbols(match as object)) {
          // Not the opaque brand: it describes the match it came from, not the
          // merge. Carrying it would mark a merged value that holds another
          // branch's properties as one that holds nothing, and the rule below
          // would then let a later opaque branch overwrite it.
          if (key === opaqueReference) continue;
          if (Object.hasOwn(unified, key)) continue;
          const descriptor = Object.getOwnPropertyDescriptor(
            match as object,
            key,
          );
          if (descriptor !== undefined) {
            Object.defineProperty(unified, key, descriptor);
          }
        }
      }
      return unified;
    }
  }
  // If we have any match, return that.
  if (matches.length > 0) {
    return matches[0];
  }
}

/**
 * Convert an IMemoryAddress to a NormalizedFullLink. The address's path
 * starts with "value" (`StoredValuePath`), which the link's path leaves off.
 */
function getNormalizedLink(
  address: IMemorySpaceValueAddress,
  schema?: JSONSchema,
): NormalizedFullLink {
  const { space, id } = address;
  const scope = address.scope ?? "space";
  const path = address.path.slice(1);
  // Every link crossing builds two of these links, so each arm is a whole
  // literal: a spread in an object literal copies its source member by member.
  return pinImmutableCell(
    schema === undefined
      ? { space, id, scope, path }
      : { space, id, scope, path, schema },
    id,
  );
}

// Value traversed must be a DAG, though it may have aliases or cell links
// that make it seem like it has cycles
export abstract class BaseObjectTraverser {
  /**
   * Constructs an instance. `context` is required: it carries the traversal's
   * acting identity (`scopeKeyIdentity`), which no default could supply —
   * identity arrives with the work, never from ambient state
   * (`key-vocabulary.md` §3).
   */
  constructor(
    protected tx: IExtendedStorageTransaction,
    protected selector: SchemaPathSelector = DEFAULT_SELECTOR,
    protected context: TraversalContext,
    public objectCreator: IObjectCreator<FabricValue> =
      new StandardObjectCreator(),
  ) {
    // Identity passthrough unless CF_TRAVERSE_CAPTURE is recording a fixture.
    this.tx = wrapTxForTraverseCapture(tx);
  }

  protected dagMemo = new Map<string, FabricValue>();

  /** How many `traverseDAG()` positions are being traversed. */
  #dagDepth = 0;
  traverseDAGCalls = 0;
  getDocAtPathCalls = 0;
  abstract traverse(
    doc: IMemorySpaceValueAttestation,
  ): TraverseResult<FabricValue>;

  protected get tracker(): PointerCycleTracker {
    return this.context.tracker;
  }

  protected get schemaTracker(): MapSet<string, SchemaPathSelector> {
    return this.context.schemaTracker;
  }

  protected get traverseCells(): boolean {
    return this.context.traverseCells;
  }

  /**
   * Attempt to traverse the document as a directed acyclic graph.
   * This is the simplest form of traversal, where we include everything.
   * If the doc's value is undefined, this will return undefined (or
   * defaultValue if provided).
   * Otherwise, it will return the fully traversed object, or, where something
   * below it takes a traversal of its own, `steps`: the rest of the
   * traversal, which returns that object.
   * If a cycle is detected, it will not traverse the cyclic element
   *
   * Our reactivity mark strategy is to mark the doc read before calling this,
   * and any time we follow a link, also mark that returned doc read.
   *
   * @param doc a doc whose value has been read recursively
   * @param defaultValue optional default value
   * @param itemLink optinal item link to use when creating links
   */
  protected traverseDAG(
    doc: IMemorySpaceValueAttestation,
    defaultValue?: FabricValue,
    itemLink?: NormalizedFullLink,
  ): TraverseResult<FabricValue> | { readonly steps: Traversal } {
    if (isPrimitive(doc.value)) {
      return { ok: this.#traverseDAGLeaf(doc, defaultValue, itemLink) };
    }
    const position = this.#enterDAGPosition(doc);
    let handedOver = false;
    try {
      const key = this.#dagMemoKey(doc, itemLink, position);
      const cached = this.#dagMemoized(key, position, defaultValue);
      if (cached !== undefined) return { ok: cached };
      if (Array.isArray(doc.value)) {
        const newValue = new Array<FabricValue>(doc.value.length);
        const inclusion = this.tracker.include(doc.value, true, newValue, doc);
        if (inclusion === null) {
          return { ok: this.tracker.getExisting(doc.value, true) };
        }
        handedOver = true;
        return this.#walkDAGContents({
          kind: "array",
          doc,
          defaultValue,
          itemLink,
          position,
          key,
          inclusion,
          index: 0,
          pausedAt: 0,
          values: doc.value,
          newValue,
        });
      } else if (doc.value instanceof FabricPrimitive) {
        // An opaque leaf: return it intact ahead of the record branch below.
        // Placed after the array arm so array reads skip the `instanceof`.
        return { ok: doc.value };
      } else if (
        doc.value instanceof FabricInstance && !isSigilLink(doc.value)
      ) {
        // TODO(danfuzz): a `FabricInstance` should be descended by its codec
        // contents, which does not exist yet. This path carries live instance
        // traffic today (the fetch builtins store a `FabricError` result value
        // that is read back through here), so unlike the schema-`default`
        // paths it cannot fail loudly yet: the instance leafs through whole.
        return { ok: doc.value };
      } else if (isSigilLink(doc.value)) {
        // Check coverage before getAtPath/followPointer adds this link target
        // to schemaTracker.
        const link = parseLink(doc.value, doc.address);
        const alreadyTracked = this.traverseCells &&
          this.isLinkedDocumentCovered(doc.address, link, DEFAULT_SELECTOR);
        const [redirDoc, _redirSelector] = this.getDocAtPath(
          doc,
          [],
          DEFAULT_SELECTOR,
          "writeRedirect",
        );
        this.tx.read(redirDoc.address, READ_FOR_SCHEDULING);
        if (redirDoc.value === undefined) {
          logger.debug(
            "traverse",
            () => [
              "getAtPath returned undefined value for",
              doc,
            ],
          );
          return { ok: null };
        }
        // If the target doc was already tracked before this traversal,
        // skip re-traversing it (followPointer already loaded and tracked it)
        // We can only do this in the querySchema version.
        // For validateAndTransform, we need the returned value, so we can't
        // optmize this out. We can tell based on traverseCells.
        if (
          this.traverseCells && alreadyTracked &&
          doc.address.id !== redirDoc.address.id
        ) {
          return { ok: null };
        }
        // our item link should point to the target of the last redirect
        itemLink = getNormalizedLink(redirDoc.address, true);
        // We can follow all the links, since we don't need to track cells
        const [valueDoc, _] = this.getDocAtPath(redirDoc, [], DEFAULT_SELECTOR);
        this.tx.read(valueDoc.address, READ_FOR_SCHEDULING);
        // Same entry gate as followPointer: an unresolvable ref names a
        // corrupt or malformed declaration (the loader logs it), and such
        // a declaration selects nothing.
        const linkSchemaCollected = link?.schema === undefined ||
          loadExternalSchemaDocs(
            this.tx,
            doc.address,
            link.schema,
            this.context,
          );
        const linked = this.traverseLinkedDoc(
          valueDoc,
          linkSchemaCollected ? link?.schema : false,
          defaultValue,
          itemLink,
        );
        if (!("steps" in linked)) return linked;
        handedOver = true;
        return { steps: this.#leaveDAGPositionAfter(position, linked.steps) };
      } else {
        const newValue: Record<string, FabricValue> = {};
        const inclusion = this.tracker.include(doc.value, true, newValue, doc);
        if (inclusion === null) {
          return { ok: this.tracker.getExisting(doc.value, true) };
        }
        handedOver = true;
        return this.#walkDAGContents({
          kind: "record",
          doc,
          defaultValue,
          itemLink,
          position,
          key,
          inclusion,
          index: 0,
          pausedAt: 0,
          entries: Object.entries(doc.value as JSONObject),
          results: [],
          newValue,
        });
      }
    } finally {
      if (!handedOver) this.#leaveDAGPosition(position);
    }
  }

  /**
   * Walks the contents of `walk`'s array or record, and returns the result,
   * or, where an element's value takes a traversal of its own, `steps`: the
   * rest of the walk. Either way, it ends the walk's position.
   */
  #walkDAGContents(
    walk: DAGWalk,
  ): TraverseResult<FabricValue> | { readonly steps: Traversal } {
    let handedOver = false;
    try {
      // Contents walked in place are walked on the JavaScript stack, as are
      // those they walk in place in turn, so only shallow ones are.
      if (this.#dagDepth >= NATIVE_DEPTH) {
        handedOver = true;
        return { steps: this.#continueDAG(walk, undefined) };
      }
      const pending = this.#walkDAG(walk);
      if (pending === undefined) return { ok: this.#finishDAG(walk) };
      handedOver = true;
      return { steps: this.#continueDAG(walk, pending) };
    } finally {
      if (!handedOver) {
        walk.inclusion[Symbol.dispose]();
        this.#leaveDAGPosition(walk.position);
      }
    }
  }

  /** `#walkDAGContents()`'s walk from where `walk` paused, at `pending`. */
  *#continueDAG(
    walk: DAGWalk,
    pending: Traversal | undefined,
  ): Traversal {
    const positions = this.context.records?.positions;
    try {
      let next = pending ?? this.#walkDAG(walk);
      while (next !== undefined) {
        let result: TraverseResult<FabricValue>;
        try {
          result = this.#dagDepth < NATIVE_DEPTH ? yield* next : yield next;
        } finally {
          if (walk.kind === "array") positions?.pop();
        }
        this.#takeDAGElement(walk, walk.pausedAt, result.ok);
        next = this.#walkDAG(walk);
      }
      return { ok: this.#finishDAG(walk) };
    } finally {
      walk.inclusion[Symbol.dispose]();
      this.#leaveDAGPosition(walk.position);
    }
  }

  /**
   * Walks `walk`'s elements from where it paused, and returns the rest of the
   * traversal of the next element whose value takes a traversal of its own,
   * pausing the walk there, or `undefined` once every element is walked. An
   * array element is a position of a record walk's own
   * (`RecordWalk.positions`), as for a schema traversal's array, until the
   * walk has taken its value.
   */
  #walkDAG(walk: DAGWalk): Traversal | undefined {
    const { doc, defaultValue } = walk;
    if (walk.kind === "record") {
      while (walk.index < walk.entries.length) {
        const index = walk.index++;
        const [k, v] = walk.entries[index];
        const itemDoc = {
          address: {
            ...doc.address,
            path: appendToPath(doc.address.path, k),
          },
          value: v,
        };
        const itemDefault = isWalkableObjectNotArray(defaultValue)
          ? (defaultValue as JSONObject)[k]
          : undefined;
        const element = this.traverseDAG(itemDoc, itemDefault);
        if ("steps" in element) {
          walk.pausedAt = index;
          return element.steps;
        }
        this.#takeDAGElement(walk, index, element.ok);
      }
      return undefined;
    }
    const { itemLink } = walk;
    const positions = this.context.records?.positions;
    while (walk.index < walk.values.length) {
      const index = walk.index++;
      if (!(index in walk.values)) continue;
      const item = walk.values[index];
      positions?.push({});
      let element: TraverseResult<FabricValue> | { readonly steps: Traversal };
      let paused = false;
      try {
        const itemDefault =
          isObjectOrArray(defaultValue) && Array.isArray(defaultValue) &&
            index < defaultValue.length
            ? defaultValue[index]
            : undefined;
        let docItem: IMemorySpaceValueAttestation = {
          address: {
            ...doc.address,
            path: appendToPath(doc.address.path, index.toString()),
          },
          value: item,
        };
        // We follow the first link in array elements so we don't have
        // strangeness with setting item at 0 to item at 1
        let arrayElementLink = itemLink;
        if (isSigilLink(item)) {
          const [redirDoc, redirSelector] = this.getDocAtPath(
            docItem,
            [],
            DEFAULT_SELECTOR,
            "writeRedirect",
          );
          const [linkDoc, _selector] = this.nextLink(
            redirDoc,
            redirSelector,
          );
          // our item link should point one past the last redirect, but it may
          // be invalid (in which case, we should base the link on redirDoc).
          arrayElementLink = getNormalizedLink(
            linkDoc.value !== undefined ? linkDoc.address : redirDoc.address,
          );
          // We can follow all the links, since we don't need to track cells
          const [valueDoc, _] = this.getDocAtPath(
            linkDoc,
            [],
            DEFAULT_SELECTOR,
          );
          docItem = valueDoc;
          this.tx.read(docItem.address, READ_FOR_SCHEDULING);
          if (docItem.value === undefined) {
            logger.debug(
              "traverse",
              () => [
                "getAtPath returned undefined value for array entry",
                doc,
              ],
            );
          }
        }
        element = this.traverseDAG(docItem, itemDefault, arrayElementLink);
        if ("steps" in element) {
          walk.pausedAt = index;
          paused = true;
          return element.steps;
        }
      } finally {
        if (!paused) positions?.pop();
      }
      this.#takeDAGElement(walk, index, element.ok);
    }
    return undefined;
  }

  /** Takes `value` as what `walk` traversed its element `index` to. */
  #takeDAGElement(walk: DAGWalk, index: number, value: FabricValue): void {
    if (walk.kind === "record") {
      walk.results.push([walk.entries[index][0], value]);
    } else {
      // Use null for missing/undefined elements (consistent with other value
      // transforms in this system, e.g. toJSON and
      // shallowFabricFromConvertibleJsValue)
      walk.newValue[index] = value === undefined ? null : value;
    }
  }

  /** Ends `walk` once every element is walked, and returns the value. */
  #finishDAG(walk: DAGWalk): FabricValue {
    const { doc, defaultValue, position, key } = walk;
    let result: FabricValue;
    if (walk.kind === "record") {
      // We copy the contents of our result into newValue so that if we have
      // a cycle, we can return newValue before we actually populate it.
      for (const [k, v] of walk.results) {
        walk.newValue[k] = v;
      }
      // Our link is based on the last link in the chain and not the first.
      const newLink = walk.itemLink ?? getNormalizedLink(doc.address, true);
      result = this.objectCreator.createObject(newLink, walk.newValue);
    } else {
      // Our link is based on the last link in the chain and not the first.
      const newLink = getNormalizedLink(doc.address, true);
      result = this.objectCreator.createObject(newLink, walk.newValue);
    }
    if (defaultValue === undefined) {
      this.dagMemo.set(key, result);
      memoized(position, key);
    }
    return result;
  }

  /** `steps`, ending the `traverseDAG()` position `position` after them. */
  *#leaveDAGPositionAfter(
    position: AttributingPosition | undefined,
    steps: Traversal,
  ): Traversal {
    try {
      return yield* steps;
    } finally {
      this.#leaveDAGPosition(position);
    }
  }

  /**
   * `traverseDAG()` for a primitive value, or an absent one, which has
   * nothing to descend into and so needs no traversal of its own.
   */
  #traverseDAGLeaf(
    doc: IMemorySpaceValueAttestation,
    defaultValue: FabricValue | undefined,
    itemLink: NormalizedFullLink | undefined,
  ): FabricValue {
    const position = this.#enterDAGPosition(doc);
    try {
      const key = this.#dagMemoKey(doc, itemLink, position);
      const cached = this.#dagMemoized(key, position, defaultValue);
      // If we have a default, annotate it and return it
      // Otherwise, return undefined
      // doc.path can be [] here, so we can't just normalize the link, which
      // would trim "value". This does impact the back to cell symbols.
      return cached !== undefined
        ? cached
        : doc.value !== undefined
        ? doc.value
        : this.objectCreator.applyDefault(
          { ...doc.address, scope: doc.address.scope ?? "space" },
          defaultValue,
        );
    } finally {
      this.#leaveDAGPosition(position);
    }
  }

  /**
   * Begins a position of `traverseDAG()` at `doc`: one of the record walk's
   * own (`RecordWalk.positions`), so that a record a link followed within it
   * enters is walked until `#leaveDAGPosition()` ends it, and one that
   * attributes what it reaches.
   */
  #enterDAGPosition(
    doc: IMemorySpaceValueAttestation,
  ): AttributingPosition | undefined {
    this.traverseDAGCalls++;
    this.#dagDepth++;
    this.context.records?.positions.push({});
    return attributingPosition(this.context, this.dagMemo, doc);
  }

  /** Ends the position `#enterDAGPosition()` began. */
  #leaveDAGPosition(position: AttributingPosition | undefined): void {
    closePosition(position);
    this.context.records?.positions.pop();
    this.#dagDepth--;
  }

  /**
   * Has every `traverseDAG()` position that takes a traversal of its own
   * hand it over rather than run it in place, as one `NATIVE_DEPTH` positions
   * deep does, until `endHandingOverDAG()`.
   */
  protected beginHandingOverDAG(): void {
    this.#dagDepth += NATIVE_DEPTH;
  }

  /** Ends what `beginHandingOverDAG()` began. */
  protected endHandingOverDAG(): void {
    this.#dagDepth -= NATIVE_DEPTH;
  }

  /**
   * The value memoized under `key` that stands for traversing `position`, if
   * any. Memoize by cell address + itemLink to avoid exponential path
   * explosion in DAGs. When multiple parents share children, every unique
   * path triggers a full re-traversal. Caching collapses this to one visit
   * per cell. itemLink must be part of the key because the same data reached
   * through different links produces different query result proxies / cell
   * identities. Skip when defaultValue is provided since it can alter the
   * result.
   */
  #dagMemoized(
    key: string,
    position: AttributingPosition | undefined,
    defaultValue: FabricValue | undefined,
  ): FabricValue | undefined {
    if (defaultValue !== undefined) return undefined;
    const cached = this.dagMemo.get(key);
    return cached !== undefined && replayed(position, key) ? cached : undefined;
  }

  /** The DAG memo's key for `doc` reached through `itemLink`. */
  #dagMemoKey(
    doc: IMemorySpaceValueAttestation,
    itemLink: NormalizedFullLink | undefined,
    position: AttributingPosition | undefined,
  ): string {
    return (itemLink
      ? addressKey(scopedAddressForKey(doc.address)) + "|" +
        addressKey(itemLink)
      : addressKey(scopedAddressForKey(doc.address))) +
      memoInstanceKey(position);
  }

  /**
   * Helper for `getAtPath()`, which supplies the parameters that are class
   * fields.
   */
  protected getDocAtPath(
    doc: IMemorySpaceValueAttestation,
    path: readonly string[],
    selector?: SchemaPathSelector,
    lastNode: LastNode = "value",
  ) {
    this.getDocAtPathCalls++;
    return getAtPath(this.tx, doc, path, this.context, selector, lastNode);
  }

  /**
   * If the doc value has a link, we will follow that link one step and return
   * the result. Otherwise, we will just return the current doc.
   *
   * @param doc doc which has been read with nonRecursive
   * @param selector
   * @returns
   */
  protected nextLink(
    doc: IMemorySpaceValueAttestation,
    selector?: SchemaPathSelector,
  ): [IMemorySpaceValueAttestation, SchemaPathSelector | undefined] {
    if (isSigilLink(doc.value)) {
      this.tx.read(doc.address, READ_FOR_SCHEDULING);
      return followPointer(this.tx, doc, [], this.context, selector, "top");
    } else {
      return [doc, selector];
    }
  }

  /**
   * Whether the schema tracker already covers what `selector`, met at
   * `address`, reaches through `link`, the link stored there.
   */
  protected isLinkedDocumentCovered(
    address: IMemorySpaceValueAddress,
    link: NormalizedFullLink,
    selector: SchemaPathSelector,
  ): boolean {
    // OFF-ARM NEUTRALITY (stage E, deliberate): coverage is only ever
    // consulted for links that DECLARE a scope. The pre-stage-E key here
    // interpolated `link.scope` raw, so an unscoped link produced an
    // "undefined" scope segment that never matched the tracker's
    // normalized entries — the covered-skip paths (which replace a
    // repeat link's value with `null` in traverseCells mode) never fired
    // for unscoped links, and consumers of traversed values (the html
    // reconciler's cell reads) rely on that. Re-keying must not widen
    // when the skip fires (testing.md §2: the OFF arm stays
    // byte-identical), so the old never-matches outcome is kept
    // explicitly. Enabling the coverage memo for unscoped links is a
    // separate, deliberate change — gated on first resolving the html
    // reconciler's `get({ traverseCells: true })` value consumption —
    // never a side effect of re-keying.
    if (link.scope === undefined) {
      return false;
    }
    // A walk that leaves this link unfollowed has walked no instance of its
    // target, and `followPointer()` does not follow the link for it.
    if (leavesLinkUnfollowed(this.context, link.scope)) return false;

    const targetSelector = narrowAndCombineSelectorForLink(
      address.path,
      selector,
      ["value", ...(link.path as readonly string[])],
      link.schema,
    );

    // Same key construction as getTrackerKey (key-vocabulary.md §1 site
    // 5): coverage proven for one scope instance is not coverage of
    // another.
    const key = getTrackerKey(link, this.context.scopeKeyIdentity);
    const internedTarget = this.#internCoverageSelector(targetSelector);
    const covering = coveringSelector(this.schemaTracker, key, internedTarget);
    if (covering === undefined) return false;
    this.context.onTrackedDoc?.(
      key,
      covering,
      address,
      coverageKind(covering, internedTarget),
    );
    return true;
  }

  /**
   * Returns the interned form of a coverage `selector`, memoized so repeated
   * structurally-equal checks reuse one frozen instance.
   *
   * Safe to call on a frozen or mutable `selector` — it never requires a
   * mutable one. Interning may deep-freeze the selector and its `path` in place
   * (a mutable selector's `schema` may also be canonicalized); a frozen input is
   * left untouched, with a fresh interned selector returned when needed. See
   * `internPathSelector()`. A schema-less (`undefined`) selector is treated as
   * `false` ("reject").
   *
   * The memo matters: `narrowAndCombineSelectorForLink()` mints a fresh
   * selector per call, so without it each repeated coverage check would
   * re-deep-freeze, re-clone, and re-hash its schema — measurably (~2x) slower
   * on link-heavy refreshes. The cache key joins the path with a single schema
   * hash rather than hashing the whole selector: hashing the path array (vs a
   * string join) is pure added cost on the hot cache-hit path.
   *
   * Module-level (capped, see `_coverageSelectorCache`) rather than
   * per-instance: short-lived traversers are created per query, and a
   * per-instance memo would re-mint (and re-full-hash) the same coverage
   * selectors for every one of them. Validity is global — the key is pure
   * content, and interning is process-wide.
   */
  #internCoverageSelector(
    selector: SchemaPathSelector,
  ): SchemaPathSelector {
    const schema = selector.schema ?? false;
    const schemaKey = hashSchema(schema);
    const cacheKey = `${selector.path.join("\0")}\0${schemaKey}`;
    const cached = _coverageSelectorCache.get(cacheKey);
    if (cached !== undefined) {
      return cached;
    }
    // Copy only to substitute the `false` schema for a missing one; otherwise
    // pass the selector through (`internPathSelector()` handles frozen input).
    const interned = internPathSelector(
      selector.schema === undefined ? { ...selector, schema } : selector,
    );
    _coverageSelectorCache.set(cacheKey, interned);
    return interned;
  }

  /**
   * Traverse a document reached by following a link, under the schema the
   * link carries, if any.
   */
  protected abstract traverseLinkedDoc(
    doc: IMemorySpaceValueAttestation,
    linkSchema: JSONSchema | undefined,
    defaultValue: FabricValue,
    itemLink: NormalizedFullLink | undefined,
  ): TraverseResult<FabricValue> | { readonly steps: Traversal };
}

/**
 * Traverses a data structure following a path and resolves any pointers.
 * If we load any additional documents, we will also let the helper know.
 *
 * We are passed a doc with a value, but this read has only been read in
 * nonRecursive mode. While we have the data, if we use these deeper portions,
 * we need to call tx.read to flag our usage.
 *
 * Our caller is responsible for registering further reads on the returned
 * attestation, though we will have flagged a nonRecursive read on any linked
 * docs, as well as deeper paths within a doc, and if we return the initial
 * doc untouched, it should have been flagged before we were called.
 *
 * @param manager - Storage manager for document access.
 * @param doc - IAttestation for the current document
 * @param path - Property/index path to follow beyond doc.address.path
 * @param context - Shared traversal state, including pointer cycles, schema
 *   tracking, metadata traversal, and metadata cycle checks.
 * @param selector: The selector being used (its path is relative to doc's root)
 * @param lastNode: defaults to "value", but if provided "writeRedirect", the
 *   return value will be the target of the last redirect pointer instead.
 *
 * @returns a tuple containing the following:
 *  - IAttestation object with the target doc, docRoot, path, and value.
 *  - Updated SchemaPathSelector that applies to the target doc.
 */
export function getAtPath(
  tx: IExtendedStorageTransaction,
  doc: IMemorySpaceValueAttestation,
  path: readonly string[],
  context: TraversalContext,
  selector?: SchemaPathSelector,
  lastNode: LastNode = "value",
): [
  IMemorySpaceValueAttestation,
  SchemaPathSelector | undefined,
] {
  return resolvePath(tx, doc, path, context, selector, lastNode, false);
}

/**
 * `getAtPath()`'s work, which begins by following the link `doc` holds when
 * `followFirst` is set, whatever `lastNode` says.
 *
 * Each link followed stays included in the cycle tracker until the whole
 * path is resolved, so a chain of links that comes back to one already
 * followed resolves to nothing, however long the chain is.
 */
function resolvePath(
  tx: IExtendedStorageTransaction,
  doc: IMemorySpaceValueAttestation,
  path: readonly string[],
  context: TraversalContext,
  selector: SchemaPathSelector | undefined,
  lastNode: LastNode,
  followFirst: boolean,
): [
  IMemorySpaceValueAttestation,
  SchemaPathSelector | undefined,
] {
  let curDoc = doc;
  let remaining = [...path];
  let followLink = followFirst;
  const followed: Disposable[] = [];

  try {
    while (true) {
      if (!followLink && isSigilLink(curDoc.value)) {
        // We've only done a nonRecursive read on curDoc, so promote that
        tx.read(curDoc.address, READ_FOR_SCHEDULING);
        // we follow links when we point to a child of the link, since we need
        // them to resolve the link.
        // we follow all links when the lastNode is value
        // we follow write redirect links when lastNode is writeRedirect
        followLink = remaining.length !== 0 || lastNode === "value" ||
          lastNode === "writeRedirect" && isWriteRedirectLink(curDoc.value);
        if (!followLink) {
          return [curDoc, selector];
        }
      }
      if (followLink) {
        followLink = false;
        [curDoc, selector, remaining] = followPointerOnce(
          tx,
          curDoc,
          remaining,
          context,
          selector,
          followed,
        );
        continue;
      }
      // Our return should never be a link
      //assert(!isSigilLink(curDoc.value));
      const part = remaining.shift();
      if (part === undefined) {
        return [curDoc, selector];
      }
      // curDoc.value is not a pointer, since we either resolved those above
      // or will at the end of this loop.
      if (Array.isArray(curDoc.value)) {
        if (part === "length") {
          curDoc = {
            ...curDoc,
            address: {
              ...curDoc.address,
              path: appendToPath(curDoc.address.path, part),
            },
            value: curDoc.value.length,
          };
        } else {
          curDoc = {
            ...curDoc,
            address: {
              ...curDoc.address,
              path: appendToPath(curDoc.address.path, part),
            },
            value: elementAt(curDoc.value, part),
          };
        }
        tx.read(curDoc.address, READ_NON_RECURSIVE_FOR_SCHEDULING);
      } else if (isString(curDoc.value) && part === "length") {
        // Handle native property access on string primitives (e.g., .length).
        // Intentionally do not call tx.read here: string length changes only when
        // the string value itself is replaced, and the parent string read already
        // captures that invalidation.
        curDoc = {
          ...curDoc,
          address: {
            ...curDoc.address,
            path: appendToPath(curDoc.address.path, part),
          },
          value: curDoc.value.length,
        };
      } else if (
        isKeyableObjectOrArray(curDoc.value) && part in curDoc.value
      ) {
        // A `FabricSpecialObject` is not descended: `in` consults the prototype
        // chain, which for one of these resolves the class surface rather than
        // the value -- `"slice"` on a `FabricBytes` would name a function as the
        // next doc value. Such a path falls to the arm below and reads as
        // absent, which is what a path into a leaf is.
        //
        // TODO(danfuzz): an instance reads as absent here too, and for it that
        // is an under-report rather than the whole story: its codec contents
        // are real, so a path addressing one resolves to nothing and the caller
        // reads the slot as missing. `traverseDAG` above takes the same
        // position for the same reason.
        const cursorObj = curDoc.value as Immutable<JSONObject>;
        curDoc = {
          ...curDoc,
          address: {
            ...curDoc.address,
            path: appendToPath(curDoc.address.path, part),
          },
          value: cursorObj[part],
        };
        tx.read(curDoc.address, READ_NON_RECURSIVE_FOR_SCHEDULING);
      } else {
        // we can only descend into pointers, objects, and arrays
        // this can happen when things aren't set up yet, so it's just debug.
        const missing = [part, ...remaining];
        logger.debug("traverse", () => [
          "Attempted to traverse into non-object/non-array value",
          curDoc,
          missing,
        ]);
        curDoc = {
          ...curDoc,
          address: {
            ...curDoc.address,
            path: appendPartsToPath(curDoc.address.path, missing),
          },
          value: undefined,
        };
        // go ahead and register this read -- a subsequent write
        // at this location should re-trigger us
        tx.read(curDoc.address, READ_NON_RECURSIVE_FOR_SCHEDULING);
        return [curDoc, selector];
      }
    }
  } finally {
    for (let i = followed.length - 1; i >= 0; i--) {
      followed[i][Symbol.dispose]();
    }
  }
}

function notFound(
  address: IMemorySpaceValueAddress,
): IMemorySpaceValueAttestation {
  return {
    address,
    value: undefined,
  };
}

const schemaScopeForSelector = (selector?: SchemaPathSelector) =>
  schemaFollowScopeCap(selector?.schema);

/**
 * The scope cap a schema imposes on the link it permits a read to follow (see
 * ContextualFlowControl.getSchemaScopeCap for the precedence, e.g.
 * `asCell: [{ kind: "cell", scope: "session" }]` caps at session). This caps
 * *which* link scopes may be followed; it must never be copied onto the
 * followed link itself.
 */
const schemaFollowScopeCap = (schema: unknown): SchemaScope | undefined =>
  ContextualFlowControl.getSchemaScopeCap(schema as JSONSchema | undefined);

const _schemaScopeCapCache = new WeakMap<object, SchemaScope | undefined>();

/**
 * {@link schemaFollowScopeCap}, memoized by schema identity. Handle
 * construction asks it of every element read as a handle, and the elements
 * of one array share one declaration, so the reference resolution behind the
 * answer runs once per declaration rather than once per element. A schema
 * whose root is a content-addressed reference is answered from the closure
 * the registry holds at the time, which may not hold it yet, so that answer
 * is never kept.
 */
function schemaFollowScopeCapMemoized(
  schema: JSONSchema | undefined,
): SchemaScope | undefined {
  if (!isObjectOrArray(schema)) return undefined;
  if (_schemaScopeCapCache.has(schema)) {
    return _schemaScopeCapCache.get(schema);
  }
  const cap = schemaFollowScopeCap(schema);
  const ref = (schema as { $ref?: unknown }).$ref;
  if (!(typeof ref === "string" && isExternalSchemaRef(ref))) {
    _schemaScopeCapCache.set(schema, cap);
  }
  return cap;
}

/**
 * The key `TraversalContext.missingLinkTargetDocs` holds a document under: its
 * space, its scope and its id, since one id names a different document in
 * each scope.
 */
function missingTargetKey(
  doc: { space: MemorySpace; id: string; scope?: CellScope },
): string {
  return `${doc.space}/${doc.scope ?? "space"}/${doc.id}`;
}

/** Records a missing link target on the context ahead of reporting it. */
function noteMissingLinkTarget(
  context: TraversalContext,
  doc: { space: MemorySpace; id: string; scope?: CellScope },
): void {
  context.missingLinkTargets++;
  context.missingLinkTargetDocs.add(missingTargetKey(doc));
}

/**
 * Report a linked document that is absent from the local replica so the
 * runtime can kick its asynchronous load. The read still resolves to
 * undefined and remains a dependency; this only schedules convergence.
 */
function reportMissingLinkTarget(
  context: TraversalContext,
  link: NormalizedFullLink,
  selector: SchemaPathSelector | undefined,
  sourceSpace: MemorySpace,
  source?: { id: string; scope?: CellScope },
): void {
  noteMissingLinkTarget(context, link);
  context.onMissingLinkTarget?.(
    {
      space: link.space,
      id: link.id,
      path: selector !== undefined
        ? selector.path.slice(1) as readonly string[]
        : link.path,
      scope: link.scope,
      ...(selector?.schema !== undefined || link.schema !== undefined
        ? {
          schema: (selector?.schema ?? link.schema) as
            | JSONSchema
            | undefined,
        }
        : {}),
    } as NormalizedFullLink,
    sourceSpace,
    source,
  );
}

/**
 * How a referrer that skipped walking a document under `needed`, because the
 * tracker's record under `covering` already covers it, is attributed to that
 * record. A record under the selector the referrer needs is the one its own
 * walk would have made, so the referrer keeps it as a walker does. A wider
 * record only covers it: when that record's walkers let go, the referrer is
 * walked again to make the record it needs. Selectors are interned, so equal
 * ones are the same object.
 */
export function coverageKind(
  covering: SchemaPathSelector,
  needed: SchemaPathSelector,
): "walked" | "covered" {
  return covering === needed ? "walked" : "covered";
}

/**
 * Schema-tracker key for an address: one entry per scope INSTANCE
 * (key-vocabulary.md §1 site 6), built from the traversal's acting
 * identity via the shared scope_key constructor.
 */
function getTrackerKey(
  address: Pick<IMemorySpaceAddress, "space" | "id" | "scope">,
  identity: ScopeKeyIdentity,
): string {
  return schemaTrackerKey(address.space, address.id, address.scope, identity);
}

/**
 * Key under which a document's reached selectors are recorded in a schema
 * tracker: `space/scope_key/id`, one entry per scope INSTANCE
 * (key-vocabulary.md §1 site 6), the scope_key resolved from the address's
 * scope and the traversal's acting identity via the shared constructor (an
 * absent scope resolves to `space`, matching how storage defaults one).
 *
 * Every writer of a tracker key builds it here, as does the query side that
 * looks one up (`toDocKey` in `runtime/memory/v2/query.ts`).
 * `isLinkedDocumentCovered` consults it only for links that DECLARE a
 * scope: an unscoped link refuses coverage explicitly rather than looking
 * up a key no writer produces — see the OFF-ARM NEUTRALITY note at that
 * site for why widening that is a deliberate change, not a tidy-up.
 */
export function schemaTrackerKey(
  space: string,
  id: string,
  scope: CellScope | null | undefined,
  identity: ScopeKeyIdentity,
): `${string}/${ScopeKey}/${string}` {
  return `${space}/${resolveScopeKey(scope ?? undefined, identity)}/${id}`;
}

/**
 * Resolves a pointer reference to its target value: follows the link `doc`
 * holds, and then resolves `path` from its target as `getAtPath()` does,
 * following whatever links it finds there.
 *
 * `followPointerOnce()` follows each link, tracking the documents it visits,
 * combining the link's schema into the selector, and marking the
 * metadata-linked documents as read where needed.
 *
 * @param tx - IStorageTransaction that can be used to read data
 * @param doc - IAttestation for the current document
 * @param path - Property/index path to follow
 * @param context - Shared traversal state, including pointer cycles, schema
 *   tracking, metadata traversal, and metadata cycle checks.
 * @param selector: SchemaPathSelector used to query the target doc
 * @param lastNode: which links to follow once `path` is resolved, as for
 *   `getAtPath()`; the link `doc` holds is followed whatever it says.
 *
 * @returns a tuple containing the following:
 *  - IAttestation object with the target doc, docRoot, path, and value.
 *  - Updated SchemaPathSelector that applies to the target doc.
 *    After following a pointer, we generally will still have path segments
 *    that we haven't handled. These will be included in the selector.path,
 *    which is relative to the top of the returned doc.
 */
function followPointer(
  tx: IExtendedStorageTransaction,
  doc: IMemorySpaceValueAttestation,
  path: readonly string[],
  context: TraversalContext,
  selector?: SchemaPathSelector,
  lastNode: LastNode = "value",
): [
  IMemorySpaceValueAttestation,
  SchemaPathSelector | undefined,
] {
  return resolvePath(tx, doc, path, context, selector, lastNode, true);
}

/**
 * Follows the link `doc` holds one step, and returns where `path` is to be
 * resolved from next: the document the link names, under `selector`
 * re-rooted there, with what remains of `path`. The link's inclusion in the
 * cycle tracker goes on `followed`, for the caller to dispose of once it has
 * resolved the rest. A link that cannot be followed returns a document
 * holding nothing, and nothing remaining.
 */
function followPointerOnce(
  tx: IExtendedStorageTransaction,
  doc: IMemorySpaceValueAttestation,
  path: readonly string[],
  context: TraversalContext,
  selector: SchemaPathSelector | undefined,
  followed: Disposable[],
): [
  IMemorySpaceValueAttestation,
  SchemaPathSelector | undefined,
  string[],
] {
  // doc.address's path doesn't have the same value nesting semantics as
  // link path, but we don't use the path field from that argument.
  let link = parseLink(doc.value, doc.address)!;
  // We may access portions of the doc outside what we have in our doc
  // attestation, so set the target to the top level doc from the manager.
  const target: IMemorySpaceValueAddress = {
    space: link.space,
    id: link.id,
    scope: link.scope,
    type: "application/json",
    // The link.path doesn't include the initial "value", so prepend it
    path: ["value", ...link.path as string[]],
  };
  // A link schema carrying external refs needs its schema documents
  // registered before the narrowing below consults them; they travel with
  // the referring document, so a well-formed declaration resolves from the
  // local store.
  const collected = link.schema === undefined || loadExternalSchemaDocs(
    tx,
    doc.address,
    link.schema,
    context,
  );
  // The crossing's own marking runs after the registration above, so a
  // declaration the registry had not yet registered from the local store
  // is resolvable when the predicate walks it; it marks off whatever the
  // schema legibly declares.
  markIfcBearingLinkCrossing(tx, doc.address.space, link.schema, link.id);
  noteLinkCrossing(context, doc.address, link);
  if (!collected) {
    // Closure documents travel WITH the documents that refer to them, so
    // an unresolvable ref names a corrupt or deliberately malformed
    // declaration. Such a declaration selects nothing: narrow with a
    // false schema, which a reader with a shape of its own ignores.
    logger.warn("traverse", () => [
      "Link schema names cid: documents this space does not hold — a " +
      "corrupt or malformed declaration; it selects nothing:",
      doc.address,
    ]);
    link = { ...link, schema: false };
  }
  if (target.space !== doc.address.space) {
    link = {
      ...link,
      schema: schemaForSpaceCrossing(tx, doc.address.space, link.schema),
    };
    if (selector !== undefined) {
      selector = {
        ...selector,
        schema: schemaForSpaceCrossing(tx, doc.address.space, selector.schema),
      };
    }
  }
  const schemaScope = schemaScopeForSelector(selector);
  if (!canFollowScopedLink(schemaScope, link.scope)) {
    // A broader-scoped read context cannot follow a link into a narrower scope
    // (e.g. a space-scoped .map()/lift row reaching a perSession/perUser cell).
    // The rule is intentional, but the follow resolves to undefined silently —
    // a frequent cause of "my PerUser/PerSession value is undefined inside a
    // map" authoring bugs (CT-1642). Warn (not info) so it actually surfaces:
    // the traverse logger runs at "warn", which previously swallowed this.
    logger.warn("traverse", () => [
      `blocked narrower-scope link follow: a "${schemaScope}"-scoped read ` +
      `cannot follow a "${link.scope}"-scoped link, so it resolves to ` +
      `undefined. If this is inside a .map()/lift, resolve the ` +
      `narrower-scoped value at the top level and pass the value down.`,
      {
        schemaScope,
        linkScope: link.scope,
        source: doc.address,
        target,
      },
    ]);
    return [notFound(target), selector, []];
  }
  if (leavesLinkUnfollowed(context, link.scope)) {
    // The walk names each document it reaches by scope instance, and acts as
    // a principal with no session, so it has no instance of a session-scoped
    // target to name. Nothing is read or recorded for the target.
    if (context.linkProbe === undefined) context.onUnresolvedLinkScope?.();
    logger.info("traverse", () => [
      "session-scoped link not followed: the walk acts as a principal " +
      "with no session",
      { source: doc.address, target },
    ]);
    return [notFound(target), selector, []];
  }
  noteDeclaredReadScope(tx, schemaScope, link.scope);
  const probe = context.linkProbe;
  if (probe !== undefined) {
    if (
      !collected || target.space !== doc.address.space ||
      selector === undefined ||
      !deepEqual(selector.path, doc.address.path)
    ) {
      probe.plain = false;
    } else if (link.schema !== undefined) {
      probe.linkSchemas.push(link.schema);
    }
  }
  if (selector !== undefined) {
    // We'll need to re-root the selector for the target doc
    // Remove the portions of doc.path from selector.path, limiting schema if
    // needed.
    // Also insert the portions of target.path, so selector is relative to
    // new target doc. We do this even if the target doc is the same doc, since
    // we want the selector path to match.
    // When traversing links, we also combine in the link's schema. Memoized
    // (returning one interned selector per repeat hop) so downstream hashing
    // stays identity-cached; see narrowAndCombineSelectorForLink.
    selector = narrowAndCombineSelectorForLink(
      doc.address.path,
      selector,
      target.path,
      link.schema,
    );
  }
  // Check to see if we've already included this link with this schema context
  const inclusion = context.tracker.include(
    doc.value!,
    selector?.schema,
    null,
    doc,
  );
  if (inclusion === null) {
    // Cycle detected - treat this as notFound to avoid traversal
    logger.warn("traverse", () => ["Encountered cycle!", doc.value]);
    return [notFound(doc.address), selector, []];
  }
  followed.push(inclusion);
  // Attempt to read the actual link location. This will often fail because
  // there is an intermediate link, but we'll handle that below
  // Load the data from the manager.
  // The path here is just the link path, but we may be interested in the deeper
  // contents and this could just be an intermediate link, so ignore this read
  // for scheduling. We'll have to tag it later.
  // We use a nonRecursive read, since we may not need everything at the target.
  if (readStatsActive) recordLinkResolution(tx);
  const { ok: valueEntry, error } = tx.read(
    target,
    context.referenceOnly
      ? {
        ...READ_NON_RECURSIVE,
        meta: Object.freeze({
          ...READ_NON_RECURSIVE.meta,
          ...linkResolutionProbe,
        }),
      }
      : READ_NON_RECURSIVE,
  );

  if (error !== undefined) {
    // If we had an unexpected error, or didn't find the doc at all, return.
    if (error.name === "NotFoundError" && error.path.length === 0) {
      // If the address we're pointing to holds no value, just return undefined.
      logger.info(
        "traverse",
        () => ["followPointer found missing document", valueEntry],
      );
      // A target absent from the replica may simply never have been pulled —
      // report it for an async load. This read still resolves notFound; the
      // absent doc is a tracked read, so the reader re-runs when it arrives.
      // Cross-space targets can never be covered by the source doc's
      // per-space subscription. Same-space targets are reported too (the
      // fresh-replica read asymmetry: a rejecting-selector sync delivers
      // only the root doc, so a link can point at a doc no selector ever
      // walked); the receiver decides whether a fetch is actually needed —
      // Runtime.ensureLinkedDocLoaded kicks same-space targets only when
      // `shouldPullDoc()` reserves the load, which for an absent doc it
      // does once until the doc is dropped or the kicked sync rejects (one
      // that resolves carrying an error keeps the reservation), so reads of
      // genuinely absent optional values do not turn into repeated server
      // queries. The reported link carries the selector's target-rooted
      // path (minus its "value" prefix) and schema so the fetch covers the
      // shape this read needs.
      if (probe === undefined) {
        reportMissingLinkTarget(context, link, selector, doc.address.space, {
          id: doc.address.id,
          scope: doc.address.scope,
        });
      }
      // We include the path in the address, so that information is available,
      return [notFound(target), selector, []];
    } else if (error.name !== "NotFoundError") {
      // Unexpected error
      logger.warn("traverse", () => ["Read error!", target, error]);
      return [notFound(target), selector, []];
    }
  }

  // If we followed a link to a doc, and the doc exists, track our visit
  // We do this even if the id is the same, since the path may differ.
  if (link.id !== undefined) {
    trackVisitedDoc(tx, target, context, selector, doc.address);
  }

  // If we got a NotFoundError, or an undefined because the last element
  // wasn't found, back up and try again
  if (
    error !== undefined ||
    (valueEntry != undefined && valueEntry.value === undefined)
  ) {
    // If the doc exists, but we don't have our entire path to the link target,
    // see if we can get there through intermediate documents.
    const lastPath = (error !== undefined)
      ? error.path // this may not be a StoredValuePath
      : valueEntry.address.path; // this is a StoredValuePath
    if (valueEntry === undefined || valueEntry.value === undefined) {
      let lastExisting: StoredValuePath = ["value"];
      // Never slice below "value" - it's the minimum valid path for getNormalizedLink
      if (lastPath.length > 1) {
        // It's possible an error path may not have a value. If so, we throw.
        if (lastPath[0] !== "value") {
          logger.error(
            "traverse",
            () => ["Invalid path:", lastPath, error, valueEntry?.address],
          );
          throw new Error("Invalid path (not a StoredValuePath)");
        }
        // The last element in path wasn't found, so chop that off
        lastExisting = ["value", ...lastPath.slice(1, -1)];
      }
      const remaining = target.path.slice(lastExisting.length);
      const partialTarget = { ...target, path: lastExisting };
      const lastValue = tx.readOrThrow(partialTarget)!;
      // The path continues from the deepest part of the target that exists:
      // what remains of the link's path, then the path given.
      // A stored document's `is` is an object with a value property, and
      // that's what our schema is relative to.
      const partialTargetDoc = {
        address: partialTarget,
        value: lastValue,
      };
      return [partialTargetDoc, selector, [...remaining, ...path]];
    }
  }

  // The path given continues from the target.
  // A stored document's `is` is an object with a value property, and
  // that's what our schema is relative to.
  const targetDoc = {
    address: target,
    value: valueEntry.value,
  };
  return [targetDoc, selector, [...path]];
}

function trackVisitedDoc(
  tx: IExtendedStorageTransaction,
  target: IMemorySpaceAddress,
  context: TraversalContext,
  selector: SchemaPathSelector | undefined,
  source?: IMemorySpaceAddress,
) {
  // We have a reference to a different doc, so track the dependency
  // and update our targetDoc
  if (selector !== undefined) {
    const key = getTrackerKey(target, context.scopeKeyIdentity);
    const interned = internPathSelector(selector);
    if (context.linkProbe !== undefined) {
      context.linkProbe.reached.push({ key, selector: interned, source });
    } else {
      context.schemaTracker.add(key, interned);
      context.onTrackedDoc?.(key, interned, source, "walked");
    }
  }
  // A document reached through a link is owed the schema document its
  // `cfc` envelope names, whichever way the walk reached it.
  if (context.traverseCells) {
    // Reading the envelope takes the whole document. Ignore this read for
    // scheduling.
    const { ok: fullDoc } = tx.read(
      { ...target, path: [] },
      { meta: ignoreReadForScheduling },
    );
    if (fullDoc) {
      loadLabelSchemaDoc(
        tx,
        {
          address: { ...fullDoc.address, space: target.space },
          value: fullDoc.value,
        },
        context,
      );
    }
  }
}

/**
 * Loads the schema-document closure behind every external ref in `schema`
 * into the traversal: each document is read (a scheduling-visible read, so
 * an absent document's arrival re-triggers the reader), added to the schema
 * tracker (which is what carries it into query results and watch sets), and
 * registered in the schema-document registry after hash verification — a
 * forged document is neither registered nor recursed into. Registered
 * documents' own external refs are followed; the DAG property bounds the
 * walk, and `context.schemaDocsLoaded` bounds it per traversal.
 *
 * Returns whether the WHOLE closure was collected — loaded and verified in
 * this space. That verdict is the delivery guarantee's gate: a schema whose
 * closure this space does not hold must not select data here, because the
 * result would depend on documents the query cannot deliver. Availability
 * is closure-transitive, so gating at the two places a schema enters a
 * traversal (the selector, a link) covers every interior resolution.
 *
 * A referrer minted from a value no space has stored
 * (`mintedFromUnstoredValue`) is the one exception: no query delivers such
 * a document, and no space holds the closure behind its links' references,
 * so a document the registry holds is taken from there — unread, untracked,
 * and not credited to the space — and the verdict for such a referrer is
 * the registry's. A document the registry lacks is read from the space as
 * for a stored referrer.
 *
 * Documents are read in the referrer's space at the canonical `"space"`
 * scope: schema documents are installed space-scoped, so a session- or
 * user-scoped referrer must not redirect the read to its own partition.
 */
function loadExternalSchemaDocs(
  tx: IExtendedStorageTransaction,
  referrer: IMemorySpaceAddress,
  schema: JSONSchema | undefined,
  context: TraversalContext,
): boolean {
  if (!containsExternalSchemaRef(schema)) return true;
  // A link inside a document minted from a value no space has stored was
  // never written, so no space holds the closure its schema's reference
  // names, and the registry that minted the reference does
  // (`docs/specs/content-addressed-schemas.md`, "Space boundaries"). For
  // such a referrer the registry decides, and what it supplies is never
  // counted as available in the referrer's space: a stored document's
  // reference is held to what that space delivers.
  const registryHeld = mintedFromUnstoredValue(referrer.id);
  loadSchemaDocClosure(
    tx,
    referrer,
    collectExternalSchemaRefHashes(schema),
    context,
    registryHeld,
  );

  // The verdict: every hash transitively reachable from the schema's own
  // refs was collected in this traversal (this call or an earlier one — the
  // per-context set accumulates), or, for a registry-held referrer, is in
  // the registry, where a document read from the space was registered too.
  const { missing } = walkSchemaDocumentClosure({
    roots: collectExternalSchemaRefHashes(schema),
    load: (hash) => {
      if (
        !registryHeld &&
        !context.schemaDocsAvailable.has(`${referrer.space}/${hash}`)
      ) {
        return undefined;
      }
      const document = lookupSchemaDocument(hash);
      return document === undefined
        ? undefined
        : { kind: "verified", schema: document };
    },
  });
  return missing.size === 0;
}

/**
 * Helper for {@link loadExternalSchemaDocs}, which loads and verifies the
 * closure behind `initialHashes` in `referrer`'s space. With `registryHeld`,
 * a document the registry holds is taken from there without a read, and is
 * not recorded as available in the space.
 */
function loadSchemaDocClosure(
  tx: IExtendedStorageTransaction,
  referrer: IMemorySpaceAddress,
  initialHashes: ReadonlySet<string>,
  context: TraversalContext,
  registryHeld: boolean,
): void {
  const fromRegistry = new Set<string>();
  const keyOf = (hash: string): string =>
    getTrackerKey(
      { space: referrer.space, id: `cid:${hash}` as URI, scope: "space" },
      context.scopeKeyIdentity,
    );
  // A closure this context loaded for an earlier referrer is this one's
  // too: each document in it the registry holds is attributed to the
  // referrer, through the registry's copy, since the walk below settles at
  // the first document it finds loaded and descends no further. One the
  // registry lacks was loaded and failed, and has no record to attribute.
  const attributeLoaded = (root: string): void => {
    const seen = new Set<string>();
    const pending = [root];
    while (pending.length > 0) {
      const hash = pending.pop()!;
      if (seen.has(hash)) continue;
      seen.add(hash);
      const registered = lookupSchemaDocument(hash);
      if (registered === undefined) continue;
      context.onTrackedDoc?.(
        keyOf(hash),
        REJECTING_SELECTOR,
        referrer,
        "walked",
      );
      for (const ref of collectExternalSchemaRefHashes(registered)) {
        pending.push(ref);
      }
    }
  };
  walkSchemaDocumentClosure({
    roots: initialHashes,
    load: (hash) => {
      const address = {
        space: referrer.space,
        id: `cid:${hash}` as URI,
        scope: "space" as const,
        path: [],
      };
      const key = keyOf(hash);
      if (context.schemaDocsLoaded.has(key)) {
        attributeLoaded(hash);
        return { kind: "settled" };
      }
      // A document the registry lacks is read from the space the referrer is
      // addressed in, as for a stored document.
      if (registryHeld) {
        const registered = lookupSchemaDocument(hash);
        if (registered !== undefined) {
          fromRegistry.add(hash);
          return { kind: "verified", schema: registered };
        }
      }
      context.schemaDocsLoaded.add(key);
      // A plain read: loads the document AND records the dependency, so an
      // absent document's later arrival re-triggers the reader.
      const result = tx.read(address);
      if (result.error !== undefined) {
        // Absence is the only failure the missing-link-target channel is
        // for (the followPointer pattern): a permission or transport error
        // is not a doc to fetch, and reporting it would kick spurious loads.
        if (result.error.name === "NotFoundError") {
          noteMissingLinkTarget(context, address);
          context.onMissingLinkTarget?.(
            {
              space: address.space,
              id: address.id,
              path: [],
              scope: address.scope,
            } as NormalizedFullLink,
            referrer.space,
          );
        }
        return undefined;
      }
      context.schemaTracker.add(key, REJECTING_SELECTOR);
      context.onTrackedDoc?.(key, REJECTING_SELECTOR, referrer, "walked");
      const doc = result.ok.value;
      if (!isObjectNotArray(doc) || !("value" in doc)) return undefined;
      return {
        kind: "stored",
        value: (doc as { value?: FabricValue }).value,
      };
    },
    onVerified: (hash, schema) => {
      registerSchemaDocument(hash, schema);
      // Loaded in this space and verified; one the registry supplied was not
      // loaded here, and the space is not credited with it.
      if (!fromRegistry.has(hash)) {
        context.schemaDocsAvailable.add(`${referrer.space}/${hash}`);
      }
    },
    onMissing: (hash, miss) => {
      // An absent document was reported where its read failed. One that is
      // not the schema its id names fails closed: it stays unregistered, so
      // refs to it stay unresolvable, and nothing below it is followed.
      if (miss !== "mismatch") return;
      logger.warn("traverse", () => [
        "Rejected schema document (content does not match its id):",
        `cid:${hash}`,
      ]);
    },
  });
}

function cfcMetaToSigilLink(obj: unknown): SigilLink | undefined {
  if (isObjectOrArray(obj) && "schemaHash" in obj) {
    const schemaHash = obj["schemaHash"];
    if (typeof schemaHash === "string" && schemaHash.length > 0) {
      return linkRefFrom<CellLinkRefPayload>({
        id: `cid:${schemaHash}`,
        scope: "space",
      });
    }
  }
  return undefined;
}

/**
 * The same-space `cid:` links a `cfc` envelope names its label documents
 * by, one per distinct reference; only version 2 defines the reference,
 * so an envelope of any other version names none.
 */
function cfcLabelDocumentLinks(envelope: unknown): SigilLink[] {
  return cfcEnvelopeLabelDocumentHashes(envelope).map((hash) =>
    linkRefFrom<CellLinkRefPayload>({
      id: `cid:${hash}` as URI,
      scope: "space",
    })
  );
}

/**
 * Loads the schema document a document's `cfc` envelope names, and the
 * label documents it references, and nothing else of its metadata, into
 * the traversal. A reader of a labeled document checks what it may read
 * against that schema and resolves its labels from those documents, so
 * the document is owed them wherever a walk reaches it, named or not. The
 * `pattern`, `argument`, and `result` links and the `internal` manifest
 * are data on the document; a caller that wants a target names it. Each
 * target enters the schema tracker, so an absent one arrives when it is
 * written. A document without an envelope loads nothing.
 */
export function loadLabelSchemaDoc(
  tx: IExtendedStorageTransaction,
  valueEntry: IMemorySpaceAttestation,
  context: TraversalContext,
): void {
  const doc = valueEntry.value as Immutable<JSONObject>;
  if (!isObjectOrArray(doc) || !("cfc" in doc)) return;
  const envelope = doc["cfc"];
  const schemaLink = isSigilLink(envelope)
    ? envelope as SigilLink
    : cfcMetaToSigilLink(envelope);
  if (schemaLink === undefined) {
    logger.warn(
      "traverse",
      () => ["Invalid `cfc` envelope in", valueEntry.address],
    );
    return;
  }
  for (const linkObj of [schemaLink, ...cfcLabelDocumentLinks(envelope)]) {
    trackMetadataDocument(tx, linkObj, valueEntry, context);
  }
}

/**
 * Helper for `loadLabelSchemaDoc`, which tracks and reads one document a
 * `cfc` envelope names. A metadata link is a same-space link
 * (05-queries.md): one resolving to another space selects nothing — the
 * per-space engine could not read it.
 */
function trackMetadataDocument(
  tx: IExtendedStorageTransaction,
  linkObj: SigilLink,
  valueEntry: IMemorySpaceAttestation,
  context: TraversalContext,
): void {
  const link = parseLink(linkObj, valueEntry.address)!;
  if (link.space !== valueEntry.address.space) {
    logger.warn(
      "traverse",
      () => [
        "Foreign-space `cfc` metadata link ignored in",
        valueEntry.address,
        "->",
        link.space,
      ],
    );
    return;
  }
  const address = {
    space: link.space,
    id: link.id!,
    scope: link.scope,
    path: [],
  };
  // Track the target before reading it: the tracker entry is what makes
  // the graph reactive to this document — a change or a later arrival
  // dirties a tracked key — so an absent-at-evaluation target must be
  // tracked too, or nothing would re-run this load when it arrives. The
  // read itself is deliberately not a scheduling read: delivery
  // reactivity rides the tracker, not the runner scheduler.
  const key = getTrackerKey(address, context.scopeKeyIdentity);
  context.schemaTracker.add(key, REJECTING_SELECTOR);
  context.onTrackedDoc?.(key, REJECTING_SELECTOR, valueEntry.address, "walked");
  tx.read(address, { meta: ignoreReadForScheduling });
}

// With unified traversal code, we don't need to worry about the server
// sending a different set of files than the client needs, so we could
// tweak this policy, but we do want to be able to restrict what we have
// to send to the client, and what the client needs to watch.
// We could do this by forking our state, then doing an allOf with each
// schema. That works well for standards, but I'd have to figure out how
// to combine the resulting objects into one.
// NOTE: I forgot about https://github.com/commonfabric/labs/pull/1868,
// which is a more sophisticated approach.
export function combineOptionalSchema(
  parentSchema: JSONSchema | undefined,
  linkSchema: JSONSchema | undefined,
): JSONSchema | undefined {
  if (parentSchema === undefined) {
    return linkSchema;
  } else if (linkSchema === undefined) {
    return parentSchema;
  }
  return combineSchemaForLink(parentSchema, linkSchema);
}

// Merge the asCell values from flagSchema into schema.
export function mergeSchemaFlags(flagSchema: JSONSchema, schema: JSONSchema) {
  const key = internSchemaPairAsKey(flagSchema, schema);
  const cached = _mergeSchemaFlagsCache.get(key);
  if (cached !== undefined) return cached;
  const result = _mergeSchemaFlagsUncached(flagSchema, schema);
  return internSet(_mergeSchemaFlagsCache, key, result);
}

function _mergeSchemaFlagsUncached(
  flagSchema: JSONSchema,
  schema: JSONSchema,
) {
  if (isObjectOrArray(flagSchema) && flagSchema.asCell !== undefined) {
    // we want to preserve asCell -- if set, this will override the value in
    // the schema
    return schemaWithProperties(schema, { asCell: flagSchema.asCell });
  }
  return schema;
}

/**
 * Generate a schema that represents the pseudo-intersection of two other
 * schemas.
 *
 * This is the strict combination: everything either schema demands stays
 * demanded (e.g. `required` entries from both sides are unioned). It fits
 * merging a compound schema's base keywords with one of its own
 * anyOf/oneOf branches, where both parts were authored together as one
 * constraint. For combining a traversal's schema with a schema found on a
 * link it follows, use {@link combineSchemaForLink} instead.
 *
 * We could handle this with an allOf (implemented with state snapshots),
 * and be JSONSchema compliant, but that leaves an unclear strategy for
 * merging the resulting objects.
 *
 * There's a lot of things you can express with JSONSchema that aren't
 * going to be properly handled here, but make a best effort.
 *
 * This operation is not generally commutative: parent and link schemas have
 * distinct precedence rules. False schemas absorb the other constraint, and
 * schemas with provably disjoint types combine to false in either order.
 *
 * We don't handle $refs in the schema, so it's quite possible to end up with
 * $ref links that can't be resolved.
 *
 * @param parentSchema
 * @param linkSchema
 * @returns
 */
export function combineSchema(
  parentSchema: JSONSchema,
  linkSchema: JSONSchema,
): JSONSchema {
  const key = internSchemaPairAsKey(parentSchema, linkSchema);
  const cached = _combineSchemaCache.get(key);
  if (cached !== undefined) return cached;
  const result = _combineSchemaUncached(parentSchema, linkSchema);
  return internSet(_combineSchemaCache, key, result);
}

/**
 * The schema a traversal continues with after crossing a link: the reader's
 * schema (`parentSchema`) takes precedence over the schema stored on the
 * link (`linkSchema`).
 *
 * Unlike {@link combineSchema}, nothing is intersected. A link routinely
 * describes more of its target than the reader asked for, and that
 * description must not widen what the read loads, demand more than the
 * reader requires, or reshape what the reader declared. The link schema is
 * consulted only where the reader is agnostic:
 *
 * - A `false` reader schema stays `false`: the reader selected nothing,
 *   and the link cannot widen that.
 * - A true or empty reader schema (`true`, `{}`, or flag-only wrappers
 *   such as `{asCell: [...]}`) adopts the link schema, keeping the
 *   reader's own `asCell` wrapper. This is what types a schemaless or
 *   handle-only read by the link it crossed — a piece typed by its own
 *   registration — and what lets a link's `false` schema attenuate an
 *   open read to nothing.
 * - Any other reader schema is used as it stands, and the link schema is
 *   ignored — including a `false` link schema, which blocks only readers
 *   that brought no shape of their own.
 *
 * `default` is the one keyword that crosses the precedence line: a value's
 * default is inherited from the LAST crossed schema that declares one. Each
 * hop's stored schema describes that hop's target, so the nearest
 * declaration is the aptest — a link's top-level `default` overrides
 * earlier links' and the reader's own, and where no link declares one the
 * reader's (including a default-only reader's, which is otherwise a true
 * schema) stands.
 *
 * A stream declaration crosses it as well, whole. A reader's shape describes
 * the value it expects at the target, and a stream's document holds none, so
 * a shape that does not itself declare the stream has nothing there to
 * describe: read as it stands, it finds the position empty and drops it, and
 * whatever requires it with it. The link's declaration is the only thing that
 * says what the position is, so it governs, and the reader gets the stream.
 *
 * A reader that asks for a plain `cell` handle is the exception: it named the
 * kind of endpoint it wants, a stream is not one, and the combination is
 * `false`, a mismatch. It is not read as `asCell: ["stream", "cell"]`, which
 * would mean a stream of cells and move the reader's wrapper into the event.
 * A reader wanting that declares it. The reader's schema is judged in its
 * structural form, so one spelled as a content-addressed reference gets the
 * same verdict as one spelled inline.
 *
 * A discarded link schema's `ifc` does NOT ride onto the result. Write
 * policy consumes declared schemas verbatim (`recordSchemaWritePolicyInput`),
 * so transplanting flow-control clauses between schemas corrupts the
 * declaration they came from — an `ownerPrincipal` clause grafted onto a
 * reader's schema reads as a different declaration than the one the owner
 * authored. The marking is independent of the combination instead: the
 * read entry point gates off the resolved link schemas directly
 * (`validateAndTransform`'s `schemaHasIfc` checks), the traversal marks
 * every link hop it crosses whose stored schema carries `ifc`
 * (`followPointer`), and enforcement reads stored cfc metadata and label
 * views rather than combined schemas.
 */
export function combineSchemaForLink(
  parentSchema: JSONSchema,
  linkSchema: JSONSchema,
): JSONSchema {
  // The `readerSchemaPrecedence` experimental flag
  // (docs/development/EXPERIMENTAL_OPTIONS.md) is the rollback override:
  // off restores the strict pseudo-intersection at link crossings. The
  // flag is server-authoritative — deployed clients adopt the server's
  // published posture, so both sides resolve hops under one rule.
  if (!getReaderSchemaPrecedenceConfig()) {
    return combineSchema(parentSchema, linkSchema);
  }
  if (ContextualFlowControl.isFalseSchema(parentSchema)) {
    return parentSchema;
  }
  // A link that declares a stream governs a reader that does not: the target
  // holds no value for the reader's shape to describe. Decided before the
  // reader is sorted into true or shaped, and on its structural form, so a
  // reader spelled as a content-addressed reference gets the same answer as
  // one spelled inline. The declaration is handed on in structural form too,
  // since what follows reads `asCell` off the schema it is given.
  if (
    ContextualFlowControl.declaresStream(linkSchema) &&
    !ContextualFlowControl.declaresStream(parentSchema)
  ) {
    const reader = isObjectNotArray(parentSchema)
      ? resolveExternalRootRefForStructure(parentSchema)
      : parentSchema;
    const readerKind = ContextualFlowControl.getAsCellKind(
      ContextualFlowControl.getAsCellValues(reader).at(0),
    );
    // A plain readable cell was asked for, and a stream is not one.
    if (readerKind === "cell") return false;
    return isObjectNotArray(linkSchema)
      ? resolveExternalRootRefForStructure(linkSchema)
      : linkSchema;
  }
  // A value's `default` is inherited from the last crossed schema that
  // declares one: each hop's stored schema describes that hop's target, so
  // the nearest declaration is the aptest, overriding earlier links' and
  // the reader's own. Hops compose left to right, so carrying the link's
  // default over the accumulated schema at each hop yields exactly that.
  if (ContextualFlowControl.isTrueSchema(parentSchema)) {
    const adopted = mergeSchemaFlags(parentSchema, linkSchema);
    // A default-only reader is a true schema; its declared default is
    // still the latest one when the adopted link schema carries none.
    const parentDefault = isObjectOrArray(parentSchema)
      ? parentSchema.default
      : undefined;
    if (
      parentDefault === undefined ||
      (isObjectOrArray(adopted) && adopted.default !== undefined) ||
      ContextualFlowControl.isFalseSchema(adopted)
    ) {
      return adopted;
    }
    const key = internSchemaPairAsKey(parentSchema, linkSchema);
    const cached = _combineLinkSchemaCache.get(key);
    if (cached !== undefined) return cached;
    return internSet(
      _combineLinkSchemaCache,
      key,
      schemaWithProperties(adopted, { default: parentDefault }),
    );
  }
  // The link's declaration is read in structural form, so a default behind a
  // content-addressed reference is inherited as an inline one is.
  const linkDefault = isObjectNotArray(linkSchema)
    ? resolveExternalRootRefForStructure(linkSchema).default
    : undefined;
  if (linkDefault === undefined) {
    return parentSchema;
  }
  // The result holds nothing of the link schema but its default, so the key
  // is the reader's schema and that default. Each document a link is read
  // out of holds the link's schema as an object of its own, and a key over
  // the whole link schema would hash one whole schema per document. The
  // second delimiter keeps this key apart from the pair key above.
  const key = `${internSchemaAsTaggedHashString(parentSchema)}|default|${
    hashStringOf(linkDefault)
  }`;
  const cached = _combineLinkSchemaCache.get(key);
  if (cached !== undefined) return cached;
  return internSet(
    _combineLinkSchemaCache,
    key,
    schemaWithProperties(parentSchema, { default: linkDefault }),
  );
}

export function schemaTypeMatchesValueType(
  schemaType: JSONSchemaTypes,
  valueType: JSONSchemaTypes,
): boolean {
  // Integer is a subtype of number: an integer value satisfies either schema,
  // while a fractional number only satisfies a number schema. Likewise, each
  // `FabricPrimitive` type is a subtype of "object": a `FabricBytes` value
  // satisfies both `{type: "FabricBytes"}` and `{type: "object"}`, while a
  // plain record only satisfies the latter.
  return schemaType === valueType ||
    (schemaType === "number" && valueType === "integer") ||
    (schemaType === "object" && isFabricPrimitiveSchemaType(valueType));
}

function getJsonNumberType(value: number): "integer" | "number" {
  return Number.isInteger(value) ? "integer" : "number";
}

function narrowSubtypeIntersection(
  parentType: JSONSchemaObj["type"],
  linkType: JSONSchemaObj["type"],
): JSONSchemaObj["type"] | undefined {
  if (parentType === undefined || linkType === undefined) return undefined;

  const parentTypes = Array.isArray(parentType) ? parentType : [parentType];
  const linkTypes = Array.isArray(linkType) ? linkType : [linkType];
  if (parentTypes.includes("unknown") || linkTypes.includes("unknown")) {
    return undefined;
  }

  // The subtype pairs mirror schemaTypeMatchesValueType: integer under
  // number, and each `FabricPrimitive` type under "object". An intersection
  // keeps the narrower member of the pair.
  let narrowed = false;
  const intersection = new Set<JSONSchemaTypes>();
  for (const parent of parentTypes) {
    for (const link of linkTypes) {
      if (parent === link) {
        intersection.add(parent);
      } else if (
        (parent === "number" && link === "integer") ||
        (parent === "integer" && link === "number")
      ) {
        intersection.add("integer");
        narrowed = true;
      } else if (parent === "object" && isFabricPrimitiveSchemaType(link)) {
        intersection.add(link);
        narrowed = true;
      } else if (link === "object" && isFabricPrimitiveSchemaType(parent)) {
        intersection.add(parent);
        narrowed = true;
      }
    }
  }

  if (!narrowed) return undefined;
  const types = [...intersection].sort();
  return types.length === 1 ? types[0] : types;
}

function _combineSchemaUncached(
  parentSchema: JSONSchema,
  linkSchema: JSONSchema,
): JSONSchema {
  if (ContextualFlowControl.isFalseSchema(parentSchema)) {
    return parentSchema;
  } else if (ContextualFlowControl.isFalseSchema(linkSchema)) {
    return linkSchema;
  } else if (ContextualFlowControl.isTrueSchema(parentSchema)) {
    return mergeSchemaFlags(parentSchema, linkSchema);
  } else if (ContextualFlowControl.isTrueSchema(linkSchema)) {
    return mergeSchemaFlags(linkSchema, parentSchema);
  }
  if (
    schemaTypesAreDisjoint(parentSchema.type, linkSchema.type)
  ) return false;
  const narrowedType = narrowSubtypeIntersection(
    parentSchema.type,
    linkSchema.type,
  );
  if (linkSchema.type === "object" && parentSchema.type === "object") {
    // A property required by either intersected schema remains required.
    const {
      required: parentRequired,
      $defs: parentDefs,
      ...parentSchemaRest
    } = parentSchema;
    const { required: linkRequired, $defs: linkDefs, ...linkSchemaRest } =
      linkSchema;
    const required = parentRequired || linkRequired
      ? [...new Set([...(parentRequired ?? []), ...(linkRequired ?? [])])]
      : undefined;
    const mergedDefs = { ...linkDefs, ...parentDefs };
    // When combining these object types, if they both have properties,
    // we only want to include any properties that they both have.
    // If only one has properties, we will use that set
    // If neither have properties, since that enables all, we will leave
    // that alone.
    // Our additionalProperties default is based on whether we we have defined
    // properties
    // If one schema has a property defined, and another schema has an
    // additionalProperties that covers that, we use the defined property
    // and don't pick up flags like asCell from additionalProperties.
    // Conceptually, this mirrors how TypeScript maps any & T ,
    // i.e. true + a link, yields T, interestingly. but
    // { foo?: string } & { bar?: string } is allowing both foo and bar.
    // this allows polymorphism (when caller asks for it), but stops
    // schemaless queries from exploding.
    const parentAdditionalProperties = parentSchema.additionalProperties ??
      ((parentSchema.properties === undefined) || undefined);
    const linkAdditionalProperties = linkSchema.additionalProperties ??
      ((linkSchema.properties === undefined) || undefined);
    if (
      parentSchema.properties === undefined &&
      parentAdditionalProperties !== undefined &&
      ContextualFlowControl.isTrueSchema(parentAdditionalProperties)
    ) {
      const additionalProperties = linkSchema.additionalProperties !== undefined
        ? mergeSchemaFlags(
          parentAdditionalProperties,
          linkSchema.additionalProperties,
        )
        : parentAdditionalProperties;
      // Need to keep the flags from parent schema here
      // We'll also be explicit about additionalProperties and required
      return mergeSchemaFlags(parentSchema, {
        ...linkSchemaRest,
        additionalProperties,
        ...(required && { required }),
        ...(Object.keys(mergedDefs).length && { $defs: mergedDefs }),
      });
    } else if (
      linkSchema.properties === undefined &&
      linkAdditionalProperties !== undefined &&
      ContextualFlowControl.isTrueSchema(linkAdditionalProperties)
    ) {
      if (parentSchema.additionalProperties !== undefined) {
        return {
          ...parentSchemaRest,
          additionalProperties: mergeSchemaFlags(
            linkAdditionalProperties,
            parentSchema.additionalProperties,
          ),
          ...(required && { required }),
          ...(Object.keys(mergedDefs).length && { $defs: mergedDefs }),
        };
      }
      return {
        ...parentSchemaRest,
        ...(required && { required }),
        ...(Object.keys(mergedDefs).length && { $defs: mergedDefs }),
      };
    }
    // Both objects may have properties
    const mergedSchemaProperties: Record<string, JSONSchema> = {};
    if (linkSchema.properties !== undefined) {
      for (const [key, value] of Object.entries(linkSchema.properties)) {
        if (
          parentSchema.properties !== undefined &&
          parentSchema.properties[key] !== undefined
        ) {
          mergedSchemaProperties[key] = combineSchema(
            parentSchema.properties[key],
            value,
          );
        } else if (parentAdditionalProperties === undefined) {
          // we have parentSchema.properties, but nothing for this property
          // so just use the linkSchema's value
          mergedSchemaProperties[key] = value;
        } else {
          mergedSchemaProperties[key] = combineSchema(
            parentAdditionalProperties!,
            value,
          );
        }
      }
    }
    if (parentSchema.properties !== undefined) {
      for (const [key, value] of Object.entries(parentSchema.properties)) {
        if (
          linkSchema.properties !== undefined &&
          linkSchema.properties[key] !== undefined
        ) {
          continue; // already handled
        } else if (linkAdditionalProperties === undefined) {
          // we have linkSchema.properties, but nothing for this property
          // so just use the parentSchema's value
          mergedSchemaProperties[key] = value;
        } else {
          mergedSchemaProperties[key] = combineSchema(
            value,
            linkAdditionalProperties,
          );
        }
      }
    }
    return {
      type: "object",
      ...linkSchema,
      ...parentSchema,
      properties: mergedSchemaProperties,
      ...(required && { required }),
      ...(Object.keys(mergedDefs).length && { $defs: mergedDefs }),
    };
  } else if (linkSchema.type === "array" && parentSchema.type === "array") {
    const {
      prefixItems: parentPrefixItems,
      ...parentSchemaWithoutPrefixItems
    } = parentSchema;
    const {
      prefixItems: linkPrefixItems,
      ...linkSchemaWithoutPrefixItems
    } = linkSchema;
    const mergedDefs = { ...linkSchema.$defs, ...parentSchema.$defs };
    const mergedSchemaItems = parentSchema.items === undefined
      ? linkSchema.items
      : linkSchema.items === undefined
      ? parentSchema.items
      : combineSchema(parentSchema.items, linkSchema.items);
    const prefixItemCount = Math.max(
      parentPrefixItems?.length ?? 0,
      linkPrefixItems?.length ?? 0,
    );
    const mergedPrefixItems = Array.from(
      { length: prefixItemCount },
      (_, index): JSONSchema => {
        const parentItem = parentPrefixItems?.[index] ?? parentSchema.items;
        const linkItem = linkPrefixItems?.[index] ?? linkSchema.items;
        return parentItem === undefined
          ? linkItem ?? true
          : linkItem === undefined
          ? parentItem
          : combineSchema(parentItem, linkItem);
      },
    );
    return {
      ...linkSchemaWithoutPrefixItems,
      ...parentSchemaWithoutPrefixItems,
      type: "array",
      ...(mergedPrefixItems.length > 0 && {
        prefixItems: mergedPrefixItems,
      }),
      ...(mergedSchemaItems !== undefined && { items: mergedSchemaItems }),
      ...(Object.keys(mergedDefs).length && { $defs: mergedDefs }),
    };
  } else {
    // this isn't great, but at least grab the flags from parent schema
    // Merge $defs from the two schema, with parent taking priority
    const mergedDefs = { ...linkSchema.$defs, ...parentSchema.$defs };
    // In this case, we use the link for flags, but generally use the parent
    // since the object types may be different
    return mergeSchemaFlags(linkSchema, {
      ...parentSchema,
      ...(narrowedType !== undefined && { type: narrowedType }),
      ...(Object.keys(mergedDefs).length && { $defs: mergedDefs }),
    });
  }
}

// docPath is where we found the pointer and are doing this work. It should
// include the initial "value" portion.
// Selector path and schema used to be relative to the "value" of the doc, but
// we want them relative to the "value" of the new doc.
// targetPath is the path in the target doc that the pointer points to -- the
// targetPath should include the initial "value"
function narrowSchema(
  docPath: readonly string[],
  selector: SchemaPathSelector,
  targetPath: readonly string[],
): SchemaPathSelector {
  let pathIndex = 0;
  while (pathIndex < docPath.length && pathIndex < selector.path.length) {
    if (docPath[pathIndex] !== selector.path[pathIndex]) {
      logger.warn(
        "traverse",
        () => ["Mismatched paths", docPath, selector.path],
      );
      // these paths should include value even if we failed to match
      return { path: ["value"], schema: false };
    }
    pathIndex++;
  }
  if (pathIndex < docPath.length) {
    // we've reached the end of our selector path, but still have parts in our doc path, so narrow the schema
    // Some of the schema may have been applicable to other parts of the doc, but we only want to use the
    // portion that will apply to the next doc.
    const schema = ContextualFlowControl.schemaAtPath(
      selector.schema!,
      docPath.slice(pathIndex),
    );
    return { path: [...targetPath], schema };
  } else {
    // We've reached the end of the doc path, but may still have stuff in our
    // selector path, so remove the path parts we've already walked from the
    // selector.
    return {
      path: [...targetPath, ...selector.path.slice(docPath.length)],
      schema: selector.schema,
    };
  }
}

function elementAt<T>(array: T[], path: string): T | undefined {
  // Only access as array index if path is a valid index string.
  // Out-of-bounds access returns undefined (standard JS behavior).
  return isArrayIndexPropertyName(path)
    ? (array as unknown as Record<string, T>)[path]
    : undefined;
}

type TraverseFailure = Readonly<{
  name: "TraverseFailure";
  code: string;
  message: string;
}>;

function createTraverseFailure(
  code: string,
  message: string,
): TraverseFailure {
  return Object.freeze({
    name: "TraverseFailure" as const,
    code,
    message,
  });
}

const TRAVERSE_FAILURES = {
  pathMismatch: createTraverseFailure("PATH_MISMATCH", "Path mismatch"),
  undefinedLink: createTraverseFailure(
    "UNDEFINED_LINK",
    "Encountered link to undefined value",
  ),
  schemaRefResolution: createTraverseFailure(
    "SCHEMA_REF_RESOLUTION",
    "Failed to resolve schema ref",
  ),
  noMatchingAnyOf: createTraverseFailure(
    "NO_MATCHING_ANY_OF",
    "No matching anyOf",
  ),
  noMatchingOneOf: createTraverseFailure(
    "NO_MATCHING_ONE_OF",
    "No matching oneOf",
  ),
  multipleMatchingOneOf: createTraverseFailure(
    "MULTIPLE_MATCHING_ONE_OF",
    "Multiple matching oneOf",
  ),
  falseAllOf: createTraverseFailure(
    "FALSE_ALL_OF",
    "Encountered false in allOf",
  ),
  falseSchema: createTraverseFailure("FALSE_SCHEMA", "Schema is false"),
  invalidType: createTraverseFailure("INVALID_TYPE", "Invalid type"),
  invalidArray: createTraverseFailure("INVALID_ARRAY", "Invalid array"),
  invalidObject: createTraverseFailure("INVALID_OBJECT", "Invalid object"),
  unexpectedDocValue: createTraverseFailure(
    "UNEXPECTED_DOC_VALUE",
    "Unexpected type for doc value",
  ),
  branchCycle: createTraverseFailure(
    "BRANCH_CYCLE",
    "Branch returns to a traversal of its own position",
  ),
} as const;

function fail<T>(
  error: TraverseFailure,
): TraverseResult<T> {
  return { error };
}

type TraverseResult<T> = { ok: T; error?: never } | {
  ok?: never;
  error: TraverseFailure;
};

/**
 * The traversal of one position, written as a generator: each value it yields
 * is the traversal of a position it reaches, and it resumes with that
 * traversal's result. `#runTraversal()` runs it.
 */
interface Traversal extends
  Generator<
    Traversal,
    TraverseResult<FabricValue>,
    TraverseResult<FabricValue>
  > {}

/**
 * A traversal of a value under each option of a combinator, paused at the
 * option `option` (`#traverseCombinator()`), with what the options it has
 * traversed the value under so far matched.
 */
type CombinatorWalk =
  & {
    readonly doc: IMemorySpaceValueAttestation;
    readonly resolved: JSONSchemaObj;
    readonly link: NormalizedFullLink | undefined;
    index: number;
    option: JSONSchema;
    readonly matches: FabricValue[];
    failure?: TraverseResult<FabricValue>;

    /**
     * What the link the value is resolves to, once an option has asked
     * (`#landingOf()`): `null` where the options cannot be narrowed by it.
     */
    landing?: Landing | null;

    /**
     * The link the value is, as the traversal of an option parses it, once an
     * option has asked: `null` where it does not parse.
     */
    pointerLink?: NormalizedFullLink | null;
  }
  & (
    | {
      readonly kind: "preparedAnyOf";
      readonly options: readonly PreparedAnyOfBranch[];
      readonly valueIsLink: boolean;
      readonly actualType: JSONSchemaTypes | null;
      readonly valueIsRecord: boolean;
    }
    | {
      readonly kind: "anyOf" | "oneOf" | "allOf";
      readonly options: readonly JSONSchema[];
      readonly restSchema: JSONSchemaObj;
    }
  );

/**
 * The value a link at an `anyOf` position resolves to, with what the options
 * are narrowed by (`SchemaObjectTraverser.#landingOf()`).
 */
type Landing = {
  /** The value at the end of the chain of links, which is not a link. */
  readonly value: FabricValue;

  readonly actualType: JSONSchemaTypes | null;
  readonly valueIsRecord: boolean;

  /** The schemas the links of the chain carried (`LinkProbe.linkSchemas`). */
  readonly linkSchemas: readonly JSONSchema[];
};

/**
 * An element of an array a schema traversal walks (`ArrayWalk`), where the
 * walk paused, with what the element's traversal takes up.
 */
type PausedArrayElement = {
  readonly index: number;
  readonly curDoc: IMemorySpaceValueAttestation;
  readonly curSelector: SchemaPathSelector;
  readonly missesBefore: number;
  readonly referenceOnly: Disposable | undefined;

  /** The rest of the element's traversal. */
  readonly steps: Traversal;
};

/**
 * A schema traversal of an array's elements (`#traverseArrayWithSchema()`),
 * which pauses at each element whose value takes a traversal of its own.
 */
type ArrayWalk = {
  readonly doc: IMemorySpaceValueAttestation;
  readonly newLink: NormalizedFullLink;
  readonly newValue: FabricValue[];
  readonly inclusion: Disposable;
  readonly docArray: readonly FabricValue[];
  readonly arrayObj: FabricValue[];
  readonly directItems: JSONSchema | undefined;
  readonly settledSchema: JSONSchema;
  readonly preparedPlainLinks:
    | {
      readonly sourceAddresses: readonly IMemorySpaceValueAddress[];
      readonly targets: readonly ArrayItemLinkTarget[];
    }
    | undefined;
  preparedPlainLinkIndex: number;
  readonly crossingsMark: number | undefined;
  index: number;
  valid: boolean;
};

/**
 * An untyped walk of an array's or a record's elements (`traverseDAG()`),
 * paused at an element whose value takes a traversal of its own, the one at
 * `pausedAt`.
 */
type DAGWalk =
  & {
    readonly doc: IMemorySpaceValueAttestation;
    readonly defaultValue: FabricValue | undefined;
    readonly itemLink: NormalizedFullLink | undefined;
    readonly position: AttributingPosition | undefined;
    readonly key: string;
    readonly inclusion: Disposable;
    index: number;
    pausedAt: number;
  }
  & (
    | {
      readonly kind: "array";
      readonly values: readonly FabricValue[];
      readonly newValue: FabricValue[];
    }
    | {
      readonly kind: "record";
      readonly entries: readonly [string, FabricValue][];
      readonly results: [string, FabricValue][];
      readonly newValue: Record<string, FabricValue>;
    }
  );

/**
 * A traversal of a record's properties (`#traverseObjectWithSchema()`),
 * paused at a property whose value takes a traversal of its own, with what
 * that property's traversal takes up.
 */
type ObjectWalk = {
  readonly doc: IMemorySpaceValueAttestation;
  readonly schema: JSONSchemaObj;
  readonly newLink: NormalizedFullLink;
  readonly newValue: Record<string, FabricValue>;
  readonly inclusion: Disposable;
  readonly entries: [string, FabricValue][];
  index: number;
  readonly filteredObj: Record<string, FabricValue>;
  readonly rejectedOverMissingTarget: Set<string>;
  readonly directProperties: Record<string, JSONSchema> | undefined;
  readonly settledSchema: JSONSchema;
  propKey: string;
  missesBefore: number;
  referenceOnly: Disposable | undefined;
};

/**
 * A traversal of a position under one schema that `#beginBranch()` began, with
 * what `#endBranch()` restores when it ends. `result` is what the traversal
 * returns without traversing the position, when it does.
 */
type Branch = {
  beginsPosition: boolean;
  outerPositionDepth: number;
  outerRounds: PositionRounds | undefined;
  memo: Map<string, TraverseResult<FabricValue>>;
  crossingsMark: number | undefined;
  position: AttributingPosition | undefined;
  memoKey: string;
  depth: number;
  outerProvisional: boolean;
  inProgressDepth: number | undefined;
  result: TraverseResult<FabricValue> | undefined;
};

/**
 * How many positions deep a traversal runs a position it reaches within its
 * own steps (`yield*`) before handing it to `#runTraversal()` instead
 * (`yield`). Running it within saves suspending the traversal that reached
 * it; handing it over keeps the JavaScript stack a traversal takes bounded,
 * however deep the data is.
 */
const NATIVE_DEPTH = 64;

/**
 * Whether a traversal run in slices is to pause where it stands
 * (`SchemaObjectTraverser.traverseInSlices()`), asked each time the
 * traversal hands a position over.
 */
export type TraversalPause = () => boolean;

/** Schema memo cache shared across SchemaObjectTraverser instances within a query */
export type SchemaMemo = Map<string, TraverseResult<FabricValue>>;

/** Create a shared memo cache to pass to multiple SchemaObjectTraverser instances */
export function createSchemaMemo(): SchemaMemo {
  return new Map();
}

// The single-identity tripwire on shared schema memos (key-vocabulary.md
// §5's identity-bound invariant, OW10): `schemaMemoAddressKey` has no
// identity component, so ONE memo instance may only ever be traversed
// under ONE identity — schema narrowing memoized under one principal's
// traversal would otherwise leak into another's (value-bleed). Every
// sharing scope today is single-identity by construction
// (the query path shares a memo only within one evaluation); this guard
// is what keeps a future sharing change from silently becoming value-bleed
// rather than a loud error. Bindings live in a side table so the memo type
// stays a plain Map.
const schemaMemoIdentityBindings = new WeakMap<SchemaMemo, string>();

const schemaMemoIdentityKey = (identity: ScopeKeyIdentity): string =>
  // Injective over the pair: JSON escapes every delimiter, and `null`
  // keeps an ABSENT component distinct from an empty string. A raw
  // `\0`-joined key let two DISTINCT identities collide (a NUL inside a
  // segment; undefined vs ""), and a collision here is exactly the
  // cross-identity sharing this tripwire exists to make loud.
  JSON.stringify([identity.principal ?? null, identity.sessionId ?? null]);

/**
 * Bind a shared schema memo to the traversing identity, or throw if it
 * was already bound to a DIFFERENT one. Called at the one choke point
 * where a shared memo meets a traversal (the SchemaObjectTraverser
 * constructor), so no cross-identity sharing path can exist without
 * tripping it.
 */
export function assertSchemaMemoIdentity(
  memo: SchemaMemo,
  identity: ScopeKeyIdentity,
): void {
  const key = schemaMemoIdentityKey(identity);
  const bound = schemaMemoIdentityBindings.get(memo);
  if (bound === undefined) {
    schemaMemoIdentityBindings.set(memo, key);
    return;
  }
  if (bound !== key) {
    throw new Error(
      "shared schema memo traversed under a second identity — sharing " +
        "one memo across identities is FORBIDDEN (value-bleed; " +
        "key-vocabulary.md §5's identity-bound invariant)",
    );
  }
}

/**
 * The rounds in which the traversal that began a position reaches a fixed
 * point, from the first combinator branch that comes back to a traversal of the
 * position still in progress.
 */
interface PositionRounds {
  /**
   * What a branch that comes back to a traversal takes in its place, by memo
   * key: that traversal's result in the latest round that reached it. A
   * traversal with none is taken as no match.
   */
  readonly standIns: Map<string, TraverseResult<FabricValue>>;

  /**
   * The results of the current round that took something in place of a
   * traversal, by memo key. A traversal reached again in the round takes its
   * result from here.
   */
  readonly results: Map<string, TraverseResult<FabricValue>>;

  /** The memo keys of the traversals a branch came back to in the round. */
  readonly cameBack: Set<string>;
}

/** Whether `result` is a match, `undefined` standing for no match. */
function isMatch(result: TraverseResult<FabricValue> | undefined): boolean {
  return result !== undefined && result.error === undefined;
}

/**
 * The document an ordinary array-item link names: one in the source's space
 * and scope, read at its root.
 */
type ArrayItemLinkTarget = IMemorySpaceValueAddress & { scope: CellScope };

export class SchemaObjectTraverser<V extends FabricValue>
  extends BaseObjectTraverser {
  #sharedSchemaMemo?: SchemaMemo;

  constructor(
    tx: IExtendedStorageTransaction,
    selector: SchemaPathSelector = DEFAULT_SELECTOR,
    context: TraversalContext,
    objectCreator?: IObjectCreator<V>,
    sharedSchemaMemo?: SchemaMemo,
  ) {
    super(tx, selector, context, objectCreator);
    if (sharedSchemaMemo !== undefined) {
      // OW10: a shared memo binds to its first traversal's identity and
      // refuses any other (value-bleed tripwire — see
      // assertSchemaMemoIdentity).
      assertSchemaMemoIdentity(sharedSchemaMemo, context.scopeKeyIdentity);
    }
    this.#sharedSchemaMemo = sharedSchemaMemo;
  }

  // Traversal stats counters
  traverseWithSchemaCalls = 0;
  traversePointerCalls = 0;
  traverseArrayCalls = 0;
  traverseObjectCalls = 0;
  override traverseDAGCalls = 0;
  anyOfBranches = 0;
  anyOfFastRejects = 0;
  anyOfPropertyMerges = 0;
  override getDocAtPathCalls = 0;
  #nativeDepthHandoffs = 0;
  // Track per-doc visit counts and unique paths
  #docVisits = new Map<string, number>();
  #uniquePaths = new Set<string>();

  /**
   * Whether diagnostics are on, read once per traversal, so one traversal
   * collects and reports the same way throughout.
   */
  #diagnostics = traverseDiagnosticsEnabled();

  #maxDepth = 0;
  #currentDepth = 0;

  /**
   * Memoization cache for `traverseWithSchema()`: key → result, scoped to one
   * `traverse()` call and cleared at the start of each. The query path may
   * instead use `sharedSchemaMemo`, which persists across the `traverse()`
   * calls of one `selectSchema` query; the read path never does, because its
   * entries are only sound within the traversal that made them.
   */
  #schemaMemo = new Map<
    string,
    TraverseResult<FabricValue>
  >();

  /**
   * The branches in progress (`#beginBranch()`), innermost last, followed by
   * those kept for the branches begun next.
   */
  #branches: Branch[] = [];
  #branchCount = 0;

  /** The traversals in progress, by memo key, each with the depth it runs at. */
  #inProgress = new Map<string, number>();

  /**
   * Depth of the traversal that began the position being evaluated. Every
   * traversal below it, down to the current one, is a combinator branch
   * evaluating that position's value at that position's address under another
   * of its schemas; `traverseWithSchema()` begins a new position.
   */
  #positionDepth = 0;

  /**
   * The rounds of the position being evaluated, once a branch has come back to
   * one of its traversals.
   */
  #rounds: PositionRounds | undefined;

  /**
   * Whether the traversal being evaluated has taken, itself or through a
   * traversal below it, a result that holds only for the current round of its
   * position. Such a result is returned but not memoized.
   */
  #provisional = false;

  /**
   * Whether an `anyOf` is narrowed by a value the walk reaches rather than
   * finds at the position: the value a link there resolves to
   * (`#linkedBranchMatches()`), and the value behind a handle the walk goes
   * through (`#holdsCellsToShape`).
   */
  #narrowsReachedValues = true;

  schemaMemoHits = 0;

  /**
   * Whether an `anyOf` is narrowed by the value a link resolves to and by
   * the value behind a handle, which a test turns off to compare a walk with
   * one that traverses such a value under every option.
   */
  get accessForTestingOnly(): { narrowsReachedValues: boolean } {
    // deno-lint-ignore no-this-alias
    const outerThis = this;
    return {
      get narrowsReachedValues() {
        return outerThis.#narrowsReachedValues;
      },
      set narrowsReachedValues(value) {
        outerThis.#narrowsReachedValues = value;
      },
    };
  }

  /**
   * How many traversals of a position this traversal ran from
   * `#runTraversal()`'s stack rather than within the traversal that reached
   * them. A traversal hands one over only while `NATIVE_DEPTH` or more
   * positions are in progress. Once one does, the shallower positions
   * waiting on it resume while that many are still in progress, so they are
   * handed over and counted too. The count is zero for a traversal that never reaches that
   * depth, and rises with the depth of the data past it. A schema that takes
   * more than one position for each level of the data, such as a recursive
   * union, reaches that depth at a shallower level of the data.
   */
  get nativeDepthHandoffs(): number {
    return this.#nativeDepthHandoffs;
  }

  get #activeMemo(): Map<
    string,
    TraverseResult<FabricValue>
  > {
    return this.#sharedSchemaMemo ?? this.#schemaMemo;
  }

  protected override traverseLinkedDoc(
    doc: IMemorySpaceValueAttestation,
    linkSchema: JSONSchema | undefined,
    defaultValue: FabricValue,
    itemLink: NormalizedFullLink | undefined,
  ): TraverseResult<FabricValue> | { readonly steps: Traversal } {
    if (
      linkSchema !== undefined &&
      !ContextualFlowControl.isTrueSchema(linkSchema)
    ) {
      const position = this.#traversePosition(doc, linkSchema, itemLink, true);
      return "steps" in position
        ? { steps: this.#linkedDocSteps(position.steps, linkSchema) }
        : this.#linkedDocValue(position, linkSchema);
    }
    return this.traverseDAG(doc, defaultValue, itemLink);
  }

  /** `traverseLinkedDoc()`'s value for the traversal `steps`. */
  *#linkedDocSteps(
    steps: Traversal,
    linkSchema: JSONSchema,
  ): Traversal {
    return this.#linkedDocValue(
      this.#currentDepth < NATIVE_DEPTH ? yield* steps : yield steps,
      linkSchema,
    );
  }

  /**
   * `traverseLinkedDoc()`'s value for `result`, a traversal under the link's
   * own schema: what it traversed to, or `null` where it did not match.
   */
  #linkedDocValue(
    result: TraverseResult<FabricValue>,
    linkSchema: JSONSchema,
  ): TraverseResult<FabricValue> {
    if (result.error !== undefined) {
      logger.debug(
        "traverse",
        () => [
          "traverseLinkedDoc schema traversal failed, link schema:",
          linkSchema,
          result.error,
        ],
      );
      return { ok: null };
    }
    return result;
  }

  override traverse(
    doc: IMemorySpaceValueAttestation,
    link?: NormalizedFullLink,
  ): TraverseResult<FabricValue> {
    // No-op unless CF_TRAVERSE_CAPTURE is recording a fixture.
    recordTraverseInvocation(
      doc,
      this.selector,
      link,
      this.context,
      this.#sharedSchemaMemo,
    );
    // Reset per-traverse stats (but NOT the shared memo)
    this.traverseWithSchemaCalls = 0;
    this.traversePointerCalls = 0;
    this.traverseArrayCalls = 0;
    this.traverseObjectCalls = 0;
    this.traverseDAGCalls = 0;
    this.anyOfBranches = 0;
    this.anyOfFastRejects = 0;
    this.anyOfPropertyMerges = 0;
    this.getDocAtPathCalls = 0;
    this.#nativeDepthHandoffs = 0;
    this.#docVisits.clear();
    this.#uniquePaths.clear();
    this.#diagnostics = traverseDiagnosticsEnabled();
    this.#maxDepth = 0;
    this.#currentDepth = 0;
    this.schemaMemoHits = 0;
    // The private memo is per-traversal on both paths — the read path holds
    // its entries there precisely because they must not outlive the
    // traversal that recorded their reads — so it is cleared unconditionally.
    // The shared one belongs to the query and is left alone.
    this.#schemaMemo.clear();
    // A selector schema carrying external refs needs its schema documents
    // loaded before traversal resolves against them; a selector whose
    // closure this space does not hold selects nothing (the delivery
    // guarantee). The loader's reads are tracked, so arrival re-runs this.
    const selectorCollected = loadExternalSchemaDocs(
      this.tx,
      doc.address,
      this.selector.schema,
      this.context,
    );
    // Reset MapSet deepEqual counters
    this.schemaTracker.deepEqualCalls = 0;
    this.schemaTracker.deepEqualMs = 0;

    const startedAt = performance.now();
    let outcome = "threw";
    let rv: TraverseResult<FabricValue>;
    let elapsed: number;
    try {
      {
        const key = getTrackerKey(doc.address, this.context.scopeKeyIdentity);
        const interned = internPathSelector(this.selector);
        this.schemaTracker.add(key, interned);
        this.context.onTrackedDoc?.(
          key,
          interned,
          this.context.trackedReferrer,
          "walked",
        );
      }
      // Flag the top level read of doc for the scheduler.
      this.tx.readOrThrow(doc.address, READ_NON_RECURSIVE_FOR_SCHEDULING);
      rv = selectorCollected
        ? this.traverseWithSelector(doc, this.selector, link)
        : fail<FabricValue>(TRAVERSE_FAILURES.schemaRefResolution);
      outcome = rv.error === undefined ? "ok" : "failed";
    } finally {
      elapsed = logger.timeDetailed(
        () =>
          JSON.stringify({
            doc: getTrackerKey(doc.address, this.context.scopeKeyIdentity),
            path: this.selector.path,
            schema: hashSchema(this.selector.schema),
            schemaCalls: this.traverseWithSchemaCalls,
            memoHits: this.schemaMemoHits,
            outcome,
          }),
        startedAt,
        "traverse",
      );
    }
    const { error } = rv;
    this.maybeReportSlowTraverse(elapsed, doc);
    if (error !== undefined) {
      // This helps track down mismatched schemas, but may be fine
      logger.debug("traverse", () => [
        "Call to traverse failed validation",
        doc,
        toIndentedDebugString(this.selector?.schema),
        this.#getDebugValue(doc),
      ]);
    }
    return rv;
  }

  /**
   * Logs the stats of a traversal that ran longer than `SLOW_TRAVERSE_MS`.
   *
   * The threshold is tested here rather than at the call site, and the call
   * site invokes this unconditionally, so that every line in the traversal
   * path runs on every traversal regardless of how long it took. A test then
   * reaches the report body by passing an `elapsed` over the threshold — see
   * `SLOW_TRAVERSE_MS` for why that matters. `topDocs` reports real counts
   * only under `CF_TRAVERSE_DIAGNOSTICS=1`, which is what populates
   * `#docVisits`.
   */
  maybeReportSlowTraverse(
    elapsed: number,
    doc: IMemorySpaceValueAttestation,
  ): void {
    if (elapsed <= SLOW_TRAVERSE_MS) return;
    // Find top visited docs
    const topDocs = [...this.#docVisits.entries()]
      .sort((a, b) => b[1] - a[1])
      .slice(0, 5)
      .map(([id, count]) => `${id.slice(0, 20)}..=${count}`)
      .join(" ");
    logger.warn("slow-traverse", () => [
      `${elapsed.toFixed(0)}ms`,
      `doc=${doc.address.id}/${doc.address.type}`,
      `trackerKeys=${this.schemaTracker.size}`,
      `trackerVals=${this.schemaTracker.totalValues}`,
      `traverseSchema=${this.traverseWithSchemaCalls}`,
      `traversePtr=${this.traversePointerCalls}`,
      `traverseArr=${this.traverseArrayCalls}`,
      `traverseObj=${this.traverseObjectCalls}`,
      `traverseDAG=${this.traverseDAGCalls}`,
      `anyOfBranches=${this.anyOfBranches}`,
      `anyOfFastRejects=${this.anyOfFastRejects}`,
      `anyOfPropertyMerges=${this.anyOfPropertyMerges}`,
      `getDocAtPath=${this.getDocAtPathCalls}`,
      `nativeDepthHandoffs=${this.#nativeDepthHandoffs}`,
      `dagMemo=${this.dagMemo.size}`,
      `uniqueDocs=${this.#docVisits.size}`,
      `uniquePaths=${this.#uniquePaths.size}`,
      `maxDepth=${this.#maxDepth}`,
      `schemaMemo=${this.#activeMemo.size}`,
      `schemaMemoHits=${this.schemaMemoHits}`,
      this.#diagnostics
        ? `topDocs=${topDocs}`
        : "topDocs=n/a (set CF_TRAVERSE_DIAGNOSTICS=1)",
    ]);
  }

  /**
   * Traverse the specified doc with the selector.
   * The selector should have been re-rooted if needed to be relative to the
   * specified doc. This generally means that its path starts with value.
   * The selector must have a valid (defined) schema
   * Once we've gotten the path of our doc to match the path of our selector,
   * we can call traverseWithSchema instead.
   */
  traverseWithSelector(
    doc: IMemorySpaceValueAttestation,
    selector: SchemaPathSelector,
    link?: NormalizedFullLink,
  ): TraverseResult<FabricValue> {
    const position = this.#traverseSelectorPosition(doc, selector, link);
    return "steps" in position ? this.#runTraversal(position.steps) : position;
  }

  /**
   * Runs `traversal` to its result. The traversals waiting on the result of
   * another are held in a stack here rather than on the JavaScript stack, so
   * the traversal's own recursion takes no JavaScript stack for each level of
   * the data: a chain of documents each linking to the next, or a value nested
   * far deeper than the stack would hold if each level took stack frames of
   * its own. They run in the order nested calls would, and an exception
   * propagates through each waiting traversal as it would through nested
   * calls. A traversal yields another only while `NATIVE_DEPTH` or more
   * positions are in progress, and `nativeDepthHandoffs` counts each one it
   * yields.
   */
  #runTraversal(traversal: Traversal): TraverseResult<FabricValue> {
    let waiting: Traversal[] | undefined;
    let current = traversal;
    let resumeWith: TraverseResult<FabricValue> | undefined;
    let thrown: { error: unknown } | undefined;
    for (;;) {
      let step: IteratorResult<Traversal, TraverseResult<FabricValue>>;
      try {
        // A traversal starts with `next()`, and resumes with its child's result.
        step = thrown !== undefined
          ? current.throw(thrown.error)
          : resumeWith === undefined
          ? current.next()
          : current.next(resumeWith);
      } catch (error) {
        const caller = waiting?.pop();
        if (caller === undefined) throw error;
        current = caller;
        resumeWith = undefined;
        thrown = { error };
        continue;
      }
      thrown = undefined;
      if (step.done) {
        const caller = waiting?.pop();
        if (caller === undefined) return step.value;
        current = caller;
        resumeWith = step.value;
      } else {
        (waiting ??= []).push(current);
        this.#nativeDepthHandoffs++;
        current = step.value;
        resumeWith = undefined;
      }
    }
  }

  /**
   * Like `traverse()`, except that it runs the traversal in slices: it yields
   * wherever `pause()` returns `true` as the traversal hands a position
   * over, and continues from there when resumed.
   *
   * Every position that takes a traversal of its own is handed over, as one
   * `NATIVE_DEPTH` positions deep is in `traverse()`, so `pause()` is asked
   * at each of them and `nativeDepthHandoffs` counts them all. What the
   * traversal records and returns is what `traverse()` records and returns.
   * A position `traverse()` would run under a plain schema plan is traversed
   * in general instead.
   *
   * Between slices the traversal holds its place in this instance, in its
   * context, and in its transaction, so nothing else may use any of them
   * until it has run to its end. A caller that gives the traversal up calls
   * `return()`, which ends each position still in progress.
   */
  *traverseInSlices(
    doc: IMemorySpaceValueAttestation,
    pause: TraversalPause,
    link?: NormalizedFullLink,
  ): Generator<void, TraverseResult<FabricValue>, void> {
    recordTraverseInvocation(
      doc,
      this.selector,
      link,
      this.context,
      this.#sharedSchemaMemo,
    );
    this.traverseWithSchemaCalls = 0;
    this.traversePointerCalls = 0;
    this.traverseArrayCalls = 0;
    this.traverseObjectCalls = 0;
    this.traverseDAGCalls = 0;
    this.anyOfBranches = 0;
    this.anyOfFastRejects = 0;
    this.anyOfPropertyMerges = 0;
    this.getDocAtPathCalls = 0;
    this.#nativeDepthHandoffs = 0;
    this.#docVisits.clear();
    this.#uniquePaths.clear();
    this.#diagnostics = traverseDiagnosticsEnabled();
    this.#maxDepth = 0;
    this.schemaMemoHits = 0;
    this.#schemaMemo.clear();
    const selectorCollected = loadExternalSchemaDocs(
      this.tx,
      doc.address,
      this.selector.schema,
      this.context,
    );
    this.schemaTracker.deepEqualCalls = 0;
    this.schemaTracker.deepEqualMs = 0;

    const key = getTrackerKey(doc.address, this.context.scopeKeyIdentity);
    const interned = internPathSelector(this.selector);
    this.schemaTracker.add(key, interned);
    this.context.onTrackedDoc?.(
      key,
      interned,
      this.context.trackedReferrer,
      "walked",
    );
    this.tx.readOrThrow(doc.address, READ_NON_RECURSIVE_FOR_SCHEDULING);
    if (!selectorCollected) {
      return fail<FabricValue>(TRAVERSE_FAILURES.schemaRefResolution);
    }

    // Counting from `NATIVE_DEPTH` is what has every position hand over.
    this.#currentDepth = NATIVE_DEPTH;
    this.beginHandingOverDAG();
    const clock = { startedAt: performance.now(), paused: 0 };
    let rv: TraverseResult<FabricValue>;
    try {
      const position = this.#traverseSelectorPosition(doc, this.selector, link);
      rv = "steps" in position
        ? yield* this.#runTraversalInSlices(position.steps, pause, clock)
        : position;
    } finally {
      this.endHandingOverDAG();
      this.#currentDepth = 0;
      this.#maxDepth = Math.max(0, this.#maxDepth - NATIVE_DEPTH);
    }
    this.maybeReportSlowTraverse(
      performance.now() - clock.startedAt - clock.paused,
      doc,
    );
    return rv;
  }

  /**
   * Like `#runTraversal()`, except that it yields wherever `pause()` returns
   * `true` as `traversal` hands a position over, adding the time until it is
   * resumed to `clock.paused`. Given up by `return()` or `throw()` while it
   * waits, it ends each traversal still waiting, innermost first.
   */
  *#runTraversalInSlices(
    traversal: Traversal,
    pause: TraversalPause,
    clock: { paused: number },
  ): Generator<void, TraverseResult<FabricValue>, void> {
    const waiting: Traversal[] = [];
    let current = traversal;
    let resumeWith: TraverseResult<FabricValue> | undefined;
    let thrown: { error: unknown } | undefined;
    let settled = false;
    try {
      for (;;) {
        let step: IteratorResult<Traversal, TraverseResult<FabricValue>>;
        try {
          step = thrown !== undefined
            ? current.throw(thrown.error)
            : resumeWith === undefined
            ? current.next()
            : current.next(resumeWith);
        } catch (error) {
          const caller = waiting.pop();
          if (caller === undefined) {
            settled = true;
            throw error;
          }
          current = caller;
          resumeWith = undefined;
          thrown = { error };
          continue;
        }
        thrown = undefined;
        if (step.done) {
          const caller = waiting.pop();
          if (caller === undefined) {
            settled = true;
            return step.value;
          }
          current = caller;
          resumeWith = step.value;
        } else {
          waiting.push(current);
          this.#nativeDepthHandoffs++;
          current = step.value;
          resumeWith = undefined;
          if (pause()) {
            const pausedAt = performance.now();
            yield;
            clock.paused += performance.now() - pausedAt;
          }
        }
      }
    } finally {
      if (!settled) {
        // The traversal handed over last has not begun, and ends as it is.
        for (
          let ending = waiting.pop();
          ending !== undefined;
          ending = waiting.pop()
        ) {
          // The value given to `return()` is one nothing reads.
          ending.return({ ok: null });
        }
      }
    }
  }

  /**
   * Traverses the doc with the specified schema. Generally handles `anyOf`.
   *
   * Our doc parameter has been read in nonRecursive mode.
   *
   * @param doc
   * @param schema
   * @param link optional top level link information that we may need to
   *   pass to the object creator later
   * @returns the traversed value, wrapped in a Result object, or an error if
   *   the doc does not match the schema
   */
  traverseWithSchema(
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchema,
    link?: NormalizedFullLink,
  ): TraverseResult<FabricValue> {
    const position = this.#traversePosition(doc, schema, link, true);
    return "steps" in position ? this.#runTraversal(position.steps) : position;
  }

  /**
   * Traverses `doc` under `schema`, as a position of its own when
   * `beginsPosition` is set, and otherwise as a combinator branch of the
   * position being evaluated: that position's value, taken under another of
   * its schemas. A branch that comes back to a traversal of the same position
   * still in progress has read nothing that traversal has not, so it stands
   * for that traversal's own result, which the traversal that began the
   * position reaches in rounds (see `#settleRounds()`).
   *
   * It goes as far as it can without a traversal of its own, and returns the
   * result, or, where the value holds something that takes one, `steps`: the
   * rest of the traversal, which ends the position. A primitive value has
   * nothing below it but the same value under other schemas, as deep as the
   * schema and no deeper, so for one it always returns the result.
   */
  #traversePosition(
    doc: IMemorySpaceValueAttestation & { readonly value: Primitive },
    schema: JSONSchema,
    link: NormalizedFullLink | undefined,
    beginsPosition: boolean,
  ): TraverseResult<FabricValue>;
  #traversePosition(
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchema,
    link: NormalizedFullLink | undefined,
    beginsPosition: boolean,
  ): TraverseResult<FabricValue> | { readonly steps: Traversal };
  #traversePosition(
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchema,
    link: NormalizedFullLink | undefined,
    beginsPosition: boolean,
  ): TraverseResult<FabricValue> | { readonly steps: Traversal } {
    const branch = this.#beginBranch(doc, schema, link, beginsPosition);
    let handedOver = false;
    try {
      if (branch.result !== undefined) return branch.result;
      const inner = this.#traverseWithSchemaInner(doc, schema, link);
      if ("steps" in inner && !isPrimitive(doc.value)) {
        handedOver = true;
        return {
          steps: this.#finishPosition(branch, doc, schema, link, inner.steps),
        };
      }
      let result = "steps" in inner ? this.#runTraversal(inner.steps) : inner;
      if (branch.depth === this.#positionDepth && this.#rounds !== undefined) {
        result = this.#runTraversal(
          this.#settleRounds(
            doc,
            schema,
            link,
            branch.memoKey,
            branch.crossingsMark,
            result,
          ),
        );
        this.#provisional = false;
      }
      this.#memoizeBranch(branch, result);
      return result;
    } finally {
      if (!handedOver) this.#endBranch(branch);
    }
  }

  /** The rest of `#traversePosition()`'s traversal of `branch`, `steps`. */
  *#finishPosition(
    branch: Branch,
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchema,
    link: NormalizedFullLink | undefined,
    steps: Traversal,
  ): Traversal {
    try {
      let result = yield* steps;
      if (branch.depth === this.#positionDepth && this.#rounds !== undefined) {
        result = yield* this.#settleRounds(
          doc,
          schema,
          link,
          branch.memoKey,
          branch.crossingsMark,
          result,
        );
        this.#provisional = false;
      }
      this.#memoizeBranch(branch, result);
      return result;
    } finally {
      this.#endBranch(branch);
    }
  }

  /**
   * `#traversePosition()` for `doc` reached under `selector`, as
   * `traverseWithSelector()` takes it.
   */
  #traverseSelectorPosition(
    doc: IMemorySpaceValueAttestation,
    selector: SchemaPathSelector,
    link: NormalizedFullLink | undefined,
  ): TraverseResult<FabricValue> | { readonly steps: Traversal } {
    const docPath = doc.address.path;
    if (deepEqual(docPath, selector.path)) {
      return this.#traversePosition(doc, selector.schema!, link, true);
    } else if (docPath.length > selector.path.length) {
      throw new Error("Doc path should never exceed selector path");
    } else if (
      !deepEqual(docPath, selector.path.slice(0, docPath.length))
    ) {
      // There's a mismatch in the initial part, so this will not match
      logger.debug("traverse", () => ["path mismatch", docPath, selector.path]);
      return fail(TRAVERSE_FAILURES.pathMismatch);
    } else { // valuePath length < selector.path.length
      const [nextDoc, nextSelector] = this.getDocAtPath(
        doc,
        selector.path.slice(docPath.length),
        selector,
        "writeRedirect",
      );
      if (nextDoc.value === undefined) {
        // While this is technically acceptable, log it
        logger.debug("traverse", () => [
          "value is undefined",
          docPath,
          selector.path,
        ]);
        if (
          nextSelector?.schema === undefined ||
          SchemaObjectTraverser.hasAsCell(nextSelector.schema)
        ) {
          // If we don't have a schema, we don't allow undefined
          // If we have a schema with asCell, we can't create a cell for this,
          // since we can't follow all the write-redirect links.
          // In the future, getAtPath could be altered to convey whether we
          // found a valid undefined node, and we can handle this better, but
          // right now there's no way for that to happen.
          return fail(TRAVERSE_FAILURES.undefinedLink);
        } else {
          return this.#isValidType(nextSelector.schema, "undefined")
            ? { ok: this.#traversePrimitive(nextDoc, nextSelector.schema) }
            : fail(TRAVERSE_FAILURES.undefinedLink);
        }
      }
      // our link should point to the target of the last redirect
      link = getNormalizedLink(nextDoc.address, nextSelector?.schema);
      return this.#traversePosition(nextDoc, nextSelector!.schema!, link, true);
    }
  }

  /**
   * Begins the traversal of `doc` under `schema`, as a position of its own
   * when `beginsPosition` is set and as a combinator branch of the position
   * being evaluated otherwise. Where the traversal's result is already known,
   * as a memoized result or as what stands in for a branch that came back to
   * a traversal in progress, the returned branch holds it, and the position
   * is not traversed. `#endBranch()` ends the branch, whatever happens.
   */
  #beginBranch(
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchema,
    link: NormalizedFullLink | undefined,
    beginsPosition: boolean,
  ): Branch {
    // Branches begin and end in turn, so the one being begun is the only one
    // in progress at its place in the stack of branches, and takes the
    // branch last kept there over.
    const branch = this.#branches[this.#branchCount++] ??= {
      beginsPosition: false,
      outerPositionDepth: 0,
      outerRounds: undefined,
      memo: this.#schemaMemo,
      crossingsMark: undefined,
      position: undefined,
      memoKey: "",
      depth: 0,
      outerProvisional: false,
      inProgressDepth: undefined,
      result: undefined,
    };
    branch.beginsPosition = beginsPosition;
    branch.outerPositionDepth = this.#positionDepth;
    branch.outerRounds = this.#rounds;
    // Both paths memoize by doc address + schema. The read path adds the
    // link and what the route of link crossings contributes, the inputs its
    // object creator reads and the query path's ignores (see
    // schemaMemoLinkKey and LinkCrossingRoute.memoKey).
    //
    // A hit skips a subtree, and with it the scheduler reads and tracker
    // entries that subtree records. That is sound because a hit means this
    // exact key was already traversed IN THIS TRAVERSAL: the first visit
    // registered those reads, and registering the same addresses again adds
    // nothing to the transaction's read set. It is also why the read path
    // memoizes into `#schemaMemo` and never into a shared one — an entry
    // living past its traversal would answer a later traversal that never
    // recorded its reads, under a `TransformObjectCreator` whose base link
    // and CFC label view belong to a different materialization.
    branch.memo = this.traverseCells ? this.#activeMemo : this.#schemaMemo;
    branch.crossingsMark = undefined;
    branch.position = undefined;
    branch.memoKey = "";
    branch.depth = 0;
    branch.outerProvisional = false;
    branch.inProgressDepth = undefined;
    branch.result = undefined;
    if (beginsPosition) {
      this.#positionDepth = this.#currentDepth + 1;
      this.#rounds = undefined;
    }
    this.traverseWithSchemaCalls++;
    this.#currentDepth++;
    this.context.records?.positions.push({});
    let completed = false;
    try {
      branch.crossingsMark = markLinkCrossings(this.context);
      if (this.#currentDepth > this.#maxDepth) {
        this.#maxDepth = this.#currentDepth;
      }
      const docId = doc.address.id;
      if (this.#diagnostics) {
        // Per-visit doc/path tracking for the slow-traverse log; the string
        // building is too hot to leave on by default (see TRAVERSE_DIAGNOSTICS).
        this.#docVisits.set(docId, (this.#docVisits.get(docId) ?? 0) + 1);
        this.#uniquePaths.add(docId + "/" + doc.address.path.join("/"));
      }
      // A walk that attributes by record keeps with each result what the
      // position attributed, and a hit makes it again for the record now
      // traversing the position, or traverses it when it cannot.
      const position = branch.position = attributingPosition(
        this.context,
        branch.memo,
        doc,
      );
      const memoKey = branch.memoKey = (this.traverseCells
        ? schemaMemoAddressKey(doc.address) + "|" + hashSchema(schema)
        : schemaMemoAddressKey(doc.address) + "|" + hashSchema(schema) + "|" +
          schemaMemoLinkKey(link) + "|" + linkCrossingsMemoKey(this.context)) +
        memoInstanceKey(position);
      const cached = branch.memo.get(memoKey);
      if (cached !== undefined && replayed(position, memoKey)) {
        this.schemaMemoHits++;
        branch.result = cached;
        completed = true;
        return branch;
      }
      // A key in progress at an outer position has been reached again through
      // a descent or a link, where the cycle tracker handles the re-entry;
      // only a key in progress at this position is a branch coming back to
      // itself.
      const inProgressDepth = this.#inProgress.get(memoKey);
      if (
        inProgressDepth !== undefined && inProgressDepth >= this.#positionDepth
      ) {
        const rounds = this.#rounds ??= {
          standIns: new Map(),
          results: new Map(),
          cameBack: new Set(),
        };
        rounds.cameBack.add(memoKey);
        this.#provisional = true;
        branch.result = rounds.standIns.get(memoKey) ??
          fail(TRAVERSE_FAILURES.branchCycle);
        completed = true;
        return branch;
      }
      const roundResult = this.#rounds?.results.get(memoKey);
      if (roundResult !== undefined) {
        this.#provisional = true;
        branch.result = roundResult;
        completed = true;
        return branch;
      }
      branch.depth = this.#currentDepth;
      branch.outerProvisional = this.#provisional;
      branch.inProgressDepth = inProgressDepth;
      this.#provisional = false;
      this.#inProgress.set(memoKey, branch.depth);
      completed = true;
      return branch;
    } finally {
      if (!completed) this.#endBranch(branch);
    }
  }

  /**
   * Keeps `result` as the result of `branch`'s traversal: memoized, or, where
   * it holds only for the current round of its position, for that round.
   */
  #memoizeBranch(branch: Branch, result: TraverseResult<FabricValue>): void {
    if (this.#provisional) {
      this.#rounds!.results.set(branch.memoKey, result);
    } else {
      branch.memo.set(branch.memoKey, result);
      memoized(branch.position, branch.memoKey);
    }
  }

  /** Ends `branch`, restoring what `#beginBranch()` changed. */
  #endBranch(branch: Branch): void {
    if (branch.depth !== 0) {
      if (branch.inProgressDepth === undefined) {
        this.#inProgress.delete(branch.memoKey);
      } else {
        this.#inProgress.set(branch.memoKey, branch.inProgressDepth);
      }
      this.#provisional ||= branch.outerProvisional;
    }
    closePosition(branch.position);
    this.context.records?.positions.pop();
    this.#currentDepth--;
    restoreLinkCrossings(this.context, branch.crossingsMark);
    if (branch.beginsPosition) {
      this.#positionDepth = branch.outerPositionDepth;
      this.#rounds = branch.outerRounds;
    }
    // A kept branch holds on to nothing of the traversal it ended.
    branch.outerRounds = undefined;
    branch.position = undefined;
    branch.result = undefined;
    this.#branchCount--;
  }

  /**
   * Runs the traversal that began the position until it reaches a fixed point,
   * given `result` from its first round, and returns its result there.
   *
   * The first round takes every branch that comes back as no match. Each later
   * round takes, in place of a traversal a branch comes back to, that
   * traversal's result in the latest round that reached it, and a traversal
   * reached again within a round takes its result from earlier in the round,
   * so a round traverses each schema at the position once. Whether a branch
   * matches turns on the value and on whether what it stands for matched,
   * never on what that holds, since a combinator merges its matches without
   * checking them. Under `anyOf` and `allOf`, what stands for a match in place
   * of what stood for none can only turn no match into a match, so each round
   * matches everything the round before did. Once a round leaves no traversal
   * that a branch came back to matching where what stood in for it did not,
   * the next round would take the same branches. That round matches as the
   * schema unrolled does, and selects every property the unrolled schema
   * selects: every schema those branches reach was traversed in the round, so
   * what a branch standing in for one adds, the round has already selected.
   * `R = anyOf(A, allOf(R, B))` selects what `A` and `B` both select. Every
   * round before that one matches a traversal the rounds before it did not,
   * so the rounds number at most one more than the schemas at the position.
   *
   * Where two matching branches project one property differently, the merge
   * keeps the later branch's projection, and the round's own merges decide
   * which that is, which need not be the one an unrolling keeps. An unrolling
   * need not settle on one: `R = anyOf(A, S)` with `S = anyOf(B, R)`, where
   * `A` and `B` select different parts of one property, keeps `A`'s
   * projection unrolled to an odd depth and `B`'s to an even one.
   *
   * A `oneOf` can reject in one round what it accepted in the round before, and
   * so has no fixed point to reach; the round before the first such rejection
   * stands.
   */
  *#settleRounds(
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchema,
    link: NormalizedFullLink | undefined,
    memoKey: string,
    crossingsMark: number | undefined,
    result: TraverseResult<FabricValue>,
  ): Traversal {
    const rounds = this.#rounds!;
    let before = result;
    for (;;) {
      rounds.results.set(memoKey, result);
      for (const [key, found] of rounds.results) {
        if (isMatch(rounds.standIns.get(key)) && !isMatch(found)) {
          return before;
        }
      }
      let rose = false;
      for (const key of rounds.cameBack) {
        if (
          !isMatch(rounds.standIns.get(key)) && isMatch(rounds.results.get(key))
        ) {
          rose = true;
          break;
        }
      }
      if (!rose) return result;
      for (const [key, found] of rounds.results) {
        rounds.standIns.set(key, found);
      }
      rounds.results.clear();
      rounds.cameBack.clear();
      before = result;
      this.#provisional = false;
      restoreLinkCrossings(this.context, crossingsMark);
      const inner = this.#traverseWithSchemaInner(doc, schema, link);
      result = "steps" in inner ? yield* inner.steps : inner;
    }
  }

  #traverseWithSchemaInner(
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchema,
    link?: NormalizedFullLink,
  ): TraverseResult<FabricValue> | {
    readonly steps: Traversal;
  } {
    // Track both the unresolved version of our schema (possibly with top
    // level $ref) and the resolved version.
    let resolved: JSONSchema | undefined = schema;
    if (isObjectOrArray(schema) && "$ref" in schema) {
      // Handle any top-level $ref in the schema
      resolved = resolveSchemaRefsCanonical(schema);
      if (resolved === undefined) {
        logger.warn(
          "traverse",
          () => ["Failed to resolve schema ref", schema],
        );
        return fail(TRAVERSE_FAILURES.schemaRefResolution);
      }
    }
    if (isObjectOrArray(resolved)) {
      if (
        doc.value === undefined && resolved.default !== undefined &&
        (resolved.anyOf || resolved.oneOf || resolved.allOf)
      ) {
        this.#noteDefaultOnAbsentValue(doc);
        return { ok: this.#applyDefault(doc, resolved) };
      }
      // There are a lot of valid logical schema flags, and we only handle
      // a very limited set here, with no support for combinations.
      if (
        resolved.anyOf || resolved.oneOf ||
        resolved.allOf !== undefined && resolved.allOf.length > 0
      ) {
        return this.#traverseCombinator(doc, resolved, link);
      }
      // If we have allOf: [], just ignore it and continue
      // TODO(@ubik2) -- maybe swap the schema to true
    }
    if (
      ContextualFlowControl.isTrueSchema(resolved) &&
      !SchemaObjectTraverser.hasAsCell(resolved)
    ) {
      const defaultValue = isObjectOrArray(resolved)
        ? resolved["default"]
        : undefined;
      // A value of true or {} means we match anything.
      // Resolve the rest of the doc, and return
      this.tx.read(doc.address, READ_FOR_SCHEDULING); // recursively read this doc
      if (!this.traverseCells && doc.value !== undefined) {
        // When not walking cells for scheduling, create a QueryResultProxy
        // directly instead of pre-traversing the DAG. TransformObjectCreator
        // ignores the pre-built value for true schemas anyway, so traversal
        // is wasted work. The proxy reads lazily from the tx on its own.
        // We don't do this when doc.value is undefined, so we can support
        // Cell.of, which essentially makes the initial value the default
        // value. Since the proxy system doesn't interact with the default
        // value system, we need to bypass that here.
        const effectiveLink = link ?? getNormalizedLink(doc.address, true);
        const proxy = this.objectCreator.createObject(
          { ...effectiveLink, schema: true },
          doc.value,
        );
        return { ok: proxy };
      }
      return this.traverseDAG(doc, defaultValue, link);
    } else if (
      ContextualFlowControl.isFalseSchema(resolved) &&
      !SchemaObjectTraverser.hasAsCell(resolved)
    ) {
      // This value rejects all objects - just return
      return fail(TRAVERSE_FAILURES.falseSchema);
    } else if (!isObjectOrArray(resolved)) {
      logger.warn(
        "traverse",
        () => ["Invalid schema is not an object", resolved],
      );
      throw new Error("Schema is neither boolean nor an object");
    }
    const schemaObj = resolved;
    const asCellValues = ContextualFlowControl.getAsCellValues(schemaObj);
    // Don't walk into opaque cells
    if (ContextualFlowControl.getAsCellKind(asCellValues.at(0)) === "opaque") {
      const newLink = link ?? getNormalizedLink(
        doc.address,
        schemaObj,
      );
      return { ok: this.objectCreator.createObject(newLink, doc.value) };
    }
    if (doc.value === undefined) {
      // If we have a default, annotate it and return it
      // Otherwise, return undefined
      const defaultValue = this.#applyDefault(doc, resolved);
      if (defaultValue !== undefined) this.#noteDefaultOnAbsentValue(doc);
      return (defaultValue !== undefined)
        ? { ok: defaultValue }
        : this.#isValidType(schemaObj, "undefined")
        ? { ok: this.#traversePrimitive(doc, schemaObj) }
        : fail(TRAVERSE_FAILURES.invalidType);
    }

    // An opaque (`type: "unknown"`) position answers presence and identity for
    // whatever is there, whatever shape it has: the declaration names a
    // reference rather than a value, so a stored string is as opaque as a
    // stored object, and one uniform answer is what lets a reader test,
    // compare and pass on any of them the same way. A link within the space
    // is exempt — it is followed first, because the reference is to what it
    // names and not to the link. A link into another space at a position
    // typed `unknown` alone is answered without being followed, by
    // `#traversePointerWithSchema()`, naming its target. Answering here
    // descends into nothing, so it is also not part of a cycle and registers
    // nothing with the tracker.
    const jsonType = getJsonType(doc.value);
    if (
      jsonType !== null && !isSigilLink(doc.value) &&
      this.#isValidType(schemaObj, jsonType) === TypeValidity.Unknown
    ) {
      const opaqueLink = link ?? getNormalizedLink(doc.address, schemaObj);
      return {
        ok: this.objectCreator.createOpaquePresence?.(opaqueLink) ??
          this.objectCreator.createObject(opaqueLink, undefined),
      };
    }

    if (doc.value === null) {
      return isPlainTypeSchema(schemaObj, "null") ||
          this.#isValidType(schemaObj, "null")
        ? { ok: this.#traversePrimitive(doc, schemaObj) }
        : fail(TRAVERSE_FAILURES.invalidType);
    } else if (isString(doc.value)) {
      return isPlainTypeSchema(schemaObj, "string") ||
          this.#isValidType(schemaObj, "string")
        ? { ok: this.#traversePrimitive(doc, schemaObj) }
        : fail(TRAVERSE_FAILURES.invalidType);
    } else if (typeof doc.value === "number") {
      // All numbers, including `NaN` and the infinities: they are
      // first-class stored values, so they project like any other number.
      return isPlainTypeSchema(schemaObj, "number") ||
          this.#isValidType(schemaObj, getJsonNumberType(doc.value))
        ? { ok: this.#traversePrimitive(doc, schemaObj) }
        : fail(TRAVERSE_FAILURES.invalidType);
    } else if (isBoolean(doc.value)) {
      return isPlainTypeSchema(schemaObj, "boolean") ||
          this.#isValidType(schemaObj, "boolean")
        ? { ok: this.#traversePrimitive(doc, schemaObj) }
        : fail(TRAVERSE_FAILURES.invalidType);
    } else if (typeof doc.value === "bigint") {
      // A `bigint` is an integer, so a `number` schema accepts it too, by
      // schemaTypeMatchesValueType's subtype rule.
      return isPlainTypeSchema(schemaObj, "integer") ||
          this.#isValidType(schemaObj, "integer")
        ? { ok: this.#traversePrimitive(doc, schemaObj) }
        : fail(TRAVERSE_FAILURES.invalidType);
    } else if (isSigilLink(doc.value)) {
      this.tx.read(doc.address, READ_FOR_SCHEDULING);
      // When traversing a pointer, use the unresolved schema, so we have
      // the same values in the schema tracker.
      return this.#traversePointerWithSchema(
        doc,
        parseLink(doc.value, doc.address),
        schema,
        link,
      );
    } else if (Array.isArray(doc.value)) {
      if (this.#isValidType(schemaObj, "array") === TypeValidity.False) {
        return fail(TRAVERSE_FAILURES.invalidType);
      }
      return this.#traverseArrayWithSchema(doc, schema, schemaObj, link);
    } else if (doc.value instanceof FabricPrimitive) {
      // An opaque leaf whose `typeof` is "object": this arm must precede the
      // record branch below, which would otherwise decompose it.
      // Type-validate against the primitive's specific type name (e.g.
      // "FabricBytes"); a schema saying "object" also accepts it via
      // schemaTypeMatchesValueType's subtype rule. Leaves are not
      // property-walked, but an object-typed schema's `required` keys must
      // exist on the instance (class accessors count — `FabricBytes.length`
      // satisfies `required: ["length"]`), mirroring the anyOf prefilters'
      // `in` checks.
      if (
        this.#isValidType(schemaObj, doc.value.schemaType) ===
          TypeValidity.False
      ) {
        return fail(TRAVERSE_FAILURES.invalidType);
      }
      if (opaqueLeafMissesRequired(schemaObj, doc.value)) {
        return fail(TRAVERSE_FAILURES.invalidObject);
      }
      return { ok: this.#traversePrimitive(doc, schemaObj) };
    } else if (doc.value instanceof FabricInstance) {
      // TODO(danfuzz): a `FabricInstance` (which can have model-visible
      // outgoing references) is not yet handled by schema traversal; correct
      // traversal descends it by its codec contents. Fail loudly until that
      // exists.
      throw new Error(
        `Cannot yet handle \`${doc.value.constructor.name}\` (a ` +
          "`FabricInstance`) in schema traversal.",
      );
    } else if (isObjectOrArray(doc.value)) {
      if (this.#isValidType(schemaObj, "object") === TypeValidity.False) {
        return fail(TRAVERSE_FAILURES.invalidType);
      }
      return this.#traverseObjectWithSchema(doc, schemaObj, link);
    }
    return fail(TRAVERSE_FAILURES.unexpectedDocValue);
  }

  /**
   * `#traverseWithSchemaInner()`'s traversal of `doc` under the options of
   * `resolved`'s combinator. It goes as far as it can without a traversal of
   * its own, and returns the result, or, where an option takes one, `steps`:
   * the rest of the traversal.
   */
  #traverseCombinator(
    doc: IMemorySpaceValueAttestation,
    resolved: JSONSchemaObj,
    link: NormalizedFullLink | undefined,
  ):
    | TraverseResult<FabricValue>
    | { readonly steps: Traversal } {
    const walk = this.#beginCombinator(doc, resolved, link);
    // Options traversed in place are traversed on the JavaScript stack, as
    // is what they traverse in place in turn, so only shallow ones are.
    if (this.#currentDepth >= NATIVE_DEPTH) {
      return { steps: this.#continueCombinator(walk, undefined) };
    }
    const pending = this.#walkCombinator(walk);
    return pending === undefined
      ? this.#finishCombinator(walk)
      : { steps: this.#continueCombinator(walk, pending) };
  }

  /** Begins the walk of `doc` under the options of `resolved`'s combinator. */
  #beginCombinator(
    doc: IMemorySpaceValueAttestation,
    resolved: JSONSchemaObj,
    link: NormalizedFullLink | undefined,
  ): CombinatorWalk {
    if (resolved.anyOf !== undefined && isInternedSchema(resolved)) {
      // Branch order, merges, and canBranchMatch's static derivations are
      // precomputed per schema identity; the inlined prefilter in
      // `#preparedBranchMatches()` is semantically identical to
      // canBranchMatch(merged, doc.value).
      return {
        kind: "preparedAnyOf",
        doc,
        resolved,
        link,
        index: 0,
        option: false,
        matches: [],
        options: prepareAnyOf(resolved, resolved.anyOf),
        valueIsLink: isSigilLink(doc.value),
        actualType: getJsonType(doc.value),
        valueIsRecord: isObjectOrArray(doc.value),
      };
    }
    // A non-interned `anyOf` takes the same path as `oneOf`: identity reuse is
    // not guaranteed (frozen schemas can be freshly minted per evaluation), so
    // the prepared form would be rebuilt per node - slower than this legacy
    // loop. Consider items without asCell or asStream first, since if we
    // aren't traversing cells, we consider them a match. `allOf` takes its
    // options in order.
    const kind = resolved.anyOf !== undefined
      ? "anyOf"
      : resolved.oneOf !== undefined
      ? "oneOf"
      : "allOf";
    const options = resolved.anyOf ?? resolved.oneOf;
    return {
      kind,
      doc,
      resolved,
      link,
      index: 0,
      option: false,
      matches: [],
      options: options === undefined ? resolved.allOf ?? [] : [
        ...options.filter((option) => !SchemaObjectTraverser.hasAsCell(option)),
        ...options.filter(SchemaObjectTraverser.hasAsCell),
      ],
      restSchema: combinatorRestSchema(resolved, kind),
    };
  }

  /**
   * Walks `walk`'s options from where it paused, and returns the rest of the
   * traversal of the next option that takes a traversal of its own, pausing
   * the walk there, or `undefined` once the walk is done.
   */
  #walkCombinator(walk: CombinatorWalk): Traversal | undefined {
    for (
      let schema = this.#nextBranch(walk);
      schema !== undefined;
      schema = this.#nextBranch(walk)
    ) {
      // TODO(@ubik2): do i need to merge the link schema?
      const position = this.#traversePosition(
        walk.doc,
        schema,
        walk.link,
        false,
      );
      if ("steps" in position) return position.steps;
      if (!this.#takeBranch(walk, position)) return undefined;
    }
    return undefined;
  }

  /** `#walkCombinator()`'s walk from where `walk` paused, at `pending`. */
  *#continueCombinator(
    walk: CombinatorWalk,
    pending: Traversal | undefined,
  ): Traversal {
    let next = pending ?? this.#walkCombinator(walk);
    while (next !== undefined) {
      const result = this.#currentDepth < NATIVE_DEPTH
        ? yield* next
        : yield next;
      next = this.#takeBranch(walk, result)
        ? this.#walkCombinator(walk)
        : undefined;
    }
    return this.#finishCombinator(walk);
  }

  /**
   * Advances `walk` to its next option the value can match, and returns the
   * schema to traverse the value under there, or `undefined` once there is
   * none.
   */
  #nextBranch(walk: CombinatorWalk): JSONSchema | undefined {
    while (walk.index < walk.options.length) {
      if (walk.kind === "preparedAnyOf") {
        const branch = walk.options[walk.index++];
        this.anyOfBranches++;
        if (branch.optionIsFalse) continue;
        if (!this.#preparedBranchMatches(walk, branch)) {
          this.anyOfFastRejects++;
          continue;
        }
        walk.option = branch.merged;
        return branch.merged;
      }
      const option = walk.options[walk.index++];
      if (walk.kind === "anyOf") this.anyOfBranches++;
      if (ContextualFlowControl.isFalseSchema(option)) {
        if (walk.kind !== "allOf") continue;
        logger.debug(
          "traverse",
          () => ["Encountered false in allOf", walk.resolved],
        );
        walk.failure = fail(TRAVERSE_FAILURES.falseAllOf);
        return undefined;
      }
      const mergedSchema = mergeSchemaOption(walk.restSchema, option);
      if (
        walk.kind === "anyOf" &&
        !(isSigilLink(walk.doc.value)
          ? this.#linkedBranchMatches(walk, mergedSchema, undefined)
          : canBranchMatch(
            mergedSchema,
            walk.doc.value,
            this.#holdsCellsToShape,
          ))
      ) {
        this.anyOfFastRejects++;
        continue;
      }
      walk.option = option;
      return mergedSchema;
    }
    return undefined;
  }

  /**
   * Whether an option that declares a handle is held to the shape it gives
   * the value behind the handle: only by a walk that traverses cells, which
   * goes through the handle where a read mints it.
   */
  get #holdsCellsToShape(): boolean {
    return this.traverseCells && this.#narrowsReachedValues;
  }

  /** Whether the value `walk` walks can match the prepared `branch`. */
  #preparedBranchMatches(
    walk: CombinatorWalk & { readonly kind: "preparedAnyOf" },
    branch: PreparedAnyOfBranch,
  ): boolean {
    if (branch.constant !== undefined) return branch.constant;
    // A handle that is minted rather than walked through matches any value,
    // and one walked through to no value is not judged by the absence: a
    // default the schema declares stands in for it.
    if (
      branch.hasAsCell &&
      !(this.#holdsCellsToShape && branch.throughCell &&
        walk.doc.value !== undefined)
    ) {
      return true;
    }
    return walk.valueIsLink
      ? this.#linkedBranchMatches(walk, branch.merged, branch)
      : preparedBranchAdmits(
        branch,
        walk.doc.value,
        walk.actualType,
        walk.valueIsRecord,
      );
  }

  /**
   * Whether the value the link `walk` walks resolves to can match the option
   * whose schema merges to `merged`, prepared as `prepared` where it is. An
   * option is held to that value only where traversing the link under it
   * comes to traverse the value: it matches whatever the link leads to where
   * it mints a handle from the link, where it caps the scope of the links it
   * follows, where the link leads into another space, where the option is
   * typed `unknown`, where the link's target is one the tracker already
   * covers for it, and where the link resolves to nothing (`#landingOf()`).
   * Only the last of those resolves the link.
   */
  #linkedBranchMatches(
    walk: CombinatorWalk,
    merged: JSONSchema,
    prepared: PreparedAnyOfBranch | undefined,
  ): boolean {
    if (!this.#narrowsReachedValues) return true;
    if (
      prepared === undefined && SchemaObjectTraverser.hasAsCell(merged) &&
      !(this.#holdsCellsToShape && followsThroughCell(merged))
    ) return true;
    if (
      prepared?.capsFollowScope ?? isCellScope(schemaFollowScopeCap(merged))
    ) return true;
    // Whatever keeps the option without the link's target is decided before
    // the link is resolved, so that an `anyOf` none of whose options follows
    // the link reads nothing of the target.
    const { doc } = walk;
    if (walk.pointerLink === undefined) {
      walk.pointerLink = parseLink(doc.value, doc.address) ?? null;
    }
    const { pointerLink } = walk;
    if (pointerLink === null || pointerLink.space !== doc.address.space) {
      return true;
    }
    // A position typed `unknown` answers for whatever value is there.
    if (isUnknownValueSchema(merged)) return true;
    // A link whose target the tracker covers for the option is not followed:
    // the option matches it as it stands.
    if (
      this.traverseCells && pointerLink.id !== doc.address.id &&
      this.isLinkedDocumentCovered(doc.address, pointerLink, {
        path: doc.address.path,
        schema: merged,
      })
    ) return true;
    const landing = this.#landingOf(walk, pointerLink);
    if (landing === null) return true;
    // The option's traversal lands under its schema combined with each
    // link's in turn, which is the option's own schema where no link
    // carries one.
    let landed = merged;
    for (const linkSchema of landing.linkSchemas) {
      landed = combineSchemaForLink(landed, linkSchema);
    }
    if (isUnknownValueSchema(landed)) return true;
    return prepared !== undefined && landed === merged
      ? preparedBranchAdmits(
        prepared,
        landing.value,
        landing.actualType,
        landing.valueIsRecord,
      )
      : canBranchMatch(landed, landing.value, this.#holdsCellsToShape);
  }

  /**
   * Resolves the link `walk` walks, once for all its options, and returns
   * the value it leads to, or `null` where the options cannot be narrowed by
   * that value: the link resolves to nothing, or a link of the chain crosses
   * into another space or is reached partway down a selector's path, where
   * the schema an option lands with is not its own combined with the links'.
   *
   * The link is followed under the whole `anyOf`, reading what the traversal
   * of any one option reads on its way to the target. Where the options are
   * narrowed, each document of the chain is recorded in the schema tracker
   * under the `anyOf`. That record is what keeps a rejected option's reach:
   * a walk of the target under it narrows again by whatever value the target
   * then holds. Its own reach now is that of the options traversed, so it
   * must not stand in for one of theirs: where the tracker's coverage decides
   * whether an option follows the link, the options are narrowed only if no
   * link carries a schema, which leaves every option's record apart from
   * the `anyOf`'s.
   */
  #landingOf(
    walk: CombinatorWalk,
    pointerLink: NormalizedFullLink,
  ): Landing | null {
    if (walk.landing !== undefined) return walk.landing;
    const { doc } = walk;
    const coverageDecides = this.traverseCells &&
      pointerLink.scope !== undefined;
    if (coverageDecides && pointerLink.schema !== undefined) {
      return walk.landing = null;
    }
    const probe: LinkProbe = { linkSchemas: [], plain: true, reached: [] };
    const mark = markLinkCrossings(this.context);
    let landed: IMemorySpaceValueAttestation;
    this.context.linkProbe = probe;
    try {
      this.tx.read(doc.address, READ_FOR_SCHEDULING);
      const [redirDoc, redirSelector] = this.getDocAtPath(
        doc,
        [],
        { path: doc.address.path, schema: walk.resolved },
        "writeRedirect",
      );
      [landed] = this.getDocAtPath(redirDoc, [], redirSelector);
    } finally {
      this.context.linkProbe = undefined;
      restoreLinkCrossings(this.context, mark);
    }
    const { value } = landed;
    if (
      !probe.plain || value === undefined || isSigilLink(value) ||
      coverageDecides && probe.linkSchemas.length > 0
    ) {
      return walk.landing = null;
    }
    for (const { key, selector, source } of probe.reached) {
      this.schemaTracker.add(key, selector);
      this.context.onTrackedDoc?.(key, selector, source, "walked");
    }
    return walk.landing = {
      value,
      actualType: getJsonType(value),
      valueIsRecord: isObjectOrArray(value),
      linkSchemas: probe.linkSchemas,
    };
  }

  /**
   * Takes `result` as the traversal of `walk`'s value under the option it is
   * at, and returns whether the walk goes on.
   */
  #takeBranch(
    walk: CombinatorWalk,
    result: TraverseResult<FabricValue>,
  ): boolean {
    if (result.error === undefined) {
      // We may just have a cell match, so the first match is what we
      // will return, but in this case, we still want to evaluate with
      // all the schema options, so we know to include all the potential
      // docs needed.
      walk.matches.push(result.ok);
      return true;
    }
    if (walk.kind !== "allOf") return true;
    // One of the allOf patterns failed to match
    logger.debug(
      "traverse",
      () => ["Failed entry in allOf", walk.doc, walk.option, walk.resolved],
    );
    walk.failure = { error: result.error };
    return false;
  }

  /** Ends `walk`, and returns what the value traversed to under it. */
  #finishCombinator(walk: CombinatorWalk): TraverseResult<FabricValue> {
    if (walk.failure !== undefined) return walk.failure;
    const { doc, resolved, matches } = walk;
    if (walk.kind === "oneOf") {
      if (matches.length === 1) {
        return { ok: matches[0] };
      }
      logger.info(
        "traverse",
        () => [
          matches.length === 0
            ? "No matching oneOf"
            : "Multiple matching oneOf",
          doc,
          walk.options,
          this.#getDebugValue(doc),
        ],
      );
      return fail(
        matches.length === 0
          ? TRAVERSE_FAILURES.noMatchingOneOf
          : TRAVERSE_FAILURES.multipleMatchingOneOf,
      );
    }
    const merged = this.objectCreator.mergeMatches(matches, resolved);
    if (walk.kind === "allOf") {
      return {
        ok: (merged ?? matches[matches.length - 1]) as Immutable<
          FabricValue
        >,
      };
    }
    if (matches.length > 0) {
      return { ok: merged };
    }
    // None of the anyOf patterns matched
    logger.info(
      "traverse",
      () => [
        "No matching anyOf",
        doc,
        walk.options,
        this.#getDebugValue(doc),
      ],
    );
    return fail(TRAVERSE_FAILURES.noMatchingAnyOf);
  }

  /**
   * Check whether the javascript type of the value matches the schema type
   *
   * This is a pruning method, and is not the full test, so don't reject early
   *
   * @param schema
   * @param valueType
   * @returns TypeValidity.True if the value type matches the schema type,
   *  TypeValidity.False if it doesn't, and TypeValidity.Unknown if we match
   *  the "unknown" type.
   */
  #isValidType(
    schema: JSONSchema,
    valueType: JSONSchemaTypes,
  ): TypeValidity {
    return schemaTypeValidity(schema, valueType);
  }

  /**
   * Materialize an exact type/properties/items subtree without repeatedly
   * re-deriving child schemas and re-entering the general schema dispatcher.
   * Returns undefined when link or array semantics require that general path.
   * The prepared plan is finite and rejects recursive schema graphs, so shapes
   * that need cycle tracking stay on the general path as well.
   */
  #traversePlainSchema(
    doc: IMemorySpaceValueAttestation,
    plan: PlainSchemaPlan,
    link?: NormalizedFullLink,
  ): TraverseResult<FabricValue> | undefined {
    const { path: _path, ...address } = doc.address;
    const reads: PlainSchemaReads = { address, paths: [] };
    const result = this.#traversePlainSchemaWithReads(
      doc,
      plan,
      link,
      reads,
    );
    this.#trackPlainSchemaReads(reads);
    return result;
  }

  #trackPlainSchemaReads(
    reads: PlainSchemaReads,
  ): void {
    if (reads.paths.length === 0) return;
    if (this.tx.trackReadPaths) {
      this.tx.trackReadPaths(reads.address, reads.paths, {
        nonRecursive: true,
      });
    } else {
      for (const path of reads.paths) {
        this.tx.read(
          { ...reads.address, path },
          READ_NON_RECURSIVE_FOR_SCHEDULING,
        );
      }
    }
    reads.paths.length = 0;
  }

  #createPlainSchemaObject(
    link: NormalizedFullLink,
    value:
      | (FabricValue | undefined)[]
      | Record<string, FabricValue | undefined>
      | FabricValue
      | undefined,
  ): FabricValue {
    return this.objectCreator.createPlainSchemaObject?.(link, value) ??
      this.objectCreator.createObject(link, value);
  }

  #traversePlainSchemaWithReads(
    doc: IMemorySpaceValueAttestation,
    plan: PlainSchemaPlan,
    link: NormalizedFullLink | undefined,
    reads: PlainSchemaReads,
  ): TraverseResult<FabricValue> | undefined {
    if (isSigilLink(doc.value)) return undefined;

    if (plan.kind === "primitive") {
      return matchesPlainType(doc.value, plan.type)
        ? { ok: doc.value }
        : fail(TRAVERSE_FAILURES.invalidType);
    }

    if (plan.kind === "array") {
      const itemPlan = plan.items;
      if (!Array.isArray(doc.value) || itemPlan.kind !== "primitive") {
        return Array.isArray(doc.value)
          ? undefined
          : fail(TRAVERSE_FAILURES.invalidType);
      }
      if (doc.value.some(isSigilLink)) return undefined;

      const newValue = new Array<FabricValue>(doc.value.length);
      const newLink = link ?? getNormalizedLink(doc.address, plan.schema);
      // Match traverseArrayWithSchema's structural and per-index reads.
      reads.paths.push(doc.address.path);
      let valid = true;
      doc.value.forEach((item, index) => {
        reads.paths.push(appendToPath(doc.address.path, index.toString()));
        if (matchesPlainType(item, itemPlan.type)) {
          newValue[index] = item;
        } else if (itemPlan.type === "undefined") {
          newValue[index] = undefined;
        } else if (itemPlan.type === "null") {
          newValue[index] = null;
        } else {
          // Keep visiting later indices after a failure: those reads are part
          // of the scheduler/subscription surface even when the array result
          // is invalid.
          valid = false;
        }
      });
      return valid
        ? { ok: this.#createPlainSchemaObject(newLink, newValue) }
        : fail(TRAVERSE_FAILURES.invalidArray);
    }

    if (isFabricSpecialObject(doc.value)) {
      // A `FabricPrimitive` is an opaque leaf; see the value-type dispatch's
      // arm (the plan compiles from the same schema family, so the same
      // posture applies here).
      if (doc.value instanceof FabricPrimitive) return { ok: doc.value };
      // TODO(danfuzz): a `FabricInstance` is not yet handled here either —
      // see the dispatch's `FabricInstance` arm. Fail loudly until it is.
      throw new Error(
        `Cannot yet handle \`${doc.value.constructor.name}\` (a ` +
          "`FabricInstance`) in plain-schema traversal.",
      );
    }
    if (!isObjectOrArray(doc.value)) return fail(TRAVERSE_FAILURES.invalidType);

    const newValue: Record<string, FabricValue> = {};
    const newLink = link ?? getNormalizedLink(doc.address, plan.schema);
    // `for...in` reads the keys off the object's own enumeration cache, where
    // `Object.keys()` would copy them into an array per object.
    for (const propKey in doc.value) {
      if (!Object.hasOwn(doc.value, propKey)) continue;
      const propValue = doc.value[propKey];
      const childPlan = plan.properties.get(propKey);
      if (childPlan === undefined) {
        this.objectCreator.addOptionalProperty(newValue, propKey, propValue);
        continue;
      }
      const propPath = appendToPath(doc.address.path, propKey);
      reads.paths.push(propPath);
      if (childPlan.kind === "primitive" && !isSigilLink(propValue)) {
        if (matchesPlainType(propValue, childPlan.type)) {
          newValue[propKey] = propValue;
        }
      } else {
        const propDoc = {
          address: { ...doc.address, path: propPath },
          value: propValue,
        };
        let result = this.#traversePlainSchemaWithReads(
          propDoc,
          childPlan,
          undefined,
          reads,
        );
        if (result === undefined) {
          // Preserve activity ordering when a child needs the general
          // traversal, which may register its own reads before returning.
          this.#trackPlainSchemaReads(reads);
          const position = this.#traversePosition(
            propDoc,
            childPlan.schema,
            undefined,
            true,
          );
          // The rest of the general traversal runs to its result here, on a
          // stack of its own. That stack starts above a plain traversal no
          // deeper than its finite plan, and a plan is taken only for an
          // element shallower than `NATIVE_DEPTH`, so the JavaScript stack
          // stays bounded.
          result = "steps" in position
            ? this.#runTraversal(position.steps)
            : position;
        }
        if (result.error === undefined) newValue[propKey] = result.ok;
      }
    }

    return {
      ok: this.#createPlainSchemaObject(
        newLink,
        newValue,
      ),
    };
  }

  /**
   * Fast one-hop resolution for the ordinary schema-less links emitted by
   * cell.set(arrayOfObjects). Complex paths, scopes, link schemas, redirects,
   * transaction errors, and query traversal retain followPointer().
   */
  #plainArrayItemLinkTarget(
    doc: IMemorySpaceValueAttestation,
    selector: SchemaPathSelector,
  ): ArrayItemLinkTarget | undefined {
    if (
      this.traverseCells || selector.schema === undefined ||
      preparePlainSchemaPlan(selector.schema) === undefined ||
      !deepEqual(doc.address.path, selector.path)
    ) {
      return undefined;
    }
    return this.#ordinaryArrayItemLinkTarget(doc.value, doc.address);
  }

  #ordinaryArrayItemLinkTarget(
    value: FabricValue,
    source: IMemorySpaceValueAddress,
  ): ArrayItemLinkTarget | undefined {
    const link = parseLink(value, source);
    const sourceScope = source.scope ?? "space";
    if (
      link === undefined || link.schema !== undefined ||
      link.path.length !== 0 || link.space !== source.space ||
      link.scope !== sourceScope
    ) {
      return undefined;
    }

    return {
      space: link.space,
      id: link.id,
      scope: link.scope,
      type: "application/json",
      path: ["value"],
    };
  }

  #followPlainArrayItemLink(
    doc: IMemorySpaceValueAttestation,
    selector: SchemaPathSelector,
  ): [IMemorySpaceValueAttestation, SchemaPathSelector] | undefined {
    const target = this.#plainArrayItemLinkTarget(doc, selector);
    if (target === undefined) return undefined;
    if (readStatsActive) recordLinkResolution(this.tx);
    const { ok, error } = this.tx.read(target, READ_NON_RECURSIVE);
    if (error !== undefined) {
      if (error.name !== "NotFoundError" || error.path.length !== 0) {
        return undefined;
      }
      this.#reportMissingPlainArrayItemLink(doc, selector, target);
      noteAddressCrossing(this.context, doc.address, target);
      return [{ address: target, value: undefined }, {
        path: target.path,
        schema: selector.schema,
      }];
    }
    if (ok.value === undefined) return undefined;
    noteAddressCrossing(this.context, doc.address, target);
    return [{ address: target, value: ok.value }, {
      path: target.path,
      schema: selector.schema,
    }];
  }

  #reportMissingPlainArrayItemLink(
    doc: IMemorySpaceValueAttestation,
    selector: SchemaPathSelector,
    target: ArrayItemLinkTarget,
  ): void {
    reportMissingLinkTarget(
      this.context,
      { space: target.space, id: target.id, scope: target.scope, path: [] },
      { path: target.path, schema: selector.schema },
      doc.address.space,
      { id: doc.address.id, scope: doc.address.scope },
    );
  }

  /**
   * Pre-resolve a homogeneous run of ordinary array-item links. This lets the
   * traversal record both source-index dependency passes in document-sized
   * batches. Target value reads deliberately remain in the element loop: each
   * one is immediately followed by that target's scheduling and schema reads,
   * preserving V2's last-document locality.
   */
  #preparePlainArrayItemLinks(
    doc: IMemorySpaceValueAttestation,
    docArray: readonly FabricValue[],
    itemSchema: JSONSchema | undefined,
  ):
    | {
      sourceAddresses: readonly IMemorySpaceValueAddress[];
      targets: readonly ArrayItemLinkTarget[];
    }
    | undefined {
    const itemPlan = itemSchema === undefined
      ? undefined
      : preparePlainSchemaPlan(itemSchema);
    if (
      itemSchema === undefined || this.traverseCells ||
      this.tx.trackReadPaths === undefined || docArray.length < 2 ||
      itemPlan?.kind !== "object" || itemPlan.properties.size === 0
    ) {
      return undefined;
    }

    const sourceAddresses: IMemorySpaceValueAddress[] = [];
    const targets: ArrayItemLinkTarget[] = [];
    for (let index = 0; index < docArray.length; index++) {
      if (!(index in docArray)) continue;
      const item = docArray[index];
      if (!isSigilLink(item) || isWriteRedirectLink(item)) return undefined;
      const sourceAddress: IMemorySpaceValueAddress = {
        ...doc.address,
        path: appendToPath(doc.address.path, index.toString()),
      };
      const target = this.#ordinaryArrayItemLinkTarget(item, sourceAddress);
      if (target === undefined) return undefined;
      sourceAddresses.push(sourceAddress);
      targets.push(target);
    }
    if (targets.length < 2) return undefined;

    return { sourceAddresses, targets };
  }

  /**
   * Traverse an an array according to the specified schema, returning
   * a new array that includes the elements that matched the schema.
   *
   * We are passed a doc that has been read with the nonRecursive flag.
   *
   * @param doc doc with address and value to traverse
   * @param schema schema that applies to this object
   * @param link optional link to pass to createObject callback
   * @returns the newly created array with entries or undefined if one of our
   *  elements failed to validate.
   */
  #traverseArrayWithSchema(
    doc: IMemorySpaceValueAttestation,
    unresolved: JSONSchema,
    schema: JSONSchemaObj,
    link: NormalizedFullLink | undefined,
  ):
    | TraverseResult<FabricValue>
    | { readonly steps: Traversal } {
    // Our link is based on the last link in the chain and not the first.
    const newLink = link ?? getNormalizedLink(doc.address, schema);
    const newValue: FabricValue[] = [];
    const inclusion = this.tracker.include(
      doc.value,
      unresolved,
      newValue,
      doc,
    );
    if (inclusion === null) {
      // newValue will be converted to a createObject result by the
      // function that added it to the tracker, so don't do that here
      return { ok: this.tracker.getExisting(doc.value, unresolved) };
    }
    let handedOver = false;
    try {
      this.traverseArrayCalls++;
      const docArray = doc.value as FabricValue[];
      const arrayObj = new Array<FabricValue>(docArray.length);
      const directItems = plainArrayItems(schema);

      // Rendering or otherwise consuming a schema-backed array depends on its
      // direct structure, not just the indices that exist right now. Record a
      // shallow read of the array itself so appends/removes can demand lazy
      // upstream computations in pull mode.
      this.tx.read(doc.address, READ_NON_RECURSIVE_FOR_SCHEDULING);

      const preparedPlainLinks = this.#preparePlainArrayItemLinks(
        doc,
        docArray,
        directItems,
      );
      if (preparedPlainLinks !== undefined) {
        const { path: _path, ...source } = doc.address;
        const sourcePaths = preparedPlainLinks.sourceAddresses.map(({ path }) =>
          path
        );
        // The old loop interleaved these two reads per index. No writes or other
        // observable work occurs between them, so recording each dependency kind
        // as one ordered run preserves the same reactivity multiset.
        this.tx.trackReadPaths!(source, sourcePaths, { nonRecursive: true });
        this.tx.trackReadPaths!(source, sourcePaths);
      }

      // Evaluate EVERY element even after one fails: a failing element voids
      // the whole array below, but each element's traversal is also what kicks
      // async loads for absent link targets (fresh-replica read asymmetry).
      // Short-circuiting at the first failure would serialize those kicks —
      // one element per convergence round — and `Cell.pull()`'s round budget
      // exhausts long before a many-element array converges. Walking the rest
      // keeps convergence proportional to link DEPTH, and on the server side
      // keeps the selector walk covering (and thus delivering + watching) the
      // remaining element docs. `#walkArray()` skips sparse holes.
      const settledSchema = ContextualFlowControl.settledForContainer(
        schema,
        "array",
      );
      const crossingsMark = markLinkCrossings(this.context);
      const walk: ArrayWalk = {
        doc,
        newLink,
        newValue,
        inclusion,
        docArray,
        arrayObj,
        directItems,
        settledSchema,
        preparedPlainLinks,
        preparedPlainLinkIndex: 0,
        crossingsMark,
        index: 0,
        valid: true,
      };
      // Elements walked in place are walked on the JavaScript stack, as is
      // what they walk in place in turn, so only a shallow array's are.
      if (this.#currentDepth >= NATIVE_DEPTH) {
        handedOver = true;
        return { steps: this.#continueArray(walk, undefined) };
      }
      const paused = this.#walkArray(walk);
      if (paused === undefined) return this.#finishArray(walk);
      handedOver = true;
      return { steps: this.#continueArray(walk, paused) };
    } finally {
      if (!handedOver) inclusion[Symbol.dispose]();
    }
  }

  /**
   * Walks `walk`'s elements from where it paused, and returns the rest of the
   * traversal of the next element that takes a traversal of its own, pausing
   * the walk there, or `undefined` once every element is walked. Each element
   * is a position of its own, reached by whatever link its slot holds, so the
   * crossings an element records go when it is done. In a walk that
   * attributes by record it is one of the walk's positions too
   * (`RecordWalk.positions`), until the walk has taken its value.
   */
  #walkArray(walk: ArrayWalk): PausedArrayElement | undefined {
    const { docArray } = walk;
    const positions = this.context.records?.positions;
    while (walk.index < docArray.length) {
      const index = walk.index++;
      if (!(index in docArray)) continue;
      positions?.push({});
      let paused: PausedArrayElement | undefined;
      try {
        paused = this.#walkArrayElement(walk, index, docArray[index]);
      } finally {
        if (paused === undefined) positions?.pop();
      }
      if (paused !== undefined) return paused;
    }
    return undefined;
  }

  /**
   * Walks the element `item` at `index` of `walk`'s array, and returns the
   * rest of its traversal where it takes one of its own, or `undefined` once
   * the walk has taken its value.
   */
  #walkArrayElement(
    walk: ArrayWalk,
    index: number,
    item: FabricValue,
  ): PausedArrayElement | undefined {
    const {
      doc,
      arrayObj,
      directItems,
      settledSchema,
      preparedPlainLinks,
      crossingsMark,
    } = walk;
    restoreLinkCrossings(this.context, crossingsMark);
    const itemSchema = directItems ??
      schemaAtPathCanonical(settledSchema, [index.toString()]);
    const batchIndex = walk.preparedPlainLinkIndex++;
    const preparedSourceAddress = preparedPlainLinks
      ?.sourceAddresses[batchIndex];
    let curDoc: IMemorySpaceValueAttestation = {
      address: preparedSourceAddress ?? {
        ...doc.address,
        path: appendToPath(doc.address.path, index.toString()),
      },
      value: item,
    };
    let curSelector: SchemaPathSelector = {
      path: curDoc.address.path,
      schema: itemSchema,
    };
    const missesBefore = this.context.missingLinkTargets;
    if (preparedPlainLinks === undefined) {
      this.tx.read(curDoc.address, READ_NON_RECURSIVE_FOR_SCHEDULING);
    }
    // We follow the first link in array elements so we don't have
    // strangeness with setting item at 0 to item at 1. If the element on
    // the array is a link, we follow that link so the returned object is
    // the current item at that location (otherwise the link would refer to
    // "Nth element"). This is important when turning returned objects back
    // into cells: We want to then refer to the actual object by default,
    // not the array location.
    //
    // If the element is an object, but not a link, we create an immutable
    // cell to hold the object, except when it is requested as Cell. While
    // this means updates aren't propagated, it seems like the right trade-off
    // for stability of links and the ability to mutate them without creating
    // loops (see below). A traversal whose context sets
    // `inlineArrayItemsInPlace` traverses the element where it is stored
    // instead.
    //
    // This makes
    // ```ts
    // const array = [...cell.get()];
    // array.splice(index, 1);
    // cell.set(array);
    // ```
    // work as expected. Handle boolean items values for element schema
    // const maybeLink = parseLink(item, arrayLink);
    if (isSigilLink(item)) {
      const elementLink = parseLink(item, curDoc.address);
      // An unknown-valued handle carries only an address. A consumer
      // reading through it needs the target.
      if (
        isUnknownCellSchema(curSelector.schema) &&
        !isWriteRedirectLink(item)
      ) {
        this.tx.read(curDoc.address, READ_FOR_SCHEDULING);
        const cellLink = getNextCellLink(
          this.tx,
          this.context,
          curDoc,
          curSelector.schema!,
        );
        arrayObj[index] = this.objectCreator.createObject(
          cellLink,
          undefined,
        );
        return undefined;
      }
      // The element hop is a crossing whichever machinery dereferences
      // it — including the prepared fast path below, which bypasses
      // followPointer — so the seam runs here.
      markIfcBearingLinkCrossing(
        this.tx,
        curDoc.address.space,
        elementLink.schema,
        elementLink.id,
      );
      if (this.traverseCells) {
        const alreadyTracked = this.isLinkedDocumentCovered(
          curDoc.address,
          elementLink,
          curSelector,
        );
        if (alreadyTracked && elementLink.id !== doc.address.id) {
          this.tx.read(curDoc.address, READ_FOR_SCHEDULING);
          arrayObj[index] = null;
          return undefined;
        }
      }
      let linkDoc: IMemorySpaceValueAttestation;
      let linkSelector: SchemaPathSelector | undefined;
      if (isWriteRedirectLink(curDoc.value)) {
        const [redirDoc, selector] = this.getDocAtPath(
          curDoc,
          [],
          curSelector,
          "writeRedirect",
        );
        curDoc = redirDoc;
        curSelector = selector!;
        // redirDoc has only followed redirects. Arrays dereference one more
        // ordinary link so returned objects refer to the linked document.
        [linkDoc, linkSelector] = this.nextLink(redirDoc, curSelector);
      } else {
        // getDocAtPath(..., "writeRedirect") immediately returns an
        // ordinary link after promoting the source read, and nextLink then
        // promotes that same read again. Do the equivalent single link hop
        // directly for the overwhelmingly common cell.set(array) shape.
        if (preparedPlainLinks === undefined) {
          this.tx.read(curDoc.address, READ_FOR_SCHEDULING);
        }
        const preparedTarget = preparedPlainLinks?.targets[batchIndex];
        if (readStatsActive && preparedTarget !== undefined) {
          recordLinkResolution(this.tx);
        }
        const preparedResult = preparedTarget === undefined
          ? undefined
          : this.tx.read(preparedTarget, READ_NON_RECURSIVE);
        const preparedMissing = preparedResult?.error?.name ===
            "NotFoundError" && preparedResult.error.path.length === 0;
        if (
          preparedTarget !== undefined &&
          (preparedResult?.ok?.value !== undefined || preparedMissing)
        ) {
          if (preparedMissing) {
            this.#reportMissingPlainArrayItemLink(
              curDoc,
              curSelector,
              preparedTarget,
            );
          }
          noteAddressCrossing(this.context, curDoc.address, preparedTarget);
          linkDoc = {
            address: preparedTarget,
            value: preparedResult?.ok?.value,
          };
          linkSelector = {
            path: preparedTarget.path,
            schema: curSelector.schema,
          };
        } else if (preparedTarget !== undefined) {
          [linkDoc, linkSelector] = followPointer(
            this.tx,
            curDoc,
            [],
            this.context,
            curSelector,
            "top",
          );
        } else {
          [linkDoc, linkSelector] = this.#followPlainArrayItemLink(
            curDoc,
            curSelector,
          ) ??
            followPointer(
              this.tx,
              curDoc,
              [],
              this.context,
              curSelector,
              "top",
            );
        }
      }
      curDoc = linkDoc;
      curSelector = linkSelector!;
      this.tx.read(curDoc.address, READ_NON_RECURSIVE_FOR_SCHEDULING);
      if (curDoc.value === undefined) {
        logger.info(
          "traverse",
          () => ["Value is undefined following array element link", curDoc],
        );
      }
    } else if (
      !this.context.inlineArrayItemsInPlace &&
      arrayItemUsesValueIdentity(item, curSelector.schema)
    ) {
      // An inline object or array gets a `snapshot:` address naming its
      // frozen value, so that the object a read returns copies
      // the data when written elsewhere; a link to this slot would name
      // whatever the slot holds next.
      //
      // A context that sets `inlineArrayItemsInPlace` does not take this
      // branch. Its traversal goes through the element at its address in
      // the document that stores it, like any other nested value, so it
      // mints no id and issues no read at a snapshot address.
      //
      // The element link exists to give the snapshot an id for the links
      // inside the element that name no document.
      const elementLink = getNormalizedLink(
        curDoc.address,
        curSelector.schema,
      );
      // Keep the source dependency and the space that owns schema refs.
      // The whole element is read recursively, then shared by the snapshot
      // with its relative-link origin, without a link-rewriting walk.
      this.tx.read(curDoc.address, READ_FOR_SCHEDULING);
      const snapshot = immutableCellsFor(this.tx).createElement(
        curDoc.value,
        elementLink,
      );
      const elementAddress = curDoc.address;
      curDoc = {
        ...curDoc,
        address: { ...curDoc.address, id: snapshot.id, path: ["value"] },
        value: snapshot.value,
      };
      // Our selector's path needs to be updated to match the new doc
      curSelector.path = curDoc.address.path;
      this.context.linkCrossingRoute?.copy(
        getNormalizedLink(elementAddress),
        getNormalizedLink(curDoc.address),
      );
    }
    // If we've asked for cells in the array and we don't need to traverse cells,
    // add the created cell instead. We check asCellOrStream regardless of
    // whether the value is a link — inline objects should also become cells
    // when the schema declares the handle at its root, to avoid reading
    // nested data on the parent's reactive transaction. A union whose options
    // declare the handles declares none there: it is traversed below, and the
    // merge of its branches mints the handle.
    if (
      !this.traverseCells && declaresHandleAtRoot(curSelector.schema)
    ) {
      // For my cell link, curDoc currently points to the last
      // redirect target, but we want cell properties to be based on the
      // link value at that location, so we effectively follow one more
      // link if available.
      // If we have a value instead of a link, create a link to the element
      // We don't traverse and validate, since this is an asCell boundary.
      // If the target is not written yet, still return a cell for it instead
      // of invalidating the parent array; downstream consumers can subscribe
      // to the child cell and observe it when the target materializes.
      const isLink = isSigilLink(curDoc.value);
      if (isLink) this.tx.read(curDoc.address, READ_FOR_SCHEDULING);
      const cellLink = isLink
        ? getNextCellLink(
          this.tx,
          this.context,
          curDoc,
          curSelector.schema!,
        )
        : getNormalizedLink(curDoc.address, curSelector.schema);
      arrayObj[index] = this.objectCreator.createObject(
        cellLink,
        undefined,
      );
    } else {
      // We want those links to point directly at the linked cells, instead
      // of using our path (e.g. ["items", "0"]), so don't pass in a
      // modified link.
      // A plan runs its element on the JavaScript stack, so only a shallow
      // element takes one.
      const plan = !this.traverseCells &&
          curSelector.schema !== undefined &&
          this.#currentDepth < NATIVE_DEPTH
        ? preparePlainSchemaPlan(curSelector.schema)
        : undefined;
      // An element reaching here as a handle is a union of handles, whose
      // branches are traversed to mint it; as for a property, those reads
      // resolve the reference and are not conflict dependencies.
      const referenceOnly = !this.traverseCells &&
          SchemaObjectTraverser.hasAsCell(curSelector.schema)
        ? this.tx.enterAmbientReadMeta(excludeReadFromConflict)
        : undefined;
      let position:
        | TraverseResult<FabricValue>
        | { readonly steps: Traversal };
      try {
        position = (plan === undefined
          ? undefined
          : this.#traversePlainSchema(curDoc, plan)) ??
          this.#traverseSelectorPosition(curDoc, curSelector, undefined);
      } catch (error) {
        referenceOnly?.[Symbol.dispose]();
        throw error;
      }
      if ("steps" in position) {
        return {
          index,
          curDoc,
          curSelector,
          missesBefore,
          referenceOnly,
          steps: position.steps,
        };
      }
      referenceOnly?.[Symbol.dispose]();
      this.#takeArrayElement(
        walk,
        index,
        curDoc,
        curSelector,
        missesBefore,
        position,
      );
    }
    return undefined;
  }

  /** `#walkArray()`'s walk from where `walk` paused, at `paused`. */
  *#continueArray(
    walk: ArrayWalk,
    paused: PausedArrayElement | undefined,
  ): Traversal {
    const positions = this.context.records?.positions;
    try {
      let next = paused ?? this.#walkArray(walk);
      while (next !== undefined) {
        try {
          let result: TraverseResult<FabricValue>;
          try {
            result = this.#currentDepth < NATIVE_DEPTH
              ? yield* next.steps
              : yield next.steps;
          } finally {
            next.referenceOnly?.[Symbol.dispose]();
          }
          this.#takeArrayElement(
            walk,
            next.index,
            next.curDoc,
            next.curSelector,
            next.missesBefore,
            result,
          );
        } finally {
          positions?.pop();
        }
        next = this.#walkArray(walk);
      }
      return this.#finishArray(walk);
    } finally {
      walk.inclusion[Symbol.dispose]();
    }
  }

  /**
   * Takes `result` as what `walk` traversed its element `index` to, reached
   * as `curDoc` under `curSelector`.
   */
  #takeArrayElement(
    walk: ArrayWalk,
    index: number,
    curDoc: IMemorySpaceValueAttestation,
    curSelector: SchemaPathSelector,
    missesBefore: number,
    result: TraverseResult<FabricValue>,
  ): void {
    const { arrayObj } = walk;
    const { ok: val, error } = result;
    if (error !== undefined) {
      // If our item doesn't match our schema, we may be able to use
      // undefined or null if those are valid according to our schema.
      const fallbackType = arrayItemFallbackType(curSelector.schema!);
      if (fallbackType !== undefined) {
        arrayObj[index] = fallbackType === "null" ? null : undefined;
        // The substitute answers for an item known to be invalid, not
        // for one whose rejection crossed a link target the replica lacks.
        if (this.context.missingLinkTargets > missesBefore) {
          this.context.substituteCoveredMissingTarget = true;
        }
      } else {
        // This array is invalid; one or more items do not match the
        // schema — the ENTIRE array reads as invalid for this caller.
        // Name the failing index + doc so the mismatch is diagnosable
        // without probe archaeology (2026-07-10 board outage: a blanked
        // array with a bare mismatch log hid WHICH element was at fault).
        logger.info(
          "traverse",
          () => [
            "Array element does not match the item schema — voiding the whole array read",
            `index=${index}`,
            curDoc.address,
          ],
        );
        walk.valid = false;
      }
    } else {
      arrayObj[index] = val;
    }
  }

  /** Ends `walk` once every element is walked, and returns the array. */
  #finishArray(walk: ArrayWalk): TraverseResult<FabricValue> {
    const { newLink, newValue, arrayObj } = walk;
    restoreLinkCrossings(this.context, walk.crossingsMark);
    if (!walk.valid) return fail(TRAVERSE_FAILURES.invalidArray);
    arrayObj.forEach((item, i) => {
      newValue[i] = item;
    });
    newValue.length = arrayObj.length;
    return { ok: this.objectCreator.createObject(newLink, newValue) };
    // TODO(danfuzz): `FabricInstance` values (containers) are not yet
    // handled by schema traversal: a correct fix descends one by its codec
    // contents, not own-props. Separately, a `FabricPrimitive` stored as
    // an array element under `items: true` still decomposes via
    // `traverseArrayWithSchema`'s `createDataCellURI` path (pre-existing;
    // not addressed here).
  }

  /**
   * Traverse an object according to the specified schema, returning
   * a new object that only includes the properties that matched the schema.
   *
   * When properties are specified in the schema, and additionalProperties
   * is not specified, properties not in the schema are not traversed, but
   * the objectCreator can control whether these optional properties are
   * included.
   *
   * When properties are not specified in the schema, and additionalProperties
   * is not specified, we have the standard JSONSchema behavior, where this is
   * equivalent to additionalProperties of true.
   *
   * @param doc doc with address and value to traverse
   * @param schema schema that applies to this object
   * @param link optional link to pass to createObject callback
   * @returns An object with only the properties that matched the schema, or
   *   where a property takes a traversal of its own, `steps`: the rest of the
   *   traversal
   */
  #traverseObjectWithSchema(
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchemaObj,
    link: NormalizedFullLink | undefined,
  ):
    | TraverseResult<FabricValue>
    | { readonly steps: Traversal } {
    // Our link is based on the last link in the chain and not the first.
    const newLink = link ?? getNormalizedLink(doc.address, schema);
    const newValue: Record<string, FabricValue> = {};
    const inclusion = this.tracker.include(doc.value, schema, newValue, doc);
    if (inclusion === null) {
      // newValue will be converted to a createObject result by the
      // function that added it to the tracker, so don't do that here
      return { ok: this.tracker.getExisting(doc.value, schema) };
    }
    this.traverseObjectCalls++;
    const walk: ObjectWalk = {
      doc,
      schema,
      newLink,
      newValue,
      inclusion,
      entries: Object.entries(doc.value!),
      index: 0,
      filteredObj: {},
      // Properties rejected by a traversal that crossed a link target the
      // replica lacks: a default filled in below would stand in for the
      // unknown.
      rejectedOverMissingTarget: new Set<string>(),
      directProperties: plainObjectProperties(schema),
      settledSchema: ContextualFlowControl.settledForContainer(
        schema,
        "object",
      ),
      propKey: "",
      missesBefore: 0,
      referenceOnly: undefined,
    };
    // A record walked in place is walked on the JavaScript stack, as are
    // the records it holds that it walks in place in turn, so only a shallow
    // one is.
    if (this.#currentDepth >= NATIVE_DEPTH) {
      return { steps: this.#continueObject(walk, undefined) };
    }
    let handedOver = false;
    try {
      const pending = this.#walkObject(walk);
      if (pending === undefined) return this.#finishObject(walk);
      handedOver = true;
      return { steps: this.#continueObject(walk, pending) };
    } finally {
      if (!handedOver) inclusion[Symbol.dispose]();
    }
  }

  /**
   * Walks `walk`'s properties from where it paused, and returns the rest of
   * the traversal of the next property whose value takes a traversal of its
   * own, pausing the walk there, or `undefined` once every property is
   * walked.
   */
  #walkObject(walk: ObjectWalk): Traversal | undefined {
    const { doc, filteredObj, directProperties, settledSchema } = walk;
    while (walk.index < walk.entries.length) {
      const [propKey, propValue] = walk.entries[walk.index++];
      // We'll use marker schemas to detect some places where we want special
      // schema behavior
      const propSchema = directProperties?.[propKey] ??
        schemaAtPathCanonical(settledSchema, [propKey], true);
      // Normally, if additionalProperties is not specified, it would
      // default to true. However, if we provided the `properties` field, we
      // treat this specially, and don't invalidate the object, but also don't
      // descend down into that property.
      // This behavior is delegated to the objectCreator, so we can have
      // different handling in cell.get (validateAndTransform) and query.
      // cell.get will ignore these properties, while the query system will
      // include their raw value (and will not follow links).
      if (
        isObjectOrArray(propSchema) && (
          propSchema.$comment === "emptyProperties" ||
          propSchema.$comment === "missingProperty"
        )
      ) {
        this.objectCreator.addOptionalProperty(filteredObj, propKey, propValue);
        continue;
      }
      const propAddress = {
        ...doc.address,
        path: appendToPath(doc.address.path, propKey),
      };
      // If we have a link, the traverseWithSchema will handle that for us.
      // If we have a value, we instead need to handle it ourselves, where the
      // schema declares the handle at its root. A union whose options declare
      // the handles declares none there: it is traversed below, and the merge
      // of its branches mints the handle.
      if (
        !this.traverseCells && declaresHandleAtRoot(propSchema) &&
        !isSigilLink(propValue)
      ) {
        // Intentionally treat asCell/asStream as an opaque boundary in
        // traverseCells=false mode for inline object values. We create a cell
        // link and do not descend/read nested properties from this value here.
        // If we have a value instead of a link, create a link to the value
        // We don't traverse and validate, since this is an asCell boundary.
        const cellLink = getNormalizedLink(propAddress, propSchema);
        const val = this.objectCreator.createObject(cellLink, undefined);
        filteredObj[propKey] = val;
      } else {
        const propDoc = { address: propAddress, value: propValue };
        // When the property is asCell (and reaches here as a sigil link rather
        // than the inline-value branch above), the descent + pointer resolution
        // only RESOLVE THE REFERENCE to construct the Cell — they read the link
        // target's shape, not a value the holder consumes. Those reads must not
        // become commit-time conflict dependencies (a holder of a reference must
        // not collide with disjoint writers under the referent's container). They
        // stay in the journal for reactivity; the holder takes a real dependency
        // only when it reads THROUGH the Cell in its body. A by-value property
        // (`hasAsCell` false) is a genuine dependency and is left unmarked.
        const missesBefore = this.context.missingLinkTargets;
        const referenceOnly = SchemaObjectTraverser.hasAsCell(propSchema)
          ? this.tx.enterAmbientReadMeta(excludeReadFromConflict)
          : undefined;
        let position: TraverseResult<FabricValue> | {
          readonly steps: Traversal;
        };
        try {
          this.tx.read(propDoc.address, READ_NON_RECURSIVE_FOR_SCHEDULING);
          position = this.#traversePosition(
            propDoc,
            propSchema,
            undefined,
            true,
          );
        } catch (error) {
          referenceOnly?.[Symbol.dispose]();
          throw error;
        }
        if ("steps" in position) {
          walk.propKey = propKey;
          walk.missesBefore = missesBefore;
          walk.referenceOnly = referenceOnly;
          return position.steps;
        }
        referenceOnly?.[Symbol.dispose]();
        this.#takeObjectProperty(walk, propKey, missesBefore, position);
      }
    }
    return undefined;
  }

  /**
   * `#traverseObjectWithSchema()`'s traversal from where `walk` paused, at the
   * property whose traversal's rest is `pending`, or from its start.
   */
  *#continueObject(
    walk: ObjectWalk,
    pending: Traversal | undefined,
  ): Traversal {
    try {
      let next = pending ?? this.#walkObject(walk);
      while (next !== undefined) {
        let result: TraverseResult<FabricValue>;
        try {
          result = this.#currentDepth < NATIVE_DEPTH ? yield* next : yield next;
        } finally {
          walk.referenceOnly?.[Symbol.dispose]();
        }
        this.#takeObjectProperty(walk, walk.propKey, walk.missesBefore, result);
        next = this.#walkObject(walk);
      }
      return this.#finishObject(walk);
    } finally {
      walk.inclusion[Symbol.dispose]();
    }
  }

  /** Takes `result` as what the walk traversed property `propKey` to. */
  #takeObjectProperty(
    walk: ObjectWalk,
    propKey: string,
    missesBefore: number,
    result: TraverseResult<FabricValue>,
  ): void {
    const { ok: val, error } = result;
    if (error === undefined) {
      walk.filteredObj[propKey] = val;
    } else if (this.context.missingLinkTargets > missesBefore) {
      walk.rejectedOverMissingTarget.add(propKey);
    }
  }

  /**
   * Ends `#traverseObjectWithSchema()`'s traversal once `walk` has walked
   * every property: applies the schema's defaults, checks its required
   * properties, and returns the object.
   */
  #finishObject(walk: ObjectWalk): TraverseResult<FabricValue> {
    const {
      doc,
      schema,
      newLink,
      newValue,
      filteredObj,
      rejectedOverMissingTarget,
    } = walk;
    // Apply defaults from our schema
    if (isObjectOrArray(schema) && schema.properties) {
      for (const propKey of Object.keys(schema.properties)) {
        // `Object.hasOwn`, not `in`: `propKey` is a schema-declared property
        // NAME and `filteredObj` is data. `in` walks the prototype chain, so a
        // schema property called `toString` or `valueOf` looked already-present
        // on every object, its default was never applied, and the caller got
        // `Object.prototype`'s function where the schema promised a value.
        if (Object.hasOwn(filteredObj, propKey)) {
          continue;
        }
        const subSchema = ContextualFlowControl.getSchemaAtPath(schema, [
          propKey,
        ]);
        if (!isObjectOrArray(subSchema)) {
          continue;
        }
        const propSchema = ContextualFlowControl.resolveSchemaRefs(subSchema);
        if (!isObjectOrArray(propSchema)) {
          continue;
        }
        const propAddress = {
          ...doc.address,
          path: appendToPath(doc.address.path, propKey),
        };
        if (ContextualFlowControl.declaresStream(propSchema)) {
          // A declared stream position is materialized whether or not the
          // data names it: the handle is minted from the schema alone, the
          // way an inline value at an asCell boundary is above, so a key the
          // data lacks there is not a missing property. Nothing is traversed:
          // the event schema describes what the stream accepts, not a value.
          // The handle's link declares the stream at its root, where the
          // creator reads it, however the property spelled the declaration.
          filteredObj[propKey] = this.objectCreator.createObject(
            getNormalizedLink(propAddress, declareStreamSchema(propSchema)),
            undefined,
          );
          continue;
        }
        if (propSchema.default == undefined) {
          continue;
        }
        if (rejectedOverMissingTarget.has(propKey)) {
          this.context.substituteCoveredMissingTarget = true;
        }
        if (SchemaObjectTraverser.hasAsCell(propSchema)) {
          const { ok: val, error } = this.#traversePosition(
            { address: propAddress, value: undefined },
            propSchema,
            undefined,
            true,
          );
          if (error === undefined) {
            logger.debug(
              "traverse",
              () => ["merging asCell/asStream default", propKey, val],
            );
            filteredObj[propKey] = val;
          }
        } else {
          const propLink = getNormalizedLink(propAddress, propSchema);
          const val = this.objectCreator.applyDefault(
            propLink,
            propSchema.default,
          );
          if (val !== undefined) {
            logger.debug(
              "traverse",
              () => ["merging schema default", propKey, val],
            );
            filteredObj[propKey] = val;
          }
        }
      }
    }

    this.#omitWithdrawnVerbs(doc, schema, filteredObj);

    // Check that all required fields are present
    if (isObjectOrArray(schema) && "required" in schema) {
      const required = schema["required"] as string[];
      if (Array.isArray(required)) {
        for (const requiredProperty of required) {
          // `Object.hasOwn`, not `in` — see the sibling check above: a required
          // name matching an `Object.prototype` member read as present on every
          // object, so the value was accepted instead of rejected.
          if (!Object.hasOwn(filteredObj, requiredProperty)) {
            logger.info("traverse", () => [
              "Missing required property",
              requiredProperty,
              "in object",
              doc.address,
              doc.value,
              "with schema",
              schema,
            ]);
            return fail(TRAVERSE_FAILURES.invalidObject);
          }
        }
      }
    }
    for (const [k, v] of Object.entries(filteredObj)) {
      newValue[k] = v;
    }
    return { ok: this.objectCreator.createObject(newLink, newValue) };
  }

  /**
   * Leaves out of `filteredObj` each property the schema declares as a stream
   * and does not require, whose value is a verb its producer no longer
   * publishes. A required position keeps its handle: its producer cannot drop
   * it through an update, so its absence is a deletion or an unfinished setup,
   * not a contract the holder was built to read.
   */
  #omitWithdrawnVerbs(
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchemaObj,
    filteredObj: Record<string, FabricValue>,
  ): void {
    const creator = this.objectCreator;
    if (
      creator.isWithdrawnVerb === undefined ||
      !isObjectNotArray(schema.properties)
    ) return;
    const required = Array.isArray(schema.required) ? schema.required : [];
    for (const propKey of Object.keys(schema.properties)) {
      if (
        required.includes(propKey) || !Object.hasOwn(filteredObj, propKey) ||
        !propertyDeclaresStream(schema, propKey)
      ) continue;
      const slot = getNormalizedLink(
        { ...doc.address, path: appendToPath(doc.address.path, propKey) },
        undefined,
      );
      if (creator.isWithdrawnVerb(slot, filteredObj[propKey])) {
        delete filteredObj[propKey];
      }
    }
  }

  /**
   * Traverses a pointer. This just has a schema, since `doc.address.path`
   * should match `selector.path`. The `doc.value` is the primitive cell link
   * `pointerLink` parses, and we've already done a non-recursive read on it.
   */
  #traversePointerWithSchema(
    doc: IMemorySpaceValueAttestation,
    pointerLink: NormalizedFullLink,
    schema: JSONSchema,
    link?: NormalizedFullLink,
  ): TraverseResult<FabricValue> | { readonly steps: Traversal } {
    this.traversePointerCalls++;
    const selector = { path: doc.address.path, schema };
    const alreadyTracked = this.traverseCells &&
      this.isLinkedDocumentCovered(doc.address, pointerLink, selector);

    // Opaque handles preserve their link directly. An unknown-valued
    // handle also preserves an ordinary link: transferring its address needs
    // no target read authority. Write redirects still resolve the local slot.
    const asCellValues = ContextualFlowControl.getAsCellValues(schema);
    if (
      ContextualFlowControl.getAsCellKind(asCellValues.at(0)) === "opaque" ||
      (isUnknownCellSchema(schema) && !isWriteRedirectLink(doc.value))
    ) {
      const cellLink = getNextCellLink(this.tx, this.context, doc, schema);
      return { ok: this.objectCreator.createObject(cellLink, undefined) };
    }
    // A link into another space found at a position typed `unknown` without
    // `asCell` is not followed, by a read or by a query-shaped walk: it is
    // the form an unknown-valued handle takes once a link's schema is
    // stripped of its `asCell` (`sanitizeSchemaForLinks()`), and the position
    // declares nothing of the target to read or select. A read there answers
    // the opaque presence an `unknown` position answers for whatever is
    // there, naming the target as the link does, without loading it; a
    // reader that reads through it loads the target then.
    if (
      pointerLink.space !== doc.address.space &&
      !isWriteRedirectLink(doc.value) && isUnknownValueSchema(schema)
    ) {
      const targetLink = getNextCellLink(this.tx, this.context, doc, schema);
      return {
        ok: this.objectCreator.createOpaquePresence?.(targetLink) ??
          this.objectCreator.createObject(targetLink, undefined),
      };
    }

    if (
      this.traverseCells && alreadyTracked &&
      pointerLink.id !== doc.address.id
    ) {
      return { ok: null };
    }

    this.getDocAtPathCalls++;
    // Only the terminal target payload is a handle-construction probe.
    // getAtPath checks every intermediate pointer before following its choice.
    const [redirDoc, redirSelector] = getAtPath(
      this.tx,
      doc,
      [],
      !this.traverseCells && SchemaObjectTraverser.hasAsCell(schema)
        ? { ...this.context, referenceOnly: true }
        : this.context,
      selector,
      "writeRedirect",
    );
    if (
      isUnknownCellSchema(schema) && isSigilLink(redirDoc.value) &&
      !isWriteRedirectLink(redirDoc.value)
    ) {
      const combinedSchema = combineOptionalSchema(
        schema,
        redirSelector?.schema,
      )!;
      const cellLink = getNextCellLink(
        this.tx,
        this.context,
        redirDoc,
        combinedSchema,
      );
      return { ok: this.objectCreator.createObject(cellLink, undefined) };
    }
    if (redirDoc.value === undefined) {
      // This may be ok, but log it anyhow
      logger.info(
        "traversePointerWithSchema",
        () => [
          "Encountered link to undefined value",
          doc,
          redirDoc,
        ],
      );
      if (
        redirSelector?.schema === undefined ||
        SchemaObjectTraverser.hasAsCell(redirSelector.schema)
      ) {
        const schema = combineOptionalSchema(
          redirSelector?.schema,
          doc.value && isSigilLink(doc.value)
            ? parseLink(doc.value, doc.address)?.schema
            : undefined,
        ) ?? redirSelector?.schema;
        const asCellValues = ContextualFlowControl.getAsCellValues(
          schema,
        );
        if (
          schema !== undefined &&
          ContextualFlowControl.getAsCellKind(asCellValues.at(0)) !== undefined
        ) {
          const cellLink = getNormalizedLink(
            redirDoc.address,
            schema,
          );
          return { ok: this.objectCreator.createObject(cellLink, undefined) };
        }
        // If we don't have a schema, we don't allow undefined
        // If we have a schema with asCell, we can't create a cell for this,
        // since we can't follow all the write-redirect links.
        return fail(TRAVERSE_FAILURES.undefinedLink);
      } else {
        // The selector combined the link's schema in at the hop, so its
        // `default` is the nearest declaration for the value at the target,
        // and an absent target reads as that default here as it does where a
        // read enters at the target itself. A default standing in for a
        // document the replica lacks is noted, so a view refuses to publish
        // it.
        const resolved = isObjectOrArray(redirSelector.schema) &&
            "$ref" in redirSelector.schema
          ? resolveSchemaRefsCanonical(redirSelector.schema)
          : redirSelector.schema;
        const defaultValue = resolved === undefined
          ? undefined
          : this.#applyDefault(redirDoc, resolved);
        if (defaultValue !== undefined) {
          this.#noteDefaultOnAbsentValue(redirDoc);
          return { ok: defaultValue };
        }
        return this.#isValidType(redirSelector.schema, "undefined")
          ? { ok: this.#traversePrimitive(redirDoc, redirSelector.schema) }
          : fail(TRAVERSE_FAILURES.undefinedLink);
      }
    }

    // For the runtime, where we don't traverse cells, we just want
    // to create a cell object and don't walk into the object beyond
    // what we need to resolve the pointers.
    // For the memory system, where we do traverse cells, we will
    // still walk into these objects regardless of the schema flag,
    // since we still need to get the connected objects.
    if (
      !this.traverseCells &&
      SchemaObjectTraverser.hasAsCell(schema)
    ) {
      const combinedSchema = combineOptionalSchema(
        schema,
        redirSelector?.schema,
      )!;
      // For my cell link, redirDoc currently points to the last redirect
      // target, but we want cell properties to be based on the link value at
      // that location, so we effectively follow one more link if available.
      if (isSigilLink(redirDoc.value)) {
        this.tx.read(redirDoc.address, READ_FOR_SCHEDULING);
      }
      const cellLink = getNextCellLink(
        this.tx,
        this.context,
        redirDoc,
        combinedSchema,
      );
      logger.debug(
        "traverse",
        () => ["Next cell link:", {
          cellLink,
          redirDoc,
          combinedSchema,
        }],
      );
      return { ok: this.objectCreator.createObject(cellLink, undefined) };
    }

    // our link should point to the target of the last redirect
    link = getNormalizedLink(redirDoc.address, schema);
    const [newDoc, newSelector] = this.getDocAtPath(
      redirDoc,
      [],
      redirSelector,
    );
    return this.#traverseSelectorPosition(newDoc, newSelector!, link);
  }

  #traversePrimitive(
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchema,
  ): FabricValue {
    if (SchemaObjectTraverser.hasAsCell(schema)) {
      return this.objectCreator.createObject(
        getNormalizedLink(doc.address, schema),
        doc.value,
      );
    } else {
      return doc.value;
    }
  }

  /**
   * Returns whether the schema declares a handle: an `asCell` entry, of
   * whatever kind.
   *
   * The schema's root `$ref` is resolved first, local or external
   * ({@link resolveRootRefForStructure}): a definition declares the handle for
   * every position of its type, so `{ $ref: "#/$defs/Profile" }` declares one
   * exactly when `Profile` does, as `{ $ref, asCell }` does at the reference.
   *
   * This handling gets a little blurry with anyOf or oneOf schemas, and
   * in those cases, we base the value on whether every option has the flag.
   * An option is read the same way, through its root `$ref` against the
   * definitions of the schema it sits in, and a union that reaches itself
   * through an option declares no handle by way of itself.
   *
   * A future improvement is to operate on pre-processed schemas, where the
   * asCell and asStream flags are factored out when possible.
   */
  static hasAsCell(schema: JSONSchema | undefined): boolean {
    if (schema === undefined || typeof schema === "boolean") {
      return false;
    }
    return typeof schema.$ref === "string" || Array.isArray(schema.anyOf) ||
        Array.isArray(schema.oneOf)
      ? declaresAsCellMemoized(schema)
      : ContextualFlowControl.getAsCellValues(schema).length > 0;
  }

  #applyDefault(
    doc: IMemorySpaceValueAttestation,
    schema: JSONSchema,
  ): FabricValue {
    if (isObjectOrArray(schema) && schema.default !== undefined) {
      const link = getNormalizedLink(doc.address, schema);
      return this.objectCreator.applyDefault(link, schema.default);
    }
    return undefined;
  }

  /**
   * A default about to fill an absent value covers a missing link target when
   * the value's document is one this traversal reported: the value is not
   * absent, only unserved.
   */
  #noteDefaultOnAbsentValue(doc: IMemorySpaceValueAttestation): void {
    if (this.context.missingLinkTargetDocs.has(missingTargetKey(doc.address))) {
      this.context.substituteCoveredMissingTarget = true;
    }
  }

  #getDebugValue(doc: IMemorySpaceValueAttestation) {
    if (doc.value === undefined) {
      return "undefined";
    }
    return toIndentedDebugString(
      this.traverseWithSelector(doc, {
        path: doc.address.path,
        schema: true,
      }),
    );
  }
}

/**
 * When we have anyOf/allOf/oneOf schemas, the outer portion may contain some
 * of our shared information, while the inner portion contains other parts.
 *
 * This combines the two while also handling potential boolean innerSchema.
 *
 * @param outerSchema
 * @param innerSchema
 */
function mergeSchemaOption(
  outerSchema: JSONSchemaObj,
  innerSchema: JSONSchema,
) {
  // TODO(@ubik2): There are situations where this merge doesn't do what the
  // JSONSchema rules should.
  // For example, `{type: "object", anyOf: [{type: "string"}]}` schema should
  // never match
  const key = internSchemaPairAsKey(outerSchema, innerSchema);
  const cached = _mergeSchemaOptionCache.get(key);
  if (cached !== undefined) return cached;
  const result = schemaWithProperties(outerSchema, innerSchema);
  return internSet(_mergeSchemaOptionCache, key, result as JSONSchema);
}

/**
 * Cheap pre-check: can this anyOf branch possibly match the given value?
 * Returns `true` (don't reject) when uncertain — conservative by design.
 * An asCell/asStream branch is a cell boundary, and is rejected only for a
 * walk that traverses cells (`traversesCells`), and only where that walk
 * goes through the handle to the value (`followsThroughCell()`).
 *
 * Checks performed (all on the top-level resolved branch):
 * - Type mismatch: branch.type vs actual JS type of value
 * - Missing required properties
 *
 * Const/enum checks are intentionally omitted: property values may contain
 * unresolved links that would match after link resolution during traversal.
 */
export function canBranchMatch(
  branch: JSONSchema,
  value: unknown,
  traversesCells = false,
): boolean {
  // Boolean schemas: true matches everything, false matches nothing
  if (typeof branch === "boolean") return branch;

  // A handle that is minted rather than walked through matches any value,
  // and one walked through to no value is not judged by the absence: a
  // default the schema declares stands in for it.
  if (
    SchemaObjectTraverser.hasAsCell(branch) &&
    !(traversesCells && value !== undefined && followsThroughCell(branch))
  ) return true;

  // If the value is an object that could be a link/pointer, bail out entirely.
  // Links are dereferenced during traversal, so the current shape of the value
  // tells us nothing about the resolved type or properties.
  if (isSigilLink(value)) return true;

  let resolved: JSONSchema | undefined = branch;
  if ("$ref" in branch) {
    resolved = resolveSchemaRefsCanonical(branch);
    if (typeof resolved === "boolean") return resolved;
    else if (resolved === undefined) return true; // we'll properly complain later
  }

  // Type mismatch check — only safe for non-link primitive values and
  // plain record objects / arrays
  if (resolved.type !== undefined) {
    const actualType = getJsonType(value);
    if (actualType !== null) {
      const schemaTypes = Array.isArray(resolved.type)
        ? resolved.type
        : [resolved.type];
      if (
        !schemaTypes.some((type) =>
          schemaTypeMatchesValueType(type, actualType)
        )
      ) return false;
    }
  }

  // For plain object values, check missing required properties.
  // Const/enum checks are omitted — property values may contain unresolved
  // links that would match after link resolution during traversal.
  if (isObjectOrArray(value)) {
    const required = requiredValueProperties(resolved);
    if (required !== undefined) {
      for (const req of required) {
        // A `FabricSpecialObject`'s surface is class accessors, so its
        // membership test is prototype-chain `in`; the nominal brand key has no
        // runtime existence and is satisfied by construction (the `TODO`
        // on `FABRIC_SPECIAL_OBJECT_BRAND` says what removing that
        // exemption takes).
        if (isFabricSpecialObject(value)) {
          if (req === FABRIC_SPECIAL_OBJECT_BRAND) continue;
          if (!(req as string in value)) return false;
          continue;
        }
        // `Object.hasOwn`, not `in`: same own-presence question as the other
        // two required-property checks in this file.
        if (!Object.hasOwn(value, req as string)) return false;
      }
    }
  }

  return true;
}

/**
 * Whether a walk that traverses cells goes through the handle `schema`
 * declares to the value behind it, and so holds that value to the schema's
 * shape: it does for every kind of handle but an opaque one, which is never
 * walked into, and a stream, whose position holds no value. A handle with no
 * declared value shape (`type: "unknown"`) has no shape to hold a value to.
 */
function followsThroughCell(schema: JSONSchema): boolean {
  const kind = ContextualFlowControl.declaredHandleKind(schema);
  return kind !== undefined && kind !== "opaque" && kind !== "stream" &&
    !isUnknownCellSchema(schema);
}

/** Whether the schema's `type` admits "object" (an absent type admits all). */
function schemaTypeIncludesObject(type: JSONSchemaObj["type"]): boolean {
  return type === undefined ||
    type === "object" ||
    (Array.isArray(type) && type.includes("object"));
}

/**
 * Whether an object-typed schema names a required property the opaque leaf
 * (a `FabricPrimitive`) does not have. Required keys are checked with `in`
 * — prototype chain included, the same check the anyOf prefilters apply —
 * so a class accessor such as `FabricBytes.length` satisfies
 * `required: ["length"]` while a key the primitive lacks rejects it. The
 * nominal brand key that schemas from pre-vocabulary compilations require,
 * `FABRIC_SPECIAL_OBJECT_BRAND`, has no runtime existence and is satisfied
 * by the instance itself. A `FabricPrimitive`-typed schema is not gated here
 * (its type never includes "object").
 *
 * Presence is the whole check: property sub-schemas are NOT enforced
 * against a primitive's accessor values, so
 * `{type: "object", properties: {length: {type: "string"}}}` matches a
 * `FabricBytes` even though its `length` is a number. Schemas generated
 * from the real class types cannot express that mismatch, so enforcement
 * would only ever act on hand-written schemas; until that is worth the
 * accessor walk, shape errors of this kind pass validation.
 */
export function opaqueLeafMissesRequired(
  schema: JSONSchemaObj,
  value: FabricPrimitive,
): boolean {
  return schemaTypeIncludesObject(schema.type) &&
    Array.isArray(schema.required) &&
    schema.required.some((key) =>
      key !== FABRIC_SPECIAL_OBJECT_BRAND && !((key as string) in value)
    );
}

/**
 * Map JS typeof to its broad JSON Schema type, or null if unknown. Every
 * number is a `"number"`, including `NaN` and the infinities: they are
 * first-class stored values in this system (the codec and content hash both
 * represent them), so the schema projection must not hide them.
 */
function getPlainJsonType(
  value: unknown,
): JSONSchemaTypes | null {
  if (value === null) return "null";
  if (value === undefined) return "undefined";
  if (isString(value)) return "string";
  if (typeof value === "number") return "number";
  // A `bigint` is an integer, which schemaTypeMatchesValueType's subtype rule
  // reads as a "number" too.
  if (typeof value === "bigint") return "integer";
  if (isBoolean(value)) return "boolean";
  if (Array.isArray(value)) return "array";
  // A `FabricPrimitive` reports its specific type name; a schema saying
  // `"object"` still accepts it via schemaTypeMatchesValueType's subtype rule.
  if (value instanceof FabricPrimitive) {
    return value.schemaType;
  }
  if (isObjectNotArray(value)) return "object";
  return null;
}

/** Returns a value's schema type, distinguishing integers from other numbers. */
export function getJsonType(value: unknown): JSONSchemaTypes | null {
  return (typeof value === "number")
    ? getJsonNumberType(value)
    : getPlainJsonType(value);
}

/** `schema` with its references resolved, or `undefined` for a boolean one. */
function schemaWithRefsResolved(
  schema: JSONSchema | undefined,
): JSONSchema | undefined {
  if (!isObjectOrArray(schema)) return undefined;
  return resolveSchemaRefsCanonical(schema);
}

/**
 * Whether `schema`, its references resolved, types its position `unknown` and
 * nothing else: a union naming `unknown` beside other types decides by them.
 */
function isUnknownValueSchema(schema: JSONSchema | undefined): boolean {
  const resolved = schemaWithRefsResolved(schema);
  return isObjectOrArray(resolved) && resolved.type === "unknown";
}

/** Returns whether a schema requests a cell handle with no declared value shape. */
export function isUnknownCellSchema(schema: JSONSchema | undefined): boolean {
  const resolved = schemaWithRefsResolved(schema);
  return isObjectOrArray(resolved) &&
    (resolved.type === "unknown" ||
      (Array.isArray(resolved.type) && resolved.type.includes("unknown"))) &&
    SchemaObjectTraverser.hasAsCell(resolved);
}

/**
 * Drops a top-level `scope` from `schema` when it is narrower than
 * `targetScope`.
 *
 * A `scope` on a slot's schema places that slot's own content: a plain value
 * written there narrows into the scoped instance. A handle minted by
 * following a reference out of the slot to a different cell addresses that
 * cell, whose scope the reference already names. Keeping the slot's scope on
 * the handle would narrow a write through it into an instance of the
 * referenced cell that nobody else reads, and leave a redirect in the cell's
 * shared instance. A reference within the same cell is the slot's own
 * narrowing redirect, which the caller leaves alone.
 */
function withoutSlotValueScope(
  schema: JSONSchema,
  targetScope: CellScope,
): JSONSchema {
  if (
    !isObjectNotArray(schema) || !isCellScope(schema.scope) ||
    scopeRank(schema.scope) <= scopeRank(targetScope)
  ) {
    return schema;
  }
  const { scope: _slotScope, ...rest } = schema;
  return internSchema(rest);
}

/**
 * Get the link for a cell reached by following one link if available.
 * If doc.value does not contain a link, the cell will point to doc.address.
 *
 * @param context - The traversal's shared state, which records the crossing
 * @param doc - IAttestation for the location of the link
 * @param schema - JSONSchema for the item
 *
 * @returns a normalized full link which will have the address and schema
 *   information that we should use for the cell.
 */
function getNextCellLink(
  tx: IExtendedStorageTransaction,
  context: TraversalContext,
  doc: IMemorySpaceValueAttestation,
  schema: JSONSchema,
): NormalizedFullLink {
  // For my cell link, itemLink currently points to the last redirect
  // target, but we want cell properties to be based on the link value at
  // that location, so we effectively follow one more link if available.
  const lastLink = parseLink(doc.value, doc.address);
  if (lastLink !== undefined) {
    if (isUnknownCellSchema(schema)) {
      // Observing a handle consumes the source pointer's own label even when
      // its target value is unavailable or outside this reader's authority.
      readMaybeLink(tx, getNormalizedLink(doc.address));
    }
    if (readStatsActive) recordLinkResolution(tx);
    // This extra hop bypasses followPointer, so it carries the crossing
    // seam itself.
    markIfcBearingLinkCrossing(
      tx,
      doc.address.space,
      lastLink.schema,
      lastLink.id,
    );
    // The link may not have the asCell flags, so pull that from itemSchema.
    // Reader precedence, like every other crossing: the handle must not
    // carry the link's wider schema past the reader's.
    const readerSchema = lastLink.id === doc.address.id &&
        lastLink.space === doc.address.space
      ? schema
      : withoutSlotValueScope(schema, lastLink.scope);
    const combined = combineSchemaForLink(
      readerSchema,
      lastLink.schema ?? true,
    );
    const target = {
      ...lastLink,
      schema: lastLink.space === doc.address.space
        ? combined
        : schemaForSpaceCrossing(tx, doc.address.space, combined),
    };
    // A handle built over a link is that link followed from the position
    // the handle is declared at, as much as a value read through it is.
    noteDeclaredReadScope(
      tx,
      schemaFollowScopeCapMemoized(schema),
      lastLink.scope,
    );
    noteLinkCrossing(context, doc.address, target);
    return target;
  }
  // It's fine if we don't have a pointer. In that case, just use the doc
  // address. If I have asCell in the schema, but a plain value, we want
  // the cell to wrap that value at its current location.
  logger.debug("traverse", [
    "getNextCellLink with non-link doc value",
    doc.value,
  ]);
  return getNormalizedLink(doc.address, schema);
}

/**
 * Returns `path` followed by `part`, in an array of exactly that length.
 * Array spread leaves spare capacity in the copy, and a read journal keeps
 * every path the traversal records until its transaction ends.
 */
function appendToPath(path: StoredValuePath, part: string): StoredValuePath {
  const result = new Array<string>(path.length + 1);
  for (let index = 0; index < path.length; index++) {
    result[index] = path[index];
  }
  result[path.length] = part;
  assertStoredValuePath(result);
  return result;
}

/** Like `appendToPath()`, for several parts. */
function appendPartsToPath(
  path: StoredValuePath,
  parts: readonly string[],
): StoredValuePath {
  const result = new Array<string>(path.length + parts.length);
  for (let index = 0; index < path.length; index++) {
    result[index] = path[index];
  }
  for (let index = 0; index < parts.length; index++) {
    result[path.length + index] = parts[index];
  }
  assertStoredValuePath(result);
  return result;
}

/**
 * How a branch list combines its options: all of them together, as an `allOf`
 * does, or any one of them, as an `anyOf` or a `oneOf` does.
 */
type BranchCombinator = "allOf" | "anyOf";

/** One reading of a schema's validity for a value type by `schemaTypeValidity()`. */
interface TypeReading {
  /** The value type the reading asks about. */
  readonly valueType: JSONSchemaTypes;

  /**
   * The branch lists the reading has read, by their options, from the first
   * it reads. A schema with no `allOf`, `anyOf` or `oneOf` is read without
   * any.
   */
  lists?: Map<readonly JSONSchema[], BranchListReading>;

  /** Whether the current round reached a list again while it was open. */
  reachedAgain: boolean;
}

/**
 * What a `TypeReading` keeps about one array of options, read as one
 * combinator against one set of definitions. One array can be read both as an
 * `allOf` and as an `anyOf`, and against more than one set of definitions,
 * where a union with no definitions to hand its options holds options that
 * carry definitions of their own. It comes to something different each way,
 * so each way keeps its own, chained through `next`.
 */
interface BranchListReading {
  readonly combinator: BranchCombinator;
  readonly definitions: JSONSchemaObj["$defs"];

  /** The same options read another way. */
  next: BranchListReading | undefined;

  /** Whether the list is being read further up. */
  open: boolean;

  /** What the list came to in the current round, once read. */
  validity: TypeValidity | undefined;

  /**
   * What stands in for the list where it is reached again while open: what it
   * came to in the round before. A list with none matches nothing.
   */
  standIn: TypeValidity | undefined;

  /** Whether the current round reached the list again while it was open. */
  reachedAgain: boolean;
}

/**
 * `schemaTypeValidity()` verdicts for memoizable schemas, by value type. A
 * verdict reached through an external reference embeds registry content, so
 * the registry clear swaps the cache.
 */
let _typeValidities = new WeakMap<
  JSONSchemaObj,
  Map<JSONSchemaTypes, TypeValidity>
>();

onSchemaRegistryClear(() => {
  _typeValidities = new WeakMap();
});

/**
 * Canonical schema/type matching (extracted from SchemaObjectTraverser so the
 * write path can share it): whether a schema can match a value of the given
 * type name, with the same $ref resolution and allOf/anyOf/oneOf handling the
 * read-side validation uses.
 *
 * The verdict is kept per schema identity where the schema is memoizable. A
 * verdict reached while an external resolution missed is not kept, since the
 * document can still arrive.
 */
function schemaTypeValidity(
  schema: JSONSchema,
  valueType: JSONSchemaTypes,
): TypeValidity {
  if (typeof schema === "boolean" || !isMemoizableSchemaInput(schema)) {
    return readTypeValidity(schema, valueType);
  }
  let byType = _typeValidities.get(schema);
  const cached = byType?.get(valueType);
  if (cached !== undefined) return cached;
  const missesBefore = externalResolutionMissCount();
  const validity = readTypeValidity(schema, valueType);
  if (externalResolutionMissCount() === missesBefore) {
    if (byType === undefined) {
      byType = new Map();
      _typeValidities.set(schema, byType);
    }
    byType.set(valueType, validity);
  }
  return validity;
}

/**
 * Like {@link schemaTypeValidity}, without the memo.
 *
 * A schema that reaches itself again through a `$ref` — a union whose handle
 * branch names the union — presents one of its branch lists again, since
 * resolution hands back a definition's own list rather than a copy. A list
 * reached again while it is being read stands for what it comes to, which the
 * reading reaches as a least fixed point in rounds, as traversal does. The
 * first round takes such a list as matching nothing, whatever combinator
 * holds it, and each later round takes what the list came to in the round
 * before. A round reads each list once for each set of definitions it is read
 * against, so definitions that several lists share are read once however many
 * reach them.
 *
 * Every list is read whether or not another has already ruled the value out,
 * so every round reaches the same lists at the same points. In the order
 * `False`, `True`, `Unknown`, what a combinator comes to only moves up as what
 * it combines moves up, so each list comes to at least what it came to the
 * round before. A round in which every list reached again came to what stood
 * in for it is the least fixed point, and each list can move up only twice, so
 * the rounds number at most one more than twice the lists reached again.
 */
function readTypeValidity(
  schema: JSONSchema,
  valueType: JSONSchemaTypes,
): TypeValidity {
  const reading: TypeReading = { valueType, reachedAgain: false };
  for (;;) {
    const validity = typeValidityWithin(schema, reading);
    if (!reading.reachedAgain || listsSettled(reading)) return validity;
    startNextRound(reading);
  }
}

/** Whether every list reached again came to what stood in for it. */
function listsSettled(reading: TypeReading): boolean {
  for (const first of reading.lists?.values() ?? []) {
    for (
      let list: BranchListReading | undefined = first;
      list;
      list = list.next
    ) {
      if (
        list.reachedAgain &&
        list.validity !== (list.standIn ?? TypeValidity.False)
      ) return false;
    }
  }
  return true;
}

/** Lets what each list came to stand in for it in the next round. */
function startNextRound(reading: TypeReading): void {
  for (const first of reading.lists?.values() ?? []) {
    for (
      let list: BranchListReading | undefined = first;
      list;
      list = list.next
    ) {
      if (list.validity !== undefined) list.standIn = list.validity;
      list.validity = undefined;
      list.reachedAgain = false;
    }
  }
  reading.reachedAgain = false;
}

/** What `schema` comes to for the reading's value type, within `reading`. */
function typeValidityWithin(
  schema: JSONSchema,
  reading: TypeReading,
): TypeValidity {
  let resolved: JSONSchema | undefined = schema;
  if (isObjectOrArray(schema) && "$ref" in schema) {
    // Handle any top-level $ref in the schema
    resolved = resolveSchemaRefsCanonical(schema);
    if (resolved === undefined) {
      logger.warn(
        "traverse",
        () => ["Failed to resolve schema ref", schema],
      );
      return TypeValidity.False;
    }
  }
  if (ContextualFlowControl.isTrueSchema(resolved)) {
    return TypeValidity.True;
  } else if (ContextualFlowControl.isFalseSchema(resolved)) {
    return TypeValidity.False;
  }
  const schemaObj = resolved as JSONSchemaObj;
  const valueType = reading.valueType;
  // Check the top level type flag
  let typeValidity: TypeValidity.True | TypeValidity.Unknown | undefined;
  if ("type" in schemaObj) {
    if (Array.isArray(schemaObj["type"])) {
      const types = schemaObj["type"];
      const concreteMatch = types.some((type) =>
        type !== "unknown" && schemaTypeMatchesValueType(type, valueType)
      );
      // `unknown` admits anything, so it decides only when nothing else in the
      // list does. A concrete type beside it is a reader asking for the value
      // — including the shape a declaration takes once combined with an
      // `unknown` carried on a link — and answering that opaquely would
      // discard a declaration somebody made.
      if (types.includes("unknown")) {
        if (!concreteMatch) typeValidity = TypeValidity.Unknown;
      } else if (!concreteMatch) {
        return TypeValidity.False;
      }
    } else if (isString(schemaObj["type"])) {
      const type = schemaObj["type"];
      // `unknown` admits anything, and alone in the scalar form it is the whole
      // declaration, so it decides. The list form above is where a concrete
      // type can sit beside it and win.
      if (type === "unknown") {
        typeValidity = TypeValidity.Unknown;
      } else if (!schemaTypeMatchesValueType(type, valueType)) {
        return TypeValidity.False;
      }
    } else {
      // invalid schema type
      throw new Error("Invalid schema type");
    }
  }
  // Limited allOf, anyOf, and oneOf handling; oneOf is handled the same as
  // anyOf. Each list is read even once another has ruled the value out.
  const definitions = schemaObj.$defs;
  const allOfValidity = schemaObj.allOf &&
    branchListValidity(schemaObj.allOf, "allOf", definitions, reading);
  const anyOfValidity = schemaObj.anyOf &&
    branchListValidity(schemaObj.anyOf, "anyOf", definitions, reading);
  const oneOfValidity = schemaObj.oneOf &&
    branchListValidity(schemaObj.oneOf, "anyOf", definitions, reading);
  if (
    allOfValidity === TypeValidity.False ||
    anyOfValidity === TypeValidity.False ||
    oneOfValidity === TypeValidity.False
  ) {
    return TypeValidity.False;
  }
  // We can't rule out a matched type based on the logical `not` clause,
  // so we don't deal with that here.
  // We have four sources of validity, which are all and-ed together.
  // Since unknown disappears in type intersections, any true will win.
  const validities = [
    typeValidity,
    allOfValidity,
    anyOfValidity,
    oneOfValidity,
  ];
  if (
    validities.some((x) => x === TypeValidity.True) ||
    validities.every((x) => x === undefined)
  ) {
    return TypeValidity.True;
  }
  return TypeValidity.Unknown;
}

/**
 * What the branch list `options`, read against `definitions`, comes to within
 * `reading`: every option together for an `allOf`, and any one of them for an
 * `anyOf` or a `oneOf`.
 */
function branchListValidity(
  options: readonly JSONSchema[],
  combinator: BranchCombinator,
  definitions: JSONSchemaObj["$defs"],
  reading: TypeReading,
): TypeValidity {
  reading.lists ??= new Map();
  const first = reading.lists.get(options);
  let list = first;
  while (
    list !== undefined &&
    (list.combinator !== combinator || list.definitions !== definitions)
  ) list = list.next;
  if (list === undefined) {
    list = {
      combinator,
      definitions,
      next: first,
      open: false,
      validity: undefined,
      standIn: undefined,
      reachedAgain: false,
    };
    reading.lists.set(options, list);
  }
  if (list.validity !== undefined) return list.validity;
  if (list.open) {
    list.reachedAgain = true;
    reading.reachedAgain = true;
    return list.standIn ?? TypeValidity.False;
  }
  list.open = true;
  list.validity = combinator === "allOf"
    ? everyOptionValidity(options, definitions, reading)
    : someOptionValidity(options, definitions, reading);
  list.open = false;
  return list.validity;
}

/** What an `allOf` over `options` comes to: unknown & T => T. */
function everyOptionValidity(
  options: readonly JSONSchema[],
  definitions: JSONSchemaObj["$defs"],
  reading: TypeReading,
): TypeValidity {
  let ruledOut = false;
  let match: TypeValidity.True | TypeValidity.Unknown | undefined;
  for (const option of options) {
    const valid = typeValidityWithin(
      cfcSchemaWithInheritedDefs(option, definitions),
      reading,
    );
    // ignore undefined result (unknown type), but if any option returns
    // false, the whole thing is false
    if (valid === TypeValidity.False) {
      ruledOut = true;
    } else if (valid === TypeValidity.True) {
      match = TypeValidity.True;
    } else if (match === undefined) {
      match = TypeValidity.Unknown;
    }
  }
  return ruledOut ? TypeValidity.False : match ?? TypeValidity.True;
}

/** What an `anyOf` or `oneOf` over `options` comes to: unknown | T => unknown. */
function someOptionValidity(
  options: readonly JSONSchema[],
  definitions: JSONSchemaObj["$defs"],
  reading: TypeReading,
): TypeValidity {
  let match: TypeValidity.True | TypeValidity.Unknown | undefined;
  for (const option of options) {
    if (ContextualFlowControl.isTrueSchema(option)) {
      // unknown | any => any
      match = TypeValidity.True;
      break;
    }
    const valid = typeValidityWithin(
      cfcSchemaWithInheritedDefs(option, definitions),
      reading,
    );
    if (valid === TypeValidity.False) {
      continue;
    } else if (match !== TypeValidity.Unknown) {
      // For a oneOf this may be more than one, but we don't know that the
      // rest of the validation will pass, so don't reject.
      match = valid;
    }
  }
  return match ?? TypeValidity.False;
}

/**
 * Whether `schema` answers a value of `valueType` opaquely — the position
 * declares a reference, and nothing in the declaration asks for the value.
 *
 * Exported so the lazy view decides it the same way traversal does; a reader
 * must not be able to tell which path answered.
 */
export function isOpaquePosition(
  schema: JSONSchema,
  valueType: JSONSchemaTypes,
): boolean {
  return schemaTypeValidity(schema, valueType) === TypeValidity.Unknown;
}

/**
 * Boolean face of the canonical matcher for callers outside this module
 * (notably the write-side scope-isolation guard in data-updating.ts):
 * `Unknown` counts as accepting, since it cannot be ruled out. Judged with
 * the exact same logic the read side uses to reject, so the write-side
 * warning and the read-side behavior cannot drift apart.
 */
export function schemaAcceptsType(
  schema: JSONSchema,
  valueType: JSONSchemaTypes,
): boolean {
  return schemaTypeValidity(schema, valueType) !== TypeValidity.False;
}

/**
 * Returns the schema supplying an object property's fallback after projection.
 * Only declared properties participate; a null default does not fill a missing
 * or rejected property. Top-level absent-value defaults are a separate rule.
 *
 * The default is the property schema's own, read after its root `$ref` is
 * resolved. One declared inside a combinator branch of that schema is not a
 * property fallback: it is applied, on both read paths, only by traversing
 * that branch against a value, and an absent or rejected property has no
 * branch traversed.
 */
export function getPropertyDefaultSchema(
  schema: JSONSchema | undefined,
  key: string,
): JSONSchemaObj | undefined {
  if (
    !isObjectOrArray(schema) || !schema.properties ||
    !Object.hasOwn(schema.properties, key)
  ) return undefined;
  const child = ContextualFlowControl.getSchemaAtPath(schema, [key]);
  if (!isObjectOrArray(child)) return undefined;
  const resolved = ContextualFlowControl.resolveSchemaRefs(child);
  return isObjectOrArray(resolved) && resolved.default != undefined
    ? resolved
    : undefined;
}

/** Returns the permitted substitute for an array item whose traversal fails. */
export function arrayItemFallbackType(
  schema: JSONSchema,
): "undefined" | "null" | undefined {
  if (schemaAcceptsType(schema, "undefined")) return "undefined";
  if (schemaAcceptsType(schema, "null")) return "null";
  return undefined;
}

/**
 * Returns whether an inline array element takes its identity from its value.
 * Links keep their referent's identity and cell handles keep the selected slot.
 */
export function arrayItemUsesValueIdentity(
  value: FabricValue,
  schema: JSONSchema | undefined,
): boolean {
  return isObjectOrArray(value) && !isSigilLink(value) &&
    !SchemaObjectTraverser.hasAsCell(schema);
}
