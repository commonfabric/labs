import {
  debugStr,
  deepFreeze,
  type FabricValue,
  isDeepFrozen,
  isWalkableObjectOrArray,
} from "@commonfabric/data-model";
import { linkRefFrom } from "@commonfabric/data-model/cell-rep";
import {
  deepFrozenCloneAndInternSchema,
  internSchema,
  isNontrivialSchema,
  toDeepFrozenSchema,
} from "@commonfabric/data-model-schema";
import {
  containsExternalSchemaRef,
  isExternalSchemaRef,
} from "@commonfabric/data-model-schema/schema-refs";
import type { JSONSchemaObj } from "@commonfabric/api";
import {
  decomposeSchema,
  recomposeSchema,
  SchemaNotDecomposableError,
  SchemaNotRecomposableError,
} from "./schema-decompose.ts";
import { mapLinkSchemas } from "@commonfabric/memory/v2/schema-table-links";
import {
  externalResolutionMissCount,
  lookupSchemaDocument,
  noteExternalResolutionMiss,
  onSchemaRegistryClear,
  registerSchemaDocument,
} from "./schema-registry.ts";
import type { MetaLinkField } from "./meta-seam.ts";
import type {
  IExtendedStorageTransaction,
  IMemorySpaceAddress,
  IReadOptions,
} from "./storage/interface.ts";
import { getContentAddressedSchemasConfig } from "./schema-doc-config.ts";
import {
  isObjectNotArray,
  isObjectOrArray,
} from "@commonfabric/js-values/types";
import { getLogger } from "@commonfabric/logger";

import type {
  AnyCell,
  DerivedInternalCellDescriptor,
  JSONSchema,
  JSONValue,
} from "./builder/types.ts";
import {
  type Cell,
  cellBinding,
  cellRuntime,
  isAnyCell,
  isCell,
  type MemorySpace,
  type Stream,
} from "./cell.ts";
import {
  ContextualFlowControl,
  resolveExternalRootRefForStructure,
  resolveRootRefForStructure,
} from "./cfc.ts";
import { resolveExternalCfcSchemaRefAsDocument } from "./cfc/schema-refs.ts";
import { createRef } from "./create-ref.ts";
import { pinImmutableCell } from "./immutable-cell.ts";
import { ensureExternalSchemaClosure } from "./schema-ifc.ts";
import {
  areNormalizedLinksSame,
  isNormalizedLink,
  isPrimitiveCellLink,
  NormalizedFullLink,
  NormalizedLink,
  parseLinkPrimitive,
  PrimitiveCellLink,
} from "./link-types.ts";
import {
  CellResultInternals,
  getCellOrThrow,
  isCellResultForDereferencing,
} from "./query-result-proxy.ts";
import { ignoreReadForScheduling } from "./scheduler.ts";
import type { CellLinkRefPayload, SigilLink } from "./sigil-types.ts";
import { toURI } from "./uri-utils.ts";

export * from "./link-types.ts";

/**
 * A type reflecting all possible link formats, including cells themselves.
 */
export type CellLink =
  | Cell<any>
  | Stream<any>
  | CellResultInternals
  | PrimitiveCellLink;

/**
 * Check if value is any kind of link or linkable entity
 */
export function isCellLink(
  value: any,
): value is CellLink {
  return (
    isCellResultForDereferencing(value) ||
    isPrimitiveCellLink(value) ||
    isCell(value)
  );
}

/**
 * Parse any link-like value to normalized format
 *
 * Overloads just help make fields non-optional that can be guaranteed to exist
 * in various combinations.
 */
export function parseLink(
  value: AnyCell<any>,
): NormalizedFullLink;
export function parseLink(
  value: CellLink,
  base: AnyCell<any> | NormalizedFullLink | IMemorySpaceAddress,
): NormalizedFullLink;
export function parseLink(
  value: CellLink,
  base?: AnyCell<any> | NormalizedLink | IMemorySpaceAddress,
): NormalizedLink;
export function parseLink(
  value: any,
  base: AnyCell<any> | NormalizedFullLink | IMemorySpaceAddress,
): NormalizedFullLink | undefined;
export function parseLink(
  value: any,
  base?: AnyCell<any> | NormalizedLink | IMemorySpaceAddress,
): NormalizedLink | undefined;
export function parseLink(
  value: any,
  base?: AnyCell<any> | NormalizedLink | IMemorySpaceAddress,
): NormalizedLink | undefined {
  // Has to be first, since below we check for "/" in value and we don't want to
  // see userland "/".
  if (isCellResultForDereferencing(value)) value = getCellOrThrow(value);

  if (isCell(value)) return value.getAsNormalizedFullLink();

  if (isPrimitiveCellLink(value)) {
    // A sigil-parsed link is DATA-DERIVED (link-types.ts `viaLinkHop`):
    // it names somebody else's doc, so a later read that dead-ends at
    // that doc missing is an unresolved input, not a known absence.
    const markDerived = <L extends NormalizedLink | undefined>(link: L): L =>
      link === undefined
        ? link
        : pinImmutableCell({ ...link, viaLinkHop: true as const }, link.id);
    if (!base) {
      return markDerived(parseLinkPrimitive(value));
    } else if (isAnyCell(base)) {
      return markDerived(
        parseLinkPrimitive(value, base.getAsNormalizedFullLink()),
      );
    } else if (isNormalizedLink(base)) {
      return markDerived(parseLinkPrimitive(value, base));
    }
    throw new Error(`Unexpected link base: ${base}`);
  }
  return undefined;
}

/**
 * Parse any link-like value to normalized format, throwing on failure
 */
export function parseLinkOrThrow(
  value: any,
  baseCell?: Cell,
): NormalizedLink {
  const result = parseLink(value, baseCell);
  if (!result) {
    throw new Error(
      debugStr`Cannot parse value as link: $quote${value}`,
    );
  }
  return result;
}

// Link identity (`areNormalizedLinksSame` and neighbors) lives in
// ./link-types.ts — one canonical implementation — and reaches importers of
// this module through the `export *` above.

// Successful externalization depends on schema documents registered during
// the current lease epoch. Frozen source schemas keep stable identity, so the
// external reference can be reused until that registry clears.
let externalizedLinkSchemaCache = new WeakMap<
  object,
  Map<KeepAsCell, JSONSchema>
>();
// Only complete closures produce cached values. The registry's retention
// lease bounds their reuse, and every lookup still checks closure availability.
let recomposedLinkSchemaCache = new WeakMap<JSONSchemaObj, JSONSchema>();
const schemaClosureLogger = getLogger("schema-closure");
onSchemaRegistryClear(() => {
  externalizedLinkSchemaCache = new WeakMap();
  recomposedLinkSchemaCache = new WeakMap();
});

/**
 * Replaces an inline schema with a reference to content-addressed schema
 * documents (`docs/specs/content-addressed-schemas.md`, Phases 1 and 2;
 * `contentAddressedSchemas` flag) — the shared emission for link schemas
 * and `$alias` binding schemas. Decomposition registers the closure in
 * the realm registry — in-session resolution works immediately — and the
 * commit pipeline materializes the documents into the destination space in
 * the same transaction as the write that carries the reference (the
 * write-side delivery guarantee). Input decomposition refuses stays inline,
 * exactly as with the flag off.
 */
export function externalizeSchema(schema: JSONSchemaObj): JSONSchema {
  try {
    const { rootRef, documents } = decomposeSchema(schema, {
      resolveDocument: lookupSchemaDocument,
    });
    for (const [hash, document] of documents) {
      registerSchemaDocument(hash, document);
    }
    return internSchema({ $ref: rootRef });
  } catch (error) {
    if (error instanceof SchemaNotDecomposableError) return schema;
    throw error;
  }
}

/**
 * The self-contained schema a link carries across a space boundary. Its
 * external documents are loaded from the space holding the declaration;
 * the target space need not hold them. A declaration inside an immutable
 * document, which no space stores, is held by the space in the address
 * naming that document, or by the registry alone for a document minted
 * from a value no space has stored. An incomplete declaration selects
 * nothing until its missing documents arrive. A declaration the decomposer
 * rejects, or one whose documents do not fit the references to them, logs a
 * warning and selects nothing; any other error propagates.
 */
export function schemaForSpaceCrossing(
  tx: IExtendedStorageTransaction,
  sourceSpace: MemorySpace,
  schema: JSONSchema | undefined,
): JSONSchema | undefined {
  if (!containsExternalSchemaRef(schema)) return schema;
  if (!ensureExternalSchemaClosure(tx, sourceSpace, schema)) return false;
  const interned = internSchema(schema as JSONSchemaObj);
  const cached = recomposedLinkSchemaCache.get(interned);
  if (cached !== undefined) return cached;
  try {
    const { rootRef, documents } = decomposeSchema(interned, {
      resolveDocument: lookupSchemaDocument,
    });
    const result = recomposeSchema(rootRef, (hash) => documents.get(hash));
    recomposedLinkSchemaCache.set(interned, result);
    return result;
  } catch (error) {
    if (
      !(error instanceof SchemaNotDecomposableError ||
        error instanceof SchemaNotRecomposableError)
    ) {
      throw error;
    }
    schemaClosureLogger.warn("schema-closure", () => [
      "Link schema cannot be recomposed; it selects nothing:",
      sourceSpace,
      error.message,
    ]);
    return false;
  }
}

// The inline form each external reference recomposed to, by reference.
// Recomposition builds a fresh closure every time; a reference names one
// content, so the form it recomposed to in this registry epoch is the form
// it has.
let inlinedSchemaByRef = new Map<string, FabricValue>();
onSchemaRegistryClear(() => {
  inlinedSchemaByRef = new Map();
});

/**
 * Rewrites reference-form link schemas inside `value` back to their inline
 * (recomposed) form, for a value whose reader has no registry to resolve a
 * reference in: one encoded into a portable `data:` identifier, one about
 * to cross the runtime boundary, and the content identity two immutable
 * documents are compared by. A reference whose closure the registry cannot
 * supply stays a reference.
 */
export function inlineExternalSchemaRefsInValue<T extends FabricValue>(
  value: T,
): T {
  return mapLinkSchemas(value, (schema) => {
    if (!isObjectNotArray(schema)) return schema;
    const ref = schema.$ref;
    if (typeof ref !== "string" || !isExternalSchemaRef(ref)) return schema;
    const inlined = inlinedSchemaByRef.get(ref);
    if (inlined !== undefined) return inlined;
    try {
      // Recomposition never mints an empty `$defs` (a closure of one
      // document returns the body alone), so the result rides as it is. A
      // schema document is plain JSON, hence a FabricValue.
      const recomposed = internSchema(
        recomposeSchema(ref, lookupSchemaDocument),
      ) as FabricValue;
      inlinedSchemaByRef.set(ref, recomposed);
      return recomposed;
    } catch {
      noteExternalResolutionMiss();
      return schema;
    }
  }) as T;
}

const wireEncoder = new TextEncoder();

/**
 * The bytes `value` takes on the wire, where frames are UTF-8 JSON;
 * `undefined` for a value JSON cannot serialize, a cyclic one among them.
 */
function wireByteLength(value: unknown): number | undefined {
  try {
    return wireEncoder.encode(JSON.stringify(value)).byteLength;
  } catch {
    return undefined;
  }
}

/**
 * Rewrites inline link schemas inside `value` to their reference form, the
 * form a link created by `createSigilLinkFromParsedLink()` carries with the
 * flag on, registering each closure in the realm registry as that does. A
 * value a pattern built by hand carries its link schemas inline, and written
 * as it stands into an ordinary document it would store, and send, every
 * closure in full for every link. A reference already stamped, a trivial
 * schema, a schema decomposition refuses, and a schema that takes no more
 * wire bytes than the reference that would replace it (a bare handle stamp
 * such as `{ asCell: ["stream"] }`, which readers combine structurally) ride
 * through unchanged. A cyclic schema has no inline wire form, so its
 * reference always replaces it. The value is rebuilt only along the paths
 * that change, so a value carrying nothing to rewrite is returned as it is.
 */
export function externalizeLinkSchemasInValue<T extends FabricValue>(
  value: T,
): T {
  return mapLinkSchemas(value, (schema) => {
    if (!isObjectNotArray(schema) || !isNontrivialSchema(schema)) {
      return schema;
    }
    if (typeof schema.$ref === "string" && isExternalSchemaRef(schema.$ref)) {
      return schema;
    }
    const externalized = externalizeLinkSchema(
      schema as JSONSchema,
      KeepAsCell.All,
    );
    if (
      !isObjectNotArray(externalized) ||
      typeof externalized.$ref !== "string" ||
      !isExternalSchemaRef(externalized.$ref)
    ) {
      return schema;
    }
    const inlineBytes = wireByteLength(schema);
    const referenceBytes = wireByteLength(externalized);
    if (
      inlineBytes !== undefined && referenceBytes !== undefined &&
      inlineBytes <= referenceBytes
    ) {
      return schema;
    }
    return externalized as FabricValue;
  }) as T;
}

/**
 * Creates a sigil link, optionally a write redirect, with shared logic
 */
export function createSigilLinkFromParsedLink(
  link: NormalizedLink,
  options: {
    base?: Cell<any> | NormalizedFullLink;
    includeSchema?: boolean;
    overwrite?: "redirect" | "this"; // default is "this"
    // Which asCell entries to preserve in the included schema. When omitted,
    // streams are kept (see below) and all other asCell entries are stripped.
    keepAsCell?: KeepAsCell;
  } = {},
): SigilLink {
  // The payload is built in full before the link is made, since a link's
  // payload is fixed once it is.
  const reference: CellLinkRefPayload = {
    path: link.path.map((p) => p.toString()),
  };

  // Handle base cell for relative references
  if (options.base) {
    const baseLink = isCell(options.base)
      ? options.base.getAsNormalizedFullLink()
      : options.base;

    // Only include id if it's different from base
    if (link.id !== baseLink.id) reference.id = toURI(link.id);

    // Only include space if it's different from base
    if (link.space && link.space !== baseLink.space) {
      reference.space = link.space;
    }
    if (link.scope && link.scope !== baseLink.scope) {
      reference.scope = link.scope;
    }
  } else {
    reference.id = link.id;
    if (link.space) reference.space = link.space;
    if (link.scope) reference.scope = link.scope;
  }

  // Include schema if requested. Empty `{}` and JSON Schema `true` are
  // permissive and should not turn links into schema-bearing links.
  if (options.includeSchema && link.schema !== undefined) {
    // Default to keeping streams unless a broader mode was requested.
    const keepAsCell = options.keepAsCell ?? KeepAsCell.OnlyStream;
    const schema = getContentAddressedSchemasConfig()
      ? externalizeLinkSchema(link.schema, keepAsCell)
      : sanitizeSchemaForLinks(link.schema, keepAsCell);
    if (isNontrivialSchema(schema)) {
      reference.schema = schema;
    }
  }

  // Option overrides link value
  if (options.overwrite) {
    if (options.overwrite === "redirect") reference.overwrite = "redirect";
    // else: "this" is the default
  } else if (link.overwrite === "redirect") {
    reference.overwrite = "redirect";
  }

  return pinImmutableCell(
    linkRefFrom<CellLinkRefPayload>(reference),
    link.id,
  );
}

/**
 * Returns `schema` stamped as a stream position: a `stream` entry at the
 * front of its `asCell` list, over the event schema the stream accepts. An
 * `asCell` entry the event schema already carries describes the event and
 * stays behind the stamp, which is the order the runtime reads a list of
 * kinds in. A schema whose front entry is already `stream` is returned as it
 * is; one that declares the stream only through a reference or a union is
 * stamped like any other, since the readers that mint a handle from a link's
 * schema look at its root alone. This is the declaration every link to a
 * stream carries, since the document behind a stream holds nothing that says
 * what the position is.
 *
 * The result is interned and remembered per input schema, so a stream
 * serialized again and again hands link serialization the same frozen
 * schema each time, which is what its own caches key on.
 */
export function declareStreamSchema(
  schema: JSONSchema | undefined,
): JSONSchema {
  if (schema === undefined || schema === true) {
    return UNTYPED_STREAM_SCHEMA;
  }
  if (schema === false) {
    return EVENTLESS_STREAM_SCHEMA;
  }
  if (
    ContextualFlowControl.getAsCellKind(
      ContextualFlowControl.getAsCellValues(
        resolveExternalRootRefForStructure(schema),
      ).at(0),
    ) === "stream"
  ) return schema;
  const remembered = declaredStreamSchemas.get(schema);
  if (remembered !== undefined) return remembered;
  const entries = Array.isArray(schema.asCell) ? schema.asCell : [];
  const declared = internSchema({
    ...schema,
    asCell: ["stream", ...entries],
  });
  declaredStreamSchemas.set(schema, declared);
  return declared;
}

const UNTYPED_STREAM_SCHEMA = internSchema({ asCell: ["stream"] });
const EVENTLESS_STREAM_SCHEMA = internSchema({
  not: true,
  asCell: ["stream"],
});
const declaredStreamSchemas = new WeakMap<object, JSONSchema>();

/**
 * Controls which `asCell` schema entries survive {@link sanitizeSchemaForLinks}.
 */
export enum KeepAsCell {
  // Strip all asCell entries (cell, opaque, and stream).
  None = "None",
  // Keep the asCell entry whole when its outer handle is a stream or a
  // database handle, the two kinds a result publishes as a capability rather
  // than as a value, or is a scoped cell handle that trusted pattern code
  // marks to keep (`__ctPreservePatternResultCell`). Strip every other entry.
  OnlyStream = "OnlyStream",
  // Keep what `OnlyStream` keeps, and of any other entry the handles from its
  // first opaque one inward, so `["cell", "opaque"]` keeps `["opaque"]`: the
  // form a pattern's result schema takes, since an opaque position is a
  // reference its holder does not read through, and a load or a read that
  // follows it reads documents nobody asked for.
  Unread = "Unread",
  // Keep the entire asCell entry (preserves cell, opaque, and stream).
  All = "All",
}

/** Whether `mode` keeps what {@link KeepAsCell.OnlyStream} keeps. */
function keepsStreams(mode: KeepAsCell): boolean {
  return mode === KeepAsCell.OnlyStream || mode === KeepAsCell.Unread;
}

/**
 * Whether `schema` declares its position an opaque reference: one whose
 * holder does not read through it. That is a schema whose outermost handle
 * is opaque, a reference to a definition that is one, among `definitions`
 * where the schema carries none of its own, or a union whose every option is
 * one. A union with any other option is not: which option holds turns on the
 * value, and a read that tries the other option follows the link.
 */
export function declaresOpaqueReference(
  schema: JSONSchema | undefined,
  definitions?: JSONSchemaObj["$defs"],
): boolean {
  return declaresOpaqueReferenceWithin(schema, definitions, new Set());
}

/**
 * Helper for {@link declaresOpaqueReference}, which holds the schemas being
 * read in `open`, so that a union reaching itself through an option reads as
 * declaring none by way of itself.
 */
function declaresOpaqueReferenceWithin(
  schema: JSONSchema | undefined,
  definitions: JSONSchemaObj["$defs"],
  open: Set<object>,
): boolean {
  if (!isObjectOrArray(schema) || open.has(schema)) return false;
  const kindOf = (declaring: JSONSchemaObj) =>
    ContextualFlowControl.getAsCellKind(
      ContextualFlowControl.getAsCellValues(declaring).at(0),
    );
  // The handle written beside a reference is the position's own.
  const own = kindOf(schema);
  if (own !== undefined) return own === "opaque";
  const declaring = resolveRootRefForStructure(
    schema.$defs === undefined && definitions !== undefined
      ? { ...schema, $defs: definitions }
      : schema,
  );
  const resolved = kindOf(declaring);
  if (resolved !== undefined) return resolved === "opaque";
  open.add(schema);
  try {
    const within = declaring.$defs ?? definitions;
    return [declaring.anyOf, declaring.oneOf].some((options) =>
      Array.isArray(options) && options.length > 0 &&
      options.every((option) =>
        declaresOpaqueReferenceWithin(option, within, open)
      )
    );
  } finally {
    open.delete(schema);
  }
}

const PRESERVE_PATTERN_RESULT_CELL = "__ctPreservePatternResultCell";

// Identity-keyed memo for `sanitizeSchemaForLinks` (see the function body).
// Values are always deep-frozen OBJECT schemas: boolean/undefined inputs take
// the early return and never reach the memo, and outputs are frozen before
// caching (their sub-trees are shared across callers).
//
// Dropped on the registry-clear transition, per the registry's rule for
// resolution-success memos: a sanitized result can EMBED references the
// strip minted (re-externalized sanitized documents), and those documents
// live in the epoch's registry. A result cached in one epoch would keep
// stamping references the next epoch's writer cannot stage — the link
// would ship without its closure, and the stored schema would go cold.
let _sanitizeCache = new WeakMap<
  object,
  Map<KeepAsCell, JSONSchema & object>
>();
onSchemaRegistryClear(() => {
  _sanitizeCache = new WeakMap();
});

/**
 * Traverse schema and remove all asCell flags.
 * Also handles circular references by using JSON Schema $ref.
 *
 * When circular references are detected, they are extracted to a $defs
 * section and replaced with $ref pointers. This ensures the output can
 * be safely serialized with JSON.stringify without exponential growth
 * or circular reference errors.
 */
export function sanitizeSchemaForLinks(
  schema: JSONSchema,
  keepAsCell?: KeepAsCell,
): JSONSchema;
export function sanitizeSchemaForLinks(
  schema: JSONSchema | undefined,
  keepAsCell?: KeepAsCell,
): JSONSchema | undefined;
export function sanitizeSchemaForLinks(
  schema: JSONSchema | undefined,
  keepAsCell: KeepAsCell = KeepAsCell.None,
): JSONSchema | undefined {
  return sanitizeSchemaForLinksInternal(schema, keepAsCell, "mutable");
}

/**
 * Sanitize a link schema and return its canonical frozen instance. Binding
 * callers already intern their result; reuse the cached frozen strip instead
 * of cloning its root and hashing that clone on every binding.
 */
export function sanitizeAndInternSchemaForLinks(
  schema: JSONSchema,
  keepAsCell?: KeepAsCell,
): JSONSchema;
export function sanitizeAndInternSchemaForLinks(
  schema: JSONSchema | undefined,
  keepAsCell?: KeepAsCell,
): JSONSchema | undefined;
export function sanitizeAndInternSchemaForLinks(
  schema: JSONSchema | undefined,
  keepAsCell: KeepAsCell = KeepAsCell.None,
): JSONSchema | undefined {
  return sanitizeSchemaForLinksInternal(schema, keepAsCell, "canonical");
}

/**
 * Like `sanitizeSchemaForLinks()`, except that the result is deep-frozen. Its
 * root is still an object of its own, and `schema` is left as it was: a part
 * of a mutable `schema` nested too deep for the strip to rebuild is copied
 * into the result, where `sanitizeSchemaForLinks()` carries it by reference.
 */
export function sanitizeAndFreezeSchemaForLinks(
  schema: JSONSchema,
  keepAsCell?: KeepAsCell,
): JSONSchema;
export function sanitizeAndFreezeSchemaForLinks(
  schema: JSONSchema | undefined,
  keepAsCell?: KeepAsCell,
): JSONSchema | undefined;
export function sanitizeAndFreezeSchemaForLinks(
  schema: JSONSchema | undefined,
  keepAsCell: KeepAsCell = KeepAsCell.None,
): JSONSchema | undefined {
  return sanitizeSchemaForLinksInternal(schema, keepAsCell, "frozen");
}

/**
 * The form `sanitizeSchemaForLinksInternal()` returns a strip in: a schema
 * the caller may change, a deep-frozen schema with a root of its own, or the
 * canonical interned instance.
 */
type SanitizedForm = "mutable" | "frozen" | "canonical";

/**
 * Helper for `sanitizeSchemaForLinksInternal()`, which returns the memoized
 * deep-frozen strip `strip` in the form `form`.
 */
function memoizedStripAs(
  strip: JSONSchema & object,
  form: SanitizedForm,
): JSONSchema {
  switch (form) {
    case "canonical":
      return internSchema(strip);
    case "frozen":
      return deepFreeze({ ...strip });
    case "mutable":
      return { ...strip };
  }
}

function sanitizeSchemaForLinksInternal(
  schema: JSONSchema | undefined,
  keepAsCell: KeepAsCell,
  form: SanitizedForm,
): JSONSchema | undefined {
  if (schema === undefined || typeof schema === "boolean") {
    return schema;
  }
  // A reference-form schema sanitizes as its resolved document: the strip is
  // a structural operation, and letting a reference pass through unstripped
  // would carry `asCell` entries into stored link schemas the flag-off
  // sanitize removed — a reader would mint handles where values are
  // expected. The sanitized (inline) result re-externalizes at the emission
  // site as usual; an unresolvable reference passes through unchanged (the
  // helper returns it as it is, and a reference has nothing to strip).
  const missesBefore = externalResolutionMissCount();
  schema = resolveExternalRootRefForStructure(schema);

  // Memoize complete resolutions by input identity and stripping mode within
  // a registry epoch. At pattern-build time the same interned/frozen
  // schema is sanitized repeatedly — measured ~46% of calls repeat a frozen
  // input, carrying ~half of the total strip time. Only deep-frozen inputs are
  // memoized (a mutable input's identity could go stale), matching the
  // identity-keyed-memo guard `traverse.ts` uses; `isDeepFrozen` is O(1) for the
  // already-frozen/cached inputs we hit here. The cache holds a deep-frozen
  // result. The mutable API returns a fresh shallow clone because reactive
  // callers can depend on its top-level identity. Binding callers request the
  // canonical result and can reuse both its identity and its cached hash.
  // The frozen form is that clone, frozen: its root stays an object of its
  // own because `createRef()` hashes an object it reaches twice in one cause
  // as `null`, so two positions of a graph sharing one schema object would
  // derive other ids than two positions holding equal ones.
  // A missing external document can change the result when it arrives, so
  // only complete resolutions enter the cache.
  const memoizable = isDeepFrozen(schema);
  if (memoizable) {
    const hit = _sanitizeCache.get(schema)?.get(keepAsCell);
    if (hit !== undefined) return memoizedStripAs(hit, form);
  }

  // Collect existing $defs names to avoid collisions
  const existingDefNames = new Set<string>();
  if ("$defs" in schema) {
    const existingDefs = schema.$defs;
    if (existingDefs && typeof existingDefs === "object") {
      for (const name of Object.keys(existingDefs)) {
        existingDefNames.add(name);
      }
    }
  }

  // Context for tracking circular references and generating $defs
  const context: SanitizeContext = {
    seen: new Map(),
    inProgress: new Set(),
    defs: {},
    defCounter: 0,
    reservedNames: existingDefNames,
    keepAsCell,
    copyBelowDepthCap: form === "frozen",
  };

  const stripped = recursiveStripAsCellFromSchema(schema, context, 0);

  // If we generated any $defs, add them to the root schema (merging existing).
  const output = Object.keys(context.defs).length > 0
    ? {
      ...stripped,
      $defs: { ...(stripped?.$defs || {}), ...context.defs },
    }
    : stripped;

  if (memoizable && externalResolutionMissCount() === missesBefore) {
    let byMode = _sanitizeCache.get(schema);
    if (byMode === undefined) {
      byMode = new Map();
      _sanitizeCache.set(schema, byMode);
    }
    // Deep-freeze the cached result: every form shares this sub-tree across
    // callers, so a consumer mutating a nested node
    // would otherwise silently poison every later same-schema build — frozen,
    // such a mutation throws loudly instead. Freezing only touches objects this
    // call built: the strip rebuilds every node, and its depth-capped bail
    // returns sub-trees of the input, which is deep-frozen on this path.
    const frozen = deepFreeze(output) as JSONSchema & object;
    byMode.set(keepAsCell, frozen);
    return memoizedStripAs(frozen, form);
  }

  switch (form) {
    case "canonical":
      return deepFrozenCloneAndInternSchema(output);
    case "frozen":
      // Freezing in place changes nothing the caller holds. The strip
      // rebuilds every record and array it walks, and for this form copies
      // what lies below its depth cap. What it carries by reference is a
      // `FabricPrimitive`, which is frozen from its construction, or a
      // function, which `deepFreeze()` leaves as it is.
      return deepFreeze(output);
    case "mutable":
      return output;
  }
}

/** Sanitizes and externalizes a link schema, memoizing frozen inputs. */
function externalizeLinkSchema(
  schema: JSONSchema,
  keepAsCell: KeepAsCell,
): JSONSchema {
  const cacheable = isObjectOrArray(schema) && isDeepFrozen(schema);
  const cached = cacheable
    ? externalizedLinkSchemaCache.get(schema)?.get(keepAsCell)
    : undefined;
  if (cached !== undefined) return cached;
  const missesBefore = externalResolutionMissCount();
  const sanitized = sanitizeSchemaForLinks(schema, keepAsCell);
  if (!isObjectNotArray(sanitized) || !isNontrivialSchema(sanitized)) {
    return sanitized;
  }
  const externalized = externalizeSchema(sanitized);
  if (
    cacheable && externalResolutionMissCount() === missesBefore &&
    isObjectNotArray(externalized) &&
    typeof externalized.$ref === "string" &&
    isExternalSchemaRef(externalized.$ref)
  ) {
    let byMode = externalizedLinkSchemaCache.get(schema);
    if (byMode === undefined) {
      byMode = new Map();
      externalizedLinkSchemaCache.set(schema, byMode);
    }
    byMode.set(keepAsCell, externalized);
  }
  return externalized;
}

interface SanitizeContext {
  // Maps original schema objects to their processed results
  seen: Map<any, any>;
  // Tracks schemas currently being processed (for cycle detection)
  inProgress: Set<any>;
  // Accumulated $defs for circular schemas
  defs: Record<string, any>;
  // Counter for generating unique def names
  defCounter: number;
  // Reserved def names (from existing $defs in input schema)
  reservedNames: Set<string>;
  // Which asCell entries to preserve while stripping.
  keepAsCell: KeepAsCell;
  // Whether a sub-tree below the depth cap is copied, deep-frozen, into the
  // result. It is carried by reference otherwise.
  copyBelowDepthCap: boolean;
}

/**
 * Recursively strips asCell flags from a JSON schema.
 * This also ensures there are no circular references in the output schema
 * by using $ref and $defs.
 *
 * @param schema
 * @param context
 * @param depth
 * @returns
 */
function recursiveStripAsCellFromSchema(
  schema: any,
  context: SanitizeContext,
  depth: number,
): any {
  // Prevent infinite recursion from proxy objects or very deep schemas
  // JSON Schema shouldn't need more than ~50 levels of nesting in practice
  if (depth > 100) {
    return context.copyBelowDepthCap ? toDeepFrozenSchema(schema) : schema;
  }

  // A NESTED reference-form schema stays a reference, but the strip must
  // reach THROUGH it: the referenced closure may carry `asCell`, and a
  // reference left unexamined would reintroduce it the moment a reader
  // resolves it — visibly clean, actually not. The referenced document
  // sanitizes through the whole pipeline (its own cycles, its own memo); a
  // document the strip leaves untouched keeps the reference verbatim, and
  // one it changes re-externalizes to the sanitized closure, so only the
  // target moves. Siblings stay on the node and strip in the walk below.
  // A member of a cyclic group sanitizes as its body carrying the group's
  // `$defs`, so the group's cycles are local refs the walk below handles and
  // the whole group re-externalizes with it. External references are
  // hash-based, so document-to-document recursion cannot cycle; an
  // unresolvable reference passes through unchanged, as at the root.
  const nestedRef = (schema as { $ref?: unknown }).$ref;
  if (typeof nestedRef === "string" && isExternalSchemaRef(nestedRef)) {
    const bare = internSchema({ $ref: nestedRef }) as JSONSchemaObj;
    const resolved = resolveExternalCfcSchemaRefAsDocument(nestedRef);
    if (resolved !== undefined && isObjectNotArray(resolved)) {
      const sanitizedDoc = sanitizeSchemaForLinks(
        resolved,
        context.keepAsCell,
      );
      const target =
        internSchema(sanitizedDoc as JSONSchemaObj) === internSchema(resolved)
          ? bare
          : externalizeSchema(internSchema(sanitizedDoc as JSONSchemaObj));
      const { $ref: _nested, ...siblings } = schema as Record<string, unknown>;
      schema = Object.keys(siblings).length > 0 && isObjectNotArray(target)
        ? { ...siblings, ...target }
        : target;
    }
  }

  // If we've already fully processed this schema, return the result
  if (context.seen.has(schema) && !context.inProgress.has(schema)) {
    return context.seen.get(schema);
  }

  // Cycle detection: if we're currently processing this schema, we have a cycle
  if (context.inProgress.has(schema)) {
    // Generate a unique name for this circular schema, avoiding collisions
    let defName: string;
    do {
      defName = `CircularSchema_${context.defCounter++}`;
    } while (context.reservedNames.has(defName) || defName in context.defs);

    // Create a $ref to the definition we'll create
    const ref = { $ref: `#/$defs/${defName}` };

    // Store the ref as the result for this schema
    // The actual definition will be added when we finish processing
    context.seen.set(schema, ref);

    return ref;
  }

  // Mark as in-progress
  context.inProgress.add(schema);

  let result;
  // Shallow copy — only top-level keys are deleted/replaced; children are
  // handled by recursive calls that create their own copies.
  const {
    [PRESERVE_PATTERN_RESULT_CELL]: preservePatternResultCell,
    ...schemaWithoutPreserveMarker
  } = schema as JSONSchemaObj & {
    readonly __ctPreservePatternResultCell?: boolean;
  };
  if (context.keepAsCell === KeepAsCell.All) {
    result = { ...schemaWithoutPreserveMarker };
  } else {
    const { asCell: _c, ...restSchema } = schemaWithoutPreserveMarker;
    const asCellValues = ContextualFlowControl.getAsCellValues(schema);
    const outer = asCellValues.at(0);
    const outerKind = ContextualFlowControl.getAsCellKind(outer);
    // Pattern results ordinarily materialize cells. A schema assembled by
    // trusted pattern code can retain one explicitly scoped link; the private
    // marker is consumed here and never reaches the serialized contract.
    const keepMarkedCell = keepsStreams(context.keepAsCell) &&
      preservePatternResultCell === true && outerKind === "cell" &&
      (schema.scope !== undefined ||
        (typeof outer === "object" && Object.hasOwn(outer, "scope")));
    // A database handle is kept as a stream is: neither is a value a result
    // holds, and a reader that is to be handed one has to be told it is one.
    if (
      (keepsStreams(context.keepAsCell) &&
        (outerKind === "stream" || outerKind === "sqlite")) ||
      keepMarkedCell
    ) {
      result = { asCell: asCellValues, ...restSchema };
    } else {
      // A handle around an opaque one, `["cell", "opaque"]`, is read through
      // as far as the opaque entry, which is where a load stops.
      const opaqueAt = context.keepAsCell === KeepAsCell.Unread
        ? asCellValues.findIndex((entry) =>
          ContextualFlowControl.getAsCellKind(entry) === "opaque"
        )
        : -1;
      result = opaqueAt === -1
        ? restSchema
        : { asCell: asCellValues.slice(opaqueAt), ...restSchema };
    }
    // Do NOT promote the stripped asCell entry's scope onto the resulting
    // schema's top-level `scope`. The scope of an asCell value belongs to the
    // link to its target (which carries its own scope) and acts as a follow cap;
    // promoting it here makes it look like an authored container scope, which is
    // then stamped onto the *container* link on reads, addressing the wrong
    // scoped instance (the read lands on an empty narrower instance). See
    // CT-1623.
  }

  // Recursively process all object properties
  //
  // TODO(danfuzz): this loop filters by key name only, so it also descends
  // into `default` and `examples` VALUES, and rewrites whatever schema
  // keywords it finds spelled inside one. Value-bearing keys want to be
  // carried by reference, the way `simplifySchemaForContext` preserves them.
  for (const [key, value] of Object.entries(result)) {
    // Skip $ref - it's just a string pointer, not a schema to process
    if (key === "$ref") continue;

    // A fabric value is carried by reference: the rebuild below reads it by
    // property name and would return `{}`, so a fabric-valued default (which
    // `Cell.of()` embeds into schemas) would be lost from the sanitized
    // schema that rides on links.
    if (isWalkableObjectOrArray(value)) {
      if (key === "$defs") {
        // Process each definition in $defs (they contain schemas that may have asCell/asStream)
        const processedDefs: Record<string, any> = {};
        for (
          const [defName, defSchema] of Object.entries(
            value as Record<string, any>,
          )
        ) {
          if (isWalkableObjectOrArray(defSchema)) {
            processedDefs[defName] = recursiveStripAsCellFromSchema(
              defSchema,
              context,
              depth + 1,
            );
          } else {
            processedDefs[defName] = defSchema;
          }
        }
        result[key] = processedDefs;
      } else if (Array.isArray(value)) {
        // Handle arrays
        (result as Record<string, unknown>)[key] = value.map((item) =>
          isWalkableObjectOrArray(item)
            ? recursiveStripAsCellFromSchema(
              item,
              context,
              depth + 1,
            )
            : item
        );
      } else {
        // Handle objects
        (result as Record<string, unknown>)[key] =
          recursiveStripAsCellFromSchema(
            value,
            context,
            depth + 1,
          );
      }
    }
  }

  // Stream properties will be removed if didn't keep streams, so we need to
  // remove them from required if present.
  if (context.keepAsCell === KeepAsCell.None) {
    removeStrippedStreamPropertiesFromRequired(schema, result, context);
  }

  // Check if this schema was marked as circular while processing
  const existingRef = context.seen.get(schema);
  if (existingRef && existingRef.$ref) {
    // This schema is part of a cycle - add it to $defs
    const defName = existingRef.$ref.replace("#/$defs/", "");
    context.defs[defName] = result;
  }

  // Mark as done and store result
  context.inProgress.delete(schema);
  context.seen.set(schema, result);

  return result;
}

function schemaLosesStreamCellMarker(
  schema: unknown,
  context: SanitizeContext,
): boolean {
  if (context.keepAsCell === KeepAsCell.All || !isObjectOrArray(schema)) {
    return false;
  }

  const asCellValues = ContextualFlowControl.getAsCellValues(schema);
  const hasStreamMarker = asCellValues.some((entry) =>
    ContextualFlowControl.getAsCellKind(entry) === "stream"
  );
  if (!hasStreamMarker) return false;

  return !(
    keepsStreams(context.keepAsCell) &&
    ContextualFlowControl.getAsCellKind(asCellValues.at(0)) === "stream"
  );
}

function removeStrippedStreamPropertiesFromRequired(
  originalSchema: JSONSchemaObj,
  result: Record<string, unknown>,
  context: SanitizeContext,
): void {
  const properties = originalSchema.properties;
  if (!isObjectOrArray(properties)) return;
  if (!Array.isArray(result.required)) return;

  const required = result.required.filter((property) =>
    typeof property !== "string" ||
    !schemaLosesStreamCellMarker(
      properties[property],
      context,
    )
  );

  if (required.length === 0) {
    delete result.required;
  } else {
    result.required = required;
  }
}

/** Get or create a cell using the resultCell as the cause. */
export function getMetaCell(
  resultCell: AnyCell<unknown>,
  type: "internal" | "argument",
  tx: IExtendedStorageTransaction,
  schema?: JSONSchema,
): Cell {
  const metaCause = { type, parent: resultCell };
  const resultCellLink = resultCell.getAsNormalizedFullLink();
  const metaLink = {
    space: resultCellLink.space,
    id: toURI(createRef({}, metaCause)),
    path: [],
    ...(resultCellLink.scope !== undefined && { scope: resultCellLink.scope }),
    ...(schema !== undefined && { schema }),
  };
  return cellRuntime(resultCell).getCellFromLink(metaLink, undefined, tx);
}

export function getDerivedInternalCellLink(
  resultCell: AnyCell<unknown>,
  descriptor: DerivedInternalCellDescriptor,
): NormalizedFullLink {
  const resultCellLink = resultCell.getAsNormalizedFullLink();
  return {
    space: resultCellLink.space,
    // The runtime's `DerivedInternalCellIds` mints the hash, which is
    // kind-free. The kind's ONLY representation is the URI scheme `toURI`
    // applies here, so this is the single place a hash becomes the id of a
    // computed cell.
    id: toURI(
      cellRuntime(resultCell).derivedInternalCellIds.idFor(
        resultCell,
        descriptor.partialCause,
      ),
      descriptor.kind,
    ),
    path: [],
    scope: descriptor.scope ?? resultCellLink.scope,
    ...(descriptor.schema !== undefined && { schema: descriptor.schema }),
  };
}

export function getStableInternalPathSegment(
  cause: unknown,
): PropertyKey | undefined {
  if (
    typeof cause === "string" ||
    typeof cause === "number" ||
    typeof cause === "symbol"
  ) {
    return cause;
  }

  if (cause !== undefined) {
    if (isObjectOrArray(cause) && "stream" in cause) {
      return `stream:${formatStableCauseSegment(cause.stream as JSONValue)}`;
    }
    return formatStableCauseSegment(cause as JSONValue);
  }

  return undefined;
}

function formatStableCauseSegment(cause: JSONValue): string {
  if (typeof cause === "string") return cause;
  if (
    typeof cause === "number" ||
    typeof cause === "boolean" ||
    cause === null
  ) {
    return String(cause);
  }

  try {
    return JSON.stringify(cause) ?? String(cause);
  } catch {
    return String(cause);
  }
}

export function getDerivedInternalCell(
  resultCell: Cell,
  descriptor: DerivedInternalCellDescriptor,
  tx?: IExtendedStorageTransaction,
): Cell {
  return cellRuntime(resultCell).getCellFromLink(
    getDerivedInternalCellLink(resultCell, descriptor),
    descriptor.schema,
    tx,
  );
}

const META_READ_OPTIONS = {
  meta: ignoreReadForScheduling,
} as const;

/**
 * Our internal and argument cells are linked to by the result cell.
 * This gets those links from the meta fields, and returns a link if present.
 *
 * By default, the meta reads are ignored for scheduling, and the schema
 * will be frozen.
 */
export function getMetaLink(
  resultCell: Cell<unknown>,
  field: MetaLinkField,
  options: IReadOptions = META_READ_OPTIONS,
): NormalizedFullLink | undefined {
  const linkObj = resultCell.getMetaRaw(field, options);
  if (linkObj === undefined) return undefined;
  const link = parseLink(linkObj, resultCell);
  return link;
}

/**
 * The schema under which the owner of the document `cell` names declares it
 * a stream, or `undefined` when no owner does.
 *
 * A stream's document holds only the `result` back-link setup writes onto
 * it, so an address that names the document alone says nothing about it:
 * there is no stored link hop to carry a declaration, and the caller brought
 * no schema. The declaration is on the owner, in the manifest link its result
 * document keeps for each derived internal cell, and this follows the
 * back-link to read it there. A cell below a document's root, or one whose
 * document names no owner, is declared by no one. The schema returned is the
 * manifest link's own, so it carries the event schema the stream was declared
 * with beside the declaration.
 */
export function ownerStreamSchema(
  cell: Cell<unknown>,
): JSONSchema | undefined {
  const target = cell.getAsNormalizedFullLink();
  if (target.path.length > 0) return undefined;
  const ownerLink = getMetaLink(cell, "result");
  if (ownerLink === undefined) return undefined;
  const owner = cellRuntime(cell).getCellFromLink(
    { ...ownerLink, path: [], schema: undefined },
    undefined,
    cellBinding(cell),
  );
  const manifest = owner.getMetaRaw("internal", META_READ_OPTIONS);
  if (!Array.isArray(manifest)) return undefined;
  for (const entry of manifest) {
    if (!isObjectNotArray(entry)) continue;
    const link = parseLink(entry.link, owner);
    if (
      link !== undefined && areNormalizedLinksSame(link, target) &&
      ContextualFlowControl.declaresStream(link.schema)
    ) return link.schema;
  }
  return undefined;
}
