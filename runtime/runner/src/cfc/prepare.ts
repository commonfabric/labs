import type { CellScope, FabricValue } from "@commonfabric/api";
import {
  CFC_ATOM_TYPE,
  CFC_COMPILED_BY_ATOM_PREFIX,
  CFC_SYSTEM_STRING_ATOMS,
  type CfcAtom,
  cfcAtom,
  type CfcModulePolicyRefAtom,
} from "@commonfabric/api/cfc";
import {
  emptySchemaObject,
  internSchema,
  internSchemaAsTaggedHashString,
} from "@commonfabric/data-model-schema";
import { walkSchemaDocumentClosure } from "@commonfabric/data-model-schema/schema-closure";
import {
  anySchema,
  forEachSubschema,
} from "@commonfabric/data-model-schema/schema-walk";
import { isWellFormedDID } from "@commonfabric/identity/did";
import {
  containsExternalSchemaRef,
  formatExternalSchemaRef,
  parseExternalSchemaRef,
  SCHEMA_META_MEMBER,
} from "@commonfabric/data-model-schema/schema-refs";
import {
  cloneForMutation,
  type CloneForMutationResult,
  fabricAwareEqual,
  FabricInstance,
  FabricPrimitive,
  hashStringOf,
  isFabricObjectOrArray,
  isFabricPlainContainer,
  isKeyableObjectOrArray,
  isWalkableObjectOrArray,
  refuseFabricInstance,
  valueEqual,
} from "@commonfabric/data-model";
import { linkProbeSubPath } from "@commonfabric/data-model/cell-rep";
import { isFabricPrimitiveSchemaType } from "@commonfabric/data-model/fabric-primitives";
import { type ACL, aclDocId } from "@commonfabric/memory/acl";
import type { MemorySpace, URI } from "@commonfabric/memory/interface";
import {
  type DocumentPath,
  type NonDocumentPath,
  STREAM_ENTRIES_DOC_PREFIX,
  toDocumentPath,
  type ValuePath,
} from "@commonfabric/memory/v2";
import {
  labelTreeNodePath,
  labelTreeWrites,
} from "@commonfabric/memory/v2/cfc-label-tree";
import {
  type CfcConfClause,
  clauseAlternatives,
  clauseReleasableBy,
  commitmentAwareEquals,
  isOrClause,
} from "@commonfabric/memory/v2/cfc-release-authority";
import { isArrayIndexPropertyName } from "@commonfabric/js-values/arrays";
import { deepEqual, deepEqualKey } from "@commonfabric/js-values/deep-equal";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { getLogger } from "@commonfabric/logger";
import { minOf } from "@commonfabric/collections/math";
import { stringTupleKey } from "@commonfabric/collections/string-tuple-key";
import {
  isObjectNotArray,
  isObjectOrArray,
} from "@commonfabric/js-values/types";
import { utf8Compare } from "@commonfabric/text/utf8";

import { encodePointer } from "../../../memory/v2/path.ts";
import type { JSONSchema, JSONSchemaObj, JSONValue } from "../builder/types.ts";
import { ContextualFlowControl } from "../cfc.ts";
import { areLinksSame } from "../link-equality.ts";
import { literalMemberMatches } from "../schema-literal-match.ts";
import {
  droppedStoredClaim,
  type ForeignPositions,
} from "./claim-preservation.ts";
import { entityKindOfIdString } from "../entity-kind.ts";
import { waveRunActorOf, waveRunContextOf } from "../executor/wave.ts";
import {
  decomposeSchema,
  recomposeSchema,
  recomposeSchemaRefs,
  SchemaNotDecomposableError,
} from "../schema-decompose.ts";
import {
  lookupSchemaDocument,
  registerSchemaDocument,
} from "../schema-registry.ts";
import { storedLabelMapEntries, storedLabelTree } from "./label-documents.ts";
import {
  readStoredCfcMetadata,
  readStoredTreeEnvelope,
  StoredCfcMetadataError,
  type StoredCfcTarget,
  type StoredTreeEnvelope,
} from "./metadata.ts";
import {
  assertStoredPrincipalConfidentialityBound,
  bindCurrentPrincipalConfidentiality,
  bindCurrentPrincipalToStoredClauses,
  bindCurrentPrincipalToStoredConfidentiality,
  isCurrentPrincipalUserClause,
} from "./current-principal-confidentiality.ts";
import { MAX_PATH_RESOLUTION_LENGTH } from "../link-resolution.ts";
import { asPatternIdentityRef, metaFieldsWritten } from "../meta-seam.ts";
import {
  isPrimitiveCellLink,
  isWriteRedirectLink,
  type NormalizedLink,
  parseLink,
  type PrimitiveCellLink,
} from "../link-utils.ts";
import { getValueAtPath, setValueAtPath } from "../path-utils.ts";
import { isRuntimeSecretId } from "../runtime-secret-id.ts";
import { arrayMatchesPositionally } from "../schema-match.ts";
import { keptElementIndices } from "../storage/array-edit-script.ts";
import { normalizeCellScope } from "../scope.ts";
import type {
  IExtendedStorageTransaction,
  IMemorySpaceAddress,
  IReadActivity,
  IReadOptions,
  MediaType,
  TransactionWriteDetail,
} from "../storage/interface.ts";
import {
  type DeclaredOnwardTarget,
  declaredOnwardTarget,
  internalVerifierRead,
  isInternalVerifierRead,
  isLinkResolutionProbe,
  isMachineryRead,
  isReadMarkedAsAttemptedWrite,
  isSchedulerDependencyRead,
  isWriteDestinationRead,
  labelMemberWriteRead,
  stableInternalVerifierRead,
} from "../storage/reactivity-log.ts";
import {
  getTransactionReadActivities,
  getTransactionWriteAttempts,
  getTransactionWrittenSpaces,
} from "../storage/transaction-inspection.ts";
import {
  type ConsumedLocation,
  exchangeEachObservation,
} from "./access-integrity.ts";
import { atomPropagationClass } from "./atom-classes.ts";
import {
  PRINCIPAL_CLAIM_KINDS,
  principalClaimSpelling,
  representsPrincipalSubject,
  subjectResemblesPrincipal,
} from "./represents-principal.ts";
import {
  canonicalizeCfcMetadata,
  canonicalizeDocumentPath,
  canonicalizeLogicalPath,
} from "./canonical.ts";
import {
  FORBIDDEN_OR_CLAUSE_ALTERNATIVE_TYPES,
  normalizeClause,
} from "./clause.ts";
import {
  appliesAtItsPathOnly,
  consumedEntriesForRead,
  entriesForConsumedLabel,
  isRuntimeMintedTemplate,
  joinLabels,
  joinLabelValues,
  labelForConsumedEntries,
  labelForEntriesAtPath,
} from "./consumed-label.ts";
import {
  ConsumedLabelIndex,
  type ConsumedLabelSelection,
} from "./consumed-label-index.ts";
import { collectDeclaredMonotonicityViolations } from "./declared-monotonicity.ts";
import {
  CfcEnvelopeStabilityError,
  envelopeStabilityReason,
} from "./envelope-stability-reason.ts";
import {
  admitsRulesOfKind,
  type CfcGrantConsumptionContext,
  evaluateExchangeRules,
  isValueIntrinsicExchangeRule,
} from "./exchange-eval.ts";
import { externalIngestStamp } from "./external-ingest.ts";
import {
  CFC_GRANT_ID_PREFIX,
  createTxCfcGrantResolver,
  flushCfcGrantConsumptionClaims,
} from "./grants.ts";
import { deriveLabelMetadataTemplateEntries } from "./label-metadata-population.ts";
import {
  containsCfcFieldCommitment,
  transformCfcLabelForCrossSpacePersist,
} from "./label-representation.ts";
import { mergeCfcLabelViews, rebaseCfcLabelView } from "./label-view-core.ts";
import { cfcLabelViewFromMetadata } from "./label-view-state.ts";
import {
  CFC_SCHEMA_MIGRATION_INCOMPATIBLE_REASON,
  CfcSchemaMigrationError,
} from "./migration-reason.ts";
import {
  type IntegrityMint,
  isValueStamp,
  MINTED_ORIGIN,
  mintedEntryReached,
  reconcileMintedEntries,
} from "./minted-integrity.ts";
import { isPrefix, PathPrefixIndex } from "./path-prefix-index.ts";
import { verdictReason } from "./verdict-reason.ts";
import {
  type CfcRefusalDetail,
  type ConsumedAtomSource,
  describeRefusalInputs,
  renderCfcAtom,
} from "./refusal-detail.ts";
import {
  entryObservationClass,
  type ReadClassSelection,
  readConsumesEntry,
  type ReadObservationShape,
  readObservationShapes,
} from "./observation-classes.ts";
import {
  meetInputWitnesses,
  mintTransformedBy,
  retainedInputWitnesses,
} from "./input-witness.ts";
import {
  atomsOutsideCeiling,
  type CfcFloorTrustContext,
  cfcIntegritySatisfiesFloor,
  cfcIntegritySatisfiesFloorCoherently,
  clauseBearsReadFailedMarker,
  uniqueCfcAtoms,
} from "./observation.ts";
import { CFC_POLICY_MANIFEST_ID_PREFIX, type ExchangeRule } from "./policy.ts";
import { createTxCfcModulePolicyResolver } from "./policy-resolver.ts";
import {
  type CfcDeclaringSchema,
  cfcSchemaEntries,
  type CfcSchemaEntry,
} from "./schema-label-view.ts";
import { sinkClassOf } from "./sink-inventory.ts";
import {
  type CfcSchemaMergeIssue,
  cfcSchemaMergeIssue,
  cfcSchemaPoliciesEqual,
  ifcDiffersOnlyByReleaseAppend,
  type MergeCfcSchemaEnvelopeOptions,
  mergeCfcSchemaEnvelopes,
  withoutUndefinedMembers,
  type WritePolicyRelease,
  writerClaimStamp,
} from "./schema-merge.ts";
import { cfcSchemaDeclaresArray } from "./schema-primitives.ts";
import {
  canonicalizeCfcSchemaDocument,
  cfcSchemaResolvedRoot,
  hoistCfcSchemaDefs,
  resolveCfcSchemaRefRoot,
  resolveCfcSchemaRefs,
} from "./schema-refs.ts";
import { writableOnlyBy } from "./space-membership.ts";
import { createTrustResolver } from "./trust.ts";
import {
  CFC_ENFORCING_STRICTNESS,
  CFC_STRUCTURAL_PROVENANCE_PIECE_SETUP_STORE,
  CFC_STRUCTURAL_PROVENANCE_PROCESSED_CLAIM,
  CFC_STRUCTURAL_PROVENANCE_RUNTIME_OWNED_STORE,
  CFC_STRUCTURAL_PROVENANCE_SETUP_PROJECTION,
  type CfcAddress,
  type CfcDocumentAddress,
  cfcDocumentKey,
  cfcEnforcementStrictness,
  type CfcLabelMetadataObservation,
  type CfcLabelView,
  type CfcMetadata,
  type CfcTxState,
  type IFCLabel,
  type ImplementationIdentity,
  type LabelMapEntry,
  type LabelObservationClass,
  runtimeWritePolicyAuthorization,
  type StoredCfcMetadata,
  type TrustSnapshot,
  type WritePolicyInput,
} from "./types.ts";
import {
  pathPatternMatches,
  recordedTrustedEventProvenanceMatchesUiContract,
  type UiContract,
  uiContractFromSchema,
  uiContractsFromSchema,
} from "./ui-contract.ts";
import { normalizeIdentitySource } from "./writer-claim-correspondence.ts";

const INTERNAL_VERIFIER_META = stableInternalVerifierRead;

// The reads of a write floor's evidence that reactivity SEES. Prepare's other
// reads carry `ignoreReadForScheduling` and are invisible to it. A link
// source's `["schema"]` member is evidence a floor weighs for a linked value
// (`linkedSourceEvidence`) and is always read this way, so the run that wrote
// the link is triggered again when the member lands. The rest of what a floor
// weighed, stored labels and the values along a linked path, is read this way
// again where the floor's refusal is a verdict (`holdFloorEvidence`), since
// nothing else would run the writer again. A stored envelope whose claim a
// candidate changed or weakened is read this way again too, where that
// refusal is a verdict (`storedClaimVerdict`). The reads are commit-time
// preconditions either way: `ignoreReadForScheduling` gates reactivity
// alone.
const FLOOR_EVIDENCE_META = {
  ...internalVerifierRead,
};

// The path whose writers a stamp's `TransformedBy` atom must agree with: the
// stamp's own, or for a `*` template, its container's, since a write to any
// slot changes what the template labels.
const transformedByProbePath = (
  entry: Pick<LabelMapEntry, "path" | "origin">,
): readonly string[] =>
  isRuntimeMintedTemplate(entry) && entry.path[entry.path.length - 1] === "*"
    ? entry.path.slice(0, -1)
    : entry.path;

/**
 * Returns the raw path of the array whose native `length` a read at
 * `rawPath` observes, or `undefined` when the read is not of an array's
 * `length`. The journal records such a read beneath the array, so it is
 * measured as a shape read of the array as well, which is what consumes the
 * array's membership. A verifier probe of the parent tells an array from an
 * object with a field named `length`, without consuming the parent's
 * payload, as `assertCfcReadCeiling` does.
 */
const nativeLengthParent = (
  tx: IExtendedStorageTransaction,
  read: Pick<IReadActivity, "space" | "id" | "type" | "scope" | "path">,
): DocumentPath | undefined => {
  if (read.path.at(-1) !== "length") return undefined;
  const parentPath = toDocumentPath(read.path.slice(0, -1));
  const parent = tx.read({ ...read, path: parentPath }, {
    meta: internalVerifierRead,
    nonRecursive: true,
  }).ok?.value;
  return Array.isArray(parent) ? parentPath : undefined;
};

/**
 * Returns the logical path of the parent a trigger read of a `length` names,
 * or `undefined` when its path does not end in `length`. A trigger read
 * (§8.9.2) holds the logical path of the read whose change scheduled the run.
 * A read of an array's `length` observes the array's membership, so the
 * parent is charged as a shape read whatever it holds when the rerun
 * prepares: the change that scheduled the rerun, or the rerun's own write,
 * may have replaced the array with something that is not one, and the count
 * the run read still came from it. An object field named `length` is charged
 * the same way, which over-charges, the safe direction.
 */
const triggerReadLengthParent = (
  path: readonly string[],
): ValuePath | undefined =>
  path.at(-1) === "length"
    ? canonicalizeLogicalPath(path.slice(0, -1))
    : undefined;

// The §4.6.4 redundant-entry collapse, applied to the per-value components
// this pass mints. `labelForEntriesAtPath` resolves each component on its own
// and joins the results, and that join is a clause union with structural
// dedup, so a `derived` or `structure` entry contributes nothing at a path
// where the DECLARED component already carries every one of its clauses.
// Which component supplied a clause does not survive that join: §8.11.4
// keeps content and flow clauses in one array rather than tracking them
// apart, and §10's observer model has a label map outside the introspection
// API as an enforcement artifact rather than an observable surface, so two
// entry sets that resolve the same boundary labels say the same thing.
//
// The growth this closes shows up on a collection whose schema declares an
// element label. An append reads the collection through that declaration, so
// the transaction's join is the declared label, and stamping the join onto
// the appended index records there what the declared `*` entry already says.
// Two entries per element (the value/shape class split), plus the
// label-metadata templates derived from them, accumulate for the life of the
// collection and carry nothing a reader did not already have.
//
// How much of that an append sheds depends on whether the runtime attributes
// it. An action transaction carries an implementation identity, which mints
// §8.9.3's `TransformedBy` into the join's integrity, and the value stamp
// carries it; no declaration states derivation provenance, so the third
// condition below keeps that stamp and the templates derived from it. What
// collapses on an attributed append is the confidentiality-only shape stamps,
// leaving four entries per element where an unattributed one leaves none.
//
// Four conditions keep the collapse exact rather than merely fail-safe:
// every effective label a boundary computes stays the label it computes with
// the entry in place, rather than a wider one.
//
//  - The entry's path is concrete. At a concrete path the resolution
//    computed here is the resolution a read performs. A `*` segment would
//    make the entry stand for many concrete paths, at some of which a more
//    specific declared entry could resolve instead.
//  - No declared entry sits strictly below that path. Every read at-or-below
//    the entry's path then resolves the declared component to what it
//    resolves to at the entry's own path, which is the one place this checks.
//  - The entry carries confidentiality only. A declared integrity claim is
//    the store policy's and a per-value one the written value's (§8.12.8),
//    so neither stands in for the other, although `labelForEntriesAtPath`
//    joins every component's integrity at a path into one set.
//  - The declared component covers the entry's clauses under every read
//    selection that consumes the entry, and covers whatever the entry's own
//    component resolves to once the entry is gone; and that residual
//    resolution carries no integrity the resolution with the entry in place
//    does not. `"all"` is one of those selections in its own right: it
//    applies no class filter, so the declared entry it resolves to can be a
//    classed one the classified selections filter out, carrying clauses
//    their covers need not.
//
//    The residual half of that condition is what holds an entry in place
//    while it shadows a less specific entry of its own component.
//    Replace-down picks one entry per component, so dropping this one hands
//    reads at its path the whole of the ancestor's label: its
//    confidentiality, which the cover has to carry, and its integrity, which
//    no other component states. Integrity arriving that way is an
//    over-claim, and §8.9.3's hereditary meet is what it would fool — the
//    weakest-link rule turns on a read of this path resolving no
//    certification, and the ancestor's would survive the meet in its
//    place.
//
// Past those conditions the collapse rests on the declared component not
// shrinking, which §8.12.1 requires of it: a clause the declaration stops
// carrying is one no dropped entry is left to state. The schema walk holds
// to that by merging the stored envelope's own schema into the one a write
// arrives with, so a write through a schema declaring less at a path does
// not lower the entry there.
//
// One boundary-visible difference rides along. The §4.6.4.2 population rule
// fails closed for a declared entry, so a path this leaves carrying its
// declaration alone reports its atoms' source-bearing fields as
// unobservable, where the derived entry it dropped supplied them the interim
// label (`label-introspection.ts`).
//
// The `shape` (existence) entries collapse like any other, and the
// freeze-at-creation mint reads their absence the way it reads the absence
// left by a path created under an empty join: a later write to that path
// whose join the declared component does not cover mints the existence entry
// then, carrying that write's join.
const READ_CLASS_SELECTIONS: readonly ReadClassSelection[] = [
  ...readObservationShapes(),
  "all",
];

const atomsContained = (
  atoms: readonly unknown[],
  within: readonly unknown[],
): boolean =>
  atoms.every((atom) => within.some((candidate) => deepEqual(candidate, atom)));

const clausesCoveredBy = (
  clauses: readonly CfcConfClause[],
  cover: readonly CfcConfClause[],
): boolean =>
  atomsContained(
    clauses.map((clause) => normalizeClause(clause)),
    cover.map((clause) => normalizeClause(clause)),
  );

/**
 * Entries arranged so the ones bearing on a concrete path are found without
 * walking the set. `labelForEntriesAtPath` considers exactly the entries
 * `isPrefix(entry.path, path)` admits, and for a concrete path that is the
 * entry's own path, one of its prefixes, or a `*` pattern matching one of
 * them — so a keyed lookup per prefix plus a walk of the `*` entries finds
 * every one of them. The `*` entries are a schema's `items` templates and the
 * runtime's `*`-child class templates, whose count follows the schema and the
 * container inventory rather than a collection's length.
 *
 * `descendants` answers the other direction, for the condition that refuses
 * an entry with a declared entry strictly below it: it holds a key for each
 * strict prefix of each concrete path, so the question is one lookup.
 */
type PathIndex = {
  byPath: Map<string, LabelMapEntry[]>;
  patterns: LabelMapEntry[];
  descendants: Set<string>;
};

const pathIndexOf = (entries: readonly LabelMapEntry[]): PathIndex => {
  const byPath = new Map<string, LabelMapEntry[]>();
  const patterns: LabelMapEntry[] = [];
  const descendants = new Set<string>();
  for (const entry of entries) {
    const path = canonicalizeLogicalPath(entry.path);
    if (path.includes("*")) {
      patterns.push(entry);
      continue;
    }
    const key = pathKey(path);
    const at = byPath.get(key);
    if (at === undefined) {
      byPath.set(key, [entry]);
    } else {
      at.push(entry);
    }
    for (let depth = 0; depth < path.length; depth++) {
      descendants.add(pathKey(path.slice(0, depth)));
    }
  }
  return { byPath, patterns, descendants };
};

/** The indexed entries that bear on a read at `path`. */
const indexedEntriesAt = (
  index: PathIndex,
  path: readonly string[],
): LabelMapEntry[] => {
  const out = index.patterns.filter((entry) =>
    isPrefix(canonicalizeLogicalPath(entry.path), path)
  );
  for (let depth = 0; depth <= path.length; depth++) {
    const at = index.byPath.get(pathKey(path.slice(0, depth)));
    if (at !== undefined) {
      for (const entry of at) out.push(entry);
    }
  }
  return out;
};

/** Whether an indexed entry sits strictly below `path`. */
const indexedEntryBelow = (
  index: PathIndex,
  path: readonly string[],
): boolean =>
  index.descendants.has(pathKey(path)) ||
  index.patterns.some((entry) => {
    const entryPath = canonicalizeLogicalPath(entry.path);
    return entryPath.length > path.length && isPrefix(path, entryPath);
  });

const isRedundantWithDeclared = (
  entry: LabelMapEntry,
  declared: PathIndex,
  sameComponent: PathIndex,
): boolean => {
  const clauses = entry.label.confidentiality ?? [];
  if (clauses.length === 0 || (entry.label.integrity?.length ?? 0) > 0) {
    return false;
  }
  const path = canonicalizeLogicalPath(entry.path);
  if (path.includes("*") || indexedEntryBelow(declared, path)) {
    return false;
  }
  const declaredAt = indexedEntriesAt(declared, path);
  const sameComponentAt = indexedEntriesAt(sameComponent, path);
  return READ_CLASS_SELECTIONS.every((selection) => {
    if (!readConsumesEntry(selection, entry)) {
      return true;
    }
    const consumes = (candidate: LabelMapEntry) =>
      readConsumesEntry(selection, candidate);
    const consumed = sameComponentAt.filter(consumes);
    const cover = labelForEntriesAtPath(declaredAt.filter(consumes), path)
      ?.confidentiality ?? [];
    const shadowed = labelForEntriesAtPath(consumed, path);
    const residual = labelForEntriesAtPath(
      consumed.filter((candidate) => candidate !== entry),
      path,
    );
    return clausesCoveredBy(clauses, cover) &&
      clausesCoveredBy(residual?.confidentiality ?? [], cover) &&
      atomsContained(residual?.integrity ?? [], shadowed?.integrity ?? []);
  });
};

/**
 * Drop the per-value entries the declared component already covers. Runs on
 * the final payload entry set, before the label-metadata templates are
 * derived from it, so a dropped entry takes its templates with it.
 */
const collapseRedundantEntries = (
  entries: readonly LabelMapEntry[],
): LabelMapEntry[] => {
  const declared = entries.filter((entry) => entry.origin === "declared");
  if (declared.length === 0) {
    return [...entries];
  }
  const declaredIndex = pathIndexOf(declared);
  const derivedIndex = pathIndexOf(
    entries.filter((entry) => entry.origin === "derived"),
  );
  const structureIndex = pathIndexOf(
    entries.filter((entry) => entry.origin === "structure"),
  );
  return entries.filter((entry) => {
    const sameComponent = entry.origin === "derived"
      ? derivedIndex
      : entry.origin === "structure"
      ? structureIndex
      : undefined;
    return sameComponent === undefined ||
      !isRedundantWithDeclared(entry, declaredIndex, sameComponent);
  });
};

// Effective label of a consumed read. A recursive read materializes the
// whole subtree under `path`, so its label is the most-specific
// ancestor-or-equal entry (§4.6.3 replace-down resolution) joined with
// every labelMap entry strictly below the read path — an ancestor read
// must not shadow descendant labels out of the consumed set (audit S7;
// e.g. `getRaw()` records one recursive root read and hands over labeled
// children with no further journal entries). Non-recursive reads observe
// only the node itself and keep ancestor-or-equal resolution.
//
// `consumes` selects entries by observation class (C1, C0 §4/§6): a read
// consumes only the entries whose class matches what it actually observed.
// This subsumes the old `excludeLinkOrigin` pointer/content split (SC-8):
// link-origin entries label the *reference* as transport (so links carry
// their target's sensitivity to wherever they land), but reading a value is
// not reading the pointer — value/shape reads skip them (the implicit
// `followRef` class of the C0 §3 carve-out), while followRef observations
// now consume exactly them. Content taint still arrives when the target is
// actually dereferenced, as an ordinary read of the target document.
// Covering (class-less) entries conflate the content channels and are
// consumed by every content read class (value/shape/enumerate) — over-taint,
// fail-safe — but never by followRef observations (C0 §6.1).
const effectiveReadLabel = (
  metadata: CfcMetadata | undefined,
  path: readonly string[],
  read: {
    nonRecursive: boolean | undefined;
    consumes: ReadClassSelection;

    /**
     * Entries excluded from this read's consumption on top of class
     * selection. Sole current user is `deriveFlowJoin`'s pair of template
     * machinery boundaries: the §8.12.8 replace-from-criteria readback
     * exclusion (a transaction re-deriving a container's membership stamps
     * must not consume the very entries it replaces — see
     * `ownRestampContainerPaths`) and the C0 §6.1 row-4 rule extended to
     * plain reads (trace-covered resolution machinery skips `*`
     * templates). Absent on every other call site (notably the
     * `"all"`-selection write gate, which stays over-inclusive by design).
     */
    excludeEntry?: (entry: LabelMapEntry) => boolean;
  },
  index?: ConsumedLabelIndex,
): IFCLabel | undefined => {
  if (metadata === undefined) return undefined;
  return labelForConsumedEntries(
    consumedEntriesForRead(metadata, path, read, index),
    path,
    read.nonRecursive,
  );
};

/**
 * The label-map entries of one read, arranged by path segment so the entries
 * that resolve at a location are found by walking that location's segments
 * rather than by scanning every entry. Each entry keeps its position in the
 * read's entry list, so a resolution sees its entries in their original order.
 */
type WitnessTrieNode = {
  /** The next segment of each entry path, `*` included as a segment. */
  children: Map<string, WitnessTrieNode>;

  /** Entries whose path ends at this node, with their list positions. */
  entries: { entry: LabelMapEntry; ordinal: number }[];
};

const witnessTrieNode = (): WitnessTrieNode => ({
  children: new Map(),
  entries: [],
});

/**
 * The entries of `root` that resolve at `location` when the input witnesses
 * of a read are computed, in their original order. An entry's `*` segment
 * stands for every concrete child, so it applies at any location beneath it;
 * a location's `*` stands for the children that carry no entry of their own,
 * so a concrete sibling's entry does not apply there. `isPrefix` matches `*`
 * on either side, which would let one witnessed child vouch for an unwitnessed
 * one.
 */
const entriesResolvingAtLocation = (
  root: WitnessTrieNode,
  location: readonly string[],
): LabelMapEntry[] => {
  const found = [...root.entries];
  let frontier = [root];
  for (const segment of location) {
    const next: WitnessTrieNode[] = [];
    for (const node of frontier) {
      const exact = node.children.get(segment);
      if (exact !== undefined) next.push(exact);
      const wildcard = segment === "*" ? undefined : node.children.get("*");
      if (wildcard !== undefined) next.push(wildcard);
    }
    if (next.length === 0) break;
    for (const node of next) {
      for (const positioned of node.entries) found.push(positioned);
    }
    frontier = next;
  }
  return found.sort((a, b) => a.ordinal - b.ordinal).map(({ entry }) => entry);
};

/** `entries` arranged as a {@link WitnessTrieNode} trie. */
const witnessTrie = (entries: readonly LabelMapEntry[]): WitnessTrieNode => {
  const root = witnessTrieNode();
  for (const [ordinal, entry] of entries.entries()) {
    let node = root;
    for (const segment of entry.path) {
      let child = node.children.get(segment);
      if (child === undefined) {
        child = witnessTrieNode();
        node.children.set(segment, child);
      }
      node = child;
    }
    node.entries.push({ entry, ordinal });
  }
  return root;
};

/**
 * Whether an entry counts as witness evidence where it resolves: every entry
 * but the runtime's concrete existence stamps. An existence stamp is minted
 * once, when its path is first stamped, and carried through every later
 * overwrite; it never carries integrity. Left in, one would shadow the value
 * stamp of whatever later wrote over its path whole, and refuse a location
 * that writer's stamp covers. Leaving it out cannot expose a stale
 * `TransformedBy`: a stamp naming a writer keeps it only while nothing else
 * writes at, above, or below its path (`carriedStampLabel`).
 */
const isWitnessEvidence = (entry: LabelMapEntry): boolean =>
  !(
    (entry.origin === "derived" || entry.origin === "structure") &&
    entry.observes === "shape" && !isRuntimeMintedTemplate(entry)
  );

/**
 * Whether `entry` is a stamp the flow stage minted, a `derived` or
 * `structure` entry: the value stamps and membership stamps whose
 * `TransformedBy` atoms name an attempt, the identity that ran and the
 * witnesses it consumed. A `TransformedBy` an entry holds by declaration, in
 * a schema's `integrity`, describes no attempt (CFC §15.4).
 */
const isFlowStageStamp = (entry: LabelMapEntry): boolean =>
  entry.origin === "derived" || entry.origin === "structure";

/**
 * An entry as witness evidence: a `*` template's integrity witnesses nothing,
 * and a `TransformedBy` held by an entry that is no flow-stage stamp
 * witnesses nothing either. Returns `entry` itself where nothing is left out,
 * so a caller can tell the two apart by identity.
 */
const asWitnessEvidence = (entry: LabelMapEntry): LabelMapEntry => {
  if (isRuntimeMintedTemplate(entry)) {
    return {
      ...entry,
      label: { confidentiality: entry.label.confidentiality },
    };
  }
  const integrity = entry.label.integrity;
  if (
    isFlowStageStamp(entry) || integrity === undefined ||
    !integrity.some(isTransformedByAtom)
  ) {
    return entry;
  }
  const kept = integrity.filter((atom) => !isTransformedByAtom(atom));
  const { integrity: _dropped, ...rest } = entry.label;
  return {
    ...entry,
    label: kept.length > 0 ? { ...rest, integrity: kept } : rest,
  };
};

/** One location an observation consumed, with what it resolves to there. */
type ResolvedLocation = {
  readonly path: readonly string[];

  /** The label the observation's entries resolve to here. */
  readonly label: IFCLabel;

  /** The entries this location's integrity is resolved over. */
  readonly evidence: readonly LabelMapEntry[];

  /** The integrity those entries resolve to here. */
  readonly integrity: readonly CfcAtom[] | undefined;
};

/**
 * The locations one observation consumed: its own path and, for a recursive
 * observation, the path of every entry beneath it. Each is resolved over the
 * entries that resolve at it, so a label written at one location does not
 * speak for its siblings. `only` selects the locations whose label carries
 * confidentiality, or every location whose label carries anything.
 *
 * A location's integrity never comes from the runtime's concrete existence
 * stamps. An existence stamp is minted once, when its path is first stamped,
 * and carried through every later overwrite; left in, it would shadow the
 * value stamp of whatever later wrote over its path whole. `templates` says
 * what a runtime-minted `*` template's integrity is: `"witness"` takes none
 * from it, as an input witness must, since a template labels membership and
 * slots rather than a written value; `"evidence"` keeps it, as a release
 * gate does for the clause the template itself carries, which
 * `carriedStampLabel` keeps honest by withdrawing the template's
 * `TransformedBy` once another writer writes in its container.
 *
 * `entries` are the ones the observation consumed. They decide a location's
 * label, as they decide the confidentiality the observation contributes to
 * the join. `evidence`, when given, is what a location's integrity is
 * resolved over instead. A shallow read of a node observes a function of the
 * value stored there — its presence and type, and for a container its keys
 * or length — and the value-class stamp is the record of who wrote that
 * value, while the shape class a shallow read consumes holds only existence
 * stamps, which never carry integrity. The schema traversal through which
 * compiled code reads its arguments makes one shallow read per node it
 * visits, scalar leaves included, so without this no location of such a
 * read would carry integrity.
 */
function* resolvedLocations(
  entries: readonly LabelMapEntry[],
  path: readonly string[],
  nonRecursive: boolean | undefined,
  only: "confidential" | "labeled",
  templates: "witness" | "evidence",
  evidence?: readonly LabelMapEntry[],
): Generator<ResolvedLocation> {
  const locations = new Map<string, readonly string[]>([
    [pathKey(path), path],
  ]);
  if (nonRecursive !== true) {
    for (const entry of entries) {
      // A consumed entry longer than `path` lies beneath it.
      if (entry.path.length <= path.length) continue;
      locations.set(pathKey(entry.path), entry.path);
    }
  }
  const consumed = witnessTrie(entries);
  const held = evidence === undefined ? undefined : witnessTrie(evidence);
  for (const location of locations.values()) {
    const resolved = entriesResolvingAtLocation(consumed, location);
    const label = labelForEntriesAtPath(resolved, location);
    if (
      label === undefined ||
      (only === "confidential"
        ? (label.confidentiality?.length ?? 0) === 0
        : !hasLabelValues(label))
    ) {
      continue;
    }
    // The consumed label is the evidence too unless something it resolved
    // is not evidence as it stands, which is the uncommon case.
    const evidenceAt = held === undefined
      ? resolved
      : entriesResolvingAtLocation(held, location);
    if (
      held === undefined &&
      evidenceAt.every((entry) =>
        isWitnessEvidence(entry) &&
        (templates === "evidence" || asWitnessEvidence(entry) === entry)
      )
    ) {
      yield {
        path: location,
        label,
        evidence: evidenceAt,
        integrity: label.integrity,
      };
      continue;
    }
    const witnessed = templates === "evidence"
      ? evidenceAt.filter(isWitnessEvidence)
      : evidenceAt.filter(isWitnessEvidence).map(asWitnessEvidence);
    yield {
      path: location,
      label,
      evidence: witnessed,
      integrity: labelForEntriesAtPath(witnessed, location)?.integrity,
    };
  }
}

/**
 * The input witnesses one observation holds: the retained atoms common to
 * every confidential location it consumed (`input-witness.ts`), or
 * `undefined` when it consumed nothing confidential. The arguments are
 * `resolvedLocations()`'s.
 */
const observationInputWitnesses = (
  entries: readonly LabelMapEntry[],
  path: readonly string[],
  nonRecursive: boolean | undefined,
  evidence?: readonly LabelMapEntry[],
): CfcAtom[] | undefined => {
  let witnesses: CfcAtom[] | undefined;
  for (
    const { integrity } of resolvedLocations(
      entries,
      path,
      nonRecursive,
      "confidential",
      "witness",
      evidence,
    )
  ) {
    const retained = retainedInputWitnesses(integrity);
    witnesses = witnesses === undefined
      ? retained
      : meetInputWitnesses(witnesses, retained);
    // Nothing survives a meet with the empty set.
    if (witnesses.length === 0) return witnesses;
  }
  return witnesses;
};

/**
 * Whether an entry's integrity is evidence about the value currently at its
 * path, which a value-intrinsic exchange rule may be matched against (spec
 * §5.3): the flow stamps (`derived`, `structure`) and the writer's own stamps
 * (`minted`), whose evidence a later write withdraws. A `declared` entry is
 * store policy, whose integrity a schema states and no write withdraws; a
 * `link` entry copies what its target carried when the reference was written;
 * an `external-ingest` mark is not checked against the value it names.
 */
const bindsCurrentValueEvidence = (entry: LabelMapEntry): boolean =>
  entry.origin === "derived" || entry.origin === "structure" ||
  entry.origin === MINTED_ORIGIN;

/**
 * The labeled locations one observation of the document `document` consumed,
 * as a release gate reads them (`access-integrity.ts`). A location is keyed
 * by the document and its path, a link probe's being the slot it probes, so
 * observing one location twice is observing one value. Its evidence is the
 * integrity of the entries resolving there that bind the current value. The
 * other arguments are `resolvedLocations()`'s.
 */
const consumedLocations = (
  document: string,
  entries: readonly LabelMapEntry[],
  path: readonly string[],
  nonRecursive: boolean | undefined,
  evidence?: readonly LabelMapEntry[],
): ConsumedLocation[] =>
  Array.from(
    resolvedLocations(
      entries,
      path,
      nonRecursive,
      "labeled",
      "evidence",
      evidence,
    ),
    ({ path: location, label, evidence, integrity }) => ({
      key: stringTupleKey([document, pathKey(probedSlotPath(location))]),
      confidentiality: label.confidentiality ?? [],
      integrity: integrity ?? [],
      evidence: labelForEntriesAtPath(
        evidence.filter(bindsCurrentValueEvidence),
        location,
      )?.integrity ?? [],
    }),
  );

/**
 * The location a label-metadata observation consumed: its clauses, and no
 * integrity, since metadata carries no evidence.
 */
const labelMetadataLocation = (
  confidentiality: readonly CfcConfClause[],
  index: number,
): ConsumedLocation => ({
  key: stringTupleKey(["label-metadata", String(index)]),
  confidentiality,
  integrity: [],
  evidence: [],
});

// Read-like shape (space/id/scope/path + a recursive read profile) for the
// addresses whose invalidating writes scheduled this run — the §8.9.2 trigger
// reads. Enabled only under the H5 gate (`triggerReadGating`); yields nothing
// otherwise, so the enforcement consumed sets are byte-identical to today when
// the flag is off. `addCfcTriggerReads` keeps only payload paths of documents
// that are not content-addressed, so entries here are user-data addresses
// only. Each is read where `triggerReadAt` says, recursively unless it is the
// invalidation of a link probe. No `meta` — trigger entries never carry the
// internal-verifier marker, so they always count.
const triggerReadSources = (
  tx: IExtendedStorageTransaction,
): Array<{
  space: MemorySpace;
  id: URI;
  scope: ReturnType<typeof normalizeCellScope>;
  path: readonly string[];
  type: "application/json";
  nonRecursive?: boolean;
  meta: Record<never, never>;
}> => {
  if (!tx.getCfcState().triggerReadGating) return [];
  return tx.getCfcState().triggerReads.map((trigger) => ({
    space: trigger.space,
    id: trigger.id as URI,
    scope: normalizeCellScope(trigger.scope),
    ...triggerReadAt(trigger.path),
    type: "application/json" as const,
    meta: {},
  }));
};

/**
 * Returns where a trigger read (§8.9.2) at `path` is taken, and whether
 * shallowly. A trigger is read recursively at its own path, the conservative
 * direction: the whole triggering value could have influenced the decision to
 * run. A trigger at the sub-path where a link exposes its recognizable form is
 * the invalidation of a probe of the slot, so it is read as the probe observed
 * it, the slot itself, shallowly. That sub-path's segments are not child
 * segments, and no `*` template beneath the slot matches them (§4.6.3).
 */
const triggerReadAt = (
  path: readonly string[],
): { path: readonly string[]; nonRecursive: boolean } => {
  const logical = canonicalizeLogicalPath(path);
  const slot = probedSlotPath(logical);
  return { path: slot, nonRecursive: slot.length < logical.length };
};

const mergeLabelValues = (
  ...sources: Array<readonly unknown[] | undefined>
) => joinLabelValues(sources);

const hasLabelValues = (label: IFCLabel): boolean =>
  (label.confidentiality?.length ?? 0) > 0 ||
  (label.integrity?.length ?? 0) > 0;

const CURRENT_PRINCIPAL_PLACEHOLDER_KEY = "__ctCurrentPrincipal";

const isCurrentPrincipalPlaceholder = (value: unknown): boolean =>
  isObjectOrArray(value) && value[CURRENT_PRINCIPAL_PLACEHOLDER_KEY] === true;

const hasCurrentPrincipalPlaceholder = (value: unknown): boolean => {
  if (isCurrentPrincipalPlaceholder(value)) {
    return true;
  }
  if (Array.isArray(value)) {
    return value.some(hasCurrentPrincipalPlaceholder);
  }
  if (isObjectOrArray(value)) {
    return Object.values(value).some(hasCurrentPrincipalPlaceholder);
  }
  return false;
};

const resolveCurrentPrincipalPlaceholders = (
  value: unknown,
  actingPrincipal: string,
): unknown => {
  if (isCurrentPrincipalPlaceholder(value)) {
    return actingPrincipal;
  }
  if (Array.isArray(value)) {
    return value.map((entry) =>
      resolveCurrentPrincipalPlaceholders(entry, actingPrincipal)
    );
  }
  if (!isObjectOrArray(value)) {
    return value;
  }

  let changed = false;
  const next: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(value)) {
    const resolved = resolveCurrentPrincipalPlaceholders(
      entry,
      actingPrincipal,
    );
    changed ||= resolved !== entry;
    next[key] = resolved;
  }
  return changed ? next : value;
};

const resolveCurrentPrincipalLabelValues = (
  values: readonly unknown[] | undefined,
  actingPrincipal: string | undefined,
): readonly CfcAtom[] | undefined => {
  if (!values) {
    return undefined;
  }
  const resolved = values.flatMap((value) => {
    if (!hasCurrentPrincipalPlaceholder(value)) {
      return [value];
    }
    return actingPrincipal
      ? [resolveCurrentPrincipalPlaceholders(value, actingPrincipal)]
      : [];
  });
  return resolved.length > 0 ? (resolved as readonly CfcAtom[]) : undefined;
};

const isCurrentPrincipalClaimAtom = (value: unknown): value is {
  readonly kind: string;
  readonly subject?: unknown;
} =>
  isObjectOrArray(value) &&
  typeof value.kind === "string" &&
  PRINCIPAL_CLAIM_KINDS.has(value.kind);

/**
 * Why `value`, a schema's authored integrity, holds a principal claim a pattern
 * may not write, or `undefined` when it holds none. Every spelling
 * `principalClaimSpelling` recognizes, at any depth, must be the canonical
 * object of exactly `kind` and `subject`, and its subject must be the runtime
 * placeholder, `owner` when the schema declares one, or, without an owner, a
 * literal that does not resemble a principal. So no reader of the canonical
 * form, and no reader that normalizes some other spelling into it, resolves a
 * pattern-written claim to a principal the runtime did not put there.
 */
const forgedPrincipalClaimReason = (
  value: unknown,
  owner: string | undefined,
  path: readonly string[],
): string | undefined => {
  if (Array.isArray(value)) {
    for (const entry of value) {
      const reason = forgedPrincipalClaimReason(entry, owner, path);
      if (reason !== undefined) return reason;
    }
    return undefined;
  }
  const spelling = principalClaimSpelling(value);
  if (spelling === "string") {
    return `current-principal integrity must be an object of kind and subject at /${
      path.join("/")
    }`;
  }
  if (spelling === "object") {
    const claim = value as Record<string, unknown>;
    if (Object.keys(claim).some((key) => key !== "kind" && key !== "subject")) {
      return `current-principal integrity must carry only kind and subject at /${
        path.join("/")
      }`;
    }
    const subject = claim.subject;
    if (
      isCurrentPrincipalPlaceholder(subject) ||
      (owner !== undefined && subject === owner) ||
      (owner === undefined && !subjectResemblesPrincipal(subject))
    ) {
      return undefined;
    }
    return `current-principal integrity subject must be runtime resolved at /${
      path.join("/")
    }`;
  }
  if (isObjectOrArray(value)) {
    return forgedPrincipalClaimReason(Object.values(value), owner, path);
  }
  return undefined;
};

const metadataAppliesToAnyPath = (
  metadata: CfcMetadata,
  paths: readonly (readonly string[])[],
): boolean => {
  const logicalPaths = paths.map(canonicalizeLogicalPath);
  const written = new PathPrefixIndex();
  for (const path of logicalPaths) written.add(path);
  const policies = new PathPrefixIndex();
  for (const entry of metadata.labelMap.entries) {
    // Claim-only entries are authored policy even without label values.
    // Derived and structure entries record flow taint instead, and a minted
    // entry records what one write stamped on its own value.
    if (
      entry.origin === "derived" || entry.origin === "structure" ||
      entry.origin === MINTED_ORIGIN
    ) {
      continue;
    }
    if (written.hasPrefixOf(entry.path)) return true;
    policies.add(entry.path);
  }
  return logicalPaths.some((path) => policies.hasPrefixOf(path));
};

// A claim that binds every later writer of the path keeps an entry for it even
// where the path carries no label, so the path stays policy-carrying for a
// writer whose own schema restates nothing. A `requiredIntegrity` floor is
// one: on a write target it is store policy (spec §8.12.4.1).
const hasPersistedPolicyClaim = (schema: CfcDeclaringSchema): boolean =>
  schema.ifc.requiredIntegrity !== undefined ||
  schema.ifc.writeAuthorizedBy !== undefined ||
  schema.ifc.writePolicyAnyOf !== undefined ||
  schema.ifc.uiContract !== undefined ||
  schema.ifc.exactCopyOf !== undefined ||
  schema.ifc.projection !== undefined;

/**
 * The logical positions of `root` at which a writer claim holds whatever
 * value the position takes: a position whose schema declares
 * `writeAuthorizedBy` or `writePolicyAnyOf`, or an `anyOf`/`oneOf` every
 * branch of which does, so no value written there escapes a claim (the group
 * chat's admin flag is a union of a `true` and a `false` branch, both the
 * toggle handler's). A union with an unclaimed branch is not such a position
 * — which branch a value takes is the value's to decide — and the positions
 * inside a union's branches are not visited: a claim there holds for that
 * branch's values only. `allOf` holds where any of its parts does.
 *
 * Paths spell array items and record entries as `*` and tuple slots by
 * index, as `cfcSchemaEntries` does; references resolve against `root`, and
 * a schema already on the walk's stack ends it, as there.
 */
const writerClaimedPositions = (
  root: JSONSchema,
): (readonly string[])[] => {
  const positions: (readonly string[])[] = [];
  const resolve = (schema: JSONSchema): JSONSchema =>
    isObjectOrArray(schema) && typeof schema.$ref === "string"
      ? ContextualFlowControl.resolveSchemaRefs(schema, root) ?? schema
      : schema;
  // The cycle check compares the schema as written — the `$ref` site — as
  // `cfcSchemaEntries` does, so a recursive definition is walked to the same
  // horizon and marks the same positions: comparing the resolved schema
  // would stop one hop earlier, and a position the entries walk reaches
  // would go unmarked.
  const claimed = (
    schema: JSONSchema,
    active: readonly JSONSchema[],
  ): boolean => {
    if (!isObjectOrArray(schema) || active.includes(schema)) return false;
    const resolved = resolve(schema);
    if (!isObjectOrArray(resolved)) return false;
    if (
      isObjectOrArray(resolved.ifc) &&
      (resolved.ifc.writeAuthorizedBy !== undefined ||
        resolved.ifc.writePolicyAnyOf !== undefined)
    ) return true;
    const next = [...active, schema];
    const unions = [resolved.anyOf, resolved.oneOf].filter(Array.isArray);
    if (
      unions.length > 0 &&
      unions.every((branches) =>
        branches.length > 0 &&
        branches.every((branch) => claimed(branch as JSONSchema, next))
      )
    ) return true;
    return Array.isArray(resolved.allOf) &&
      resolved.allOf.some((part) => claimed(part as JSONSchema, next));
  };
  const visit = (
    schema: JSONSchema,
    path: readonly string[],
    active: readonly JSONSchema[],
  ): void => {
    if (!isObjectOrArray(schema) || active.includes(schema)) return;
    const resolved = resolve(schema);
    if (!isObjectOrArray(resolved)) return;
    if (claimed(schema, active)) positions.push(path);
    const next = [...active, schema];
    const recordOnly = resolved.properties === undefined ||
      (isObjectOrArray(resolved.properties) &&
        Object.keys(resolved.properties).length === 0);
    forEachSubschema(resolved, (child, keyword, key, index) => {
      switch (keyword) {
        case "properties":
          visit(child, [...path, key!], next);
          break;
        case "allOf":
          visit(child, path, next);
          break;
        case "items":
          visit(child, [...path, "*"], next);
          break;
        case "prefixItems":
          visit(child, [...path, String(index!)], next);
          break;
        case "additionalProperties":
          if (recordOnly) visit(child, [...path, "*"], next);
          break;
        default:
          // A union's branches hold for their own values only.
          break;
      }
    });
  };
  visit(root, [], []);
  return positions;
};

const claimPathToLogicalPath = (
  claim: unknown,
): readonly string[] | undefined => {
  if (
    Array.isArray(claim) &&
    claim.every((segment) => typeof segment === "string")
  ) {
    return canonicalizeLogicalPath(claim);
  }
  if (typeof claim === "string") {
    if (claim.startsWith("/")) {
      return canonicalizeLogicalPath(
        claim.split("/").filter((segment) => segment.length > 0),
      );
    }
    return canonicalizeLogicalPath([claim]);
  }
  return undefined;
};

/**
 * Whether, in `space`, module `successor` is attested to succeed module
 * `predecessor`, directly or through a chain, by the delegations the
 * transaction is pinned to. A transaction staging a source update is pinned to
 * that update's proposed delegations as well (see `Runtime.edit()`), so a
 * release sees the succession it is about to attest.
 */
const moduleSucceeds = (
  tx: IExtendedStorageTransaction,
  space: MemorySpace,
  successor: string,
  predecessor: string,
): boolean =>
  tx.getCfcState().moduleDelegations.get(space)?.get(successor)?.includes(
    predecessor,
  ) === true;

/**
 * Why the writer claim `claim` refuses the write `targetIdentity` made at
 * `path`, or `undefined` where there is no claim or it admits the write.
 */
const writeAuthorizedByReason = (
  tx: IExtendedStorageTransaction,
  claim: unknown,
  path: readonly string[],
  targetSpace: MemorySpace,
  targetIdentity?: ImplementationIdentity,
): string | undefined => {
  if (claim === undefined) {
    return undefined;
  }

  const trustSnapshot = tx.getCfcState().trustSnapshot;
  if (!trustSnapshot?.id || !trustSnapshot?.actingPrincipal) {
    return `writeAuthorizedBy requires a trust snapshot at /${path.join("/")}`;
  }

  // Verify against the identity that authored this target's writes. A write
  // recorded without an active identity stays unattributed (undefined) and
  // fails closed below; it must not borrow the transaction's current identity
  // (audit S13).
  const identity = targetIdentity;
  if (
    Array.isArray(claim) && claim.every((entry) => typeof entry === "string")
  ) {
    if (!identity || identity.kind !== "builtin") {
      return `writeAuthorizedBy requires a trusted builtin identity at /${
        path.join("/")
      }`;
    }
    if (!claim.includes(identity.builtinId)) {
      return `writeAuthorizedBy failed at /${path.join("/")}`;
    }
    return undefined;
  }

  const bindingIdentity = parseWriteAuthorizedByBindingIdentity(claim);
  if (!bindingIdentity) {
    return `unsupported trust-sensitive claim writeAuthorizedBy at /${
      path.join("/")
    }`;
  }
  if (!identity || identity.kind !== "verified" || !identity.bindingPath) {
    return `writeAuthorizedBy requires a trusted verified binding identity at /${
      path.join("/")
    }`;
  }
  // Identity arm (fail closed): the claim's content-addressed moduleIdentity
  // must match the live identity's. The legacy bundleId-only arm (stored
  // pre-#4009 claims) retired with the legacy read path (identity E5,
  // data-wipe decision): a claim without a moduleIdentity is rejected.
  //
  // The binding is `moduleIdentity` + `bindingPath`. The claim's file SPELLING
  // deliberately does not participate: it is resolver-dependent (the same
  // module spells differently across piece-deploy and HTTP compiles —
  // labs#4772), while moduleIdentity already pins the module content-
  // addressed, subsuming anything the spelling could soundly assert.
  const claimedModuleIdentity = bindingIdentity.moduleIdentity;
  const writerModuleIdentity = identity.moduleIdentity;
  const identityArmMatches = typeof claimedModuleIdentity === "string" &&
    typeof writerModuleIdentity === "string" &&
    writerModuleIdentity.length > 0 &&
    (writerModuleIdentity === claimedModuleIdentity ||
      moduleSucceeds(
        tx,
        targetSpace,
        writerModuleIdentity,
        claimedModuleIdentity,
      ));
  if (
    !identityArmMatches ||
    !arraysEqual(identity.bindingPath, bindingIdentity.path)
  ) {
    return `writeAuthorizedBy failed at /${path.join("/")}`;
  }
  return undefined;
};

/** One alternative of a `writePolicyAnyOf`: a writer, and its gesture. */
type WritePolicyAlternative = {
  /** The alternative's writer claim, as `writeAuthorizedByReason()` reads. */
  readonly writer: unknown;

  /** Whether the alternative names a reviewed gesture. */
  readonly namesGesture: boolean;

  /**
   * The gesture's contract, where it names one that parses. One that does
   * not parse is matched by no event.
   */
  readonly contract?: UiContract;
};

/**
 * The alternatives of the `writePolicyAnyOf` that `ifc` declares, or
 * `undefined` when it declares none.
 */
const writePolicyAlternatives = (
  ifc: unknown,
): readonly WritePolicyAlternative[] | undefined => {
  if (!isObjectOrArray(ifc) || !Array.isArray(ifc.writePolicyAnyOf)) {
    return undefined;
  }
  return ifc.writePolicyAnyOf.map((policy) => {
    const writer = isObjectNotArray(policy)
      ? policy.writeAuthorizedBy
      : undefined;
    if (!isObjectNotArray(policy) || policy.uiContract === undefined) {
      return { writer, namesGesture: false };
    }
    const contract = uiContractFromSchema({ ifc: policy } as JSONSchema);
    return { writer, namesGesture: true, contract };
  });
};

/**
 * Why no alternative of a `writePolicyAnyOf` at `path` admits the write, or
 * `undefined` when one admits it for every identity that wrote there. An
 * alternative admits a write when its gesture is satisfied — it names none,
 * a matching trusted event was recorded for the path, or `waived.gesture` —
 * and its writer is the identity that wrote, or `waived.writer`. Both halves
 * are of one alternative, so one writer's gesture never admits another
 * writer. A writer refusal where some alternative's gesture was satisfied is
 * offered to `deferWriterRefusal`, as a lone claim's is.
 *
 * Each claim is read as the schema holds it, as a lone claim is. A stamped
 * claim admits the module it was stamped with, and a stored claim with no
 * stamp admits no writer, since nothing ties it to a module. A compile that
 * knows module identities stamps every member where it lowers the list.
 */
const writePolicyAnyOfReason = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
  alternatives: readonly WritePolicyAlternative[],
  identities: readonly (ImplementationIdentity | undefined)[],
  waived: { readonly writer: boolean; readonly gesture: boolean },
  deferWriterRefusal?: (reason: string, path: readonly string[]) => boolean,
): string | undefined => {
  const gestured = alternatives.filter((alternative) =>
    !alternative.namesGesture || waived.gesture ||
    (alternative.contract !== undefined &&
      trustedEventMatchesContract(tx, target, path, alternative.contract))
  );
  const reason = `writePolicyAnyOf failed at /${path.join("/")}`;
  if (gestured.length === 0) return reason;
  if (waived.writer) return undefined;
  for (const identity of identities) {
    const refusals = gestured.map((alternative) =>
      writeAuthorizedByReason(
        tx,
        alternative.writer,
        path,
        target.space,
        identity,
      )
    );
    if (refusals.includes(undefined)) continue;
    if (deferWriterRefusal?.(reason, path) === true) continue;
    return reason;
  }
  return undefined;
};

const parseWriteAuthorizedByBindingIdentity = (
  claim: unknown,
): {
  moduleIdentity?: string;
  file: string;
  path: string[];
} | undefined => {
  if (!isObjectOrArray(claim) || !isObjectOrArray(claim.__ctWriterIdentityOf)) {
    return undefined;
  }
  const identity = claim.__ctWriterIdentityOf;
  if (
    typeof identity.file !== "string" ||
    !Array.isArray(identity.path) ||
    !identity.path.every((entry) => typeof entry === "string")
  ) {
    return undefined;
  }
  return {
    ...(typeof identity.moduleIdentity === "string"
      ? { moduleIdentity: identity.moduleIdentity }
      : {}),
    file: identity.file,
    path: [...identity.path],
  };
};

const arraysEqual = (
  left: readonly string[],
  right: readonly string[],
): boolean =>
  left.length === right.length &&
  left.every((value, index) => value === right[index]);

type StructuralProvenanceInput = Extract<
  WritePolicyInput,
  { kind: "structural-provenance" }
>;

type LinkWritePolicyInput = Extract<
  WritePolicyInput,
  { kind: "link-write" }
>;

const structuralProvenanceForPath = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
  claim: string,
): StructuralProvenanceInput | undefined => {
  const logicalPath = canonicalizeLogicalPath(path);
  return writePolicyInputsForDocument(tx, target).find((
    input,
  ): input is StructuralProvenanceInput =>
    input.kind === "structural-provenance" &&
    tx.isRuntimeWritePolicyInput(input) &&
    input.claim === claim &&
    input.target.space === target.space &&
    input.target.id === target.id &&
    input.target.scope === target.scope &&
    arraysEqual(canonicalizeLogicalPath(input.target.path), logicalPath)
  );
};

/**
 * Whether `value` at `path` of the document `id` is what a served event's
 * processed claim writes. Only a stream's entries document holds one, and
 * only while the path holds what the claim writes: `true` for the mark and
 * for `withheld`, nothing for a cleared delivery deferral. It says nothing of
 * whether the runtime named the path a claim; `isProcessedClaimPath()` and
 * the transaction's write-identity summary each also require that.
 */
export const isProcessedClaimValue = (
  id: string,
  path: readonly string[],
  value: unknown,
): boolean =>
  id.startsWith(STREAM_ENTRIES_DOC_PREFIX) &&
  value === (path.at(-1) === "deliveryDeferral" ? undefined : true);

/**
 * Whether `path` of `target` is a served event's processed claim, as an
 * authorized `CFC_STRUCTURAL_PROVENANCE_PROCESSED_CLAIM` marker on `tx` names
 * it, holding `value`, the value the transaction wrote there
 * (`isProcessedClaimValue()`). Anything else written there is measured as any
 * write is.
 */
const isProcessedClaimPath = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
  value: unknown,
): boolean =>
  isProcessedClaimValue(target.id, path, value) &&
  structuralProvenanceForPath(
      tx,
      target,
      path,
      CFC_STRUCTURAL_PROVENANCE_PROCESSED_CLAIM,
    ) !== undefined;

const setupProjectionSourceMatchesValue = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): boolean => {
  const projection = structuralProvenanceForPath(
    tx,
    target,
    path,
    CFC_STRUCTURAL_PROVENANCE_SETUP_PROJECTION,
  );
  if (projection === undefined) {
    return false;
  }
  // The marker names the redirect this setup projects; the value the
  // transaction leaves at the path is what says the projection is really
  // there. A replayed setup re-stages the redirect the document already
  // holds, which writes nothing, so reading only this transaction's writes
  // would deny a projection it did establish.
  const targetValue = effectiveValueForTarget(tx, { ...target, path });
  if (!isWriteRedirectLink(targetValue)) {
    return false;
  }
  // A link whose address omits its document names the document holding it,
  // so it is resolved against the target before it is compared.
  const projected = parseLink(targetValue, { ...target, path: [] });
  const projectedPath = projected.path.map((entry) => String(entry));
  return projection.sources.some((source) =>
    projected.space === source.space && projected.id === source.id &&
    normalizeCellScope(projected.scope) === normalizeCellScope(source.scope) &&
    arraysEqual(projectedPath, source.path)
  );
};

// `writeAuthorizedBy` is a *modification* gate (CFC spec §8.15.10): it restricts
// who may edit an existing owner-protected value. It does not govern the trusted
// instantiation that first projects and initializes a field (§8.15.4 — defaults
// are installed by trusted runtime/pattern instantiation; write authorization
// applies to *subsequent* modifications).
//
// When the runtime instantiates a pattern whose result declares owner-protected
// fields, it records a setup-projection marker on the result cell for each
// field it projects to one of the piece's own internal cells — the cells the
// setup creates, minted from the result cell's cause, that hold the field's
// value and carry its `writeAuthorizedBy` schema. The pattern initializing
// those fields (e.g. `avatar = ""`, `elements = []`) is its own trusted creation
// step, authored by the runtime's result projection, not by the per-field edit
// handler. Recognize a target as that trusted-creation site when it is the
// redirect *source* of a setup-projection marker recorded in this transaction,
// covering the field path. A redirect to any other cell — a binding staged into
// an argument, or a result field naming the piece's argument or a cell the code
// setting the piece up closed over — records a binding of its slot instead
// (`writeIsRuntimeInitialization`), which does not count here: the cell it
// names belongs to whoever handed the piece the binding, and the setup
// initializes none of it.
//
// This is safe because the marker counts only with the runtime's authorization
// (`isRuntimeWritePolicyInput`), which the runtime's result projection records
// it with and pattern code, reaching the transaction through its cells, cannot
// supply — and only when the projection STRUCTURE is established
// (instantiation), not on value edits (which leave the projection unchanged and
// so record no marker). What the exemption follows is
// the marker, not the presence of a write: a setup replayed over a document
// that already holds the projected redirect writes nothing and is still the
// trusted creation step, while a write bearing no marker — a direct untrusted
// write, a no-op re-write, a later field edit — remains fully enforced. The
// slot the pattern result is placed into is independently gated by its own
// `writeAuthorizedBy`, and the owner binding by `currentPrincipalIntegrityReason`.
const writeIsPatternSetupInitialization = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): boolean => {
  const logicalPath = canonicalizeLogicalPath(path);
  return writePolicyInputsForDocument(tx, target).some((input) =>
    input.kind === "structural-provenance" &&
    tx.isRuntimeWritePolicyInput(input) &&
    input.claim === CFC_STRUCTURAL_PROVENANCE_SETUP_PROJECTION &&
    input.sources.some((source) => {
      if (
        source.space !== target.space || source.id !== target.id ||
        normalizeCellScope(source.scope) !== target.scope
      ) {
        return false;
      }
      // Only the redirect target itself, or a field nested under it, counts as
      // this pattern's trusted initialization: the marker's `source` path must
      // be a prefix of (or equal to) the field being written. We deliberately do
      // not exempt writes to an *ancestor* of the redirect target, which would
      // cover more than the projected field. (`concretePathHasPrefix(path,
      // prefix)` tests whether `prefix` is a prefix of `path`.)
      return concretePathHasPrefix(
        logicalPath,
        canonicalizeLogicalPath(source.path),
      );
    })
  );
};

/**
 * Whether `value` is a link naming the same cell as `recorded`, with the same
 * write behavior: a write redirect for a write redirect, a plain link for a
 * plain one. What else a link's payload carries, its schema among it, says how
 * the cell is read, and is no part of which cell it names. `base` resolves a
 * relative link.
 */
const linksNameSameCell = (
  value: FabricValue,
  recorded: FabricValue,
  base: NormalizedLink,
): boolean =>
  isPrimitiveCellLink(value) && isPrimitiveCellLink(recorded) &&
  isWriteRedirectLink(value) === isWriteRedirectLink(recorded) &&
  areLinksSame(value, recorded, base);

/**
 * Whether the slot an initialization names ends the transaction holding what
 * it recorded: the same bytes, or for a capture, a link to the same cell.
 */
const slotHoldsInitialization = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  input: Extract<WritePolicyInput, { kind: "initialization" }>,
): boolean => {
  const document = {
    space: target.space,
    id: target.id as URI,
    scope: target.scope,
  };
  const final = tx.readValueOrThrow({
    ...document,
    path: [...input.target.path],
  }, { meta: INTERNAL_VERIFIER_META });
  return input.mode === "capture" || input.mode === "binding"
    ? linksNameSameCell(final, input.value, { ...document, path: [] })
    : valueEqual(final, input.value);
};

/**
 * The write details of `tx` for `target`'s document, or every write detail of
 * its space where the transaction cannot narrow them to one document, or none
 * where it cannot list its writes.
 */
const writeDetailsOf = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): Iterable<TransactionWriteDetail> =>
  tx.getWriteDetailsForTarget?.(target) ?? tx.getWriteDetails?.(target.space) ??
    [];

/** What a write detail wrote of its document's payload, and where. */
type PayloadWrite = {
  /** Payload path the detail wrote at; `[]` is the whole payload. */
  path: string[];

  /** Payload the detail left at `path`. */
  value: FabricValue | undefined;

  /** Payload `path` held when the detail's address was first written. */
  previousValue: FabricValue | undefined;
};

/**
 * The payload write `detail` records, or `undefined` for a detail at one of
 * the document's own members, such as `cfc` or `source`, which writes no
 * payload.
 *
 * A detail at the document root is a write of the whole payload. It carries
 * the document itself, whose `value` member is the payload: the first write
 * to a document that does not exist is recorded there, whatever path the
 * write named, and so is a write of the whole document. A detail at
 * `["value", ...path]` is a write at `path`.
 */
const payloadWriteOf = (
  detail: TransactionWriteDetail,
): PayloadWrite | undefined => {
  const path = detail.address.path;
  if (path.length === 0) {
    const payload = (document: FabricValue | undefined) =>
      isObjectOrArray(document)
        ? (document as { value?: FabricValue }).value
        : undefined;
    return {
      path: [],
      value: payload(detail.value),
      previousValue: payload(detail.previousValue),
    };
  }
  if (path[0] !== "value") return undefined;
  return {
    path: path.slice(1).map(String),
    value: detail.value,
    previousValue: detail.previousValue,
  };
};

/** The payload of a document before a transaction's writes and after them. */
type PayloadChange = {
  /** The payload as the transaction found it. */
  before: FabricValue | undefined;

  /** The payload the transaction's writes leave. */
  after: FabricValue | undefined;
};

/** What a transaction did to the payload of one document. */
type PayloadState = {
  /** The payload writes, in the order their addresses were first written. */
  writes: readonly PayloadWrite[];

  /** Whether one of the writes is at `path` or above it. */
  wroteAtOrAbove(path: readonly string[]): boolean;

  /** Whether one of the writes is at `path` or beneath it. */
  wroteAtOrBeneath(path: readonly string[]): boolean;

  /**
   * The payload before the transaction and after it, or `undefined` for a
   * transaction that does not offer the documents it wrote.
   */
  change(): PayloadChange | undefined;
};

/** The paths of a document's payload writes, as a tree of their segments. */
type WrittenPathNode = {
  /** Whether a write is at this node's path. */
  written: boolean;

  /** The nodes one segment further, by segment. */
  children: Map<string, WrittenPathNode>;
};

/** The payload states a transaction's documents had at one length of its log. */
const payloadStates = new WeakMap<
  IExtendedStorageTransaction,
  { attempts: number; byDocument: Map<string, PayloadState> }
>();

/**
 * What `tx` did to the payload of `target`'s document: its payload writes,
 * and the payload it found and the one it leaves.
 *
 * A write detail keeps what its address held when the transaction first wrote
 * there and what its last write there left, for that one address. Neither is
 * what the document held before the transaction or holds after it once the
 * transaction has written more than one address, so those two are taken from
 * the transaction's own record of the document and not from any detail.
 *
 * The answer is kept for as long as the transaction's log of write attempts
 * has the length it had, and is not kept for a transaction with no such log.
 */
const payloadStateOf = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): PayloadState => {
  const attempts = getTransactionWriteAttempts(tx)?.length;
  let kept = attempts === undefined ? undefined : payloadStates.get(tx);
  if (attempts !== undefined && kept?.attempts !== attempts) {
    kept = { attempts, byDocument: new Map() };
    payloadStates.set(tx, kept);
  }
  const key = cfcDocumentKey(target);
  const known = kept?.byDocument.get(key);
  if (known !== undefined) return known;

  const writes: PayloadWrite[] = [];
  for (const detail of writeDetailsOf(tx, target)) {
    if (detail.address.id !== target.id) continue;
    if (normalizeCellScope(detail.address.scope) !== target.scope) continue;
    const write = payloadWriteOf(detail);
    if (write !== undefined) writes.push(write);
  }
  const payload = (document: FabricValue | undefined) =>
    isObjectOrArray(document)
      ? (document as { value?: FabricValue }).value
      : undefined;
  // A transaction that writes each member of a list by its own address has
  // as many writes as members, and each member's decision asks which writes
  // lie on its path, so the paths are indexed once.
  const written: WrittenPathNode = { written: false, children: new Map() };
  for (const { path } of writes) {
    let node = written;
    for (const segment of path) {
      let child = node.children.get(segment);
      if (child === undefined) {
        child = { written: false, children: new Map() };
        node.children.set(segment, child);
      }
      node = child;
    }
    node.written = true;
  }
  let change: { payloads: PayloadChange | undefined } | undefined;
  const state: PayloadState = {
    writes,
    wroteAtOrAbove: (path) => {
      let node: WrittenPathNode | undefined = written;
      for (const segment of path) {
        if (node.written) return true;
        node = node.children.get(segment);
        if (node === undefined) return false;
      }
      return node.written;
    },
    wroteAtOrBeneath: (path) => {
      let node: WrittenPathNode | undefined = written;
      for (const segment of path) {
        node = node.children.get(segment);
        if (node === undefined) return false;
      }
      return true;
    },
    change: () => {
      if (change === undefined) {
        const written = tx.getWrittenDocument?.(target);
        change = {
          payloads: written === undefined ? undefined : {
            before: payload(written.before),
            after: payload(written.after),
          },
        };
      }
      return change.payloads;
    },
  };
  kept?.byDocument.set(key, state);
  return state;
};

/**
 * Whether one of `writes`, at or above `path`, found a value at `path`. A
 * write keeps what its address held when the transaction first wrote there,
 * so this holds for a value stored before the transaction and for one the
 * transaction wrote and then wrote over.
 */
const someWriteReplacedValueAt = (
  writes: readonly PayloadWrite[],
  path: readonly string[],
): boolean =>
  writes.some((write) =>
    concretePathHasPrefix(path, write.path) &&
    write.previousValue !== undefined &&
    getValueAtPath(write.previousValue, path.slice(write.path.length)) !==
      undefined
  );

/**
 * The write details of `tx` covering the logical `path` of `target`'s
 * document, in the order their paths were first written.
 */
const writeDetailsCovering = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): TransactionWriteDetail[] => {
  const addressPath = ["value", ...path];
  return [...writeDetailsOf(tx, target)].filter((detail) =>
    detail.address.id === target.id &&
    normalizeCellScope(detail.address.scope) === target.scope &&
    concretePathHasPrefix(addressPath, detail.address.path.map(String))
  );
};

/**
 * What the snapshot of `detail`, a write detail covering the logical `path`,
 * held at that path, or `undefined` where it can't tell: where the detail
 * records no presence, or the way down passes through a value that is not an
 * object or array, or one `opaque` names.
 */
const previousAtPath = (
  detail: TransactionWriteDetail,
  path: readonly string[],
  opaque: (value: unknown) => boolean,
): { present: false } | { present: true; value: FabricValue } | undefined => {
  if (detail.previousPresent === undefined) return undefined;
  if (!detail.previousPresent) return { present: false };
  let previous = detail.previousValue;
  for (const segment of ["value", ...path].slice(detail.address.path.length)) {
    if (!isWalkableObjectOrArray(previous) || opaque(previous)) {
      return undefined;
    }
    if (!Object.hasOwn(previous, segment)) return { present: false };
    previous = (previous as Record<string, FabricValue>)[segment];
  }
  return { present: true, value: previous };
};

/**
 * A runtime initialization covers one absent slot and its exact final value.
 * A capture covers a slot that was absent or held a link to the same cell,
 * and ends holding a link to it, whatever schema each link carries. A binding
 * covers a slot that ends holding a link to the cell its setup staged,
 * whatever the slot held before. `waived` names the declaration the calling
 * gate would waive for it: one the stored envelope already makes on an absent
 * slot keeps its requirement, so installing a link waives only a declaration
 * the candidate schema introduces. A stored `writePolicyAnyOf` makes both declarations,
 * since each of its alternatives names a writer and may name a gesture.
 */
const writeIsRuntimeInitialization = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  stored: ReadableStoredCfcEnvelope,
  path: readonly string[],
  waived: "writeAuthorizedBy" | "uiContract",
): boolean => {
  const candidates = writePolicyInputsForDocument(tx, target).filter((input) =>
    input.kind === "initialization" && input.mode !== "replay" &&
    tx.isRuntimeWritePolicyInput(input) &&
    input.target.space === target.space && input.target.id === target.id &&
    normalizeCellScope(input.target.scope) === target.scope &&
    concretePathHasPrefix(path, input.target.path)
  );
  // A capture refuses a re-point that a binding of the same slot accepts, so
  // where both cover the path the capture decides, whatever order the
  // records sort in.
  const input =
    candidates.find((input) =>
      input.kind === "initialization" && input.mode === "capture"
    ) ?? candidates[0];
  if (input?.kind !== "initialization") return false;
  // A capture or a binding covers a link to a cell, redirect or not, and
  // nothing the cell holds. The slot is what it installs; a write through a
  // redirect there lands at the cell it names, and that cell's own policy
  // decides it.
  const staged = input.mode === "capture" || input.mode === "binding";
  if (staged && !isPrimitiveCellLink(input.value)) return false;
  if (!slotHoldsInitialization(tx, target, input)) return false;
  // A setup stages its bindings again on every run, and a pattern version
  // may name another cell for one, so the slot ending at the cell this
  // setup staged is all a binding asks; a write in the transaction that
  // re-points the slot elsewhere leaves it holding another cell.
  if (input.mode === "binding") return true;
  const covering = writeDetailsCovering(tx, target, input.target.path);
  // A link staged over the link the slot holds already lands no write there:
  // the slot keeps its link, so nothing is repointed.
  if (staged && covering.length === 0) return true;
  // The slot as it stood before the transaction. A write detail keeps its
  // path's state from before the path was first written, and details come in
  // the order their paths were first written, so the first covering detail
  // saw the slot before anything in the transaction covered it. A later one
  // saw the transaction's own earlier writes: a slot filled and then
  // rewritten through its parent shows the link there, which says nothing
  // about what the slot held before. Overlapping write paths capture
  // different intermediate states, so the deepest detail is no substitute.
  const first = covering[0];
  const before = first === undefined
    ? undefined
    : previousAtPath(first, input.target.path, isWriteRedirectLink);
  if (before === undefined) return false;
  // A capture staged again, under whatever schema its link now carries, over
  // a slot that held a link to the same cell repoints nothing, even when the
  // transaction empties and refills the slot.
  if (
    input.mode === "capture" && before.present &&
    linksNameSameCell(before.value, input.value, { ...target, path: [] })
  ) return true;
  // A declaration the stored envelope already makes on the slot keeps its own
  // requirement, whatever the candidate schema introduces beside it.
  if (
    stored.status === "loaded" &&
    cfcSchemaEntries(stored.schema).some((entry) =>
      pathPatternsOverlap(entry.path, path) &&
      (entry.schema.ifc[waived] !== undefined ||
        entry.schema.ifc.writePolicyAnyOf !== undefined)
    )
  ) return false;
  return !before.present;
};

/**
 * The write-policy inputs that can bear on `target`'s document, by the
 * documents an input names: its target, and for a structural-provenance
 * claim its sources too. The index is built once per transaction for the
 * inputs recorded so far and rebuilt when more are recorded, so a check at
 * one of a commit's many written paths reads the inputs about that document
 * rather than every input the transaction holds.
 */
const writePolicyInputsForDocument = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): readonly WritePolicyInput[] => {
  const inputs = tx.getCfcState().writePolicyInputs;
  let indexed = writePolicyInputIndexes.get(tx);
  if (indexed === undefined || indexed.length !== inputs.length) {
    const byDocument = new Map<string, WritePolicyInput[]>();
    const add = (
      address: { space: MemorySpace; id: string; scope?: CellScope },
      input: WritePolicyInput,
    ) => {
      const key = cfcDocumentKey(address);
      const list = byDocument.get(key);
      if (list === undefined) byDocument.set(key, [input]);
      else if (list[list.length - 1] !== input) list.push(input);
    };
    for (const input of inputs) {
      if ("target" in input && input.target !== undefined) {
        add(input.target, input);
      }
      if (input.kind === "structural-provenance") {
        for (const source of input.sources) add(source, input);
      }
    }
    indexed = { length: inputs.length, byDocument };
    writePolicyInputIndexes.set(tx, indexed);
  }
  return indexed.byDocument.get(cfcDocumentKey(target)) ?? [];
};

const writePolicyInputIndexes = new WeakMap<
  IExtendedStorageTransaction,
  { length: number; byDocument: Map<string, WritePolicyInput[]> }
>();

/**
 * The inputs of one document's list by the paths they name in that document,
 * each with its position in the list.
 */
type WritePolicyInputPathNode = {
  children: Map<string, WritePolicyInputPathNode>;
  inputs: { position: number; input: WritePolicyInput }[];
};

/**
 * The path index of each document's list that
 * `writePolicyInputsForDocument()` built.
 */
const writePolicyInputPathIndexes = new WeakMap<
  readonly WritePolicyInput[],
  WritePolicyInputPathNode
>();

/**
 * The write-policy inputs about `target`'s document that name a path in it at
 * or above `path`, in the order they were recorded: an input whose target, or
 * for a structural-provenance claim any of whose sources, is in the document
 * at a concrete prefix of `path` (`concretePathHasPrefix`). Every other input
 * of the document names no place that covers `path`, so a check that asks
 * only about covering inputs reads these and decides as it would over all of
 * `writePolicyInputsForDocument()`.
 *
 * A transaction that writes many slots of one document records an input for
 * each, and a check at each slot that scanned them all would make the
 * preparation quadratic in the slots written. The index is by path segment,
 * so a query costs the length of `path` and the inputs it returns.
 */
const writePolicyInputsCoveringPath = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): readonly WritePolicyInput[] => {
  const inputs = writePolicyInputsForDocument(tx, target);
  if (inputs.length === 0) return inputs;
  let root = writePolicyInputPathIndexes.get(inputs);
  if (root === undefined) {
    root = { children: new Map(), inputs: [] };
    const key = cfcDocumentKey(target);
    const add = (
      address: CfcDocumentAddress & { path: readonly string[] },
      position: number,
      input: WritePolicyInput,
    ) => {
      if (cfcDocumentKey(address) !== key) return;
      let node = root!;
      for (const segment of address.path) {
        let next = node.children.get(segment);
        if (next === undefined) {
          next = { children: new Map(), inputs: [] };
          node.children.set(segment, next);
        }
        node = next;
      }
      // An input that names one path twice is listed there once.
      if (node.inputs[node.inputs.length - 1]?.input !== input) {
        node.inputs.push({ position, input });
      }
    };
    inputs.forEach((input, position) => {
      if ("target" in input && input.target !== undefined) {
        add(input.target, position, input);
      }
      if (input.kind === "structural-provenance") {
        for (const source of input.sources) add(source, position, input);
      }
    });
    writePolicyInputPathIndexes.set(inputs, root);
  }
  const covering: { position: number; input: WritePolicyInput }[] = [];
  let nodes = 0;
  let node: WritePolicyInputPathNode | undefined = root;
  for (let depth = 0; node !== undefined; depth++) {
    if (node.inputs.length > 0) {
      nodes++;
      for (const entry of node.inputs) covering.push(entry);
    }
    if (depth === path.length) break;
    node = node.children.get(path[depth]);
  }
  // One node's inputs are in recorded order already. Inputs from several
  // nodes are put back in it, and an input that names two covering paths is
  // returned once.
  if (nodes > 1) covering.sort((a, b) => a.position - b.position);
  const result: WritePolicyInput[] = [];
  for (const { input } of covering) {
    if (result[result.length - 1] !== input) result.push(input);
  }
  return result;
};

/**
 * Whether `path` lies at or under a capture or binding the runtime staged in
 * this transaction, with the slot still holding it. Staging writes nothing
 * the referenced value holds, so the integrity the receiving slot's schema
 * would add describes content the stager did not write and is not minted for
 * it.
 */
const pathHoldsStagedReference = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): boolean => {
  const logicalPath = canonicalizeLogicalPath(path);
  const scope = normalizeCellScope(target.scope);
  return writePolicyInputsCoveringPath(tx, target, logicalPath).some((input) =>
    input.kind === "initialization" &&
    (input.mode === "capture" || input.mode === "binding") &&
    tx.isRuntimeWritePolicyInput(input) &&
    input.target.space === target.space && input.target.id === target.id &&
    normalizeCellScope(input.target.scope) === scope &&
    concretePathHasPrefix(logicalPath, input.target.path) &&
    slotHoldsInitialization(tx, { ...target, scope }, input)
  );
};

const sameDocument = (
  address: {
    space: MemorySpace;
    id: string;
    scope?: ReturnType<typeof normalizeCellScope>;
  },
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): boolean =>
  address.space === target.space && address.id === target.id &&
  normalizeCellScope(address.scope) === target.scope;

/**
 * Whether the transaction attempted nothing on `target`'s document but the
 * reads a schema application marks as attempted writes, one at each of
 * `paths`. A write that changes nothing leaves no write attempt, but does
 * leave an attempted-write read of its own.
 */
const attemptsOnlyApplicationsAt = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  paths: readonly (readonly string[])[],
): boolean => {
  const writes = getTransactionWriteAttempts(tx);
  if (
    writes === undefined || writes.some((write) => sameDocument(write, target))
  ) {
    return false;
  }
  const unmatched = [...paths];
  for (const read of getTransactionReadActivities(tx)) {
    if (!sameDocument(read, target)) continue;
    if (!isReadMarkedAsAttemptedWrite(read.meta)) continue;
    const path = canonicalizeDocumentPath(
      toDocumentPath(read.path.map(String)),
    );
    // A document's own member is never one of the payload paths applied.
    if (path === undefined) return false;
    const index = unmatched.findIndex((candidate) =>
      arraysEqual(candidate, path)
    );
    if (index === -1) return false;
    unmatched.splice(index, 1);
  }
  return unmatched.length === 0;
};

/**
 * Whether the transaction attributes what it initializes at `target` to the
 * acting principal: every document of a transaction marked whole
 * (`CfcTxState.attributedInitialization`), and the documents of a piece it is
 * marked for (`CfcTxState.attributedPieces`), which are the piece's result
 * document and each store `inputs`, the write-policy inputs about `target`,
 * show its setup naming for it in this transaction.
 */
const attributesInitializationAt = (
  tx: IExtendedStorageTransaction,
  target: CfcDocumentAddress,
  inputs: readonly WritePolicyInput[],
): boolean => {
  const state = tx.getCfcState();
  if (state.attributedInitialization) return true;
  if (state.attributedPieces.length === 0) return false;
  const key = cfcDocumentKey(target);
  const pieces = new Set(state.attributedPieces.map(cfcDocumentKey));
  return pieces.has(key) ||
    inputs.some((input) =>
      input.kind === "structural-provenance" &&
      tx.isRuntimeWritePolicyInput(input) &&
      (input.claim === CFC_STRUCTURAL_PROVENANCE_PIECE_SETUP_STORE ||
        input.claim === CFC_STRUCTURAL_PROVENANCE_RUNTIME_OWNED_STORE) &&
      cfcDocumentKey(input.target) === key &&
      input.sources.length > 0 && pieces.has(cfcDocumentKey(input.sources[0]))
    );
};

/**
 * Whether `path` lies at or under a value the runtime initialized on nobody's
 * behalf, so that a claim its schema would add about the current principal —
 * that the value represents or was authored by them — describes nothing the
 * acting principal did.
 *
 * A value initialized in this transaction — a constructed cell's seed, the
 * reference that exposes it, a new field's default, a cell a pattern's setup
 * projects a result field to — is the pattern's default; the principal whose
 * runtime constructed the cell chose nothing of it. The transaction of a
 * handler run is the exception (`CfcTxState.attributedInitialization`): the
 * principal invoked the handler, and what it initializes is theirs as any
 * write of theirs is. So is the transaction that brings a piece into being on
 * their behalf, for that piece's own documents (`CfcTxState.attributedPieces`)
 * and no other piece's: a projection it re-stages for a piece that already
 * existed is initialized on nobody's behalf.
 *
 * A preserved runtime output and a replayed argument slot leave their path as
 * it stands, in any transaction, and are nobody's act: the claim a stored
 * label makes there is carried forward (`persistedLabelEntries`). A path the
 * transaction does change at, a handler's write over a replayed slot among
 * them, is no replay and is attributed as the transaction is.
 */
const pathHoldsUnattributedInitialization = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): boolean => {
  const logicalPath = canonicalizeLogicalPath(path);
  const covers = (address: {
    space: MemorySpace;
    id: string;
    scope?: ReturnType<typeof normalizeCellScope>;
    path: readonly string[];
  }): boolean =>
    address.space === target.space && address.id === target.id &&
    normalizeCellScope(address.scope) === normalizeCellScope(target.scope) &&
    concretePathHasPrefix(logicalPath, canonicalizeLogicalPath(address.path));
  // Every test below holds only of an input that covers the path, so each
  // reads the covering inputs. Whether the transaction attributes what it
  // initializes is a question about the document, and reads all of its
  // inputs.
  const covering = writePolicyInputsCoveringPath(tx, target, logicalPath);
  if (
    !attributesInitializationAt(
      tx,
      target,
      writePolicyInputsForDocument(tx, target),
    ) &&
    covering.some((input) => {
      if (input.kind === "structural-provenance") {
        if (!tx.isRuntimeWritePolicyInput(input)) return false;
        // A setup projection names the result field it projects and the
        // internal cell holding the field's value; both are the pattern's own
        // initialization (`writeIsPatternSetupInitialization`). A slot holding
        // a binding the setup staged is an initialization of its own, whose
        // integrity the staging mints none of (`pathHoldsStagedReference`).
        return input.claim === CFC_STRUCTURAL_PROVENANCE_SETUP_PROJECTION &&
          [input.target, ...input.sources].some(covers);
      }
      return input.kind === "initialization" &&
        (input.mode === "seed" || input.mode === "projection" ||
          input.mode === "default") &&
        tx.isRuntimeWritePolicyInput(input) && covers(input.target) &&
        valueEqual(
          tx.readValueOrThrow({
            space: target.space,
            id: target.id as URI,
            scope: target.scope,
            path: [...input.target.path],
          }, { meta: INTERNAL_VERIFIER_META }),
          input.value,
        );
    })
  ) {
    return true;
  }
  const unchangedTarget = { ...target, id: target.id as URI };
  return covering.some((input) =>
    tx.isRuntimeWritePolicyInput(input) &&
    ((input.kind === "preserved-output" && covers(input.target) &&
      writePreservesRuntimeOutput(tx, unchangedTarget)) ||
      (input.kind === "initialization" && input.mode === "replay" &&
        covers(input.target) &&
        writeLeavesPathUnchanged(tx, unchangedTarget, path)))
  );
};

/**
 * What a label derived from a schema mints for the acting principal.
 * `mintSchemaIntegrity` false leaves out every integrity atom the schema adds;
 * `attributeCurrentPrincipal` false leaves out only the atoms that name the
 * current principal — the `represents-principal` and `authored-by` claims —
 * and keeps the rest. `mintValueStamps` false leaves out the `addIntegrity`
 * atoms that label the written value alone (`valueStampsOf()`), which the
 * `minted` component carries.
 */
type LabelMintOptions = {
  mintSchemaIntegrity?: boolean;
  attributeCurrentPrincipal?: boolean;
  mintValueStamps?: boolean;
  // The principal a placeholder `ownerPrincipal` binds where the value is an
  // initialization on nobody's behalf (`attributeCurrentPrincipal` false): the
  // recorded creator of the piece the document belongs to. The persisted label
  // then mints `represents-principal` for them and no other claim about the
  // current principal (`updateAddedOwnerCreator`).
  bindOwnerTo?: string;
};

/**
 * The mint options for the label persisted at `path`: no schema integrity
 * over a reference the runtime staged, and no claim about the current
 * principal over a value the runtime initialized on nobody's behalf. With
 * `schema`, the schema at the path, such an initialization at a placeholder
 * `ownerPrincipal` binds the owning piece's recorded creator instead
 * (`updateAddedOwnerCreator`).
 */
const labelMintOptionsAt = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
  schema?: JSONSchema,
): LabelMintOptions => {
  const attributeCurrentPrincipal = !pathHoldsUnattributedInitialization(
    tx,
    target,
    path,
  );
  const bindOwnerTo = !attributeCurrentPrincipal && schema !== undefined &&
      isObjectOrArray(schema) && isObjectOrArray(schema.ifc) &&
      isCurrentPrincipalPlaceholder(schema.ifc.ownerPrincipal)
    ? updateAddedOwnerCreator(tx, target, path)
    : undefined;
  return {
    mintSchemaIntegrity: !pathHoldsStagedReference(tx, target, path),
    attributeCurrentPrincipal,
    ...(bindOwnerTo !== undefined && { bindOwnerTo }),
  };
};

/**
 * The principal a placeholder `ownerPrincipal` at `path` binds when the value
 * there is initialized on nobody's behalf: the recorded creator of the piece
 * `target` belongs to, where the stored label at the path names no owner yet.
 * A path whose stored label already names an owner keeps it, carried forward
 * as every unattributed re-stage carries it; a piece with no record, or a
 * document that is no piece's, binds no one, and the field is its first
 * writer's as before the record existed.
 *
 * A source update is nobody's act, so without this the field an update adds
 * would belong to whoever first wrote it. The piece's creator chose the origin
 * and with it delegated every later release, so the field is theirs.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/87
const updateAddedOwnerCreator = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): string | undefined => {
  // An envelope that cannot be read names no owner and rules none out.
  const stored = loadStoredCfcEnvelope(tx, target);
  if (stored.status === "unreadable") return undefined;
  if (representedPrincipalsAt(stored, path).length > 0) return undefined;
  return pieceCreatorOfDocument(tx, target);
};

/**
 * The result document of the piece the document `target` belongs to: the
 * document itself where it records a `creator` or a `patternIdentity`, else
 * the piece's result document, which an argument document and an internal
 * document belong to two ways: the setup naming them for the piece in this
 * transaction (`runtime.piece-setup-store`, `runtime.owned-store`, whose
 * first source is the result document), and the `result` meta link a setup
 * writes on them. A document that records a `creator` or a `patternIdentity`
 * is a result document, whose own `result` link names its parent piece, so
 * that link is not followed for it.
 */
const pieceResultOfDocument = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
):
  | {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  }
  | undefined => {
  if (
    pieceCreatorRecordedOn(tx, target) !== undefined ||
    readPieceMeta(tx, target, "patternIdentity") !== undefined
  ) {
    return target;
  }
  const key = cfcDocumentKey(target);
  const named = writePolicyInputsForDocument(tx, target).find((input) =>
    input.kind === "structural-provenance" &&
    tx.isRuntimeWritePolicyInput(input) &&
    (input.claim === CFC_STRUCTURAL_PROVENANCE_PIECE_SETUP_STORE ||
      input.claim === CFC_STRUCTURAL_PROVENANCE_RUNTIME_OWNED_STORE) &&
    cfcDocumentKey(input.target) === key && input.sources.length > 0
  );
  if (named !== undefined && named.kind === "structural-provenance") {
    return linkDocument(named.sources[0]);
  }
  const result = parseLink(readPieceMeta(tx, target, "result"), {
    ...target,
    id: target.id as URI,
    path: [],
  });
  if (result === undefined) return undefined;
  return {
    space: result.space,
    id: result.id,
    scope: normalizeCellScope(result.scope),
  };
};

/** One meta field of `document`, read as the verifier reads it. */
const readPieceMeta = (
  tx: IExtendedStorageTransaction,
  document: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  field: "creator" | "patternIdentity" | "result",
): unknown =>
  tx.readOrThrow({
    space: document.space,
    id: document.id as URI,
    scope: document.scope,
    path: [field],
  }, { meta: INTERNAL_VERIFIER_META });

/** The access list of `space` as the transaction holds it, if any. */
const readAccessList = (
  tx: IExtendedStorageTransaction,
  space: MemorySpace,
): ACL | undefined =>
  tx.read({
    space,
    id: aclDocId(space) as URI,
    scope: normalizeCellScope(undefined),
    type: "application/json",
    path: ["value"],
  }, { meta: INTERNAL_VERIFIER_META }).ok?.value as ACL | undefined;

/** The well-formed DID `document`'s own `creator` meta field records. */
const pieceCreatorRecordedOn = (
  tx: IExtendedStorageTransaction,
  document: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): string | undefined => {
  const recorded = readPieceMeta(tx, document, "creator");
  return typeof recorded === "string" && isWellFormedDID(recorded)
    ? recorded
    : undefined;
};

/**
 * The recorded creator of the piece the document `target` belongs to
 * (`pieceResultOfDocument`): the `creator` its result document records. A
 * result document without a record names no creator.
 */
const pieceCreatorOfDocument = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): string | undefined => {
  const result = pieceResultOfDocument(tx, target);
  return result === undefined ? undefined : pieceCreatorRecordedOn(tx, result);
};

/**
 * Whether `value` is one compiler-lowered `PolicyOf` marker: a module policy
 * reference whose subject is the owning-space placeholder, with its module,
 * symbol and digest named.
 */
const isPolicyOfMarker = (value: unknown): boolean =>
  isObjectOrArray(value) && !Array.isArray(value) &&
  value.type === CFC_ATOM_TYPE.Policy && value.policyRefKind === "module" &&
  typeof value.moduleIdentity === "string" &&
  typeof value.symbol === "string" &&
  typeof value.policyDigest === "string" &&
  isObjectOrArray(value.subject) &&
  (value.subject as Record<string, unknown>)[OWNING_SPACE_PLACEHOLDER] ===
    true;

/** One `ifc.reclassify` declaration of a schema, at its logical path. */
type ReclassifyDeclaration = {
  readonly path: readonly string[];
  readonly marker: unknown;
  readonly conditional: boolean;
};

/**
 * Every `ifc.reclassify` declaration of `schema` (the lowered form of
 * `Reclassified`), at its logical value path. A declaration that is not
 * exactly one well-formed `PolicyOf` marker (`isPolicyOfMarker`) throws, so
 * a schema carrying one is refused whether or not reclassification is on,
 * and a merge that unions two policies at one path is refused too.
 */
const reclassifyDeclarationsOf = (
  schema: JSONSchema | undefined,
): readonly ReclassifyDeclaration[] => {
  if (schema === undefined) return [];
  return cfcSchemaEntries(schema).flatMap((entry) => {
    const declared = (entry.schema.ifc as Record<string, unknown>).reclassify;
    if (declared === undefined) return [];
    const path = canonicalizeLogicalPath(entry.path);
    if (
      !Array.isArray(declared) || declared.length !== 1 ||
      !isPolicyOfMarker(declared[0])
    ) {
      throw new Error(
        `reclassify at /${
          path.join("/")
        } must name exactly one compiler-lowered PolicyOf`,
      );
    }
    return [{
      path,
      marker: declared[0],
      conditional: entry.conditional === true,
    }];
  });
};

/** Whether the declared path `declared` (`*` matching any key) covers `path`. */
const declaredPathCovers = (
  declared: readonly string[],
  path: readonly string[],
): boolean =>
  declared.length <= path.length &&
  declared.every((segment, index) =>
    segment === "*" || segment === path[index]
  );

/**
 * Whether `clause` is the piece creator's alone to release and names them
 * only as a `User`: `clauseReleasableBy` admits it for `creator`, and every
 * alternative is a `User` atom, plain or a commitment to the creator. The
 * creator's `Context`, `Resource`, home `Space` and `PersonalSpace` clauses
 * are kept as they are.
 */
const isCreatorUserClause = (
  clause: CfcConfClause,
  creator: string,
): boolean =>
  clauseReleasableBy(clause, creator) &&
  clauseAlternatives(clause).every((alternative) =>
    isObjectOrArray(alternative) &&
    (alternative as { type?: unknown }).type === CFC_ATOM_TYPE.User
  );

/** What `reclassifiedFlowConfidentiality` decides a write's join by. */
type ReclassificationContext = {
  /** The schemas the transaction's writers brought to the document. */
  readonly declaring: JSONSchema | undefined;
  /** The envelope the document stored before the transaction, if any. */
  readonly stored: JSONSchema | undefined;
  /** The envelope this commit persists. */
  readonly merged: JSONSchema;
  /** The authoring identities of the writers' schema inputs, by path. */
  readonly identities:
    | Map<string, ImplementationIdentity | undefined>
    | undefined;
  /** The value paths the transaction wrote on the document. */
  readonly writtenPaths: readonly (readonly string[])[];
};

/**
 * The confidentiality of the flow join `join` as the written document
 * `target` stores it. A reclassification under a policy `P` that a writer's
 * own schema declares (`ifc.reclassify`, the lowered form of `Reclassified`)
 * replaces each clause the piece's recorded creator alone may release as a
 * `User` (`isCreatorUserClause`) with that clause or `P`, `P`'s subject
 * resolved to the target's space, whose manifest the resolution installs
 * there. Every other clause is kept.
 *
 * Throws, which refuses the write, where a declaration is malformed
 * (`reclassifyDeclarationsOf`), or where a write to a document the
 * transaction did not create brings a declaration covering a value it writes
 * that the document did not store, at that path and policy: an audience is
 * the creating program's to choose, not a later writer's. A declaration
 * covering no value the transaction writes, as when a link to a share's
 * result is stored beneath it, is persisted without a refusal, since
 * refusing it would refuse storing such a link in any existing record; a
 * later write there is honored only under every condition below.
 * (`PROPOSAL.md`, Risks.)
 *
 * Returns the join as it is, with a diagnostic saying why, unless all of
 * these hold: the transaction's `patternReclassification` dial is on; one
 * declaration, outside any union branch, covers every path the transaction
 * wrote on the document, because the join is stamped document-wide; every
 * writer at those paths (`identitiesForClaimPath`) is a module of the piece's
 * own pattern, the module its `patternIdentity` names, so a declaration that
 * any other writer brings, or one the document stores for a writer that
 * brought none, releases nothing; the piece records a creator; and the join
 * holds a clause that is theirs to release.
 *
 * The creator is the authority because a computation has no acting user:
 * the creator installed the pattern that computes the value, and releasing a
 * clause that is theirs alone is choosing the audience of their own content
 * (§8.12.7's `canReleaseStoredClause`, applied to a new value).
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/111
const reclassifiedFlowConfidentiality = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  context: ReclassificationContext,
  join: readonly CfcConfClause[],
): readonly CfcConfClause[] => {
  const declared = reclassifyDeclarationsOf(context.declaring);
  reclassifyDeclarationsOf(context.merged);
  const storedDeclarations = reclassifyDeclarationsOf(context.stored);
  // Only the write that creates the document declares a reclassification. A
  // document that already exists keeps the one it stored, at the same path
  // and under the same policy, whether or not it stored an envelope at all.
  // A declaration covering no value this transaction writes releases nothing
  // now, as when a link to another piece's result is stored beneath it.
  if (
    declared.length > 0 && !createdInTransaction(tx, { ...target, path: [] })
  ) {
    for (
      const declaration of declared.filter((declaration) =>
        context.writtenPaths.some((path) =>
          declaredPathCovers(declaration.path, path)
        )
      )
    ) {
      const storedHere = storedDeclarations.some((stored) =>
        arraysEqual(stored.path, declaration.path) &&
        commitmentAwareEquals(
          stored.marker as FabricValue,
          declaration.marker as FabricValue,
        )
      );
      if (!storedHere) {
        throw new Error(
          `reclassify at /${
            declaration.path.join("/")
          } of ${target.id} is not in its stored envelope; only the write that creates the document declares one`,
        );
      }
    }
  }
  if (join.length === 0) return join;
  const unchanged = (why: string): readonly CfcConfClause[] => {
    tx.noteCfcDiagnostic(
      `reclassify: ${target.id} keeps its flow join: ${why}`,
    );
    return join;
  };
  if (declared.length === 0) {
    return storedDeclarations.length === 0 ? join : unchanged(
      "its stored reclassification binds no writer that did not declare it",
    );
  }
  if (tx.getCfcState().patternReclassification !== true) {
    return unchanged("the cfcPatternReclassification dial is off");
  }
  const where = (path: readonly string[]) => `/${path.join("/")}`;
  if (context.writtenPaths.length === 0) {
    return unchanged("the transaction wrote no value on it");
  }
  const covering = declared.filter((declaration) =>
    context.writtenPaths.every((path) =>
      declaredPathCovers(declaration.path, path)
    )
  );
  if (covering.length === 0) {
    return unchanged(
      `no reclassification covers every written path (declared at ${
        declared.map((declaration) => where(declaration.path)).join(", ")
      }; written at ${context.writtenPaths.map(where).join(", ")})`,
    );
  }
  const declaration = covering[covering.length - 1];
  if (
    covering.some((other) =>
      !commitmentAwareEquals(
        other.marker as FabricValue,
        declaration.marker as FabricValue,
      )
    )
  ) {
    return unchanged("its covering reclassifications name different policies");
  }
  if (covering.some((other) => other.conditional)) {
    return unchanged(
      `the reclassification at ${
        where(declaration.path)
      } sits in a union branch`,
    );
  }
  const result = pieceResultOfDocument(tx, target);
  const pieceModule = result === undefined
    ? undefined
    : asPatternIdentityRef(readPieceMeta(tx, result, "patternIdentity"))
      ?.identity;
  if (pieceModule === undefined) {
    return unchanged("it belongs to no piece that names its pattern");
  }
  const writers = identitiesForClaimPath(
    context.identities,
    declaration.path,
    context.writtenPaths,
  );
  if (
    !writers.every((identity) =>
      identity?.kind === "verified" && identity.moduleIdentity === pieceModule
    )
  ) {
    return unchanged(
      `a writer at ${where(declaration.path)} is not ${pieceModule}`,
    );
  }
  const creator = pieceCreatorRecordedOn(tx, result!);
  if (creator === undefined) {
    return unchanged("its piece records no creator");
  }
  if (!join.some((clause) => isCreatorUserClause(clause, creator))) {
    return unchanged(`no clause is ${creator}'s alone to release`);
  }
  // A run acting for someone else chose what it read, as a handler's event
  // chooses the documents it names (§3.8.4's trigger integrity).
  const snapshot = tx.getCfcState().trustSnapshot;
  // An empty acting principal names no one, as `#pieceCreatorFor` reads it.
  const acting = snapshot === undefined || !snapshot.actingPrincipal ||
      servedRunActsForNoOne(tx, snapshot)
    ? undefined
    : snapshot.actingPrincipal;
  if (acting !== undefined && acting !== creator) {
    return unchanged(`its run acts for ${acting}, not ${creator}`);
  }
  // CFC debt (`share-space-declassify/PROPOSAL.md`, "CFC debt"): whoever can
  // write the piece's space can change its pattern, its argument and
  // anything it reads, and so choose what is released in the creator's name.
  // Until the store can attest that the creator chose a release's inputs
  // (§3.8.4), a release is honored only where no one else can write there,
  // as the space's access list says, and only where the store serving the
  // space enforces that list, since a list it does not enforce names no one
  // who may write.
  for (
    const space of new Set([result!.space, target.space])
  ) {
    if (tx.storeEnforcesAccessLists?.(space) !== true) {
      return unchanged(
        `the store serving ${space} does not enforce access lists`,
      );
    }
    if (!writableOnlyBy(readAccessList(tx, space), creator)) {
      return unchanged(
        `${creator} is not the only principal who may write ${space}`,
      );
    }
  }
  const policy = resolvePolicyOfValue(
    tx,
    declaration.marker,
    target.space,
  ) as CfcAtom;
  return join.map((clause) =>
    isCreatorUserClause(clause, creator)
      ? normalizeClause(
        { anyOf: [...clauseAlternatives(clause), policy] } as CfcConfClause,
      )
      : clause
  );
};

/**
 * The claims `values` make about the current principal, resolved for a value
 * initialized on nobody's behalf whose owner is `owner`: a
 * `represents-principal` claim on the placeholder names `owner`, and every
 * other claim on the placeholder is left out, as it is for any such value.
 */
const resolveOwnerBindingValues = (
  values: readonly unknown[] | undefined,
  owner: string,
): readonly CfcAtom[] | undefined => {
  if (!values) {
    return undefined;
  }
  const resolved = values.flatMap((value) => {
    if (!hasCurrentPrincipalPlaceholder(value)) {
      return [value];
    }
    return isCurrentPrincipalClaimAtom(value) &&
        value.kind === "represents-principal" &&
        isCurrentPrincipalPlaceholder(value.subject)
      ? [{ kind: value.kind, subject: owner }]
      : [];
  });
  return resolved.length > 0 ? (resolved as readonly CfcAtom[]) : undefined;
};

/**
 * Whether the label persisted at `path` mints the claims its schema makes
 * about the current principal, as `labelMintOptionsAt()` decides.
 */
const claimsCurrentPrincipalAt = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): boolean => {
  const mint = labelMintOptionsAt(tx, target, path);
  return mint.mintSchemaIntegrity !== false &&
    mint.attributeCurrentPrincipal !== false;
};

/** A single runtime output attempt may preserve an existing root reference. */
const writePreservesRuntimeOutput = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): boolean => {
  const input = writePolicyInputsForDocument(tx, target).find((input) =>
    input.kind === "preserved-output" && tx.isRuntimeWritePolicyInput(input) &&
    sameDocument(input.target, target) && input.target.path.length === 0
  );
  if (input?.kind !== "preserved-output") return false;
  return attemptsOnlyApplicationsAt(tx, target, [[]]) &&
    valueEqual(
      tx.readValueOrThrow({ ...target, path: [] }, {
        meta: INTERNAL_VERIFIER_META,
      }),
      input.value,
    );
};

/** Whether the schemas recorded on `target` sit one at each of `paths`. */
const schemasRecordedOnlyAt = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  paths: readonly (readonly string[])[],
): boolean => {
  const unmatched = [...paths];
  for (const input of tx.getCfcState().writePolicyInputs) {
    if (input.kind !== "schema" || !sameDocument(input.target, target)) {
      continue;
    }
    const path = canonicalizeLogicalPath(input.target.path);
    const index = unmatched.findIndex((candidate) =>
      arraysEqual(candidate, path)
    );
    if (index === -1) return false;
    unmatched.splice(index, 1);
  }
  return true;
};

/**
 * Whether the transaction's only business with `target` is a host's policy
 * application (`applyCfcPolicyToExistingValue`): the runtime marked it, a
 * builtin authored it, and nothing was written or recorded on the document
 * beside it. Such a transaction leaves the document's writer and click claims to the writers
 * they name, since it makes no write for them to govern.
 */
const writeIsPolicyApplication = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  identityForPath: (
    path: readonly string[],
  ) => ImplementationIdentity | undefined,
): boolean => {
  const applications = writePolicyInputsForDocument(tx, target).filter((
    input,
  ): input is Extract<WritePolicyInput, { kind: "policy-application" }> =>
    input.kind === "policy-application" &&
    tx.isRuntimeWritePolicyInput(input) && sameDocument(input.target, target)
  );
  return applications.length > 0 &&
    applications.every((input) =>
      identityForPath(input.target.path)?.kind === "builtin"
    ) &&
    attemptsOnlyApplicationsAt(
      tx,
      target,
      applications.map((input) => input.target.path),
    ) &&
    // Rewriting the bytes a document holds attempts no write but records its
    // schema, so the schemas recorded on the document must be the
    // applications' own: one at each application's path.
    schemasRecordedOnlyAt(
      tx,
      target,
      applications.map((input) => input.target.path),
    );
};

/**
 * Whether the runtime recorded `path`, or a slot above it, as an argument slot
 * a setup replay carries over from the stored document. Only that replay's
 * re-staging is a candidate for leaving a protected path as it is: any other
 * write attempt at a writer-policied path, even one that changes no byte,
 * needs the path's writer.
 */
const writeReplaysArgumentSlot = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): boolean =>
  writePolicyInputsForDocument(tx, target).some((input) =>
    input.kind === "initialization" && input.mode === "replay" &&
    tx.isRuntimeWritePolicyInput(input) &&
    input.target.space === target.space && input.target.id === target.id &&
    normalizeCellScope(input.target.scope) === target.scope &&
    concretePathHasPrefix(
      canonicalizeLogicalPath(path),
      canonicalizeLogicalPath(input.target.path),
    )
  );

/**
 * Whether this transaction leaves the value at `path` exactly as it found it:
 * no write it recorded changed anything at the path, above it where the
 * difference reaches the path, or below it. A staged write carrying the value
 * the document already holds records no write detail, so a path that only
 * such attempts cover is unchanged. That is what a runtime replaying a
 * piece's setup in another session does to an input it did not create: it
 * re-stages the argument, and every byte stays where the first session left
 * it. A path holding a wildcard is compared from its concrete prefix down,
 * which is the conservative reading.
 *
 * Unchanged bytes are half of "modified nothing". The caller defers the
 * writer refusal to the persist loop, which discards it only when the
 * document's envelope is canonically unchanged too.
 */
const writeLeavesPathUnchanged = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): boolean => {
  // Everything before the first wildcard (the whole path when it has none).
  const protectedPath = [
    "value",
    ...path.slice(0, [...path, "*"].indexOf("*")),
  ];
  // An authoritative transaction commits each document it wrote whole, over
  // whatever the store holds by then, so bytes it found unchanged in its own
  // view are no evidence about what it leaves behind.
  // A transaction that cannot list its writes proves nothing either.
  const details = tx.getWriteDetailsForTarget?.(target) ??
    tx.getWriteDetails?.(target.space);
  if (tx.isAuthoritativeWrites?.() === true || details === undefined) {
    return false;
  }
  for (const detail of details) {
    // A space-wide listing holds other documents' writes too.
    const sameDocument = detail.address.id === target.id &&
      normalizeCellScope(detail.address.scope) === target.scope;
    const detailPath = detail.address.path.map(String);
    if (sameDocument && concretePathHasPrefix(detailPath, protectedPath)) {
      // The value layer keeps a member holding `undefined`, so two `undefined`
      // ends can still be a member removed or added. A write that changed
      // nothing records no detail at all, so a recorded one with both ends
      // `undefined` is read as a change.
      if (
        (detail.value === undefined && detail.previousValue === undefined) ||
        !fabricAwareEqual(detail.value, detail.previousValue)
      ) return false;
    } else if (
      sameDocument && concretePathHasPrefix(protectedPath, detailPath)
    ) {
      const relative = protectedPath.slice(detailPath.length);
      if (
        hasValueAtPath(detail.value, relative) !==
          hasValueAtPath(detail.previousValue, relative) ||
        !fabricAwareEqual(
          getValueAtPath(detail.value, relative),
          getValueAtPath(detail.previousValue, relative),
        )
      ) return false;
    }
  }
  return true;
};

/**
 * Whether `value` holds a member at `path`, one holding `undefined` included.
 */
const hasValueAtPath = (value: unknown, path: readonly string[]): boolean => {
  let current = value;
  for (const key of path) {
    if (!isObjectOrArray(current) || !Object.hasOwn(current, key)) {
      return false;
    }
    current = (current as Record<string, unknown>)[key];
  }
  return true;
};

/** An owner adoption accepts only the unchanged bytes at its exact target. */
const writeIsOwnerAdoption = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): boolean => {
  return writePolicyInputsForDocument(tx, target).some((input) =>
    input.kind === "owner-adoption" && tx.isRuntimeWritePolicyInput(input) &&
    input.owner === tx.getCfcState().trustSnapshot?.actingPrincipal &&
    input.target.space === target.space && input.target.id === target.id &&
    normalizeCellScope(input.target.scope) === target.scope &&
    arraysEqual(input.target.path, path) &&
    loadStoredCfcEnvelope(tx, target).status === "none" &&
    valueEqual(
      tx.readValueOrThrow({ ...target, path: [...path] }, {
        meta: INTERNAL_VERIFIER_META,
      }),
      input.value,
    )
  );
};

// The prepare pass's reader of a stored envelope. `cfc/metadata.ts` owns
// what an envelope is and how its labels resolve; this settles only how the
// reads are marked.
//
// The read is marked as a runtime-internal verifier read, so the commit's
// conflict set drops it (spec §18.6.2, §8.9.4); it carries
// `ignoreReadForScheduling` besides, so reactivity skips it like every other
// read this pass makes. A writer that depends on the envelope reads it
// through `readStoredCfcMetadata`'s own policy, which omits that marker.
//
// An envelope this build cannot interpret throws a `StoredCfcMetadataError`.
// Callers on the commit path turn that into an unreadable envelope (rejected
// in enforcing modes) or abort loudly; none of them reads the document as an
// unlabeled one.
const storedMetadataFor = (
  tx: IExtendedStorageTransaction,
  space: MemorySpace,
  id: URI,
  scope: ReturnType<typeof normalizeCellScope>,
  type: MediaType,
  meta = INTERNAL_VERIFIER_META,
): CfcMetadata | undefined =>
  readStoredCfcMetadata(tx, { space, id, scope, type }, { meta });

// The same read for a consumer that is run again when what it consumed
// changes (a sink): a verifier read still, so it adds no taint and the
// collection below skips it, but one reactivity sees, so a write of a label
// alone, the value left as it was, runs that consumer again.
const SUBSCRIBED_ENVELOPE_META = internalVerifierRead;

/** A source's projected view and the principal claims its root owns. */
type LinkSourceProjection = {
  view?: CfcLabelView;
  principalClaims: CfcAtom[];
};

/**
 * Resolves input envelopes during one boundary preparation.
 *
 * Target verification shares successful reads, including absent envelopes.
 * The transaction's applied-write log invalidates every document changed since
 * the previous target, including whole-document writes inside schema helpers.
 * Each preparation owns a fresh resolver. Without write inspection, reuse is
 * limited to one target's input collection.
 */
export class VerifierMetadataResolver {
  #tx: IExtendedStorageTransaction;
  #envelopes = new Map<
    MemorySpace,
    Map<
      ReturnType<typeof normalizeCellScope>,
      Map<URI, Map<MediaType, CfcMetadata | undefined>>
    >
  >();
  #seenWrites = 0;
  #generation = 0;
  #viewIndexes = new WeakMap<CfcMetadata, ConsumedLabelIndex>();
  #views = new WeakMap<CfcMetadata, Map<string, LinkSourceProjection>>();
  #labelIndexes = new WeakMap<CfcMetadata, ConsumedLabelIndex>();
  #labels = new WeakMap<CfcMetadata, Map<string, IFCLabel | undefined>>();
  #linkSources = new WeakMap<CfcMetadata, Map<string, CfcMetadata>>();
  #prepared = new Set<string>();
  #coverIndexes = new WeakMap<CfcLabelView, ConsumedLabelIndex>();
  #covers = new WeakMap<CfcLabelView, Map<string, IFCLabel | undefined>>();

  /** Binds metadata reads and write inspection to the same transaction. */
  constructor(tx: IExtendedStorageTransaction) {
    this.#tx = tx;
  }

  /**
   * Advances each time a refresh retires a resolution, so a caller holding
   * results read through this resolver can tell whether any still stands.
   */
  get generation(): number {
    return this.#generation;
  }

  /** Returns the current envelope, propagating unreadable-envelope errors. */
  read(
    space: MemorySpace,
    id: URI,
    scope: ReturnType<typeof normalizeCellScope>,
    type: MediaType,
  ): CfcMetadata | undefined {
    let scopes = this.#envelopes.get(space);
    if (scopes === undefined) {
      scopes = new Map();
      this.#envelopes.set(space, scopes);
    }
    let documents = scopes.get(scope);
    if (documents === undefined) {
      documents = new Map();
      scopes.set(scope, documents);
    }
    let types = documents.get(id);
    if (types === undefined) {
      types = new Map();
      documents.set(id, types);
    }
    if (!types.has(type)) {
      types.set(type, storedMetadataFor(this.#tx, space, id, scope, type));
    }
    return types.get(type);
  }

  /** Projects stored link labels through the source's final payload writes. */
  linkSource(
    metadata: CfcMetadata,
    key: string,
    target: ValueWriteTarget | undefined,
    inputs: readonly LinkWritePolicyInput[],
  ): CfcMetadata {
    if (
      this.#prepared.has(key) || (target === undefined && inputs.length === 0)
    ) {
      return metadata;
    }
    let sources = this.#linkSources.get(metadata);
    if (sources === undefined) {
      sources = new Map();
      this.#linkSources.set(metadata, sources);
    }
    let current = sources.get(key);
    if (current === undefined) {
      const entries = metadata.labelMap.entries.filter((entry) =>
        entry.origin !== "link" ||
        !linkEntrySuperseded(this.#tx, target, entry.path, inputs)
      );
      current = entries.length === metadata.labelMap.entries.length
        ? metadata
        : { ...metadata, labelMap: { ...metadata.labelMap, entries } };
      sources.set(key, current);
    }
    return current;
  }

  /** Marks an envelope whose persisted entries already describe final writes. */
  didPrepare(key: string): void {
    this.#prepared.add(key);
  }

  /** Resolves a source label using the validated envelope's path index. */
  label(metadata: CfcMetadata, path: readonly string[]): IFCLabel | undefined {
    let labels = this.#labels.get(metadata);
    if (labels === undefined) {
      labels = new Map();
      this.#labels.set(metadata, labels);
    }
    const key = encodePointer(path);
    if (labels.has(key)) return labels.get(key);
    let index = this.#labelIndexes.get(metadata);
    if (index === undefined) {
      index = new ConsumedLabelIndex(metadata.labelMap.entries, {
        onQuery: (wildcard) =>
          this.#tx.noteCfcPreparationWork?.(
            wildcard ? "overlapWildcardQueries" : "overlapConcreteQueries",
          ),
      });
      this.#labelIndexes.set(metadata, index);
    }
    const label = labelForEntriesAtPath(
      index.overlapping(path, false).map(({ entry }) => entry),
      path,
    );
    labels.set(key, label);
    return label;
  }

  /**
   * Reuses projections while their validated source envelope is unchanged.
   *
   * A path that holds a reference is a slot: the principal claims its
   * containers declare above it describe content their authors wrote, and a
   * reference staged into a container is not that content (CFC §8.15.4), so
   * with `holdsReference` those claims are left out of the projection as a
   * link entry at the slot would leave them out.
   */
  projection(
    metadata: CfcMetadata | undefined,
    path: readonly string[],
    holdsReference = false,
  ): LinkSourceProjection | undefined {
    if (metadata === undefined) return undefined;
    let views = this.#views.get(metadata);
    if (views === undefined) {
      views = new Map();
      this.#views.set(metadata, views);
    }
    // The mode leads the key: a pointer never starts with a letter, so the
    // two modes of one path cannot meet, whatever its segments hold.
    const key = `${holdsReference ? "r" : "v"}${pathKey(path)}`;
    if (!views.has(key)) {
      let index = this.#viewIndexes.get(metadata);
      if (index === undefined) {
        index = new ConsumedLabelIndex(metadata.labelMap.entries, {
          onQuery: (wildcard) =>
            this.#tx.noteCfcPreparationWork?.(
              wildcard ? "overlapWildcardQueries" : "overlapConcreteQueries",
            ),
        });
        this.#viewIndexes.set(metadata, index);
      }
      const logicalPath = canonicalizeLogicalPath(path);
      const covering = withoutShadowedPrincipalClaims(
        index.overlapping(logicalPath).map(({ entry }) => entry),
        logicalPath,
      );
      const projected = holdsReference
        ? covering.map((entry) =>
          entry.path.length < logicalPath.length &&
            isPrefix(entry.path, logicalPath)
            ? { ...entry, label: withoutPrincipalClaims(entry.label) }
            : entry
        )
        : covering;
      views.set(key, {
        view: cfcLabelViewFromMetadata({
          ...metadata,
          labelMap: { ...metadata.labelMap, entries: projected },
        }, path),
        principalClaims: (labelForEntriesAtPath(projected, logicalPath)
          ?.integrity ?? []).filter((atom) =>
            principalClaimSpelling(atom) !== undefined
          ),
      });
    }
    return views.get(key);
  }

  /**
   * Returns the label of the view's entries that cover `path` most deeply,
   * joined where several sit at that depth, or `undefined` where none covers
   * it.
   */
  cover(
    view: CfcLabelView | undefined,
    path: readonly string[],
  ): IFCLabel | undefined {
    if (view === undefined) return undefined;
    let covers = this.#covers.get(view);
    if (covers === undefined) {
      covers = new Map();
      this.#covers.set(view, covers);
    }
    const key = encodePointer(path);
    if (!covers.has(key)) {
      let index = this.#coverIndexes.get(view);
      if (index === undefined) {
        index = new ConsumedLabelIndex(
          view.entries.map((entry) => ({
            path: canonicalizeLogicalPath(entry.path),
            label: entry.label,
          })),
          {
            onQuery: (wildcard) =>
              this.#tx.noteCfcPreparationWork?.(
                wildcard ? "overlapWildcardQueries" : "overlapConcreteQueries",
              ),
          },
        );
        this.#coverIndexes.set(view, index);
      }
      let depth = -1;
      let labels: IFCLabel[] = [];
      for (const { entry } of index.overlapping(path, false)) {
        if (entry.path.length > depth) {
          depth = entry.path.length;
          labels = [entry.label];
        } else if (entry.path.length === depth) labels.push(entry.label);
      }
      covers.set(
        key,
        labels.length === 0
          ? undefined
          : labels.length === 1
          ? labels[0]
          : joinLabels(labels),
      );
    }
    return covers.get(key);
  }

  /**
   * Invalidates changed documents before a target collects its input labels.
   * Applied writes form an append-only log during preparation, so only its
   * new suffix needs inspection.
   */
  refresh(): void {
    // The raw transaction distinguishes unavailable inspection from an empty
    // log; the extended prefix-gating API returns an empty log for both.
    const writes = getTransactionWriteAttempts(this.#tx.tx);
    if (writes === undefined) {
      this.#envelopes.clear();
      this.#viewIndexes = new WeakMap();
      this.#views = new WeakMap();
      this.#labelIndexes = new WeakMap();
      this.#labels = new WeakMap();
      this.#linkSources = new WeakMap();
      this.#coverIndexes = new WeakMap();
      this.#covers = new WeakMap();
      this.#seenWrites = 0;
      this.#generation += 1;
      return;
    }
    for (let index = this.#seenWrites; index < writes.length; index++) {
      const write = writes[index];
      const documents = this.#envelopes.get(write.space)?.get(
        normalizeCellScope(write.scope),
      );
      const types = documents?.get(write.id);
      for (const metadata of types?.values() ?? []) {
        if (metadata === undefined) continue;
        for (const { view } of this.#views.get(metadata)?.values() ?? []) {
          if (view === undefined) continue;
          this.#coverIndexes.delete(view);
          this.#covers.delete(view);
        }
        this.#views.delete(metadata);
        this.#viewIndexes.delete(metadata);
        this.#labelIndexes.delete(metadata);
        this.#labels.delete(metadata);
        this.#linkSources.delete(metadata);
      }
      if (documents?.delete(write.id)) this.#generation += 1;
    }
    this.#seenWrites = writes.length;
  }
}

/** Collects each target's distinct generated paths in input order. */
const generatedOutputPathsByTarget = (
  inputs: readonly WritePolicyInput[],
): Map<string, readonly (readonly string[])[]> => {
  const result = new Map<string, (readonly string[])[]>();
  const seenByTarget = new Map<string, Set<string>>();
  for (const input of inputs) {
    if (
      input.kind !== "schema" || input.schema === undefined ||
      input.schemaRole !== "output"
    ) {
      continue;
    }
    const key = targetKey(input.target);
    const path = canonicalizeLogicalPath(input.target.path);
    let seen = seenByTarget.get(key);
    if (seen === undefined) {
      seen = new Set();
      seenByTarget.set(key, seen);
      result.set(key, []);
    }
    const encoded = encodePointer(path);
    if (!seen.has(encoded)) {
      seen.add(encoded);
      result.get(key)!.push(path);
    }
  }
  return result;
};

/** The distinct paths each target's schema write-policy inputs wrote through. */
const schemaInputPathsByTarget = (
  inputs: readonly WritePolicyInput[],
): Map<string, (readonly string[])[]> => {
  const result = new Map<string, (readonly string[])[]>();
  const seenByTarget = new Map<string, Set<string>>();
  for (const input of inputs) {
    if (input.kind !== "schema" || input.schema === undefined) continue;
    const key = targetKey(input.target);
    const path = canonicalizeLogicalPath(input.target.path);
    let seen = seenByTarget.get(key);
    if (seen === undefined) {
      seenByTarget.set(key, seen = new Set());
      result.set(key, []);
    }
    const encoded = encodePointer(path);
    if (!seen.has(encoded)) {
      seen.add(encoded);
      result.get(key)!.push(path);
    }
  }
  return result;
};

/**
 * The stored envelope as seen from each path a write went through below the
 * root, wrapped back to its place in the document. Enumerating a
 * recursive definition from the root stops where it meets itself, so a write
 * deeper than that meets its claims only through the envelope taken at its
 * own path, which is the policy a writer declaring nothing there is handed.
 */
const storedEnvelopesAtWrittenPaths = (
  stored: JSONSchema,
  paths: readonly (readonly string[])[],
): JSONSchema[] =>
  [...new Map(paths.map((path) => [encodePointer(path), path])).values()]
    .flatMap((path) => {
      if (path.length === 0) return [];
      const atPath = ContextualFlowControl.getSchemaAtPath(stored, [...path]);
      return atPath === undefined || atPath === true
        ? []
        : [schemaEnvelopeForTargetPath(atPath, path, stored)];
    });

/**
 * Each target's candidate schema: the schemas its write-policy inputs carry,
 * each placed at its input's path and merged. `storedSchemaFor` returns the
 * schema a target's document stores, which decides whether an index in an
 * input's path names an item of an array or a property
 * ({@link schemaEnvelopeForTargetPath}); it is asked only for a target with
 * an index in such a path.
 */
const candidateSchemasByTarget = (
  inputs: readonly WritePolicyInput[],
  identityForInput: (input: WritePolicyInput) =>
    | ImplementationIdentity
    | undefined,
  generatedOutputPaths: ReadonlyMap<
    string,
    readonly (readonly string[])[]
  >,
  storedSchemaFor: (key: string) => JSONSchema | undefined,
): Map<string, JSONSchema> => {
  const result = new Map<string, JSONSchema>();
  for (const input of inputs) {
    if (input.kind !== "schema" || input.schema === undefined) {
      continue;
    }
    const key = targetKey(input.target);
    const schema = rebindWriteAuthorizedByClaims(
      input.schema,
      identityForInput(input),
    );
    const candidate = schemaEnvelopeForTargetPath(
      schema,
      input.target.path,
      input.target.path.some(isArrayIndexPropertyName)
        ? storedSchemaFor(key)
        : undefined,
    );
    const existing = result.get(key);
    result.set(
      key,
      existing === undefined
        ? internSchema(candidate)
        : schemasEqualIgnoringWriterStamp(existing, candidate)
        ? existing
        : mergeCfcSchemaEnvelopes(existing, candidate, {
          generatedOutputPaths: generatedOutputPaths.get(key),
        }), // Guaranteed interned.
    );
  }
  return result;
};

/**
 * Maps each write target cell to its first write-authority-bearing input per path
 * (path + the implementation identity that authored each, captured when the
 * input was recorded). `writeAuthorizedBy` is verified per field, so we keep
 * each input's identity separately rather than collapsing a cell to a single
 * identity: a cell may carry several protected fields written under different
 * identities. Only `schema` and `link-write` inputs author the IFC entries that
 * `writeAuthorizedBy` checks (a value write and a link write into a protected
 * slot respectively); `trusted-event`, `structural-provenance` (setup markers),
 * `custom`, and `sink-request` inputs do not, so they must not contribute an
 * authoring identity (including them would let an unrelated input's identity be
 * borrowed for the writeAuthorizedBy check).
 */
const writePolicyIdentitiesByTarget = (
  inputs: readonly WritePolicyInput[],
  identityForInput: (input: WritePolicyInput) =>
    | ImplementationIdentity
    | undefined,
): Map<string, Map<string, ImplementationIdentity | undefined>> => {
  const result = new Map<
    string,
    Map<string, ImplementationIdentity | undefined>
  >();
  for (const input of inputs) {
    if (input.kind !== "schema" && input.kind !== "link-write") {
      continue;
    }
    const key = targetKey(input.target);
    let paths = result.get(key);
    if (paths === undefined) result.set(key, paths = new Map());
    const path = encodePointer(input.target.path);
    if (!paths.has(path)) paths.set(path, identityForInput(input));
  }
  return result;
};

/**
 * The authoring identities a claim at a field path answers to: that of the
 * input {@link identityForSchemaPath} finds, that of every input beneath the
 * path, and, for every value write that overlaps the path, that of the input
 * at or above the write, since a write beneath a claimed path changes the
 * value the claim governs. A write with no input at or above it answers as
 * `undefined`, which no claim accepts, and so does a claim with nothing at
 * all around it.
 */
const identitiesForClaimPath = (
  entries: Map<string, ImplementationIdentity | undefined> | undefined,
  path: readonly string[],
  writtenPaths: readonly (readonly string[])[],
): readonly (ImplementationIdentity | undefined)[] => {
  const nearest = (at: readonly string[]) => {
    for (let depth = at.length; depth >= 0; depth--) {
      const key = encodePointer(at.slice(0, depth));
      if (entries?.has(key)) return { found: true, identity: entries.get(key) };
    }
    return { found: false, identity: undefined };
  };
  const identities: (ImplementationIdentity | undefined)[] = [];
  const own = nearest(path);
  if (own.found) identities.push(own.identity);
  const beneath = `${encodePointer(path)}/`;
  for (const [key, identity] of entries ?? []) {
    if (key.startsWith(beneath)) identities.push(identity);
  }
  for (const writtenPath of writtenPaths) {
    if (pathsOverlap(path, writtenPath)) {
      identities.push(nearest(writtenPath).identity);
    }
  }
  return identities.length > 0 ? identities : [undefined];
};

/** The value paths the transaction attempted to write on `target`. */
const valueWritePathsOf = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): readonly (readonly string[])[] =>
  (getTransactionWriteAttempts(tx) ?? []).flatMap((write) => {
    if (!sameDocument(write, target)) return [];
    const path = canonicalizeDocumentPath(
      toDocumentPath(write.path.map(String)),
    );
    return path === undefined ? [] : [path];
  });

/**
 * The authoring identity for a field path: the schema input on this cell whose
 * own path is the longest prefix of (or equal to) the field path. That input is
 * the one whose schema contributed the IFC entry at this path, so its identity
 * is the one `writeAuthorizedBy` must be verified against.
 */
const identityForSchemaPath = (
  entries: Map<string, ImplementationIdentity | undefined> | undefined,
  path: readonly string[],
): ImplementationIdentity | undefined => {
  if (entries === undefined) return undefined;
  for (let depth = path.length; depth >= 0; depth--) {
    const key = encodePointer(path.slice(0, depth));
    // A deeper unattributed input shadows any attributed ancestor.
    if (entries.has(key)) return entries.get(key);
  }
  return undefined;
};

/**
 * The payload paths the transaction wrote under an identity other than a
 * builtin's (`CfcTxState.nonBuiltinWrites`), by target. Runtime-minted
 * evidence a builtin's schema names at a path one of them overlaps could
 * stand for a value that identity chose, even where a builtin wrote the path
 * after it, so `gateRuntimeMintedIntegrity` treats it as an unattributed
 * write's.
 */
const nonBuiltinWritePathsByTarget = (
  writes: readonly CfcAddress[],
): Map<string, (readonly string[])[]> => {
  const result = new Map<string, (readonly string[])[]>();
  for (const write of writes) {
    const key = targetKey(write);
    let paths = result.get(key);
    if (paths === undefined) result.set(key, paths = []);
    paths.push(write.path);
  }
  return result;
};

const targetKey = (target: {
  space: MemorySpace;
  id: string;
  scope?: ReturnType<typeof normalizeCellScope>;
}): string =>
  `${target.space}\u0000${normalizeCellScope(target.scope)}\u0000${target.id}`;

/** The key `deriveFlowJoin` answers a read declared onward under. */
const declaredOnwardKey = (target: DeclaredOnwardTarget): string =>
  `${targetKey(target)}\u0000${pathKey(target.path)}`;

const targetFromKey = (key: string): {
  space: MemorySpace;
  scope: ReturnType<typeof normalizeCellScope>;
  id: URI;
} => {
  const [space, scope, id] = key.split("\u0000") as [
    MemorySpace,
    ReturnType<typeof normalizeCellScope>,
    URI,
  ];
  return { space, scope, id };
};

const linkWritesByTarget = (
  inputs: readonly WritePolicyInput[],
): Map<string, LinkWritePolicyInput[]> => {
  const result = new Map<string, LinkWritePolicyInput[]>();
  for (const input of inputs) {
    if (input.kind !== "link-write") {
      continue;
    }
    const key = targetKey(input.target);
    const entries = result.get(key) ?? [];
    entries.push(input);
    result.set(key, entries);
  }
  return result;
};

/** Selects each slot's last recorded link matching the source it still holds. */
const currentLinkWritesByTarget = function* (
  tx: IExtendedStorageTransaction,
  linkWrites: ReadonlyMap<string, readonly LinkWritePolicyInput[]>,
): Generator<void, Map<string, LinkWritePolicyInput[]>> {
  const result = new Map<string, LinkWritePolicyInput[]>();
  for (const [key, inputs] of linkWrites) {
    const slots = new Map<string, LinkWritePolicyInput[]>();
    for (const input of inputs) {
      const path = pathKey(input.target.path);
      const slot = slots.get(path);
      if (slot === undefined) slots.set(path, [input]);
      else slot.push(input);
    }
    const current: LinkWritePolicyInput[] = [];
    for (const slot of slots.values()) {
      yield;
      const first = slot[0];
      const target = {
        ...first.target,
        id: first.target.id as URI,
        path: [...first.target.path],
      };
      const final = parseLink(
        tx.readValueOrThrow(target, { meta: INTERNAL_VERIFIER_META }),
        target,
      );
      if (final === undefined) continue;
      const input = slot.findLast((input) =>
        targetKey(final) === targetKey(input.source) &&
        arraysEqual(final.path, input.source.path)
      );
      if (input !== undefined) current.push(input);
    }
    result.set(key, current);
  }
  return result;
};

const pathKey = (path: NonDocumentPath): string => encodePointer(path);

const pathPatternsOverlap = (
  prefix: readonly string[],
  path: readonly string[],
): boolean =>
  prefix.length <= path.length &&
  prefix.every((segment, index) =>
    segment === "*" || path[index] === "*" || segment === path[index]
  );

const pathsOverlap = (
  left: readonly string[],
  right: readonly string[],
): boolean =>
  pathPatternsOverlap(left, right) || pathPatternsOverlap(right, left);

const linkWriteCoversAffectedPath = (
  writePath: readonly string[],
  entryPath: readonly string[],
  inputs: readonly LinkWritePolicyInput[],
): boolean =>
  inputs.some((input) => {
    const linkPath = canonicalizeLogicalPath(input.target.path);
    return pathsOverlap(linkPath, writePath) &&
      pathsOverlap(linkPath, entryPath);
  });

const linkWritesCoverCfcAffectedPaths = (
  metadata: CfcMetadata,
  writePaths: readonly (readonly string[])[],
  inputs: readonly LinkWritePolicyInput[],
): boolean =>
  writePaths.every((writePath) =>
    metadata.labelMap.entries.every((entry) => {
      const entryPath = canonicalizeLogicalPath(entry.path);
      return !pathsOverlap(entryPath, writePath) ||
        linkWriteCoversAffectedPath(writePath, entryPath, inputs);
    })
  );

// Strip the writer-identity provenance stamp from a binding's `{ file, path }`
// so schemas compare by BINDING, ignoring which verified module produced the
// input. New claims stamp the content-addressed `moduleIdentity`, but
// pre-migration stored/fixture claims may carry a legacy `bundleId` (inert
// under verification, which reads `moduleIdentity`) — strip both so a
// surviving `bundleId` can't manufacture a false schema difference.
const stripWriterIdentityStamp = (value: unknown): unknown => {
  if (Array.isArray(value)) {
    return value.map(stripWriterIdentityStamp);
  }
  // A link is carried whole. It is a reference rather than a record of the
  // writer's, so there is no stamp inside one to strip.
  if (isPrimitiveCellLink(value)) {
    return value;
  }
  // A fabric-valued node -- a schema `default`, say -- is carried by
  // reference: rebuilding one by its properties would return `{}` and erase
  // the difference between two schemas that differ only there.
  //
  // TODO(danfuzz): this still rebuilds every plain record it visits, schema
  // `default` VALUES included, so a default that happens to carry `file`
  // beside `bundleId` has the stamp keys stripped out of it and compares
  // equal to one that never carried them. Value-bearing keys want to be
  // carried by reference too.
  //
  // An instance is carried whole here as well. This arm returns rather than
  // rebuilding, so nothing of it is lost, and refusing would take down a
  // schema comparison over a default that holds one.
  if (!isKeyableObjectOrArray(value)) {
    return value;
  }

  const next: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(value)) {
    if (
      (key === "bundleId" || key === "moduleIdentity") &&
      typeof value.file === "string"
    ) {
      continue;
    }
    next[key] = stripWriterIdentityStamp(entry);
  }
  return next;
};

const schemasEqualIgnoringWriterStamp = (
  left: JSONSchema,
  right: JSONSchema,
): boolean =>
  fabricAwareEqual(
    stripWriterIdentityStamp(left),
    stripWriterIdentityStamp(right),
  );

const candidateDeclaresNothing = (
  candidate: JSONSchema | undefined,
): boolean =>
  candidate === true ||
  (isObjectNotArray(candidate) && Object.keys(candidate).length === 0);

// Exported for unit testing of the merge-skip decision. Not part of the
// public CFC surface.
export const storedSchemaCoversCandidateEnvelope = (
  stored: JSONSchema | undefined,
  candidate: JSONSchema | undefined,
): boolean => {
  // A candidate that declares nothing — JSON Schema `true`, or the empty
  // object schema `getSchemaAtPath` returns for it — carries no label, no
  // policy claim and no shape, so folding it into a stored schema that
  // admits values leaves that schema as it stands. `false` admits none, and
  // the merge refuses that form, so it is not one of those.
  //
  // The reading is narrower than `cfcSchemaIsTrue`, which also admits a
  // schema whose only keys are `ifc`, `asCell`, `asStream`, `scope`,
  // `default` or `$defs`. Each of those carries something the merge folds
  // in.
  if (stored !== false && candidateDeclaresNothing(candidate)) {
    return true;
  }
  if (stored === undefined || candidate === undefined) {
    return false;
  }
  if (schemasEqualIgnoringWriterStamp(stored, candidate)) {
    return true;
  }
  if (!isObjectOrArray(stored) || !isObjectOrArray(candidate)) {
    return false;
  }
  if (candidate.ifc !== undefined) {
    return false;
  }

  if (isObjectOrArray(candidate.properties)) {
    if (!isObjectOrArray(stored.properties)) {
      return false;
    }
    const storedProperties = stored.properties;
    // What a stored `additionalProperties` governs is every key the STORED
    // side does not name, and the merge pulls that claim down onto a key the
    // candidate names (`leftClaim` in `mergeCfcSchemaEnvelopes`). So a
    // candidate key absent from the stored properties is covered only where
    // no such claim stands to be pulled down; otherwise the merge is what
    // mints the label for it.
    const storedGovernsUnnamedKeys = stored.additionalProperties !== undefined;
    if (
      !Object.entries(candidate.properties).every(([key, child]) =>
        Object.hasOwn(storedProperties, key)
          ? storedSchemaCoversCandidateEnvelope(
            storedProperties[key] as JSONSchema | undefined,
            child as JSONSchema,
          )
          : !storedGovernsUnnamedKeys &&
            storedSchemaCoversCandidateEnvelope(
              undefined,
              child as JSONSchema,
            )
      )
    ) {
      return false;
    }
    // Rest claims (PR #4969 review): a candidate additionalProperties is a
    // claim about every key absent from the CANDIDATE's properties — which
    // includes keys the stored side NAMES. Stored rest does not govern
    // stored-named keys, so each stored-only named property must itself
    // cover the candidate rest claim, and the rest claims must cover too.
    // No candidate rest claim means the properties coverage above suffices;
    // boolean forms must match exactly.
    const candidateRest = candidate.additionalProperties;
    if (candidateRest === undefined) {
      return true;
    }
    if (typeof candidateRest === "boolean") {
      return stored.additionalProperties === candidateRest;
    }
    for (const [key, storedChild] of Object.entries(storedProperties)) {
      if (Object.hasOwn(candidate.properties, key)) continue;
      if (
        !storedSchemaCoversCandidateEnvelope(
          storedChild as JSONSchema,
          candidateRest,
        )
      ) {
        return false;
      }
    }
    return isObjectOrArray(stored.additionalProperties) &&
      storedSchemaCoversCandidateEnvelope(
        stored.additionalProperties,
        candidateRest,
      );
  }

  // Tuple slots: when either side declares prefixItems, coverage requires
  // slot-wise coverage — otherwise the items branch below would judge
  // envelopes "covered" while their tuple slots differ, and the candidate's
  // slot info would be dropped instead of merged (fail-open). Arities must
  // be EQUAL (PR #4969 review): with differing arities, one side's rest
  // `items` claims positions the other covers with slots, and the shared
  // items branch below cannot compare those — fail closed and merge.
  if (
    candidate.prefixItems !== undefined || stored.prefixItems !== undefined
  ) {
    if (
      !Array.isArray(candidate.prefixItems) ||
      !Array.isArray(stored.prefixItems) ||
      candidate.prefixItems.length !== stored.prefixItems.length
    ) {
      return false;
    }
    const storedSlots = stored.prefixItems;
    if (
      !candidate.prefixItems.every((slot, index) =>
        storedSchemaCoversCandidateEnvelope(storedSlots[index], slot)
      )
    ) {
      return false;
    }
    // Slots covered; the rest `items` (if any) is judged by the shared
    // branch below. A slots-only candidate reaches the conservative
    // `return false` (merge) the same way.
  }

  if (
    isObjectOrArray(candidate.items) &&
    isObjectOrArray(stored.items)
  ) {
    return storedSchemaCoversCandidateEnvelope(stored.items, candidate.items);
  }

  return false;
};

const rebindWriteAuthorizedByClaims = (
  schema: JSONSchema,
  identity: ImplementationIdentity | undefined,
): JSONSchema => {
  if (!identity || identity.kind !== "verified") {
    return schema;
  }
  const moduleIdentity = typeof identity.moduleIdentity === "string" &&
      identity.moduleIdentity.length > 0
    ? identity.moduleIdentity
    : undefined;
  if (!moduleIdentity) {
    return schema;
  }
  // Only the function NAMED by a binding may stamp that binding's provenance
  // moduleIdentity. The writer's own binding (sourceFile + bindingPath) must
  // match the claim's binding (file + path) exactly; otherwise a foreign
  // writer that
  // merely *initializes* the protected field — e.g. profile-create's
  // `submitProfileCreation` seeding a freshly `inSpace`'d ProfileHome whose
  // `elements` bind to profile-home's `mutateElements` — would stamp ITS module
  // identity onto someone else's binding. That stamp can never match the live
  // bound writer at verification time (CT-1740: seed stamped profile-create's
  // id, the card-add write stamped profile-home's → "writeAuthorizedBy must
  // remain stable"). Leaving the foreign-seeded claim unstamped lets the
  // genuine bound writer stamp it (one-stamped/one-unstamped reconciles).
  const writerFile = normalizeIdentitySource(identity.sourceFile);
  const writerPath = identity.bindingPath;
  return rebindWriteAuthorizedByClaimsInner(
    schema,
    { moduleIdentity, writerFile, writerPath },
  ) as JSONSchema;
};

const rebindWriteAuthorizedByClaimsInner = (
  value: unknown,
  ids: {
    moduleIdentity?: string;
    writerFile?: string;
    writerPath?: readonly string[];
  },
): unknown => {
  if (Array.isArray(value)) {
    let changed = false;
    const next = value.map((entry) => {
      const rebound = rebindWriteAuthorizedByClaimsInner(entry, ids);
      changed ||= rebound !== entry;
      return rebound;
    });
    return changed ? next : value;
  }
  if (!isObjectOrArray(value)) {
    return value;
  }

  let changed = false;
  const next: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(value)) {
    const rebound = rebindWriteAuthorizedByClaimsInner(entry, ids);
    changed ||= rebound !== entry;
    next[key] = rebound;
  }

  if (isObjectOrArray(value.ifc)) {
    const ifc = value.ifc;
    const nextIfc: Record<string, unknown> = { ...ifc };
    let ifcChanged = false;
    const stamped = stampWriterClaim(ifc.writeAuthorizedBy, ids);
    if (stamped !== undefined) {
      nextIfc.writeAuthorizedBy = stamped;
      ifcChanged = true;
    }
    // Each alternative's writer is stamped by that writer alone, exactly as a
    // lone claim is.
    if (Array.isArray(ifc.writePolicyAnyOf)) {
      let alternativesChanged = false;
      const alternatives = ifc.writePolicyAnyOf.map((policy) => {
        if (!isObjectNotArray(policy)) return policy;
        const stampedPolicy = stampWriterClaim(policy.writeAuthorizedBy, ids);
        if (stampedPolicy === undefined) return policy;
        alternativesChanged = true;
        return { ...policy, writeAuthorizedBy: stampedPolicy };
      });
      if (alternativesChanged) {
        nextIfc.writePolicyAnyOf = alternatives;
        ifcChanged = true;
      }
    }
    if (ifcChanged) {
      next.ifc = nextIfc;
      changed = true;
    }
  }

  return changed ? next : value;
};

/**
 * Helper for `rebindWriteAuthorizedByClaimsInner()`, which returns `claim`
 * stamped with the writer's content-addressed module identity when it is an
 * unstamped claim naming exactly the writer `ids` describes, or `undefined`
 * when it is anything else and stays as it is.
 */
const stampWriterClaim = (
  claim: unknown,
  ids: {
    moduleIdentity?: string;
    writerFile?: string;
    writerPath?: readonly string[];
  },
): unknown => {
  if (!isObjectOrArray(claim)) return undefined;
  // Stamp an unstamped claim with the content-addressed moduleIdentity —
  // the only verification arm (the legacy bundleId arm retired with the
  // legacy read path, identity E5). A claim carrying a legacy bundleId
  // stamp is NOT unstamped: it is recognized as stamped — and unservable —
  // so it fails closed at verification instead of being silently re-bound
  // to whichever verified writer touches it next.
  const bindingFile = isObjectOrArray(claim.__ctWriterIdentityOf) &&
      typeof claim.__ctWriterIdentityOf.file === "string"
    ? normalizeIdentitySource(claim.__ctWriterIdentityOf.file)
    : undefined;
  const bindingPath = isObjectOrArray(claim.__ctWriterIdentityOf) &&
      Array.isArray(claim.__ctWriterIdentityOf.path)
    ? claim.__ctWriterIdentityOf.path as readonly string[]
    : undefined;
  // The writer must BE the function named by the binding (see the binding
  // match rationale in rebindWriteAuthorizedByClaims). When we can identify
  // both bindings, require they match; a mismatch means a foreign writer is
  // initializing the field, so we leave the claim unstamped.
  // Minting the FIRST stamp requires exact (slash-normalized) file
  // equality, not the tolerant spelling correspondence: a claim being
  // stamped here rides a schema emitted by the SAME compile as the live
  // writer, so their spellings agree whenever the writer genuinely is the
  // named binding. Cross-spelling healing of stored claims deliberately
  // does NOT happen here — the current compile's claim gets stamped
  // exactly, and reconcileWriterClaimStamp adopts that stamp onto the
  // stored spelling (schema-merge.ts). Keeping the mint exact means the
  // tolerance never widens who can create authority, only how an
  // already-minted stamp meets an aged spelling.
  const writerOwnsBinding = ids.writerFile !== undefined &&
    ids.writerPath !== undefined && bindingFile !== undefined &&
    bindingPath !== undefined &&
    ids.writerFile === bindingFile &&
    arraysEqual(ids.writerPath, bindingPath);
  if (
    !isObjectOrArray(claim.__ctWriterIdentityOf) ||
    claim.__ctWriterIdentityOf.bundleId !== undefined ||
    claim.__ctWriterIdentityOf.moduleIdentity !== undefined ||
    !writerOwnsBinding
  ) {
    return undefined;
  }
  return {
    ...claim,
    __ctWriterIdentityOf: {
      ...claim.__ctWriterIdentityOf,
      ...(ids.moduleIdentity ? { moduleIdentity: ids.moduleIdentity } : {}),
    },
  };
};

/**
 * Places `schema` at `path` inside a document schema. Each segment of the path
 * becomes a property of an object, except a segment that indexes an array,
 * which becomes the array's `items`. A `*` segment indexes an array. A
 * canonical index does where `stored`, the schema the document stores,
 * declares an array at the segments above it, so that the result merges with
 * the stored schema instead of clashing with it by type. Anywhere else,
 * including where nothing is stored, an index names a property, as a numeric
 * key of an object does. An index placed as `items` states the schema for
 * every item of the array, which is where a claim on the items of an array is
 * declared.
 */
const schemaEnvelopeForTargetPath = (
  schema: JSONSchema,
  path: readonly string[],
  stored?: JSONSchema,
): JSONSchema => {
  const segments = canonicalizeLogicalPath(path);
  if (segments.length === 0) return schema;
  // The schema placed below the path segments is a document of its own, so
  // its `$defs` move to the envelope's root, which is where its
  // `#/$defs/<name>` refs point once it sits below another root.
  const { fragments: [body], definitions } = hoistCfcSchemaDefs([schema]);
  let envelope = body;
  for (let depth = segments.length - 1; depth >= 0; depth--) {
    const segment = segments[depth];
    envelope = segment === "*" ||
        (isArrayIndexPropertyName(segment) &&
          storedDeclaresArrayAt(stored, segments.slice(0, depth)))
      ? {
        type: "array",
        items: envelope,
      }
      : {
        type: "object",
        properties: {
          [segment]: envelope,
        },
      };
  }
  return definitions === undefined ? envelope : {
    ...(envelope as Record<string, unknown>),
    $defs: definitions,
  } as JSONSchema;
};

/**
 * Whether `stored` declares an array at `path`, where a reference there
 * declares what the schema it names declares.
 */
const storedDeclaresArrayAt = (
  stored: JSONSchema | undefined,
  path: readonly string[],
): boolean => {
  const atPath = ContextualFlowControl.getSchemaAtPath(stored, [...path]);
  return isObjectOrArray(atPath) &&
    cfcSchemaDeclaresArray(resolveCfcSchemaRefs(atPath) ?? atPath);
};

// The reserved CFC document namespaces: the durable policy manifests a
// consultation installs, and the release grants `writeCfcGrant` authors along
// with the receipts that spend them. Both hold policy state, and the
// transaction write chokepoint gates every unprivileged write to them — a
// manifest write throws, a grant write is recorded and becomes a fail-closed
// prepare reason. The runtime's own privileged persistence is what remains,
// and it is not a user value write for schema write policy, flow labels, or
// writer-fit to measure.
//
// A write the chokepoint recorded as unprivileged holds its document out of
// the exemption, so a forged write is measured like any other value write and
// carries the join. Which namespace that matters for follows from the two
// arms. A forged manifest write throws, so no such document reaches the
// boundary. A forged grant write is recorded and still reaches storage under
// the modes that do not reject, and the label it carries there is what ties a
// later read of the document back to what the forging transaction observed.
// Reads of these documents stay measured for the same reason.
const isReservedCfcDocumentId = (id: string): boolean =>
  id.startsWith(CFC_POLICY_MANIFEST_ID_PREFIX) ||
  id.startsWith(CFC_GRANT_ID_PREFIX);

const valueWriteTargets = (
  tx: IExtendedStorageTransaction,
): Map<
  string,
  {
    space: MemorySpace;
    scope: ReturnType<typeof normalizeCellScope>;
    id: URI;
    type: MediaType;
    paths: (readonly string[])[];
    // Last written value per path (pathKey), for flow-label value-shape
    // classification (pure link structure is not stamped).
    valuesByPath: Map<string, unknown>;
    // Pre-transaction snapshot per path (pathKey), first write wins — the
    // same before-state `upsertWriteDetail` preserves per recorded path,
    // deduped here across raw aliases of one logical path (a document-root
    // write and a `["value"]` write both land at logical `[]`). Recorded
    // writes land at the deepest still-existing ancestor (the
    // materialization point), so probing this snapshot at a RELATIVE
    // sub-path recovers whether that path existed before the transaction.
    // Consumed by the §8.12.8 re-mint-on-recreation arm of the frozen
    // existence carry.
    previousValuesByPath: Map<string, unknown>;
    // Pre-transaction slot presence AT each recorded path (first write
    // wins, like the snapshot): the detail's `previousPresent` flag where
    // the transaction provides it, else `previousValue` definedness — a
    // present slot holding `undefined` must not read as absent (the
    // snapshot value cannot make that distinction at its own root).
    previousPresentByPath: Map<string, boolean>;
  }
> => {
  const result = new Map<
    string,
    {
      space: MemorySpace;
      scope: ReturnType<typeof normalizeCellScope>;
      id: URI;
      type: MediaType;
      paths: (readonly string[])[];
      valuesByPath: Map<string, unknown>;
      previousValuesByPath: Map<string, unknown>;
      previousPresentByPath: Map<string, boolean>;
    }
  >();
  const forgedSystemDocuments = new Set<string>();
  for (const recorded of tx.getCfcState().unprivilegedSystemWrites ?? []) {
    // Document ids can contain slashes; each separator is a possible boundary.
    for (
      let offset = recorded.indexOf("/");
      offset !== -1;
      offset = recorded.indexOf("/", offset + 1)
    ) {
      forgedSystemDocuments.add(recorded.slice(0, offset));
    }
  }
  for (const space of getTransactionWrittenSpaces(tx)) {
    for (const write of tx.getWriteDetails?.(space) ?? []) {
      const rawPath = write.address.path;
      // A write to one of the document's own members, such as `cfc`,
      // `source`, or a field the meta seam addresses, writes no payload, so
      // no payload path is labeled for it (spec §4.6.5). The write
      // chokepoint records every write that reaches `cfc` or `source`
      // without the runtime's authority, and refuses an unmarked meta-seam
      // write outright.
      const writePath = canonicalizeDocumentPath(rawPath);
      if (writePath === undefined) continue;
      // A link at a payload field named `internal` is the runtime's link
      // plumbing inside a process document's value. Link writes carry their
      // labels through the link-write machinery, not here.
      if (
        write.address.id.startsWith("cid:") ||
        (
          isReservedCfcDocumentId(write.address.id) &&
          !forgedSystemDocuments.has(write.address.id)
        ) ||
        (
          writePath[0] === "internal" &&
          isPrimitiveCellLink(write.value)
        )
      ) {
        continue;
      }
      // A document-root write carries the RAW envelope ({value, source, …}):
      // writeOrThrow's missing-doc retry materializes the whole document in
      // one write at storage path []. `writePath` is already logical, so the
      // recorded value must be too — the envelope's `value` member. Keeping
      // the raw envelope would let `pureLinkContainerPaths` walk through the
      // `value` wrapper and emit it as a stamp path, persisting membership
      // anchored at ["value"] where no canonical-path read consumes it; the
      // envelope's other members (`source`, `cfc`) are the runtime surfaces
      // the raw-path exclusions above keep out of flow labeling.
      const writtenValue = rawPath.length === 0
        ? (isObjectOrArray(write.value)
          ? (write.value as { value?: unknown }).value
          : undefined)
        : write.value;
      // The creation signal unwraps the envelope like `writtenValue`: a
      // document-root write's `previousValue` is the prior RAW envelope, so
      // the logical root existed before only if that envelope carried a
      // `value` member (the detail's presence flag describes the envelope,
      // not the member — definedness stands in at that one level).
      const previousWrittenValue = rawPath.length === 0
        ? (isObjectOrArray(write.previousValue)
          ? (write.previousValue as { value?: unknown }).value
          : undefined)
        : write.previousValue;
      const previousWrittenPresent = rawPath.length === 0
        ? previousWrittenValue !== undefined
        : write.previousPresent ?? write.previousValue !== undefined;
      const key = targetKey(write.address);
      const existing = result.get(key);
      if (existing !== undefined) {
        existing.paths.push(writePath);
        existing.valuesByPath.set(pathKey(writePath), writtenValue);
        if (!existing.previousValuesByPath.has(pathKey(writePath))) {
          existing.previousValuesByPath.set(
            pathKey(writePath),
            previousWrittenValue,
          );
          existing.previousPresentByPath.set(
            pathKey(writePath),
            previousWrittenPresent,
          );
        }
      } else {
        result.set(key, {
          space: write.address.space,
          scope: normalizeCellScope(write.address.scope),
          id: write.address.id as URI,
          type: (write.address.type ?? "application/json") as MediaType,
          paths: [writePath],
          valuesByPath: new Map([[pathKey(writePath), writtenValue]]),
          previousValuesByPath: new Map([[
            pathKey(writePath),
            previousWrittenValue,
          ]]),
          previousPresentByPath: new Map([[
            pathKey(writePath),
            previousWrittenPresent,
          ]]),
        });
      }
    }
  }
  return result;
};

/** What one of {@link valueWriteTargets}' documents records of its writes. */
type ValueWriteTarget = ReturnType<typeof valueWriteTargets> extends
  Map<string, infer Target> ? Target : never;

/**
 * Where a stored per-element entry of a rewritten array goes: it stays where
 * it is, it moves to `path` with the element it labels, or it is dropped with
 * an element the write removed.
 */
type ElementEntryPlacement =
  | { kind: "kept" }
  | { kind: "moved"; path: readonly string[] }
  | { kind: "dropped" };

/**
 * The most removals and additions the alignment of an array's old and new
 * elements searches for a shortest edit script within, between their common
 * prefix and suffix (`keptElementIndices()`). It is the bound the commit's
 * array diff uses.
 */
const ELEMENT_ALIGNMENT_MAX_EDITS = 64;

/** What a stored entry is, for {@link elementEntryPlacements}. */
const isPerValueElementEntry = (entry: LabelMapEntry): boolean =>
  (entry.origin === "derived" || entry.origin === "structure") &&
  entry.observes !== "shape" &&
  !isRuntimeMintedTemplate({
    origin: entry.origin,
    path: canonicalizeLogicalPath(entry.path),
  });

/**
 * Sets the slot at `rel` beneath `root` to `slot`, or empties it where
 * `present` is false. `root` and every container in `owned` are copies this
 * caller may change; any other container on the way down is copied once,
 * put in its parent's place, and added to `owned`, so a later call for a
 * path through it copies nothing. Returns false where a container on the way
 * is not a plain array or record.
 */
const setSlotIn = (
  root: unknown[],
  owned: Set<unknown>,
  rel: readonly string[],
  slot: unknown,
  present: boolean,
): boolean => {
  let container = root as unknown as Record<string, unknown>;
  for (let depth = 0; depth < rel.length - 1; depth++) {
    const key = rel[depth]!;
    let child = container[key];
    if (!isFabricPlainContainer(child as FabricValue)) return false;
    if (!owned.has(child)) {
      child = Array.isArray(child)
        ? child.slice()
        : { ...(child as Record<string, unknown>) };
      owned.add(child);
      container[key] = child;
    }
    container = child as Record<string, unknown>;
  }
  const key = rel[rel.length - 1]!;
  if (present) container[key] = slot;
  else delete container[key];
  return true;
};

/**
 * Where each stored per-value entry beneath an element of an array this
 * transaction rewrote goes, so that an entry follows the element it labels.
 *
 * The value diff (`normalizeAndDiff()`) writes an array index by index, and
 * writes nothing at an index whose value did not change. An element that
 * moves onto an index holding an equal value is therefore not written there,
 * and the clear of entries beneath written paths leaves that index the
 * entries of the element that stood there before. So the old and new arrays
 * are aligned by a shortest edit script (`keptElementIndices()`), and an
 * entry beneath an old element the script keeps at another index moves there
 * with it. A script keeps a subsequence, so an element that changes places
 * with others, such as the first of three moved to the end, is one it
 * removes at the old index and adds at the new one. Each old element the
 * script removes is therefore paired, in order, with the first new element
 * it adds that is equal to it and not yet paired, and its entries move there.
 * An entry beneath an old element left unpaired is dropped, except where the
 * new element at the same index is one the script adds and nothing is paired
 * with: an element edited in place pairs with itself there, and its entries
 * are cleared beneath the paths the diff wrote and kept elsewhere, as before.
 *
 * Only `derived` and `structure` entries move, existence entries excepted:
 * those are frozen at their path's creation (§8.12.8) and stay where they
 * are. Declared entries are policy for a position, and link entries follow
 * the reference their slot holds (`linkEntrySuperseded`).
 *
 * An array is aligned where the transaction wrote beneath one of its indices
 * or its length and wrote neither it nor any path above it, and where no
 * array above it is aligned: an element that moves is equal to what it was,
 * so nothing beneath it moves within it. The old array is the new one with
 * each written path's value before the transaction put back, deepest first.
 * Returns `undefined` where no stored entry is beneath such an array.
 */
const elementEntryPlacements = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  written: ValueWriteTarget,
  writtenPrefixes: PathPrefixIndex,
  storedEntries: readonly LabelMapEntry[],
): ((entryPath: readonly string[]) => ElementEntryPlacement) | undefined => {
  const entryPaths = storedEntries.filter(isPerValueElementEntry)
    .map((entry) => canonicalizeLogicalPath(entry.path));
  if (entryPaths.length === 0) return undefined;
  const candidates = new Map<string, readonly string[]>();
  for (const path of written.paths) {
    for (let depth = 0; depth < path.length; depth++) {
      const segment = path[depth]!;
      if (segment !== "length" && !isArrayIndexPropertyName(segment)) continue;
      const array = path.slice(0, depth);
      const key = pathKey(array);
      if (candidates.has(key) || writtenPrefixes.hasPrefixOf(array)) continue;
      if (
        !entryPaths.some((entryPath) =>
          entryPath.length > depth && isPrefix(array, entryPath) &&
          isArrayIndexPropertyName(entryPath[depth]!)
        )
      ) {
        continue;
      }
      candidates.set(key, array);
    }
  }
  const arrays = [...candidates.values()].filter((array) =>
    ![...candidates.values()].some((outer) =>
      outer.length < array.length && isPrefix(outer, array)
    )
  );
  const alignments: {
    array: readonly string[];
    kept: Int32Array;
    added: Uint8Array;
    afterLength: number;
  }[] = [];
  for (const array of arrays) {
    const after = tx.readValueOrThrow({ ...target, path: [...array] }, {
      meta: INTERNAL_VERIFIER_META,
    });
    if (!Array.isArray(after)) continue;
    const beneath = written.paths
      .filter((path) => path.length > array.length && isPrefix(array, path))
      .sort((left, right) => right.length - left.length);
    const beforeArray: unknown[] = after.slice();
    const owned = new Set<unknown>([beforeArray]);
    let beforeLength: number | undefined;
    let rebuilt = true;
    for (const path of beneath) {
      const key = pathKey(path);
      const rel = path.slice(array.length);
      const previous = written.previousValuesByPath.get(key);
      if (rel.length === 1 && rel[0] === "length") {
        if (typeof previous === "number") beforeLength = previous;
        continue;
      }
      rebuilt = setSlotIn(
        beforeArray,
        owned,
        rel,
        previous,
        written.previousPresentByPath.get(key) ?? previous !== undefined,
      );
      if (!rebuilt) break;
    }
    if (!rebuilt) continue;
    if (beforeLength !== undefined) beforeArray.length = beforeLength;
    const beforeKeys: (string | undefined)[] = [];
    const afterKeys: (string | undefined)[] = [];
    const keyOf = (
      values: readonly unknown[],
      keys: (string | undefined)[],
      index: number,
    ): string =>
      keys[index] ??= index in values
        ? `=${hashStringOf(values[index] as FabricValue)}`
        : "hole";
    const kept = keptElementIndices(
      beforeArray.length,
      after.length,
      (beforeIndex, afterIndex) =>
        (beforeIndex in beforeArray) === (afterIndex in after) &&
        (Object.is(beforeArray[beforeIndex], after[afterIndex]) ||
          keyOf(beforeArray, beforeKeys, beforeIndex) ===
            keyOf(after, afterKeys, afterIndex)),
      ELEMENT_ALIGNMENT_MAX_EDITS,
    );
    const added = new Uint8Array(after.length).fill(1);
    for (const afterIndex of kept) if (afterIndex >= 0) added[afterIndex] = 0;
    const addedByKey = new Map<string, number[]>();
    for (let afterIndex = after.length - 1; afterIndex >= 0; afterIndex--) {
      if (added[afterIndex] === 0) continue;
      const key = keyOf(after, afterKeys, afterIndex);
      const queue = addedByKey.get(key);
      if (queue === undefined) addedByKey.set(key, [afterIndex]);
      else queue.push(afterIndex);
    }
    for (let beforeIndex = 0; beforeIndex < kept.length; beforeIndex++) {
      if (kept[beforeIndex]! >= 0) continue;
      const afterIndex = addedByKey.get(
        keyOf(beforeArray, beforeKeys, beforeIndex),
      )?.pop();
      if (afterIndex === undefined) continue;
      kept[beforeIndex] = afterIndex;
      added[afterIndex] = 0;
    }
    alignments.push({ array, kept, added, afterLength: after.length });
  }
  if (alignments.length === 0) return undefined;
  return (entryPath) => {
    for (const { array, kept, added, afterLength } of alignments) {
      if (entryPath.length <= array.length || !isPrefix(array, entryPath)) {
        continue;
      }
      const segment = entryPath[array.length]!;
      if (!isArrayIndexPropertyName(segment)) return { kind: "kept" };
      const index = Number(segment);
      if (index >= kept.length) return { kind: "kept" };
      const afterIndex = kept[index]!;
      if (afterIndex === index) return { kind: "kept" };
      if (afterIndex >= 0) {
        return {
          kind: "moved",
          path: [
            ...array,
            String(afterIndex),
            ...entryPath.slice(array.length + 1),
          ],
        };
      }
      return index < afterLength && added[index] === 1
        ? { kind: "kept" }
        : { kind: "dropped" };
    }
    return { kind: "kept" };
  };
};

/**
 * What stands at `rel` below `value`: the first link met on the way down,
 * which the path then continues inside of and which is therefore what the
 * path resolves through, else the value at `rel`, else nothing.
 */
const pointerAlongPath = (
  value: unknown,
  rel: readonly string[],
): { link: unknown } | { value: unknown } | undefined => {
  let current = value;
  for (let depth = 0;; depth++) {
    if (isPrimitiveCellLink(current)) return { link: current };
    if (depth === rel.length) return { value: current };
    if (!isObjectOrArray(current) || !Object.hasOwn(current, rel[depth])) {
      return undefined;
    }
    current = (current as Record<string, unknown>)[rel[depth]];
  }
};

/**
 * Whether the transaction replaced the pointer a link-origin entry at
 * `entryPath` labels: whether some payload write at or above that path left
 * something other than the pointer that stood there when it began. The
 * pointer is the first link on the way down to the entry's path, or the
 * value there when no link is on the way.
 *
 * Matching is by exact segment, never `PathPrefixIndex`'s wildcard: a
 * link-origin entry names a concrete path, and a payload key spelled `*` is
 * a key like any other, not every sibling of it.
 *
 * Comparing the values is what keeps a write that stores the same pointer
 * again, as a raw write that records no link write does, from clearing the
 * labels nothing then re-mints.
 */
const linkEntryPointerReplaced = (
  tx: IExtendedStorageTransaction,
  target: ValueWriteTarget,
  entryPath: readonly string[],
): boolean =>
  target.paths.some((written) => {
    if (
      written.length > entryPath.length ||
      !written.every((segment, index) => segment === entryPath[index])
    ) {
      return false;
    }
    const rel = entryPath.slice(written.length);
    const writtenKey = pathKey(written);
    const before = target.previousPresentByPath.get(writtenKey) === false
      ? undefined
      : pointerAlongPath(target.previousValuesByPath.get(writtenKey), rel);
    const after = pointerAlongPath(
      writeDetailValueForTarget(tx, { ...target, path: written }, "value") ??
        target.valuesByPath.get(writtenKey),
      rel,
    );
    if (before === undefined || after === undefined) {
      return before !== after;
    }
    const base = {
      space: target.space,
      id: target.id,
      scope: target.scope,
      type: target.type,
      path: [],
    };
    if ("link" in before && "link" in after) {
      return !areLinksSame(before.link, after.link, base);
    }
    return "link" in before || "link" in after ||
      !deepEqual(before.value, after.value);
  });

/** Returns whether final writes replace or rederive a stored link entry. */
const linkEntrySuperseded = (
  tx: IExtendedStorageTransaction,
  target: ValueWriteTarget | undefined,
  path: readonly string[],
  inputs: readonly LinkWritePolicyInput[],
): boolean =>
  inputs.some((input) =>
    concretePathHasPrefix(path, canonicalizeLogicalPath(input.target.path))
  ) || (target !== undefined && linkEntryPointerReplaced(tx, target, path));

/**
 * Whether `id` names a document of one of the two id classes no schema can
 * declare a store policy on.
 *
 * A computed cell holds a derivation's result, under its own URI scheme
 * (`computed:fid1:<hash>`; see `entity-kind.ts` and
 * `docs/specs/computed-cell-identity.md`). A stream's entries document holds
 * that stream's durable event entries and the marks recording which have been
 * handled, at an id derived from the stream's link so that every party — the
 * firing client, the serving space's drain, another space's outbox delivery —
 * addresses the same document with no coordination (`STREAM_ENTRIES_DOC_PREFIX`
 * in `@commonfabric/memory/v2`).
 *
 * This is an enumeration of two id classes rather than a rule about documents
 * the runtime mints. The runtime mints many more, and runtime-owned-store
 * admission (§8.12.5) is what most of them take: a document anchoring splits
 * out of a value has an id derived from its parent's, which no author named,
 * and it is
 * measured. Adding a class here means arguing that case on its own.
 *
 * A class is enumerable here only while its ids say which class they are. A
 * document at a plain `of:fid1:<hash>` id looks like every other document, so
 * a third class of that shape is named by the runtime as it writes it instead
 * — `CFC_STRUCTURAL_PROVENANCE_UNDECLARABLE_STORE`, which the compilation
 * cache records for its own documents.
 *
 * The entries document's half is a prefix inside the `of:` scheme rather than
 * a scheme of its own, so the id shape alone does not say who wrote it. Two
 * gates compose over one instead: this one skips the ceiling, and the memory
 * server owns the shape — an authored write reaches a document under that
 * prefix only as a declared tail append, and only under
 * `EXPERIMENTAL_SERVER_EXECUTION` (events.md §1, §4).
 */
const isUndeclarableIdClass = (id: string): boolean =>
  entityKindOfIdString(id) === "computed" ||
  id.startsWith(STREAM_ENTRIES_DOC_PREFIX);

/**
 * Whether a schema could have declared a store policy for a write on `id` —
 * the documents the §8.12.4 writer-fit measurement quantifies over.
 *
 * Two things are outside it. The two id classes of {@link
 * isUndeclarableIdClass} are one. The other is `markedUndeclarable`, a
 * document the runtime named as it wrote it, for a class whose ids carry no
 * shape of their own. A pattern declares policy on the data it names, and it
 * names neither.
 *
 * Both stay flow stamp targets: the join lands on them as the `derived`
 * component, so a later read of one is tainted and a later egress of one is
 * gated on that label. The residency clause is part of the ceiling this
 * skips, so a derivation's result may land in a space whose name none of the
 * label's clauses carry.
 *
 * `docs/specs/cfc-enforcement-matrix.md` §4 carries the reasoning.
 */
const isDeclarablePolicyStore = (
  id: string,
  joinIsLocal: boolean,
  markedUndeclarable: boolean,
): boolean =>
  (!isUndeclarableIdClass(id) && !markedUndeclarable) || !joinIsLocal;

/**
 * The principal whose instance of a `user` or `session` document a write by
 * `tx` lands in, which the §8.12.4 residency clause names as the instance's
 * reader. The instance's scope key is built from that principal, and the
 * memory server serves an instance only to that principal's sessions, so the
 * principal is the whole audience of what it holds. The space's serving loop
 * reads every instance too, as the runtime that runs each principal's work
 * rather than as a reader of it. The guarantee is as strong as the
 * deployment's binding of instances to principals.
 *
 * On a client it is the runtime's own identity, since the memory server keys a
 * client's scoped writes by the session it authenticated, whichever principal
 * the transaction's trust snapshot names as acting. On the serving posture it
 * is the scope-key identity of the run's wave context, which the wave seal
 * keys the run's scoped writes by. A served transaction whose context carries
 * none names no one, even where its storage transaction resolves reads under
 * an identity of its own: the seal then keys its writes to the serving
 * runtime's own instance, and an effect completion, which has no context,
 * commits under the identity its outbox carriage records.
 */
const scopedResidencyPrincipal = (
  tx: IExtendedStorageTransaction,
): string | undefined =>
  tx.getCfcState().clientIdentity ??
    waveRunContextOf(tx)?.scopeKeyIdentity?.principal;

// S16 flow labels (default transition): one conservative confidentiality join
// per transaction — everything the transaction observed taints everything it
// wrote (§8.9.2/§8.9.3 collapsed to tx granularity). Reads of runtime-internal
// surfaces (verifier reads, `cid:` schema docs, and a document's own members
// such as `cfc` and `source`) are excluded, mirroring the write-side
// exclusions.

// A written value made entirely of references (links at every leaf, or
// empty structure) carries no readable content of its own: the per-slot
// link entries label each reference precisely, so stamping the covering
// per-tx join on the shell would smear unrelated taint across everything
// a routing transaction shuffles — and feed a reconciler's own output
// taint back into its next run's J when it reads its previous output. Any
// non-link leaf (string, number, boolean, null) makes the value content.
// Such writes get `structure` (shape-only) stamps instead of covering
// `derived` ones — see `pureLinkContainerPaths`.
// A `FabricPrimitive` is a content leaf like any other: its state is private,
// so enumerating it finds no members and would classify a byte blob as
// pure structure. A `FabricInstance` is content too, an error's message for
// one, so it takes the covering stamp. That answer needs no descent, so the
// walk gives it rather than refusing the instance and crashing the commit.
const isPureLinkStructure = (value: unknown): boolean => {
  if (value === undefined) return true;
  if (isPrimitiveCellLink(value)) return true;
  if (value instanceof FabricInstance) return false;
  if (Array.isArray(value)) {
    return value.every((member) => isPureLinkStructure(member));
  }
  if (isWalkableObjectOrArray(value)) {
    return Object.values(value).every((member) => isPureLinkStructure(member));
  }
  return false;
};

/**
 * Whether `value` holds a reference anywhere, as a result root whose data
 * sits beside its wiring's references does (`withRestatedResultWirings`).
 * A `FabricInstance` is a content leaf, as it is to `isPureLinkStructure`:
 * this walk cannot reach a reference inside one, and answers `false` rather
 * than refusing the instance and crashing the commit, which leaves such a
 * root as stored, as one holding data alone is left.
 */
const holdsReference = (value: unknown): boolean => {
  if (isPrimitiveCellLink(value)) return true;
  if (value instanceof FabricInstance) return false;
  if (isWalkableObjectOrArray(value)) {
    return Object.values(value).some((member) => holdsReference(member));
  }
  return false;
};

/**
 * The whole-value roots recorded in `target` by the identity the
 * transaction's flow join names: a root another identity wrote in the same
 * transaction is not this writer's to claim.
 */
const writersRecordedRoots = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
) => {
  const key = targetKey(target);
  const { writeIdentity } = tx.getCfcState();
  return tx.getCfcState().assertedValueRoots.filter(({ address, identity }) =>
    targetKey(address) === key && !writeIdentity.multiple &&
    identity !== undefined && deepEqual(identity, writeIdentity.identity)
  );
};

/**
 * The references the runtime stored in `target` for the writer the flow join
 * names (`CfcAssertedValueRoot.reference`), by the path of the slot holding
 * each.
 */
const recordedReferences = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): Map<string, CfcAddress> => {
  const references = new Map<string, CfcAddress>();
  for (const { address, reference } of writersRecordedRoots(tx, target)) {
    if (reference === undefined) continue;
    references.set(pathKey(address.path), reference);
  }
  return references;
};

/**
 * Whether every primitive cell link in `value`, `value` included, is a
 * reference the runtime recorded at its path: the one `references` maps that
 * path to, spelled as a plain reference to that document's root. `path` is
 * where `value` sits in `target`.
 */
const holdsOnlySuppliedReferences = (
  value: unknown,
  path: readonly string[],
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  references: ReadonlyMap<string, CfcAddress>,
): boolean => {
  if (isPrimitiveCellLink(value)) {
    const reference = references.get(pathKey(path));
    if (reference === undefined || isWriteRedirectLink(value)) return false;
    const link = parseLink(value, { ...target, path: [] });
    return link !== undefined && link.id === reference.id &&
      link.space === reference.space &&
      normalizeCellScope(link.scope) === normalizeCellScope(reference.scope) &&
      canonicalizeLogicalPath(link.path).length === 0 &&
      canonicalizeLogicalPath(reference.path).length === 0;
  }
  if (Array.isArray(value)) {
    return value.every((member, index) =>
      holdsOnlySuppliedReferences(
        member,
        [...path, String(index)],
        target,
        references,
      )
    );
  }
  if (isWalkableObjectOrArray(value)) {
    return Object.entries(value).every(([key, member]) =>
      holdsOnlySuppliedReferences(member, [...path, key], target, references)
    );
  }
  return true;
};

/**
 * The destinations of this transaction's whole-value writes in one document
 * that its flow stamp covers as if it had written them whole.
 *
 * `Cell.set` hands the diff a whole value, and the diff writes only the paths
 * whose stored value differs. Where the destination already held a container
 * — a `Default` the runtime's setup wrote, say — the stamp then lands on the
 * changed members alone, and the container nodes keep whatever labeled them
 * before, which records nobody as their writer. An input witness asks who
 * wrote every confidential location a transformation read, container nodes
 * included, so the endorsed writer's output would never carry its witness.
 * After the write every position under the destination holds the value the
 * writer supplied, so stamping the destination states what a whole write
 * would.
 *
 * That holds only for plain data. A position holding a reference holds the
 * pointer, and a pointer the diff found in place — a write redirect, which
 * the diff writes through rather than over — is not one the writer supplied,
 * so a destination with a reference beneath it is left to the per-path
 * stamps, unless the reference is one the runtime recorded storing at that
 * path for this writer (`CfcAssertedValueRoot.reference`). A destination is
 * also taken only where
 * - the transaction wrote beneath it, so a no-op write stamps nothing;
 * - the join names the writer (`TransformedBy`), which is the one thing the
 *   stamp adds over the per-path stamps; and
 * - the join fits every ceiling declared at or beneath it, so the wider stamp
 *   never measures a misfit the per-path stamps did not; and
 * - the destination is one this transaction created, or the transaction
 *   read no content at or beneath it, nor recursively above it. A writer that read its destination can carry what it found into what
 *   it sets, and the diff leaves such a value where it is; stamping the
 *   destination whole would then name the writer as the author of a value
 *   another writer put there. The diff's own reads of its destination
 *   (`writeDestinationRead`) do not count, and nor does a reference probe,
 *   which resolving the destination makes and which observes no content.
 * Recording is the runtime's alone (`recordCfcAssertedValueRoot`).
 */
const assertedValueRootPaths = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  writtenPaths: readonly (readonly string[])[],
  fitsCeilingsFrom: (root: readonly string[]) => boolean,
  previousPresence: ReadonlyMap<string, boolean> | undefined,
): (readonly string[])[] => {
  const key = targetKey(target);
  const roots: (readonly string[])[] = [];
  const seen = new Set<string>();
  let observed:
    | { path: readonly string[]; recursive: boolean }[]
    | undefined;
  const observedWithin = (root: readonly string[]): boolean => {
    if (observed === undefined) {
      const found: { path: readonly string[]; recursive: boolean }[] = [];
      forEachFlowObservation(
        tx,
        (space, id, scope, _type, logicalPath, observation) => {
          if (
            !observation.writeDestination &&
            observation.shape !== "followRef" &&
            targetKey({ space, id, scope }) === key
          ) {
            found.push({
              path: logicalPath,
              recursive: observation.shape === "value" &&
                observation.nonRecursive !== true,
            });
          }
          return false;
        },
      );
      observed = found;
    }
    return observed.some(({ path, recursive }) =>
      isPrefix(root, path) || (recursive && isPrefix(path, root))
    );
  };
  const recorded = writersRecordedRoots(tx, target);
  const references = recordedReferences(tx, target);
  for (const { address } of recorded) {
    const root = canonicalizeLogicalPath(address.path);
    const rootKey = pathKey(root);
    if (seen.has(rootKey)) continue;
    seen.add(rootKey);
    if (!writtenPaths.some((written) => isPrefix(root, written))) continue;
    const value = tx.readValueOrThrow({ ...target, path: root }, {
      meta: INTERNAL_VERIFIER_META,
    });
    if (
      value === undefined ||
      !holdsOnlySuppliedReferences(value, root, target, references)
    ) continue;
    if (!fitsCeilingsFrom(root)) continue;
    // A destination this transaction created holds nothing it did not
    // write, whatever it read on the way.
    if (previousPresence?.get(rootKey) !== false && observedWithin(root)) {
      continue;
    }
    roots.push(root);
  }
  return roots;
};

// Container nodes (arrays/records — including empty ones) inside a
// pure-link-structure value. Their SHAPE — membership, key set, order,
// length — is information the writing transaction computed (a filter's
// predicate decides which slots survive, §8.5.6.1/SC-7), so each container
// node gets an exact-path `structure` stamp with the per-tx join. Bare
// link leaves get nothing: a pointer read at the leaf's own path is blind
// passing, and the link entry already carries the target's transport
// label. `undefined` (a removal) mints no stamp of its own; if the removed
// path carried labels, the SC-4 grow folds them into the written path's
// existence entry (see `clearedExistence` in the persist region), so only
// the removal of never-labeled paths stays unrecorded.
const pureLinkContainerPaths = (
  value: unknown,
  path: readonly string[],
  out: (readonly string[])[],
): void => {
  if (isPrimitiveCellLink(value) || value === undefined) {
    return;
  }
  if (Array.isArray(value)) {
    out.push(path);
    value.forEach((member, index) =>
      pureLinkContainerPaths(member, [...path, String(index)], out)
    );
    return;
  }
  // A `FabricSpecialObject` mints no path here: it is a content leaf, not a
  // container whose shape the writing transaction computed.
  if (isWalkableObjectOrArray(value)) {
    out.push(path);
    for (const [key, member] of Object.entries(value)) {
      pureLinkContainerPaths(member, [...path, key], out);
    }
  }
};

/**
 * The slot a link-resolution probe asked about: its path without the sub-path
 * at which a link exposes its recognizable form (`linkProbeSubPath`, the
 * sigil's `["/", "link@1"]` in the legacy layout, nothing in the atomic one).
 */
const probedSlotPath = (path: readonly string[]): readonly string[] => {
  const sigil = linkProbeSubPath();
  const slotLength = path.length - sigil.length;
  if (sigil.length === 0 || slotLength < 0) return path;
  return sigil.every((segment, index) => path[slotLength + index] === segment)
    ? path.slice(0, slotLength)
    : path;
};

/**
 * The entries a read of `shape` consumes, as the selection an index shares
 * across transactions: one predicate per shape, under the shape's name.
 */
const consumedByShape = (
  shape: ReadObservationShape,
): ConsumedLabelSelection => {
  let selection = consumedByShapeSelections.get(shape);
  if (selection === undefined) {
    selection = {
      key: shape,
      keeps: (entry) => readConsumesEntry(shape, entry),
    };
    consumedByShapeSelections.set(shape, selection);
  }
  return selection;
};

const consumedByShapeSelections = new Map<
  ReadObservationShape,
  ConsumedLabelSelection
>();

const forEachFlowObservation = (
  tx: IExtendedStorageTransaction,
  consume: (
    space: MemorySpace,
    id: URI,
    scope: ReturnType<typeof normalizeCellScope>,
    type: MediaType,
    logicalPath: readonly string[],
    observation: {
      shape: ReadObservationShape;
      nonRecursive: boolean | undefined;
      // True when a same-tx dereference-trace source covers this read
      // at-or-above (the C0 §6.1 row-4 machinery predicate). Probe reads
      // never arrive covered: the probe of a followed slot arrives as the
      // pointer observation it is, and the rest are skipped outright. A
      // covered PLAIN read is the resolution machinery's ordinary journal
      // shape at a followed slot, and is excluded from `*`-template
      // consumption in `deriveFlowJoin`.
      coveredByTrace: boolean;
      // True when the read carries the op-instantiation/wiring machinery
      // marker (`machineryRead`): the runtime setting up operations reads
      // plumbing containers' child paths (slot scalars, `length`, alias
      // shells) with journal shapes indistinguishable from application
      // observations. Marked reads keep their ordinary consumption but are
      // excluded from `*`-template consumption in `deriveFlowJoin` — the
      // machinery-read boundary that lets the generic pure-link mint route
      // ship (SC-8 remainder; template-population §6).
      machinery: boolean;
      // True when the read carries `writeDestinationRead`. `deriveFlowJoin`
      // drops these (§18.6.2); every other consumer of this walk keeps
      // them, which is what leaves `flowLabelWorkExists` — and with it
      // whether the flow stage runs at all — exactly as it was.
      writeDestination: boolean;
      // Set for a CONTENT observation of a read carrying
      // `declaredOnwardRead`: what it consumed at its own path lands on the
      // target named here, as its membership stamp, so `deriveFlowJoin`
      // leaves that out of the join's confidentiality (what it consumed at
      // the slots is per-item and joins) and keeps its integrity in the
      // meet. The pointer observations such a read's scope makes are never
      // declared onward. Every other consumer of this walk keeps the read.
      declaredOnward: DeclaredOnwardTarget | undefined;
      // True for the probe of a slot this transaction went on to follow: a
      // `followRef` observation made by a dereference rather than standing
      // alone.
      followedSlot: boolean;
    },
  ) => boolean,
  options?: {
    /**
     * Walk only the journaled reads taken before this journal position,
     * beside the trigger reads (§8.9.2). A read with no position is walked.
     */
    journalBefore?: number;
  },
): boolean => {
  // Probe reads issued while FOLLOWING a reference belong to the dereference
  // (C0 §4's dereference row): the follow is journaled as a dereference
  // trace, and the taint of what was actually read arrives via the ordinary
  // reads of the target document. Recognize them by the recorded trace
  // sources: a probe at-or-below a followed slot's path in the same document
  // belongs to that dereference. One of them is an observation all the same:
  // the probe of the followed slot itself, which found the reference the
  // dereference went on to follow (`probesFollowedSlot`).
  let traceSourcesByDoc:
    | Map<string, { covering: PathPrefixIndex; followed: Set<string> }>
    | undefined;
  const traceSources = (
    space: MemorySpace,
    id: URI,
    scope: ReturnType<typeof normalizeCellScope>,
  ) => {
    if (traceSourcesByDoc === undefined) {
      traceSourcesByDoc = new Map();
      for (const trace of tx.getCfcState().dereferenceTraces) {
        const key = targetKey({
          space: trace.source.space,
          id: trace.source.id as URI,
          scope: normalizeCellScope(trace.source.scope),
        });
        let sources = traceSourcesByDoc.get(key);
        if (sources === undefined) {
          sources = { covering: new PathPrefixIndex(), followed: new Set() };
          traceSourcesByDoc.set(key, sources);
        }
        const source = canonicalizeLogicalPath(trace.source.path);
        sources.covering.add(source);
        sources.followed.add(pathKey(source));
      }
    }
    return traceSourcesByDoc.get(targetKey({ space, id, scope }));
  };
  const probeBelongsToDereference = (
    space: MemorySpace,
    id: URI,
    scope: ReturnType<typeof normalizeCellScope>,
    logicalPath: readonly string[],
  ): boolean =>
    traceSources(space, id, scope)?.covering.hasPrefixOf(logicalPath) === true;
  // Whether `logicalPath` is the probe of a slot this transaction followed:
  // the one read of a dereference that observes which reference sits at the
  // slot, where the probes beneath it only walk the path that remains.
  const probesFollowedSlot = (
    space: MemorySpace,
    id: URI,
    scope: ReturnType<typeof normalizeCellScope>,
    logicalPath: readonly string[],
  ): boolean =>
    traceSources(space, id, scope)?.followed.has(
      pathKey(probedSlotPath(logicalPath)),
    ) === true;
  const journalBefore = options?.journalBefore;
  for (const read of tx.getReadActivities?.() ?? []) {
    if (isInternalVerifierRead(read.meta)) {
      continue;
    }
    if (
      journalBefore !== undefined && read.journalIndex !== undefined &&
      read.journalIndex >= journalBefore
    ) {
      continue;
    }
    // Scheduler dependency seeding materializes declared deps so the
    // reactivity log covers them; it is scheduling machinery, not handler
    // consumption (§8.10.1) — the action body's own reads carry the taint.
    // Checked before probe classification: seeding resolves links, and its
    // probes carry both markers (ambient meta merges), so they stay
    // machinery, not followRef observations.
    if (isSchedulerDependencyRead(read.meta)) {
      continue;
    }
    if (read.id.startsWith("cid:")) {
      continue;
    }
    // A read of one of the document's own members, such as `cfc` or
    // `source`, observes no payload, so it consumes no payload label (spec
    // §4.6.5).
    const logicalPath = canonicalizeDocumentPath(read.path);
    if (logicalPath === undefined) {
      continue;
    }
    // Read classification (C1, C0 §4): a link-resolution probe that is NOT
    // part of a dereference this transaction performed observed WHICH
    // reference sits at the slot without following it — a followRef
    // observation. These used to be skipped outright, which was the SC-8
    // residual: the fact-of-which-element went unlabeled. They now consume
    // followRef-class entries (the pointer's own link-origin label) — and
    // only those; the target's content taint still arrives only via an
    // ordinary read of the target document. `nonRecursive` reads (key-add,
    // length, count) observe shape and membership; everything else is a
    // recursive value read.
    //
    // A probe the RUNTIME issued as its own plumbing is not an observation
    // at all, and is skipped with the trace-covered ones. §4.6.3 puts the
    // link-carried label on a STANDALONE reference-identity read — something
    // the computation did with the answer — and the machinery marker names
    // the reads no computation asked for: op instantiation, result plumbing,
    // and the list coordinators' scaffolding, which probe prior slots to
    // compare identities. What such a probe does with the reference it finds
    // is write that same reference somewhere else, and the link write
    // carries the reference's own restriction to the slot it lands in
    // (`linkSlotLabel` below), so the pointer's protection
    // arrives pointwise at the destination. Joining it into the flow stamp
    // as well smears it over everything else the wiring transaction wrote —
    // in a piece's case over the whole result projection, which is what took
    // a nested piece's entire `$UI` away under the §8.10.6 display ceiling.
    // A coordinator's genuine dependencies stay outside the marked scope:
    // `filter` reads every predicate result there, and `flatMap` every child
    // result. `map` reads no element value anywhere — it republishes
    // references — so the link-origin entry the link write mints at each
    // output slot is the whole of an element's protection in its output, and
    // `cfc-template-population.test.ts` measures that over a labeled element.
    const space = read.space;
    const id = read.id as URI;
    const scope = normalizeCellScope(read.scope);
    // Computed on demand rather than for every read: `flowLabelWorkExists`
    // consumes observations without ever reading `coveredByTrace`, and it is
    // the caller that runs on every reactive action commit. Only a
    // link-resolution probe needs the answer here, and only `deriveFlowJoin`
    // asks for it afterwards. Memoized so the two cannot disagree.
    let coveredByTraceMemo: boolean | undefined;
    const coveredByTrace = (): boolean =>
      coveredByTraceMemo ??= probeBelongsToDereference(
        space,
        id,
        scope,
        logicalPath,
      );
    let shape: ReadObservationShape;
    let followsSlot = false;
    if (isLinkResolutionProbe(read.meta)) {
      if (isMachineryRead(read.meta)) {
        continue;
      }
      if (coveredByTrace()) {
        // A dereference retains the restrictions of the reference it follows
        // (§4.6.3, §8.2.4): the probe of the followed slot is a pointer
        // observation like a standalone one. The other probes a dereference
        // covers found no reference to follow.
        if (!probesFollowedSlot(space, id, scope, logicalPath)) {
          continue;
        }
        followsSlot = true;
      }
      shape = "followRef";
    } else {
      shape = read.nonRecursive === true ? "shape" : "value";
    }
    if (
      consume(
        space,
        id,
        scope,
        (read.type ?? "application/json") as MediaType,
        logicalPath,
        // `coveredByTrace` extends the C0 §6.1 row-3/row-4 boundary to
        // PLAIN reads for the one entry kind whose consumption at slot
        // paths is new (the `*`-path class templates): resolution
        // machinery journals ordinary reads at followed slots and inside
        // their link sigils, and those must stay pointer HANDLING, not
        // pointer observation — see the template exclusion in
        // `deriveFlowJoin`. `machinery` is the same boundary for the
        // wiring reads no trace covers (op instantiation, dependency
        // seeding, result plumbing, coordinator scaffolding).
        {
          shape,
          nonRecursive: read.nonRecursive,
          get coveredByTrace() {
            return !followsSlot && coveredByTrace();
          },
          machinery: isMachineryRead(read.meta),
          writeDestination: isWriteDestinationRead(read.meta),
          // A declared-onward read declares its CONTENT observations onward:
          // the membership at the node and what sits inline at its slots.
          // The pointer observations its scope makes — which reference sits
          // at each slot, the identity a child is set up from — stay the
          // attempt's own, so a child's setup and the container's slot
          // templates carry them (spec §8.5.4.3).
          declaredOnward: shape === "followRef"
            ? undefined
            : declaredOnwardTarget(read.meta),
          followedSlot: followsSlot,
        },
      )
    ) {
      return true;
    }
    // A machinery read keeps exactly the consumption it has unmarked, which
    // for a `length` read is the entries at `length`.
    const lengthOf = shape === "followRef" || isMachineryRead(read.meta)
      ? undefined
      : nativeLengthParent(tx, read);
    const lengthPath = lengthOf === undefined
      ? undefined
      : canonicalizeDocumentPath(lengthOf);
    if (
      lengthPath !== undefined &&
      consume(
        space,
        id,
        scope,
        (read.type ?? "application/json") as MediaType,
        lengthPath,
        {
          shape: "shape",
          nonRecursive: true,
          get coveredByTrace() {
            return coveredByTrace();
          },
          machinery: false,
          writeDestination: isWriteDestinationRead(read.meta),
          declaredOnward: declaredOnwardTarget(read.meta),
          followedSlot: false,
        },
      )
    ) {
      return true;
    }
  }
  // Dereference trace TARGETS deliberately do NOT contribute: following a
  // reference is an observation of the link (the probe of the followed slot,
  // above), not a read of the target's content. When a transaction actually reads a
  // value through a link, the target read appears in the journal as an
  // ordinary read activity and is covered above; counting trace ends too
  // would taint identity-only link handling (e.g. the list builtins'
  // coordinators resolving element links they never read) with the target's
  // full label — exactly the blind-passing idiom flow labels must keep
  // cheap (design D4, SC-8).
  // Trigger reads (§8.9.2): the addresses whose invalidating writes
  // scheduled this run. The decision to run now was influenced by their
  // values even when this run's branch never re-reads them — without this,
  // "dep changed" leaks one bit per change through the timing/existence of
  // writes the rerun makes. `addCfcTriggerReads` keeps only payload paths
  // of documents that are not content-addressed, and the `cid:` check stays
  // here as defense in depth for trigger entries that arrive by other
  // construction paths: `cid:` docs sit on an unverified write path any
  // same-space writer can reach (audit S5), so a poisoned labelMap on one
  // must not join the flow derivation.
  for (const trigger of tx.getCfcState().triggerReads) {
    if (trigger.id.startsWith("cid:")) {
      continue;
    }
    const id = trigger.id as URI;
    const scope = normalizeCellScope(trigger.scope);
    const at = triggerReadAt(trigger.path);
    // A trigger read of a `length` observes its parent's membership. A
    // probe's trigger, read shallowly at its slot, is no read of a `length`.
    const lengthOf = at.nonRecursive
      ? undefined
      : triggerReadLengthParent(at.path);
    if (
      consume(
        trigger.space,
        id,
        scope,
        "application/json",
        at.path,
        {
          shape: "value",
          nonRecursive: at.nonRecursive,
          coveredByTrace: false,
          machinery: false,
          writeDestination: false,
          declaredOnward: undefined,
          followedSlot: false,
        },
      ) ||
      (lengthOf !== undefined &&
        consume(
          trigger.space,
          id,
          scope,
          "application/json",
          lengthOf,
          {
            shape: "shape",
            nonRecursive: true,
            coveredByTrace: false,
            machinery: false,
            writeDestination: false,
            declaredOnward: undefined,
            followedSlot: false,
          },
        ))
    ) {
      return true;
    }
  }
  return false;
};

/**
 * The result wirings a setup writes or restates in this transaction
 * (§8.9.1.3), by document, from the runtime's own record of each: whether the
 * build and the piece's identity alone decided which reference sits at each
 * slot, the journal position the setup began at, and whether the runtime
 * started the setup on its own. A document set up more than once is
 * build-decided only where every setup says so, and takes the latest
 * position, so that what every setup's choice rested on joins; it is
 * runtime-started where any setup is. Only a wiring at the document's root is
 * taken.
 */
const resultWiringsByTarget = (
  tx: IExtendedStorageTransaction,
): Map<
  string,
  { buildDecided: boolean; setupBegan: number; runtimeStarted: boolean }
> => {
  const result = new Map<
    string,
    { buildDecided: boolean; setupBegan: number; runtimeStarted: boolean }
  >();
  for (const input of tx.getCfcState().writePolicyInputs) {
    if (
      input.kind !== "result-wiring" || !tx.isRuntimeWritePolicyInput(input) ||
      canonicalizeLogicalPath(input.target.path).length > 0
    ) {
      continue;
    }
    const key = targetKey({
      space: input.target.space,
      id: input.target.id as URI,
      scope: normalizeCellScope(input.target.scope),
    });
    const known = result.get(key);
    result.set(key, {
      buildDecided: input.buildDecided && (known?.buildDecided ?? true),
      setupBegan: Math.max(input.setupBegan, known?.setupBegan ?? 0),
      runtimeStarted: input.runtimeStarted || (known?.runtimeStarted ?? false),
    });
  }
  return result;
};

/**
 * `targets`, the transaction's value writes, with each result wiring a setup
 * restates written at the root of its document (§8.9.1.3). A setup that finds
 * the wiring unchanged writes nothing, and one that changes it writes only the
 * slots that changed, while the wiring's membership is the root container's:
 * taking the root as written is what re-mints that membership either way.
 * What the root holds is read as the transaction leaves it, through a
 * verifier read that consumes nothing. A root holding data beside
 * references is taken too, where the setup is an asking one
 * (`#isAsking` in `runner.ts`) that the runtime did not start on its own: one
 * holding the reads that chose what the data shows. The persist region
 * re-derives that root's value entries from the transaction's join, as the
 * setup's write of the root would, and leaves its existence entry as it is
 * (`restatedDataRoot` there). A document the transaction does not hold a value
 * for is left out.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/88
// SPEC-PENDING https://github.com/commonfabric/specs/pull/98
const withRestatedResultWirings = (
  tx: IExtendedStorageTransaction,
  targets: ReturnType<typeof valueWriteTargets>,
): ReturnType<typeof valueWriteTargets> => {
  const wirings = resultWiringsByTarget(tx);
  if (wirings.size === 0) return targets;
  const result: ReturnType<typeof valueWriteTargets> = new Map(targets);
  for (const [key, wiring] of wirings) {
    const written = targets.get(key);
    if (written?.paths.some((path) => path.length === 0)) continue;
    const { space, id, scope } = targetFromKey(key);
    const value = tx.read({
      space,
      id,
      scope,
      type: "application/json",
      path: ["value"],
    }, { meta: internalVerifierRead }).ok?.value;
    // A root holding data and no reference is left as stored: whether a
    // restatement re-derives its value entry is a question on specs#98.
    if (
      value === undefined ||
      (!isPureLinkStructure(value) &&
        (wiring.runtimeStarted || !holdsReference(value)))
    ) {
      continue;
    }
    const root = pathKey([]);
    result.set(key, {
      space,
      scope,
      id,
      type: written?.type ?? "application/json",
      paths: [...(written?.paths ?? []), []],
      valuesByPath: new Map([
        ...(written?.valuesByPath ?? []),
        [root, value],
      ]),
      // The document held a value before the transaction: a setup that
      // creates its result document writes the root itself.
      previousValuesByPath: new Map([
        ...(written?.previousValuesByPath ?? []),
        [root, value],
      ]),
      previousPresentByPath: new Map([
        ...(written?.previousPresentByPath ?? []),
        [root, true],
      ]),
    });
  }
  return result;
};

// The containers whose membership stamps THIS transaction re-derives this
// attempt — the §8.12.8 replace-from-criteria readback exclusion set
// (template-population §3.1). Two re-stamp routes, mirroring the persist
// region: containers a list coordinator DECLARED this reconcile
// (`recordCfcStructureContainer`), and container nodes of pure-link-structure
// value writes. A reconciling coordinator reads its own previous output as
// diff/identity scaffolding; with the `*`-child class templates persisted,
// those readback reads would resolve the very entries this attempt drops and
// re-mints — joining J_prev into J on every reconcile and turning the
// normative replace-from-criteria into the accumulate-forever §8.12.8
// rejects. So the writer's own flow join skips exactly the REPLACED entries
// (the enumerate stamp and the `*`-child templates of its own re-stamped
// containers); the frozen existence entry is not replaced and not excluded.
// Foreign readers — and this transaction's reads of every OTHER container —
// consume templates in full, which is what closes the SC-4/SC-8 residuals.
const ownRestampContainerPaths = (
  tx: IExtendedStorageTransaction,
): Map<string, Set<string>> => {
  const result = new Map<string, Set<string>>();
  const add = (key: string, containerPath: readonly string[]) => {
    let paths = result.get(key);
    if (paths === undefined) {
      paths = new Set();
      result.set(key, paths);
    }
    paths.add(pathKey(containerPath));
  };
  for (const addr of tx.getCfcState().structureContainers) {
    add(
      targetKey({
        space: addr.space,
        id: addr.id as URI,
        scope: normalizeCellScope(addr.scope),
      }),
      canonicalizeLogicalPath(addr.path),
    );
  }
  // A result wiring that carries a reference over from the stored result is
  // not build-decided: what the setup read there decided what it writes, so
  // its readback joins, whether the setup restates the wiring or writes it.
  const wirings = resultWiringsByTarget(tx);
  for (
    const [key, target] of withRestatedResultWirings(tx, valueWriteTargets(tx))
  ) {
    if (wirings.get(key)?.buildDecided === false) continue;
    for (const path of target.paths) {
      const written = target.valuesByPath.get(pathKey(path));
      if (written === undefined || !isPureLinkStructure(written)) {
        continue;
      }
      const containers: (readonly string[])[] = [];
      pureLinkContainerPaths(written, path, containers);
      for (const container of containers) {
        add(key, container);
      }
    }
  }
  return result;
};

// Whether `entry` is one of the membership entries a re-stamp of the given
// container paths replaces: the container-anchored enumerate stamp, or a
// `*`-child class template of one of the containers.
const isReplacedMembershipEntry = (
  entry: LabelMapEntry,
  containers: ReadonlySet<string>,
): boolean => {
  if (entry.origin !== "structure") {
    return false;
  }
  const entryPath = canonicalizeLogicalPath(entry.path);
  if (entry.observes === "enumerate") {
    return containers.has(pathKey(entryPath));
  }
  return entryPath.length > 0 &&
    entryPath[entryPath.length - 1] === "*" &&
    containers.has(pathKey(entryPath.slice(0, -1)));
};

/**
 * Whether `entry` is a runtime-minted `*`-child template strictly beneath
 * `slot`: one labeling which reference sits at a child of the slot, or deeper.
 * `*` matches on either side, as it does wherever an entry is resolved.
 */
const isRuntimeTemplateBeneath = (
  entry: LabelMapEntry,
  slot: readonly string[],
): boolean => {
  const path = canonicalizeLogicalPath(entry.path);
  return path.length > slot.length &&
    isRuntimeMintedTemplate({ origin: entry.origin, path }) &&
    isPrefix(slot, path);
};

/**
 * Whether `entry` is a link entry strictly beneath `slot`. Beneath a slot
 * that holds a reference, the document has no position of its own, so such
 * an entry labels a position of the reference's target.
 */
const isLinkEntryBeneath = (
  entry: LabelMapEntry,
  slot: readonly string[],
): boolean => {
  if (entry.origin !== "link") return false;
  const path = canonicalizeLogicalPath(entry.path);
  return path.length > slot.length && concretePathHasPrefix(path, slot);
};

/**
 * Whether `entry` is a writer's stamp as a followed reference's witness takes
 * one: a stamp the flow stage minted that a value read consumes, naming the
 * code that wrote. A link entry is none, whatever integrity it holds, and so
 * is a declared one: the first labels the pointer, the second states a
 * schema's claim, and neither names an attempt.
 */
const isWriterStamp = (entry: LabelMapEntry): boolean =>
  isWitnessEvidence(entry) && isFlowStageStamp(entry) &&
  readConsumesEntry("value", entry) &&
  (entry.label.integrity ?? []).some(isTransformedByAtom);

/**
 * Whether a writer's stamp sits at exactly `slot` in an envelope that does
 * not say where its stamps sit (`CfcStampPlacement`). An append lands at the
 * list's live tail, and an envelope written before the placement rule held
 * (CFC §8.10.2.2) described the list its transaction read, so in one a
 * slot's stamp can sit beside another writer's reference, and nothing in it
 * says which reference the stamp describes (§18.7).
 */
const slotStampPlacementUnknown = (
  metadata: CfcMetadata,
  slot: readonly string[],
): boolean => {
  if (metadata.stampPlacement === "committed") return false;
  const key = pathKey(slot);
  return metadata.labelMap.entries.some((entry) =>
    pathKey(entry.path) === key && isWriterStamp(entry)
  );
};

/**
 * The input witnesses a followed reference holds at its slot: the retained
 * atoms of the value stamps that resolve there, and none when the envelope
 * does not say the stamp at the slot was placed with its reference. A
 * `TransformedBy` an entry at the slot holds by declaration is no value
 * stamp and witnesses nothing (`asWitnessEvidence`). Which reference sits at
 * a slot decides which document a reader reads, so a reader that follows one
 * to confidential content consumed the choice as an input, whatever the
 * slot's own label says. A reference link writes put in place carries no
 * value stamp of its own, so it retains nothing unless its writer's stamp
 * covers the slot (`assertedValueRootPaths`).
 */
const followedReferenceWitnesses = (
  metadata: CfcMetadata | undefined,
  slot: readonly string[],
): CfcAtom[] => {
  if (metadata === undefined) return [];
  if (slotStampPlacementUnknown(metadata, slot)) return [];
  const evidence = consumedEntriesForRead(metadata, slot, {
    nonRecursive: true,
    consumes: "value",
  }).filter(isWitnessEvidence).map(asWitnessEvidence);
  return retainedInputWitnesses(
    labelForEntriesAtPath(evidence, slot)?.integrity,
  );
};

/** Notes that the read at `read` carried `atom`, by the entry at `labelPath`. */
type ConsumedSourceNote = (
  atom: CfcConfClause,
  read: CfcAddress,
  labelPath: readonly string[],
) => void;

/**
 * A list of consumed-atom sources in first-seen order, one per (clause, read
 * address, label path): the terms a refusal matches its offending clauses on
 * (`describeRefusalInputs`). Two label-map entries of one document carrying
 * the same clause to the same read are one source.
 */
const consumedAtomSources = (): {
  readonly sources: readonly ConsumedAtomSource[];
  note: ConsumedSourceNote;
} => {
  const sources: ConsumedAtomSource[] = [];
  const buckets = new Map<string, ConsumedAtomSource[]>();
  return {
    sources,
    note: (atom, read, labelPath) => {
      // The tuple keeps address fields and pointer boundaries unambiguous,
      // including paths containing separators. Only atoms sharing that
      // identity need structural comparison.
      const key = stringTupleKey([
        read.id,
        read.space,
        read.scope,
        pathKey(read.path),
        pathKey(labelPath),
        deepEqualKey(atom),
      ]);
      const bucket = buckets.get(key);
      if (bucket?.some((seen) => deepEqual(seen.atom, atom))) {
        return;
      }
      const source = { atom, read, labelPath };
      sources.push(source);
      if (bucket === undefined) buckets.set(key, [source]);
      else bucket.push(source);
    },
  };
};

/** Helper for `deriveFlowJoin`, which computes labels from transaction reads. */
const deriveFlowJoinImpl = (
  tx: IExtendedStorageTransaction,
  options?: {
    /**
     * Collect the spaces of observations that contributed label content to
     * the join (inv-12 Stage 1). The per-target predicates in
     * `prepareBoundaryCommit` test whether any labeled contribution
     * originated outside the destination space.
     */
    collectLabeledSpaces?: boolean;

    /**
     * Collect the documents whose stored labels the join read, so that a
     * refusal the join decided can make the run depend on them.
     */
    collectLabelSources?: boolean;

    /**
     * Collect which reads carried each clause of the join's confidentiality,
     * so that a refusal the join decides names the inputs it consumed.
     */
    collectSources?: boolean;

    /**
     * Join only the reads journaled before this journal position, beside the
     * trigger reads (§8.9.2) and the transaction's other observations: what
     * the transaction had read when a setup it runs began, which decided
     * what that setup builds. A result wiring's membership is stamped from
     * this (§8.9.1.3). A read with no position, and the label-metadata and
     * external-content observations, which carry none, are all joined
     * whenever they happened, which over-taints.
     */
    journalBefore?: number;
  },
): {
  confidentiality: CfcConfClause[];
  integrity: CfcAtom[];
  /**
   * The confidentiality the reads declared onward consumed at their own
   * paths, which the join leaves out of `confidentiality`: what lands on
   * the targets those reads named, all together and per target.
   */
  declaredOnward: CfcConfClause[];
  declaredOnwardAt: ReadonlyMap<string, {
    target: DeclaredOnwardTarget;
    confidentiality: CfcConfClause[];
  }>;
  labeledSpaces?: ReadonlySet<MemorySpace>;

  /**
   * With `collectLabelSources`, the documents whose stored labels the join
   * read, or `undefined` where the join also weighed a label no document
   * holds: the flow of external content.
   */
  labelSources?: readonly StoredCfcTarget[];

  /**
   * With `collectSources`, the reads that carried each clause of
   * `confidentiality` in, in first-seen order, resolved on first ask. A read
   * is named for the entries the join took from it: those its observation
   * class consumes and the join's exclusions leave in, and of those, the ones
   * its label resolves to. A label-metadata observation is named for its
   * target, and external content for the reads its receipt names.
   */
  sources?: () => readonly ConsumedAtomSource[];
} => {
  const atoms: unknown[] = [];
  const declaredAtoms: unknown[] = [];
  // With `collectSources`, one step per contribution to `atoms`, in the
  // join's order, each noting the sources of what it contributed. They run
  // only when the sources are asked for, which a refusal alone does.
  const sourceSteps: ((note: ConsumedSourceNote) => void)[] | undefined =
    options?.collectSources === true ? [] : undefined;
  const declaredAtomsAt = new Map<
    string,
    { target: DeclaredOnwardTarget; atoms: unknown[] }
  >();
  // Class-aware integrity meet (§8.9.3 / §3.1.6.2): hereditary atoms
  // survive only when EVERY contributing observation carries them. An
  // observation with no resolved label has empty integrity and empties the
  // meet — weakest link, which is what carries PolicyCertified-class
  // certification honestly: a single uncertified input means the output is
  // uncertified. (In practice most transactions read some unlabeled doc,
  // so the meet is usually empty until inputs are universally certified —
  // staged conformance per SC-9, never over-claiming.)
  let hereditaryMeet: CfcAtom[] | undefined;
  // The implementation identity the join is attributed to (see the
  // `TransformedBy` mint below), and the input witnesses retained for it:
  // the meet, over every confidential observation, of what that observation
  // carried at all of its confidential locations (`input-witness.ts`).
  // `undefined` until a confidential observation arrives, and never computed
  // when there is no identity to attribute the join to.
  const writeIdentity = tx.getCfcState().writeIdentity;
  const identity = writeIdentity.multiple ? undefined : writeIdentity.identity;
  let inputWitnesses: CfcAtom[] | undefined;
  const noteInputWitnesses = (held: readonly CfcAtom[] | undefined): void => {
    if (held === undefined) return;
    inputWitnesses = inputWitnesses === undefined
      ? [...held]
      : meetInputWitnesses(inputWitnesses, held);
  };
  const labeledSpaces = options?.collectLabeledSpaces === true
    ? new Set<MemorySpace>()
    : undefined;
  let labelSources = options?.collectLabelSources === true
    ? new Map<string, StoredCfcTarget>()
    : undefined;
  let labelWithoutDocument = false;
  const noteLabelSource = (
    document: { space: MemorySpace; id: string; scope?: CellScope },
    type: MediaType,
  ): void => {
    labelSources?.set(stringTupleKey([targetKey(document), type]), {
      space: document.space,
      id: document.id,
      scope: normalizeCellScope(document.scope),
      type,
    });
  };
  // Exchange at observation (§5.3): "A runtime MUST evaluate exchange
  // wherever a label is consumed: when a value is observed into a
  // computation", and a value-intrinsic rule's result is the one that
  // travels: "values derived from that observation carry the exchanged
  // confidentiality". The evidence such a rule guards on is bound to the
  // value observed, and the join below drops it, so a gate that reads what
  // this transaction writes finds none of it.
  const policyEvaluationMode = tx.getCfcState().policyEvaluationMode;
  const snapshotCarriesExchange =
    tx.getCfcState().policySnapshot?.records.some((record) =>
      record.rules.some(isValueIntrinsicExchangeRule)
    ) ?? false;
  // Nothing the flow join does installs a manifest.
  const manifestFor = passManifestLookup(tx);
  /**
   * Returns `clauses`, the confidentiality one observation of the document
   * `document` in `space` consumed, as the value-intrinsic rules leave it:
   * each rule matched at one location the observation consumed, against the
   * evidence there about the value currently at it, as a release gate
   * matches it (`access-integrity.ts`). `entries`, `path` and `nonRecursive`
   * are what the observation's label was resolved from, and `evidence`
   * returns the entries a location's evidence is resolved over where those
   * are not `entries`. `membership` returns the further locations a read
   * that stops at a container consumes: the container's length, whose
   * writer the evidence at the container does not speak for.
   *
   * The clauses come back as read where the policy-evaluation dial is not
   * `enforce` and where no location carries evidence.
   *
   * Where an evaluation runs out of fuel, or a module policy it names does not
   * resolve, each clause that location consumed comes back split into its
   * alternatives, one clause each. A module policy's value-intrinsic rules can
   * fire only here, since the join drops the evidence they guard on, and a
   * manifest consultation adds no precondition that would catch a replica that
   * has not received it (§4.4.1, commonfabric/specs#109, pending). Keeping the
   * clauses as read is not the strict side there, since a `dropClause` rule on
   * a clause of several alternatives removes one, which tightens it, and §5.3.2
   * makes exhaustion "a hard boundary failure (fail closed), not permission to
   * continue with a partially rewritten label". The split is never looser than
   * the clauses as read, and is stricter than any outcome that keeps one of a
   * clause's original alternatives. It is not a bound on every outcome: a rule
   * that adds an alternative can enable another that then drops an original
   * one, leaving a clause the split does not imply. Exhaustion needs more than
   * 64 firings at one location. The flow join has callers outside prepare (a
   * query builtin's request label, the serving loop's processed claim), so it
   * refuses through the label it returns rather than by throwing.
   */
  const exchangedAtObservation = (
    document: string,
    space: MemorySpace,
    clauses: readonly CfcConfClause[],
    entries: readonly LabelMapEntry[],
    path: readonly string[],
    nonRecursive: boolean | undefined,
    evidence: () => readonly LabelMapEntry[] | undefined,
    membership: () => readonly ConsumedLocation[],
  ): readonly CfcConfClause[] => {
    if (
      policyEvaluationMode !== "enforce" || clauses.length === 0 ||
      (!snapshotCarriesExchange &&
        modulePolicyReferencesIn(clauses).length === 0)
    ) {
      return clauses;
    }
    const locations = [
      ...consumedLocations(
        document,
        entries,
        path,
        nonRecursive,
        evidence(),
      ),
      // A recursive observation's own locations already include the length.
      ...(nonRecursive === true ? membership() : []),
    ];
    if (locations.every((location) => location.evidence.length === 0)) {
      return clauses;
    }
    return exchangeEachObservation(
      clauses,
      locations,
      (consumed, evidence) => {
        const outcome = evaluateGatedConfidentiality(
          tx,
          consumed,
          evidence,
          [],
          "observing",
          space,
          admitsRulesOfKind("value-intrinsic"),
          manifestFor,
        );
        return outcome.exhausted || outcome.resolutionFailures.length > 0
          ? consumed.flatMap((clause) => clauseAlternatives(clause))
          : outcome.confidentiality;
      },
    ).confidentiality;
  };
  // Each pass owns its snapshots: prepare can run again after metadata writes.
  const metadataByDoc = new Map<string, {
    metadata: CfcMetadata | undefined;
    indexes: Map<ReadObservationShape, ConsumedLabelIndex>;
    labels: Map<string, IFCLabel | undefined>;

    // By the same key as `labels`, the confidentiality an observation joins,
    // exchanged where it was observed (`exchangedAtObservation`).
    exchanged: Map<string, readonly CfcConfClause[]>;
    witnesses: Map<string, () => CfcAtom[] | undefined>;

    // With `collectSources`, by the same key as `labels`, the entries the
    // confidentiality an observation joins is resolved from, and the keys
    // whose sources a step already notes: a second observation with the
    // same key names the same sources.
    joined: Map<string, readonly LabelMapEntry[]>;
    sourced: Set<string>;
  }>();
  // §8.12.8 readback exclusion: see `ownRestampContainerPaths`.
  const ownRestamps = ownRestampContainerPaths(tx);
  // Where each document was read with confidential content, and each
  // location a content read observed, for the references followed into it
  // (`followedReferenceWitnesses`).
  const confidentialReads = new Map<
    string,
    { path: readonly string[]; recursive: boolean }[]
  >();
  const observedLocations = new Map<string, {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
    path: readonly string[];
    recursive: boolean;
  }>();
  // The followed slots whose own label is confidential, by document and
  // path: references that count as followed whatever their target carries.
  const confidentialFollowedSlots = new Set<string>();
  // The paths this transaction wrote, by document, indexed and listed; built
  // on first use.
  let writtenPaths: Map<string, PathPrefixIndex> | undefined;
  let writtenPathLists:
    | Map<string, readonly (readonly string[])[]>
    | undefined;
  const valuesAsRead = new Map<string, { value: unknown } | undefined>();
  /**
   * Returns the value at `path` of the document `target` names as this
   * transaction read it, or `undefined` when that is not known: the
   * transaction wrote at, above or beneath `path`, so what it holds now is
   * not what was read, or the document is a runtime secret, whose value only
   * its own module reads. The stored label metadata is the state the reads
   * consumed, so a value compared against it has to be that state too.
   *
   * A read records no value, so outside those two cases this returns the
   * value at prepare. The writes it checks are `valueWriteTargets`', which
   * leaves out content-addressed and reserved documents and the runtime's own
   * link plumbing; none of those puts a value where a probe found a
   * reference. A replica change after the read fails the commit's read-set
   * validation instead, except for a read the commit does not validate
   * (`ignoreReadForCommit`).
   */
  const valueAsRead = (
    target: {
      space: MemorySpace;
      id: URI;
      scope: ReturnType<typeof normalizeCellScope>;
    },
    path: readonly string[],
  ): { value: unknown } | undefined => {
    const key = stringTupleKey([targetKey(target), pathKey(path)]);
    if (valuesAsRead.has(key)) return valuesAsRead.get(key);
    if (writtenPaths === undefined) {
      writtenPaths = new Map();
      writtenPathLists = new Map();
      for (const [document, written] of valueWriteTargets(tx)) {
        const index = new PathPrefixIndex();
        for (const writtenPath of written.paths) index.add(writtenPath);
        writtenPaths.set(document, index);
        writtenPathLists.set(document, written.paths);
      }
    }
    const read = isRuntimeSecretId(target.id) ||
        writtenPaths.get(targetKey(target))?.overlaps(path)
      ? undefined
      : {
        value: tx.readValueOrThrow({ ...target, path }, {
          meta: INTERNAL_VERIFIER_META,
          nonRecursive: true,
        }),
      };
    valuesAsRead.set(key, read);
    return read;
  };
  // What each written document held before this transaction, by document;
  // built on first use.
  const valuesBefore = new Map<string, ReturnType<typeof storedValuesAt>>();
  /**
   * Returns whether the slot at `path` of the document `target` names held a
   * reference in the state its stored label metadata describes, which is the
   * state before this transaction. Where the transaction left the slot alone,
   * that is the value as read. Where it wrote at or above the slot, what the
   * slot held before is recovered from the transaction's writes
   * (`storedValuesAt`). A slot the transaction wrote only beneath, whose
   * earlier state can't be told, or of a runtime secret, is taken to hold
   * none, so everything stored beneath it stays consumed.
   */
  const heldReferenceBefore = (
    target: {
      space: MemorySpace;
      id: URI;
      scope: ReturnType<typeof normalizeCellScope>;
    },
    path: readonly string[],
  ): boolean => {
    const read = valueAsRead(target, path);
    if (read !== undefined) return isPrimitiveCellLink(read.value);
    if (isRuntimeSecretId(target.id)) return false;
    const key = targetKey(target);
    const coveredByWrite = writtenPathLists?.get(key)?.some((written) =>
      concretePathHasPrefix(path, written)
    );
    if (coveredByWrite !== true) return false;
    let before = valuesBefore.get(key);
    if (before === undefined) {
      before = storedValuesAt(tx, target);
      valuesBefore.set(key, before);
    }
    const held = before(path);
    return held?.length === 1 && isPrimitiveCellLink(held[0]);
  };
  forEachFlowObservation(
    tx,
    (space, id, scope, type, logicalPath, observation) => {
      // The write path reading its own destination to decide which
      // sub-paths differ (§18.6.2,
      // `docs/specs/cfc-write-destination-reads.md`). No program asked for
      // it, and what it returns decides which writes are emitted, never a
      // written value. Where what is stored there sends the write
      // elsewhere, the diff reads the slot again without the marker, so
      // that read arrives here and joins.
      if (observation.writeDestination) {
        return false;
      }
      const key = targetKey({ space, id, scope });
      if (identity !== undefined && observation.shape !== "followRef") {
        const recursive = observation.shape === "value" &&
          observation.nonRecursive !== true;
        const locationKey = stringTupleKey([key, pathKey(logicalPath)]);
        if (!observedLocations.get(locationKey)?.recursive) {
          observedLocations.set(locationKey, {
            space,
            id,
            scope,
            path: logicalPath,
            recursive,
          });
        }
      }
      let document = metadataByDoc.get(key);
      if (document === undefined) {
        noteLabelSource({ space, id, scope }, type);
        document = {
          metadata: storedMetadataFor(tx, space, id, scope, type),
          indexes: new Map(),
          labels: new Map(),
          exchanged: new Map(),
          witnesses: new Map(),
          joined: new Map(),
          sourced: new Set(),
        };
        metadataByDoc.set(key, document);
      }
      const indexFor = (
        shape: ReadObservationShape,
      ): ConsumedLabelIndex | undefined => {
        let index = document.indexes.get(shape);
        if (index === undefined && document.metadata !== undefined) {
          index = new ConsumedLabelIndex(document.metadata.labelMap.entries, {
            onQuery: (wildcard) =>
              tx.noteCfcPreparationWork?.(
                wildcard ? "overlapWildcardQueries" : "overlapConcreteQueries",
              ),
            select: consumedByShape(shape),
          });
          document.indexes.set(shape, index);
        }
        return index;
      };
      const index = indexFor(observation.shape);
      const ownedContainers = ownRestamps.get(key);
      // `*`-template consumption keeps the C0 §6.1 row-3/row-4 boundary the
      // probe channel already has, extended to PLAIN reads: resolution
      // machinery journals ordinary reads at followed slots (the slot
      // scalar, the sigil interior) on its way to the target, and those
      // must not consume the slot templates — the follow's taint arrives
      // via the target's own reads (row 4) and via the probe of the followed
      // slot, which consumes the slot's `followRef` template once, while
      // STANDALONE slot observations (no covering trace) consume in full
      // (row 3, the SC-8 closures). Without this, every traversal hop through a stamped
      // container smears the container's J onto whatever the transaction
      // writes — re-importing the pointwise smear the S16 substrate
      // removed (measured: the phase-B pointwise map suite). The
      // `machinery` arm is the same boundary for the wiring reads no trace
      // covers: op instantiation, dependency seeding, result plumbing and
      // coordinator scaffolding read plumbing containers' child paths
      // (slot scalars, `length`, alias shells) as scaffolding, and letting
      // those standalone-shaped reads consume templates smeared one
      // reconcile's J into the next op's action chain — what kept the
      // generic mint route off in Stage A (the SC-8 remainder). Marked
      // reads keep every OTHER consumption (link entries, concrete
      // structure/derived) — byte-identical to their pre-template
      // behavior, so the exclusion cannot under-taint relative to main.
      //
      // The `probedSlot` arm is of another kind: it says what a pointer
      // observation is about. A probe keeps the templates at its slot and
      // drops the runtime-minted ones beneath it. It asks which reference
      // sits at ONE slot, and a template beneath labels which reference sits
      // at a child. Read at the sigil's path, a probe of a container matches
      // the container's own child template through the sigil key, as though
      // "/" were a child, and in the atomic layout, where the probe reads the
      // slot itself, recursion reaches it too. `Cell.set` probes the root of
      // the store it writes, so without this arm a writer of a store created
      // under a label carries that label onto every document it writes.
      //
      // The arm takes nothing from a reader of the children. Following a
      // child's slot consumes the template there through the probe of that
      // slot, reading a child's content or existence consumes the
      // `value`/`shape` twins, and a probe of a child's own slot consumes the
      // template there. Declared entries are the schema's policy and stay
      // consumed: a declared `observes:"followRef"` entry has no twin, and
      // this probe is what reaches it when a reader takes a whole
      // container's references.
      //
      // A probe of a slot that holds a reference drops the link entries
      // beneath the slot as well. The document has no position there, so
      // such an entry labels a position of the target, which the target
      // labels itself and a dereference consumes there: a reference-identity
      // read consumes no observation of the target (§4.6.3), and a copy of
      // the target's labels is no part of the reference's own (§8.2.5). A
      // link write persists none, but a stored envelope can hold them, as
      // copies of the target's labels. The link entry at the slot, which
      // carries such an envelope's restrictions on the reference itself,
      // stays consumed (§18.7).
      //
      // Whether the slot holds a reference is asked of the state the stored
      // envelope describes, the one before this transaction, so a
      // transaction that takes the reference and then writes the slot, as a
      // conditional re-pointing does, drops them too.
      const probedSlot = observation.shape === "followRef"
        ? probedSlotPath(logicalPath)
        : undefined;
      let holdsReferenceMemo: boolean | undefined;
      const holdsReference = (slot: readonly string[]): boolean =>
        holdsReferenceMemo ??= heldReferenceBefore({ space, id, scope }, slot);
      const excludesTemplates = observation.coveredByTrace ||
        observation.machinery ||
        ownedContainers !== undefined || probedSlot !== undefined;
      const labelKey = stringTupleKey([
        observation.shape,
        String(observation.nonRecursive === true),
        String(observation.coveredByTrace || observation.machinery),
        String(observation.declaredOnward !== undefined),
        encodePointer(logicalPath),
      ]);
      let label = document.labels.get(labelKey);
      if (!document.labels.has(labelKey)) {
        const exclusion = excludesTemplates
          ? {
            excludeEntry: (entry: LabelMapEntry) =>
              ((observation.coveredByTrace || observation.machinery) &&
                isRuntimeMintedTemplate({
                  origin: entry.origin,
                  path: canonicalizeLogicalPath(entry.path),
                })) ||
              (ownedContainers !== undefined &&
                isReplacedMembershipEntry(entry, ownedContainers)) ||
              (probedSlot !== undefined &&
                (isRuntimeTemplateBeneath(entry, probedSlot) ||
                  (isLinkEntryBeneath(entry, probedSlot) &&
                    holdsReference(probedSlot)))),
          }
          : {};
        const entries = document.metadata === undefined
          ? undefined
          : consumedEntriesForRead(
            document.metadata,
            logicalPath,
            {
              nonRecursive: observation.nonRecursive,
              consumes: observation.shape,
              ...exclusion,
            },
            index,
          );
        label = entries === undefined ? undefined : labelForConsumedEntries(
          entries,
          logicalPath,
          observation.nonRecursive,
        );
        document.labels.set(labelKey, label);
        // For a read declared onward, the entries it consumed at the slots.
        let slotEntries: readonly LabelMapEntry[] | undefined;
        if (sourceSteps !== undefined && entries !== undefined) {
          document.joined.set(labelKey, entries);
        }
        if (observation.declaredOnward !== undefined && entries !== undefined) {
          // The split a read declared onward is routed by, below: what the
          // read resolves to AT its own path — the entries at the path and
          // the ancestors that cover it, replace-down per component, as a
          // shallow read there would consume — and what it consumed below,
          // at the slots.
          const depth = logicalPath.length;
          document.labels.set(
            `${labelKey}#node`,
            labelForConsumedEntries(entries, logicalPath, true),
          );
          // What the read consumed at the slots: the entries below the
          // path, and the covering entries at or above it, which label the
          // items too (§4.6.3 replace-down) — but not the membership's own
          // class entries at the path (`shape`, `enumerate`), which are
          // about the set and resolve at their exact path alone.
          const below = entries.filter((entry) => {
            if (canonicalizeLogicalPath(entry.path).length > depth) {
              return true;
            }
            const entryClass = entryObservationClass(entry);
            return entryClass !== "shape" && entryClass !== "enumerate";
          });
          document.labels.set(
            `${labelKey}#below`,
            labelForConsumedEntries(
              below,
              logicalPath,
              observation.nonRecursive,
            ),
          );
          if (sourceSteps !== undefined) {
            document.joined.set(labelKey, below);
          }
          slotEntries = below;
        }
        // A shallow content read's locations are resolved over what a value
        // read of them would consume; see `observationInputWitnesses`. So are
        // those of a probe of a slot that holds no reference: what it finds
        // there is the value stored at the slot, whose writer the value stamp
        // records. A probe of a slot holding a reference, or of one whose
        // value as read is not known, keeps its own entries: the pointer at a
        // slot is labeled by the link write that put it there, which carries
        // no `TransformedBy`, so a reference still retains no witness.
        const observationEvidence = () => {
          const read = probedSlot === undefined
            ? undefined
            : valueAsRead({ space, id, scope }, probedSlot);
          const at = observation.shape === "shape"
            ? logicalPath
            : read !== undefined && !isPrimitiveCellLink(read.value)
            ? probedSlot
            : undefined;
          return at === undefined ? undefined : consumedEntriesForRead(
            document.metadata!,
            at,
            { nonRecursive: true, consumes: "value", ...exclusion },
            indexFor("value"),
          );
        };
        // A read that stops at a container observes its membership: for a
        // list, how long it is. The length is a value of its own, stamped by
        // whoever last changed it, and nothing else the read consumes says
        // who that was. Its value stamps are a location of the read, both
        // for the input witnesses and for exchange, so that neither a
        // witness nor a release survives a list other code truncated. A
        // record's key named `length` is read the same way, which can only
        // withhold. Resolved on first use.
        let lengthEntriesMemo: readonly LabelMapEntry[] | undefined;
        const lengthPath = [...logicalPath, "length"];
        const lengthEntries = (): readonly LabelMapEntry[] => {
          if (lengthEntriesMemo !== undefined) return lengthEntriesMemo;
          // A recursive read consumed the length's entries already; what
          // reaches its declared target is its node alone, so they are a
          // location of that node too.
          lengthEntriesMemo = (document.metadata === undefined ||
              observation.shape === "followRef"
            ? []
            : observation.nonRecursive === true
            ? consumedEntriesForRead(
              document.metadata,
              lengthPath,
              { nonRecursive: true, consumes: "value", ...exclusion },
              indexFor("value"),
            )
            : entries ?? []).filter((entry) =>
              pathKey(entry.path) === pathKey(lengthPath)
            );
          return lengthEntriesMemo;
        };
        const membership = (): readonly ConsumedLocation[] =>
          lengthEntries().length === 0
            ? []
            : consumedLocations(key, lengthEntries(), lengthPath, true);
        // What joins of this observation, exchanged where it was observed.
        // A read declared onward joins what it consumed at the slots; what
        // it consumed at its own path lands on the target it names, and is
        // exchanged the same way, as a shallow read there. The evidence is
        // the input witnesses': a shallow read observes a function of the
        // value stored at its node, and the shape class it consumes holds
        // no integrity of its own.
        const joinedEntries = entries === undefined
          ? undefined
          : observation.declaredOnward !== undefined
          ? slotEntries
          : entries;
        const joinedClauses = (observation.declaredOnward !== undefined
          ? document.labels.get(`${labelKey}#below`)
          : label)?.confidentiality ?? [];
        if (joinedEntries !== undefined && joinedClauses.length > 0) {
          document.exchanged.set(
            labelKey,
            exchangedAtObservation(
              key,
              space,
              joinedClauses,
              joinedEntries,
              logicalPath,
              observation.nonRecursive,
              observationEvidence,
              membership,
            ),
          );
        }
        const nodeClauses = document.labels.get(`${labelKey}#node`)
          ?.confidentiality ?? [];
        if (entries !== undefined && nodeClauses.length > 0) {
          document.exchanged.set(
            `${labelKey}#node`,
            exchangedAtObservation(
              key,
              space,
              nodeClauses,
              entries,
              logicalPath,
              true,
              observationEvidence,
              membership,
            ),
          );
        }
        // Computed on first use, since a followed slot's probe never uses it
        // and resolving a probe's evidence may read the slot's value.
        let computed: { witnesses: CfcAtom[] | undefined } | undefined;
        document.witnesses.set(labelKey, () => {
          computed ??= {
            // Skipped once the meet is empty, which no later observation
            // can refill.
            witnesses: entries === undefined || identity === undefined ||
                inputWitnesses?.length === 0 ||
                !entries.some((entry) =>
                  (entry.label.confidentiality?.length ?? 0) > 0
                )
              ? undefined
              : observationInputWitnesses(
                entries,
                logicalPath,
                observation.nonRecursive,
                observationEvidence(),
              ),
          };
          return computed.witnesses;
        });
        // The membership a read that stops at a container observes is a
        // location of its input witnesses (see `lengthEntries`).
        const lengthWitnesses = observation.nonRecursive !== true ||
            identity === undefined || inputWitnesses?.length === 0 ||
            lengthEntries().length === 0
          ? undefined
          : observationInputWitnesses(lengthEntries(), lengthPath, true);
        document.witnesses.set(`${labelKey}#length`, () =>
          lengthWitnesses);
      }
      // Every observation counts toward the input witnesses, `followRef`
      // included: which reference sits at a slot is information the
      // transformation consumed, and a pointer the endorsed writer did not
      // write must not pass as its input.
      //
      // The probe of a followed slot is the exception, because the reference
      // is counted where it is followed: what a followed reference witnesses
      // is read off the value stamps at its slot, below
      // (`followedReferenceWitnesses`). A followed slot whose own label is
      // confidential is counted there even when its target is public.
      if (!observation.followedSlot) {
        noteInputWitnesses(document.witnesses.get(labelKey)?.());
        noteInputWitnesses(document.witnesses.get(`${labelKey}#length`)?.());
      } else if (label?.confidentiality?.length) {
        confidentialFollowedSlots.add(
          stringTupleKey([key, pathKey(probedSlotPath(logicalPath))]),
        );
      }
      // Any observation with label CONTENT marks its space as a label
      // contributor. Deliberately over-approximate for integrity (an
      // observation whose hereditary atoms all meet away still marks its
      // space): the join does not attribute surviving atoms to sources, so
      // ambiguity fails toward protection (inv-12 Stage 1).
      if (
        labeledSpaces !== undefined && label !== undefined &&
        ((label.confidentiality?.length ?? 0) > 0 ||
          (label.integrity?.length ?? 0) > 0)
      ) {
        labeledSpaces.add(space);
      }
      // A read declared onward charges what it consumed AT its own path —
      // the membership — where its reader declares it
      // (`declaredOnwardRead`), which is answered as `declaredOnward` and
      // kept out of the join. What it consumed at the slots is per-item:
      // each item's shape, the reference scalar materialized there (the
      // reference-valued-children rule, spec §4.6.3), which a child is set
      // up from, so it joins like any content read's. The read's integrity
      // meets below like any content read's.
      // SPEC-PENDING https://github.com/commonfabric/specs/pull/85
      // A child set up from this read carries less than §8.5.4.3 as written
      // gives it (the whole journal, enumeration included), and the
      // container's membership stamp is what lands it. Lands ahead of the
      // ruling by the CFC owner's decision; the marker goes when the ruling
      // merges and the snapshot is re-pinned.
      if (observation.declaredOnward !== undefined) {
        const node = document.labels.get(`${labelKey}#node`);
        if (node?.confidentiality?.length) {
          const target = observation.declaredOnward;
          const at = declaredOnwardKey(target);
          let onward = declaredAtomsAt.get(at);
          if (onward === undefined) {
            onward = { target, atoms: [] };
            declaredAtomsAt.set(at, onward);
          }
          for (
            const atom of document.exchanged.get(`${labelKey}#node`) ??
              node.confidentiality
          ) {
            declaredAtoms.push(atom);
            onward.atoms.push(atom);
          }
        }
      }
      const joined = observation.declaredOnward !== undefined
        ? document.labels.get(`${labelKey}#below`)?.confidentiality
        : label?.confidentiality;
      if (joined?.length) {
        // What joins is the label as exchanged where it was observed. The
        // bookkeeping below, and the input witnesses above, go by the label
        // as read: a location whose clause a rule released is still a
        // confidential input of this transformation.
        for (const atom of document.exchanged.get(labelKey) ?? joined) {
          atoms.push(atom);
        }
        if (sourceSteps !== undefined && !document.sourced.has(labelKey)) {
          document.sourced.add(labelKey);
          const consumed = document.joined.get(labelKey) ?? [];
          const read = { space, id, scope, path: logicalPath } as CfcAddress;
          const nonRecursive = observation.nonRecursive;
          sourceSteps.push((note) => {
            for (
              const entry of entriesForConsumedLabel(
                consumed,
                logicalPath,
                nonRecursive,
              )
            ) {
              const labelPath = canonicalizeLogicalPath(entry.path);
              for (const atom of entry.label.confidentiality ?? []) {
                note(atom, read, labelPath);
              }
            }
          });
        }
        let reads = confidentialReads.get(key);
        if (reads === undefined) {
          reads = [];
          confidentialReads.set(key, reads);
        }
        reads.push({
          path: logicalPath,
          recursive: observation.shape !== "shape" &&
            observation.nonRecursive !== true,
        });
      }
      // followRef observations contribute confidentiality only. The
      // hereditary meet quantifies over the transformation's CONTENT inputs
      // (§8.9.3 derives certification for what the tx computed from);
      // pointer-topology observations are transport, whose integrity
      // evidence is the value stamp at the followed slot, taken above.
      // Letting them into the meet would empty it on every terminal
      // resolution probe (probes rarely resolve a label), silently ending
      // TransformedBy/PolicyCertified propagation everywhere.
      if (observation.shape === "followRef") {
        return false;
      }
      const hereditary = (label?.integrity ?? []).filter((atom) =>
        atomPropagationClass(atom) === "hereditary"
      );
      hereditaryMeet = hereditaryMeet === undefined
        ? [...hereditary]
        : hereditaryMeet.filter((kept) =>
          hereditary.some((atom) => deepEqual(atom, kept))
        );
      return false;
    },
    { journalBefore: options?.journalBefore },
  );
  // Label-metadata observations (inv-12 Stage 2, the SC-6 revisit): the
  // introspection surface's explicit records join the derivation with their
  // §4.6.4.2 population-rule labels. Confidentiality only, like followRef
  // observations above: observing label METADATA is not consuming content,
  // so it must neither seed nor empty the hereditary integrity meet. The
  // observation's space counts as a label contributor for the Stage 1
  // cross-space predicate — a foreign doc's metadata observed here makes the
  // stamped entry representation-eligible, same posture as a foreign labeled
  // read.
  for (const observation of tx.getCfcState().labelMetadataObservations) {
    noteLabelSource(observation.target, "application/json");
    if (observation.confidentiality.length === 0) continue;
    labeledSpaces?.add(observation.target.space);
    for (const atom of observation.confidentiality) atoms.push(atom);
    sourceSteps?.push((note) => {
      for (const atom of observation.confidentiality) {
        note(atom, observation.target, observation.target.path);
      }
    });
    // The input-witness meet is not the hereditary one: it quantifies over
    // every confidential input, so a confidential input that carries no
    // evidence, as label metadata does not, empties it
    // (docs/specs/cfc-transformed-by-input-witnesses.md).
    noteInputWitnesses([]);
  }
  for (
    const observation of tx.getCfcState().externalContentObservations ?? []
  ) {
    labelWithoutDocument = true;
    if (
      labeledSpaces !== undefined &&
      ((observation.flow.confidentiality?.length ?? 0) > 0 ||
        (observation.flow.integrity?.length ?? 0) > 0)
    ) {
      for (const space of observation.labeledSpaces) labeledSpaces.add(space);
    }
    for (const atom of observation.flow.confidentiality ?? []) {
      atoms.push(atom);
    }
    // `observation.flow` is itself a flow join, whose integrity is a meet
    // over what the content consumed, so it overstates no input.
    if ((observation.flow.confidentiality?.length ?? 0) > 0) {
      noteInputWitnesses(retainedInputWitnesses(observation.flow.integrity));
      // The receipt names the reads that carried what the content's reads
      // consumed, counted as the egress collector counts them, and not the
      // reads its own flow join took each clause from. Of those, the ones
      // carrying a clause of the flow are named for it.
      const flowed = observation.flow.confidentiality!;
      sourceSteps?.push((note) => {
        for (const source of observation.sources) {
          if (flowed.some((atom) => deepEqual(atom, source.atom))) {
            note(source.atom, source.read, source.labelPath);
          }
        }
      });
    }
    const hereditary = (observation.flow.integrity ?? []).filter((atom) =>
      atomPropagationClass(atom) === "hereditary"
    );
    hereditaryMeet = hereditaryMeet === undefined
      ? [...hereditary]
      : hereditaryMeet.filter((kept) =>
        hereditary.some((atom) => deepEqual(atom, kept))
      );
  }
  // A reference a transformation observed and followed to confidential
  // content is an input location of its own: the slot holding it decided
  // what was read. It counts whether or not the slot is itself labeled, and
  // so does a reference whose target is such a slot. A write redirect counts
  // like any other reference: pattern code can store one as data, and a
  // read follows it as it follows any other. Nothing here applies to a
  // transformation that read nothing confidential.
  if (
    identity !== undefined && inputWitnesses?.length !== 0 &&
    confidentialReads.size > 0
  ) {
    const docKey = (address: Omit<CfcAddress, "path">) =>
      targetKey({
        space: address.space,
        id: address.id as URI,
        scope: normalizeCellScope(address.scope),
      });
    type ObservedLocation = typeof observedLocations extends
      Map<string, infer V> ? V : never;
    const references: { slot: ObservedLocation; target: CfcAddress }[] = [];
    // A shallow read observed the value at its path; a recursive one, every
    // value beneath it, each reference among them included.
    const collect = (
      location: ObservedLocation,
      value: unknown,
      path: readonly string[],
    ): void => {
      if (isPrimitiveCellLink(value)) {
        const link = parseLink(value, { ...location, path: [] });
        references.push({
          slot: { ...location, path },
          target: {
            space: link.space,
            id: link.id,
            scope: normalizeCellScope(link.scope),
            path: canonicalizeLogicalPath(link.path),
          },
        });
        return;
      }
      if (!location.recursive) return;
      if (Array.isArray(value)) {
        value.forEach((member, index) =>
          collect(location, member, [...path, String(index)])
        );
      } else if (isWalkableObjectOrArray(value)) {
        for (const [member, nested] of Object.entries(value)) {
          collect(location, nested, [...path, member]);
        }
      }
    };
    for (const location of observedLocations.values()) {
      collect(
        location,
        tx.readValueOrThrow(location, { meta: INTERNAL_VERIFIER_META }),
        location.path,
      );
    }
    // The observation that observed a location registered its document.
    const metadataOf = (location: ObservedLocation) =>
      metadataByDoc.get(docKey(location))!.metadata;
    // A slot whose stamp the envelope does not place witnesses nothing,
    // whether its reference is followed or only observed: the stamp does
    // not say which reference it describes.
    for (const { slot } of references) {
      const metadata = metadataOf(slot);
      if (
        metadata !== undefined &&
        slotStampPlacementUnknown(metadata, slot.path)
      ) {
        noteInputWitnesses([]);
        break;
      }
    }
    const readsConfidentially = (target: CfcAddress): boolean =>
      (confidentialReads.get(docKey(target)) ?? []).some((read) =>
        isPrefix(target.path, read.path) ||
        (read.recursive && isPrefix(read.path, target.path))
      );
    // A worklist over the references by the document each names, so a
    // chain of references is walked once rather than once per link.
    type Reference = (typeof references)[number];
    const byTargetDoc = new Map<string, Reference[]>();
    for (const reference of references) {
      const key = docKey(reference.target);
      const named = byTargetDoc.get(key);
      if (named === undefined) byTargetDoc.set(key, [reference]);
      else named.push(reference);
    }
    const followed = new Set<Reference>();
    const pending: Reference[] = [];
    const unaccounted = new Set(confidentialFollowedSlots);
    for (const reference of references) {
      const slotKey = stringTupleKey([
        docKey(reference.slot),
        pathKey(reference.slot.path),
      ]);
      const confidentialSlot = confidentialFollowedSlots.has(slotKey);
      unaccounted.delete(slotKey);
      if (confidentialSlot || readsConfidentially(reference.target)) {
        followed.add(reference);
        pending.push(reference);
      }
    }
    // A confidential followed slot no content read observed has no value
    // stamp to be read off, so it witnesses nothing.
    if (unaccounted.size > 0) noteInputWitnesses([]);
    while (pending.length > 0) {
      const next = pending.pop()!;
      for (const reference of byTargetDoc.get(docKey(next.slot)) ?? []) {
        if (
          !followed.has(reference) &&
          isPrefix(reference.target.path, next.slot.path)
        ) {
          followed.add(reference);
          pending.push(reference);
        }
      }
    }
    for (const { slot } of followed) {
      const metadata = metadataOf(slot);
      noteInputWitnesses(followedReferenceWitnesses(metadata, slot.path));
      if (inputWitnesses?.length === 0) break;
    }
  }
  const confidentiality = uniqueCfcAtoms(atoms);
  const integrity: CfcAtom[] = [...(hereditaryMeet ?? [])];
  // Derivation provenance (§8.9.3 TransformedBy): the identity that wrote,
  // and the input witnesses retained beside it (`input-witness.ts`). The
  // flow join is one per-tx label stamped on every written doc, so the
  // identity must hold for the whole tx: minted only when every
  // non-privileged write was authored under the same defined identity (a
  // served event's processed claim, the runtime's write and outside the
  // stamp, is not one of them),
  // captured at write time (see `CfcTxState.writeIdentity`) — not whichever
  // identity is current at prepare, which a later run in the same tx may
  // have changed and which an unattributed write must not borrow. Ambiguity
  // omits the atoms (fail-safe under-claim). Minted only alongside an entry
  // that exists anyway; runtime-minted (schema-forgery gated).
  if (
    identity !== undefined &&
    (confidentiality.length > 0 || integrity.length > 0)
  ) {
    for (const atom of mintTransformedBy(identity, inputWitnesses)) {
      integrity.push(atom);
    }
  }
  if (labelWithoutDocument) labelSources = undefined;
  let sources: readonly ConsumedAtomSource[] | undefined;
  return {
    declaredOnward: uniqueCfcAtoms(declaredAtoms),
    declaredOnwardAt: new Map(
      [...declaredAtomsAt].map(([at, onward]) => [at, {
        target: onward.target,
        confidentiality: uniqueCfcAtoms(onward.atoms),
      }]),
    ),
    confidentiality,
    integrity: uniqueCfcAtoms(integrity),
    ...(labeledSpaces !== undefined ? { labeledSpaces } : {}),
    ...(options?.collectLabelSources === true
      ? { labelSources: labelSources && [...labelSources.values()] }
      : {}),
    ...(sourceSteps !== undefined
      ? {
        sources: () => {
          if (sources === undefined) {
            const collected = consumedAtomSources();
            for (const step of sourceSteps) step(collected.note);
            sources = collected.sources;
          }
          return sources;
        },
      }
      : {}),
  };
};

/**
 * Cheap relevance trigger for the flow-labels dial: true when the
 * transaction observed any labeled document or wrote into one. Used by the
 * commit gate / prepare chokepoint to auto-mark relevance, so flow-label
 * derivation does not depend on callers remembering `markCfcRelevant`.
 */
export const flowLabelWorkExists = (
  tx: IExtendedStorageTransaction,
): boolean => {
  // Metadata minted by this transaction itself (raw `["cfc"]` seeding, or a
  // prior prepare pass) must not make the transaction flow-relevant: flow
  // labels exist to catch flows over *pre-existing* labels, and self-minted
  // metadata writes are either the CFC machinery's own or the raw-seed test
  // idiom. The raw-write surface itself is the S18 chokepoint seam, not a
  // relevance question.
  const selfMintedDocs = new Set<string>();
  for (const space of getTransactionWrittenSpaces(tx)) {
    for (const write of tx.getWriteDetails?.(space) ?? []) {
      // Either a direct `["cfc"]` write or a whole-envelope root write whose
      // value embeds a `cfc` record (the raw-seed idiom). A write whose final
      // value equals its value before the transaction minted nothing, so the
      // metadata it touched is still the pre-existing kind. That includes one
      // that changed only whether an `undefined` slot is present: such a slot
      // holds no label, and counting the document self-minted would only hide
      // the entries it already had.
      if (
        (write.address.path[0] === "cfc" ||
          (write.address.path.length === 0 && isObjectOrArray(write.value) &&
            isObjectOrArray((write.value as { cfc?: unknown }).cfc))) &&
        !fabricAwareEqual(write.value, write.previousValue)
      ) {
        selfMintedDocs.add(targetKey({
          space: write.address.space,
          id: write.address.id,
          scope: normalizeCellScope(write.address.scope),
        }));
      }
    }
  }
  const entriesByDoc = new Map<
    string,
    {
      any: boolean;
      entries: readonly LabelMapEntry[];
      consumed: Map<ReadObservationShape, boolean>;
    }
  >();
  const docEntries = (
    space: MemorySpace,
    id: URI,
    scope: ReturnType<typeof normalizeCellScope>,
    type: MediaType,
  ) => {
    const key = targetKey({ space, id, scope });
    let known = entriesByDoc.get(key);
    if (known === undefined) {
      if (selfMintedDocs.has(key)) {
        known = { any: false, entries: [], consumed: new Map() };
      } else {
        const entries =
          storedMetadataFor(tx, space, id, scope, type)?.labelMap.entries ??
            [];
        known = { any: entries.length > 0, entries, consumed: new Map() };
      }
      entriesByDoc.set(key, known);
    }
    return known;
  };
  // Read side mirrors the J derivation's class selection: an entry makes a
  // tx relevant only when a read class the tx performed consumes it. A doc
  // holding only link-origin (implicit followRef) entries is relevant to a
  // standalone probe read — the SC-8 consumption — but still not to
  // value/shape reads.
  if (
    forEachFlowObservation(
      tx,
      (space, id, scope, type, _logicalPath, observation) => {
        const document = docEntries(space, id, scope, type);
        let consumed = document.consumed.get(observation.shape);
        if (consumed === undefined) {
          consumed = document.entries.some((entry) =>
            readConsumesEntry(observation.shape, entry)
          );
          document.consumed.set(observation.shape, consumed);
        }
        return consumed;
      },
    )
  ) {
    return true;
  }
  // Write side keeps any-entry sensitivity: overwriting a link-labeled path
  // must run the flow stage to clear/replace the per-value components.
  for (const [, target] of valueWriteTargets(tx)) {
    if (docEntries(target.space, target.id, target.scope, target.type).any) {
      return true;
    }
  }
  return false;
};

/**
 * Relevance trigger for the per-sink confidentiality ceiling (audit item 21):
 * true when the transaction recorded a sink-request write-policy input whose
 * sink declares a ceiling. Used by the commit chokepoint to auto-mark
 * relevance, the same way `flowLabelWorkExists` does for the flow dial.
 *
 * Without this, a request assembled from a value pulled through a schema-less
 * link never marks the transaction relevant: the materializing read carries no
 * `ifc` schema and the read target's stored metadata is not consulted on that
 * read path, so nothing calls `markCfcRelevant`. The transaction then commits
 * without `prepareCfc`, and `verifySinkRequestCeilings` (which only runs inside
 * `prepareBoundaryCommit`) never gates the egress — the request leaves carrying
 * confidentiality outside the ceiling. Tying relevance to the egress act itself
 * closes that gap regardless of how the request's inputs were read: the same
 * transaction's consumed reads still supply the confidentiality the ceiling is
 * checked against (§5.2.1 / §7.3-7.5 egress gate).
 */
export const gatedSinkRequestExists = (
  tx: IExtendedStorageTransaction,
): boolean => {
  const state = tx.getCfcState();
  const ceilings = state.sinkMaxConfidentiality;
  if (ceilings === undefined) {
    return false;
  }
  return state.writePolicyInputs.some((input) =>
    input.kind === "sink-request" && ceilings[input.sink] !== undefined
  );
};

const linkWritePolicyOnlySchema = (
  schema: CfcDeclaringSchema,
  path: readonly string[],
): JSONSchemaObj => {
  if (!path.includes("*")) return { ifc: { ...schema.ifc } };
  const { integrity: _integrity, ...ifc } = schema.ifc;
  return Object.keys(ifc).length === 0 ? {} : { ifc };
};

const schemaClaimsForLinkWrites = (
  schema: JSONSchema,
  inputs: readonly LinkWritePolicyInput[],
): JSONSchema => {
  let result: JSONSchema | undefined;
  const targetPaths = new PathPrefixIndex();
  for (const input of inputs) {
    targetPaths.add(canonicalizeLogicalPath(input.target.path));
  }
  for (const entry of cfcSchemaEntries(schema)) {
    if (!targetPaths.overlaps(entry.path)) {
      continue;
    }
    // A claim inside an `anyOf` or `oneOf` branch holds for the values that
    // branch matches, which a reference slot does not show; the value's own
    // write, in the document the reference reaches, is where that branch is
    // selected and its claim checked. Overlaying it here unconditionally
    // would make every branch a carrier, which the merge refuses.
    if (entry.conditional === true) {
      continue;
    }
    const policySchema = linkWritePolicyOnlySchema(entry.schema, entry.path);
    if (Object.keys(policySchema).length === 0) continue;
    const envelope = schemaEnvelopeForTargetPath(
      policySchema,
      entry.path,
    );
    result = result === undefined
      ? envelope
      : mergeCfcSchemaEnvelopes(result, envelope);
  }
  return result ?? {};
};

// The consumption class an authored schema declares for its ifc label (C5).
// Only the four class values count; anything else (including absence) is
// covering — the over-taint direction, so a typo'd class can only widen
// consumption, never narrow it (fail-safe).
const declaredObservesClass = (
  schema: JSONSchema,
): LabelObservationClass | undefined => {
  const observes = isObjectOrArray(schema) && isObjectOrArray(schema.ifc)
    ? (schema.ifc as { observes?: unknown }).observes
    : undefined;
  return observes === "value" || observes === "shape" ||
      observes === "enumerate" || observes === "followRef"
    ? observes
    : undefined;
};

/** The `ifc` keys the specification types as lists of atoms or clauses. */
const LABEL_LIST_KEYS = [
  "confidentiality",
  "integrity",
  "addIntegrity",
  "requiredIntegrity",
  "maxConfidentiality",
] as const;

const unsupportedTrustSensitiveReason = (
  schema: CfcDeclaringSchema,
  path: readonly string[],
): string | undefined => {
  // Claims the runner does not implement. A write to a path declaring one must
  // fail closed rather than be silently ignored (and dropped by schema-merge),
  // which would give an author no enforcement and no error (audit S10).
  const unsupportedKeys = [
    "collection",
    "opaque",
    "passThrough",
    "recomposeProjections",
    "combinedFrom",
    "combinationType",
    "transformation",
    "addedIntegrity",
  ] as const;
  const ifc = schema.ifc as Record<string, unknown>;
  for (const key of unsupportedKeys) {
    if (ifc[key] !== undefined) {
      return `unsupported trust-sensitive claim ${key} at /${path.join("/")}`;
    }
  }
  if (
    ifc.writePolicyAnyOf !== undefined &&
    !isWellFormedWritePolicyAnyOf(ifc)
  ) {
    return `malformed writePolicyAnyOf at /${path.join("/")}`;
  }
  // A label list declared as anything but a list is malformed (§4.2.1, §8.8).
  // Its readers skip what is not a list, so it would be enforced as no label,
  // no floor, or no ceiling, or crash the commit; a malformed declaration
  // fails here instead (§8.10.3).
  for (const key of LABEL_LIST_KEYS) {
    if (ifc[key] !== undefined && !Array.isArray(ifc[key])) {
      return `malformed ${key} at /${path.join("/")}`;
    }
  }
  const malformedRequirement = malformedUiContractRequirement(ifc.uiContract);
  if (malformedRequirement !== undefined) {
    return `malformed uiContract.${malformedRequirement} at /${path.join("/")}`;
  }
  const contracts = [
    ifc.uiContract,
    ...(Array.isArray(ifc.writePolicyAnyOf)
      ? ifc.writePolicyAnyOf.map((policy) =>
        isObjectNotArray(policy) ? policy.uiContract : undefined
      )
      : []),
  ];
  if (contracts.some(requiresUnmatchableEventIntegrity)) {
    return `unsupported trust-sensitive claim uiContract.requiredEventIntegrity ` +
      `holding an atom that is not a string at /${path.join("/")}`;
  }
  return undefined;
};

/**
 * The trust requirement that `contract`, a UI contract as a schema declares
 * it, writes in a form its parse (`uiContractFromSchema()`) drops, or
 * `undefined` where the parse keeps every one. The parse keeps a
 * `trustedPattern` only as a nonempty string and a `requiredEventIntegrity`
 * only as a list, so a requirement written otherwise would be enforced as
 * none.
 */
const malformedUiContractRequirement = (
  contract: unknown,
): "trustedPattern" | "requiredEventIntegrity" | undefined => {
  if (!isObjectNotArray(contract)) return undefined;
  if (
    contract.trustedPattern !== undefined &&
    (typeof contract.trustedPattern !== "string" ||
      contract.trustedPattern === "")
  ) {
    return "trustedPattern";
  }
  if (
    contract.requiredEventIntegrity !== undefined &&
    !Array.isArray(contract.requiredEventIntegrity)
  ) {
    return "requiredEventIntegrity";
  }
  return undefined;
};

/**
 * Whether `contract`, a UI contract as a schema declares it, requires an
 * event-integrity atom that is not a string. The specification writes such
 * atoms (§8.15), but renderer-attested event integrity is a list of strings
 * and the parse keeps only string atoms, so the requirement would be dropped;
 * a write it governs is refused instead, as an unsupported claim.
 */
const requiresUnmatchableEventIntegrity = (contract: unknown): boolean =>
  isObjectNotArray(contract) &&
  Array.isArray(contract.requiredEventIntegrity) &&
  contract.requiredEventIntegrity.some((atom) => typeof atom !== "string");

/**
 * Whether the `writePolicyAnyOf` that `ifc` declares is one this runner
 * enforces: a nonempty list of alternatives, each a writer claim with at most a
 * UI contract that parses beside it, its trust requirements written in the
 * form the parse keeps, and no writer or contract of the
 * position's own beside the list, which would leave unclear which of the two
 * governs.
 */
const isWellFormedWritePolicyAnyOf = (ifc: Record<string, unknown>) => {
  const alternatives = ifc.writePolicyAnyOf;
  return Array.isArray(alternatives) && alternatives.length > 0 &&
    ifc.writeAuthorizedBy === undefined && ifc.uiContract === undefined &&
    alternatives.every((policy) =>
      isObjectNotArray(policy) && policy.writeAuthorizedBy !== undefined &&
      Object.keys(policy).every((key) =>
        key === "writeAuthorizedBy" || key === "uiContract"
      ) &&
      (policy.uiContract === undefined ||
        (uiContractFromSchema({ ifc: policy } as JSONSchema) !== undefined &&
          malformedUiContractRequirement(policy.uiContract) === undefined))
    );
};

// FORBIDDEN_OR_CLAUSE_ALTERNATIVE_TYPES (the §3.1.8 principal-like
// discipline) moved to clause.ts — it is now shared with the grant-audience
// validation in grants.ts (§8.12.7 route 2a), which enforces the same
// rejection on grant audience entries at write time.
const disallowedAuthoredClauseReason = (
  schema: CfcDeclaringSchema,
  path: readonly string[],
): string | undefined => {
  const confidentiality = (schema.ifc as Record<string, unknown>)
    .confidentiality;
  if (!Array.isArray(confidentiality)) {
    return undefined;
  }
  for (const clause of confidentiality) {
    if (!isOrClause(clause)) {
      continue;
    }
    for (const alternative of clauseAlternatives(clause)) {
      if (
        isObjectOrArray(alternative) && typeof alternative.type === "string" &&
        FORBIDDEN_OR_CLAUSE_ALTERNATIVE_TYPES.has(alternative.type)
      ) {
        return `authored OR-clause alternative of type ${alternative.type} ` +
          `is not permitted at /${path.join("/")} (spec §3.1.8: alternatives ` +
          `must be principal-like; Expires/Caveat forbidden as alternatives)`;
      }
    }
  }
  return undefined;
};

const exactCopySourcePath = (
  schema: CfcDeclaringSchema,
): readonly string[] | undefined =>
  claimPathToLogicalPath(schema.ifc.exactCopyOf);

// §8.3 projection claims. The lowered authored form (`Projection` /
// `ProjectionOf` / `ProjectionPath` in @commonfabric/api/cfc) is
// `{ from, path }`: this entry's value is the field at JSON pointer `path`
// inside the structured value at logical path `from` of the SAME document
// (like `exactCopyOf`, cross-document claims are not expressible — a link at
// the source path compares as the link sigil and fails closed). Both
// pointers use the CanonicalPointer dialect: "/" is the root, segments are
// ~0/~1-escaped.
type ProjectionClaim = {
  // Logical path of the structured source value within the document.
  source: readonly string[];
  // Pointer segments of the projected field inside the source value.
  field: readonly string[];
};

const decodePointerSegment = (segment: string): string =>
  segment.replaceAll("~1", "/").replaceAll("~0", "~");

const parseCanonicalPointer = (
  pointer: unknown,
): readonly string[] | undefined => {
  if (typeof pointer !== "string" || !pointer.startsWith("/")) {
    return undefined;
  }
  if (pointer === "/") {
    return [];
  }
  return pointer.slice(1).split("/").map(decodePointerSegment);
};

// `undefined` = no claim on this schema; `"malformed"` = a claim is present
// but unparseable — the caller must fail closed (a schema arriving from
// storage or the wire is not typed; silently skipping verification would
// accept the claim unverified, audit S10's posture).
const projectionClaimSpec = (
  schema: JSONSchema,
): ProjectionClaim | "malformed" | undefined => {
  const ifc = isObjectOrArray(schema) && isObjectOrArray(schema.ifc)
    ? schema.ifc as { projection?: unknown }
    : undefined;
  const claim = ifc?.projection;
  if (claim === undefined) {
    return undefined;
  }
  if (!isObjectOrArray(claim)) {
    return "malformed";
  }
  const source = parseCanonicalPointer(claim.from);
  const field = parseCanonicalPointer(claim.path);
  if (source === undefined || field === undefined) {
    return "malformed";
  }
  return { source: canonicalizeLogicalPath(source), field };
};

// A schema-entry path (a `pathKey` — the canonical pointer encoding) parsed
// back to segments. Entry paths use "*" for array-item / record-value
// positions (`cfcSchemaEntries()`).
const entryPathFromKey = (key: string): readonly string[] =>
  key === "" ? [] : key.slice(1).split("/").map(decodePointerSegment);

// Does a schema-entry path cover a PREFIX of a concrete source path? "*"
// matches any concrete segment: an items-level label applies uniformly to
// every element, so treating it as covering a concrete index is exact — the
// exact-`Map.get` alternative silently DROPPED the items-level label for a
// concrete-element projection (fail-open label loss; review P1).
const entryPathCoversPrefix = (
  entryPath: readonly string[],
  source: readonly string[],
): boolean =>
  entryPath.length <= source.length &&
  entryPath.every((segment, i) => segment === "*" || segment === source[i]);

// §8.3.2 scoped-integrity carry for a verified projection claim: the
// projected field inherits the source's confidentiality in full (§8.3.1) and
// carries the source's integrity SCOPED to the projected pointer — the
// projection can never claim whole-object integrity (§8.3.4 goal 1), while
// checked recomposition (`recomposeProjections`) stays unsupported. Every
// source schema entry covering the projected location contributes, each
// scoped by the pointer of the projected field RELATIVE to that entry (a
// deeper source location makes a longer residual claim); the entry AT the
// projected location itself is an exact copy, so its atoms carry unscoped
// (§8.3.4's interop note: no `projection: "/"`). Dropped, fail-closed:
// - string atoms (no field to carry the scope binding),
// - provenance-class atoms (evidence about a specific event, boundary, or
//   environment — the propagation-class registry forbids any claim carrying
//   them onto an output; see atom-classes.ts),
// - atoms whose existing `scope` is not a record (cannot be extended).
// Like the `exactCopyOf` carry, the result feeds `derivePersistedLabel`,
// so `gateRuntimeMintedIntegrity` still strips runtime-minted evidence from
// non-builtin-authored writes downstream.
const projectedSourceLabel = (
  sourceEntryLabels: Map<string, IFCLabel>,
  claim: ProjectionClaim,
): IFCLabel => {
  const source = canonicalizeLogicalPath([...claim.source, ...claim.field]);
  const confidentiality: CfcConfClause[] = [];
  const integrity: CfcAtom[] = [];
  // Map insertion order is the schema-walk order (parents before children),
  // so contributions stay ordered ancestor-first along the source lineage.
  for (const [key, label] of sourceEntryLabels) {
    const entryPath = entryPathFromKey(key);
    if (!entryPathCoversPrefix(entryPath, source)) {
      continue;
    }
    for (const atom of label.confidentiality ?? []) confidentiality.push(atom);
    const relative = source.slice(entryPath.length);
    for (const atom of label.integrity ?? []) {
      if (relative.length === 0) {
        integrity.push(atom);
        continue;
      }
      if (
        !isObjectOrArray(atom) || atomPropagationClass(atom) === "provenance"
      ) {
        continue;
      }
      const scope = (atom as { scope?: unknown }).scope;
      if (scope !== undefined && !isObjectOrArray(scope)) {
        continue;
      }
      integrity.push({
        ...atom,
        scope: { ...(scope ?? {}), projection: encodePointer(relative) },
      });
    }
  }
  return {
    confidentiality: confidentiality.length > 0 ? confidentiality : undefined,
    integrity: integrity.length > 0 ? integrity : undefined,
  };
};

/**
 * The principals the stored envelope's declared label at `path`, or at the
 * nearest declared path above it, names in `represents-principal` claims: the
 * owners a field has, as the store records them.
 */
const representedPrincipalsAt = (
  stored: ReadableStoredCfcEnvelope,
  path: readonly string[],
): string[] => {
  if (stored.status !== "loaded") return [];
  const logicalPath = canonicalizeLogicalPath(path);
  let nearest: LabelMapEntry | undefined;
  for (const entry of stored.metadata.labelMap.entries) {
    if (
      (entry.origin === "declared" || entry.origin === undefined) &&
      isPrefix(entry.path, logicalPath) &&
      (nearest === undefined || nearest.path.length < entry.path.length)
    ) {
      nearest = entry;
    }
  }
  return [
    ...new Set(
      (nearest?.label.integrity ?? []).flatMap((atom) => {
        const subject = representsPrincipalSubject(atom);
        return subject === undefined ? [] : [subject];
      }),
    ),
  ];
};

/**
 * Whether the run on `tx` acts for no one on a serving runtime, so that a
 * claim or an owner binding resolved for it would name a principal it does not
 * act for. A run acts for the actor its serving loop stamps on it. A run of
 * the loop's own (`bookkeeping`) acts for the principal whose trust snapshot
 * the loop attached to it, such as the owner the space-root ensure resolves or
 * the parent of a start it defers, and for no one under the serving runtime's
 * ambient snapshot, which names the runtime itself. Any other run with no
 * stamped actor acts for no one whatever snapshot it carries: a demanded
 * derivation carries its demander's for its reads, before the seal settles
 * whether it acts for anyone. A transaction no serving loop stamped acts for
 * no one under the ambient snapshot. Off the serving posture every run acts
 * for the runtime's own user.
 */
export const servedRunActsForNoOne = (
  tx: IExtendedStorageTransaction,
  trustSnapshot: TrustSnapshot,
): boolean => {
  const servingIdentity = tx.getCfcState().servingIdentity;
  if (servingIdentity === undefined || waveRunActorOf(tx) !== undefined) {
    return false;
  }
  const kind = waveRunContextOf(tx)?.kind;
  if (kind !== undefined && kind !== "bookkeeping") return true;
  return trustSnapshot.actingPrincipal === servingIdentity;
};

const currentPrincipalIntegrityReason = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  stored: ReadableStoredCfcEnvelope,
  schema: CfcDeclaringSchema,
  path: readonly string[],
): string | undefined => {
  const ifc = schema.ifc;
  const integrity = Array.isArray(ifc.integrity) ? ifc.integrity : [];
  const addIntegrity = Array.isArray(ifc.addIntegrity) ? ifc.addIntegrity : [];
  const currentPrincipalValues = [...integrity, ...addIntegrity];
  const ownerPrincipalSpec = ifc.ownerPrincipal;
  if (ownerPrincipalSpec !== undefined) {
    const trustSnapshot = tx.getCfcState().trustSnapshot;
    if (trustSnapshot === undefined) {
      return `ownerPrincipal requires a trust snapshot at /${path.join("/")}`;
    }
    if (!trustSnapshot.id) {
      return `ownerPrincipal requires a trust snapshot id at /${
        path.join("/")
      }`;
    }
    if (!trustSnapshot.actingPrincipal) {
      return `ownerPrincipal requires an acting principal at /${
        path.join("/")
      }`;
    }
    const ownerPrincipal = isCurrentPrincipalPlaceholder(ownerPrincipalSpec)
      ? trustSnapshot.actingPrincipal
      : ownerPrincipalSpec;
    if (!isWellFormedDID(ownerPrincipal)) {
      return `ownerPrincipal must be a DID at /${path.join("/")}`;
    }
    const forgedOwnerClaim = forgedPrincipalClaimReason(
      currentPrincipalValues,
      ownerPrincipal,
      path,
    );
    if (forgedOwnerClaim !== undefined) {
      return forgedOwnerClaim;
    }
    const resolvedCurrentPrincipalValues = resolveCurrentPrincipalLabelValues(
      currentPrincipalValues,
      trustSnapshot.actingPrincipal,
    ) ?? currentPrincipalValues;
    // Only an atom the label holds directly counts, since that is all a
    // reader reads.
    const representsOwner = resolvedCurrentPrincipalValues.some((atom) =>
      representsPrincipalSubject(atom) === ownerPrincipal
    );
    if (!representsOwner) {
      return `ownerPrincipal requires matching represents-principal integrity at /${
        path.join("/")
      }`;
    }
    // A run that acts for no one would match or bind an owner it does not
    // act for, the service under the serving runtime's own snapshot. Two
    // writes at a placeholder owner check no owner and bind no one, so only
    // those are left to admit: an initialization on nobody's behalf, and a
    // reference the runtime staged there, which writes nothing of the value
    // it names and mints no owner claim (`pathHoldsStagedReference`), as the
    // result document's binding to an argument field an update adds.
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/64
    if (
      servedRunActsForNoOne(tx, trustSnapshot) &&
      (!isCurrentPrincipalPlaceholder(ownerPrincipalSpec) ||
        !(pathHoldsUnattributedInitialization(tx, target, path) ||
          pathHoldsStagedReference(tx, target, path)))
    ) {
      return `ownerPrincipal requires the run's actor at /${path.join("/")}`;
    }
    if (trustSnapshot.actingPrincipal !== ownerPrincipal) {
      return `ownerPrincipal mismatch at /${path.join("/")}`;
    }
    if (ifc.writeAuthorizedBy === undefined) {
      return `ownerPrincipal requires writeAuthorizedBy at /${path.join("/")}`;
    }
    // A placeholder owner names the principal the stored label represents,
    // once a write has recorded one: the field is theirs, and a write by
    // anyone else through its writer is refused. Until a write records an
    // owner, the acting principal's write binds them. An initialization on
    // nobody's behalf claims nothing and leaves the stored owner as it is.
    if (
      isCurrentPrincipalPlaceholder(ownerPrincipalSpec) &&
      !pathHoldsUnattributedInitialization(tx, target, path)
    ) {
      const owners = representedPrincipalsAt(stored, path);
      if (owners.length > 1) {
        return `ownerPrincipal requires a single stored owner at /${
          path.join("/")
        }`;
      }
      if (owners.length === 1 && owners[0] !== trustSnapshot.actingPrincipal) {
        return `ownerPrincipal mismatch at /${path.join("/")}`;
      }
    }
    return undefined;
  }
  if (currentPrincipalValues.length === 0) {
    return undefined;
  }
  const forgedClaim = forgedPrincipalClaimReason(
    currentPrincipalValues,
    undefined,
    path,
  );
  if (forgedClaim !== undefined) {
    return forgedClaim;
  }
  if (!currentPrincipalValues.some(hasCurrentPrincipalPlaceholder)) {
    return undefined;
  }

  const trustSnapshot = tx.getCfcState().trustSnapshot;
  if (trustSnapshot === undefined) {
    return `current-principal integrity requires a trust snapshot at /${
      path.join("/")
    }`;
  }
  if (!trustSnapshot.id) {
    return `current-principal integrity requires a trust snapshot id at /${
      path.join("/")
    }`;
  }
  if (!trustSnapshot.actingPrincipal) {
    return `current-principal integrity requires an acting principal at /${
      path.join("/")
    }`;
  }
  // A run that acts for no one would mint a claim naming a principal it does
  // not act for, the service under the serving runtime's own snapshot.
  if (
    servedRunActsForNoOne(tx, trustSnapshot) &&
    claimsCurrentPrincipalAt(tx, target, path)
  ) {
    return `current-principal integrity requires the run's actor at /${
      path.join("/")
    }`;
  }
  // Every write the position admits has to come from a writer it declares:
  // a lone writer, or alternatives that each name one. A gesture is required
  // only where the position declares one, and its own gate enforces it.
  if (
    writePolicyAlternatives(ifc) === undefined &&
    ifc.writeAuthorizedBy === undefined
  ) {
    return `current-principal integrity requires writeAuthorizedBy at /${
      path.join("/")
    }`;
  }
  return undefined;
};

/**
 * Why each write of the `creator` meta field this transaction makes is
 * refused: nothing for a write the runtime's record of a piece's creator
 * admits, and one reason per write refused.
 *
 * The field names the principal a piece was created for, and it is worth
 * more than a space grant only if a write to it is admitted once, by the
 * runtime, and refused afterward. A write is admitted when it lands the whole
 * field; when the runtime recorded the same principal for the document
 * (`CfcTxState.pieceCreators`), which is what carries its authorization; when
 * the value is a well-formed DID; when it is not the serving runtime's own
 * identity, since a piece the service creates for no one has no creator to
 * record; and when the transaction is the one that brings the piece into
 * being, writing `patternIdentity` where none was present. A piece created
 * before the runtime recorded creators gains none: the evidence a later
 * transaction could read, the stored labels of its fields or which piece is
 * its space's root, is evidence a co-writer of the space can arrange.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/87
const pieceCreatorRecordReasons = (
  tx: IExtendedStorageTransaction,
): string[] => {
  const state = tx.getCfcState();
  const reasons: string[] = [];
  // The chokepoint recorded every such write, so a transaction that made none
  // costs no pass over its write log.
  const spaces = new Set(state.creatorRecordWrites.map(({ space }) => space));
  for (const space of spaces) {
    const details = [...(tx.getWriteDetails?.(space) ?? [])];
    for (const detail of details) {
      const { path, id, scope } = detail.address;
      if (!metaFieldsWritten(path, detail.value).includes("creator")) continue;
      const refuse = (why: string) =>
        reasons.push(`creator record for ${id}: ${why}`);
      if (path.length > 1) {
        refuse("the field is written whole or not at all");
        continue;
      }
      const creator = path.length === 0
        ? (detail.value as { creator?: unknown } | undefined)?.creator
        : detail.value;
      if (typeof creator !== "string" || !isWellFormedDID(creator)) {
        refuse("the creator must be a DID");
        continue;
      }
      if (creator === state.servingIdentity) {
        refuse("the serving runtime creates a piece for no one");
        continue;
      }
      const target = { space, id, scope: normalizeCellScope(scope) };
      const key = cfcDocumentKey(target);
      // A pointer slot holding `undefined` holds no pointer, as the meta
      // seam reads it: `clearInTransaction` leaves the slot so, and the
      // setup that installs a pointer there brings the piece into being as
      // one over an absent slot does. A write whose prior presence is unknown
      // proves nothing.
      const pointerOf = (value: unknown, root: boolean) =>
        root
          ? (value as { patternIdentity?: unknown } | undefined)
            ?.patternIdentity
          : value;
      const installsPointer = details.some((other) => {
        const root = other.address.path.length === 0;
        return other.address.id === id &&
          normalizeCellScope(other.address.scope) === target.scope &&
          (root ||
            (other.address.path.length === 1 &&
              other.address.path[0] === "patternIdentity")) &&
          pointerOf(other.value, root) !== undefined &&
          (other.previousPresent === false ||
            (other.previousPresent === true &&
              pointerOf(other.previousValue, root) === undefined));
      });
      if (detail.previousPresent !== false) {
        refuse("a piece records its creator once");
        continue;
      }
      if (!installsPointer) {
        refuse(
          "only the transaction that brings the piece into being records one",
        );
        continue;
      }
      if (
        !state.pieceCreators.some((record) =>
          cfcDocumentKey(record.piece) === key && record.creator === creator
        )
      ) {
        refuse("the runtime recorded no such creator");
      }
    }
  }
  return reasons;
};

// Exported for unit testing of write-detail reconstruction (the granularity
// composition below). Not part of the public CFC surface.
export const writeDetailValueForTarget = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
    path: readonly string[];
  },
  key: "value" | "previousValue",
): FabricValue => {
  const targetPath = target.path.map((entry) => String(entry));
  // A write detail holds the value of one address, and the value at a path
  // can rest on the details of several, so both values are read off the
  // transaction's record of the document where it offers one. A transaction
  // that offers none is reconstructed from the details below.
  const state = payloadStateOf(tx, target);
  const change = state.change();
  if (change !== undefined) {
    return state.wroteAtOrAbove(targetPath)
      ? getValueAtPath(
        key === "value" ? change.after : change.before,
        targetPath,
      )
      : undefined;
  }
  let matchingWrite: PayloadWrite | undefined;
  let matchingWritePath: string[] | undefined;
  // Deeper ("descendant") writes under the target path are overlaid onto the
  // base value below, so a value recorded granularly (an envelope plus
  // per-field writes -- as happens when it is deep-frozen and so written
  // field-by-field) reconstructs the same as one recorded coarsely (a single
  // whole-object write). Reconstruction must not depend on write granularity.
  const descendants: { rel: string[]; value: FabricValue | undefined }[] = [];
  for (const detail of writeDetailsOf(tx, target)) {
    if (detail.address.id !== target.id) continue;
    if (normalizeCellScope(detail.address.scope) !== target.scope) continue;
    const write = payloadWriteOf(detail);
    if (write === undefined) continue;
    const writePath = write.path;
    if (writePath.length > targetPath.length) {
      // Descendant write: when `targetPath` is a prefix, keep it to overlay
      // onto the base value (composing granular field-writes).
      if (targetPath.every((segment, index) => segment === writePath[index])) {
        descendants.push({
          rel: writePath.slice(targetPath.length),
          value: write[key],
        });
      }
      continue;
    }
    if (!writePath.every((segment, index) => segment === targetPath[index])) {
      continue;
    }
    if (
      matchingWrite === undefined ||
      (matchingWritePath?.length ?? -1) < writePath.length
    ) {
      matchingWrite = write;
      matchingWritePath = writePath;
    }
  }

  const value = matchingWrite?.[key];
  if (value === undefined || matchingWritePath === undefined) {
    return undefined;
  }
  const baseValue = matchingWritePath.length === targetPath.length
    ? value
    : getValueAtPath(value, targetPath.slice(matchingWritePath.length));

  // Only the effective `value` composes deeper field-writes; the
  // `previousValue` of the longest ancestor write already captures the whole
  // pre-write subtree.
  if (key !== "value" || descendants.length === 0) {
    return baseValue;
  }

  if (!isFabricObjectOrArray(baseValue)) {
    // Base isn't a container yet deeper writes exist (rare/incoherent): build a
    // fresh container and overlay onto it (it's freshly mutable -- no COW).
    const result: Record<PropertyKey, unknown> | unknown[] =
      descendants.every(({ rel }) => isArrayIndexPropertyName(rel[0]))
        ? []
        : {};
    for (const { rel, value: descendantValue } of descendants) {
      setValueAtPath(result, rel, descendantValue);
    }
    return result as FabricValue;
  }

  // Overlay the deeper field-writes onto the base via copy-on-write
  // spine-thawing: only the containers along each overlay path are shallow-
  // copied; large off-spine subtrees are preserved by reference, never
  // deep-copied. Process shallowest-first so an envelope write at a parent
  // path lands before writes to its children. `cloneForMutation` defaults to
  // `force: true`, so the shared (deep-frozen) base is never mutated.
  const ordered = [...descendants].sort((a, b) => a.rel.length - b.rel.length);
  let root: FabricValue = baseValue;
  for (const { rel, value: descendantValue } of ordered) {
    const leaf = rel[rel.length - 1]!;
    const thawed: CloneForMutationResult<FabricValue> = cloneForMutation(
      root,
      rel.slice(0, -1),
      { createMissing: true, nextKeyAfterPath: leaf },
    );
    if (thawed.pathValue instanceof FabricInstance) {
      // An instance is a container, but its state is private, so `leaf`
      // addresses nothing in it: assigning through one would leave an own
      // property the codec cannot persist. This is every overlay path's
      // parent, the base's own included, so it is the only check needed.
      //
      // TODO(danfuzz): descend by codec-mediated traversal into instance
      // state, at which point an overlay onto one becomes a walk rather than
      // a refusal.
      refuseFabricInstance(
        thawed.pathValue,
        "when overlaying deeper CFC field-writes",
      );
    }
    setValueAtPath(
      thawed.pathValue as Record<PropertyKey, unknown> | unknown[],
      [leaf],
      descendantValue,
    );
    root = thawed.value;
  }
  return root;
};

const writeValueForTarget = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
    path: readonly string[];
  },
): FabricValue => writeDetailValueForTarget(tx, target, "value");

const previousWriteValueForTarget = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
    path: readonly string[];
  },
): FabricValue => writeDetailValueForTarget(tx, target, "previousValue");

/**
 * Where the value at `address` lives at the end of this transaction: the
 * address reached by reading through every link on the way to it from the
 * root of its document, or `"absent"` where nothing is there. `stored` says
 * whether the walk followed a link this transaction did not write. A link's
 * target path is walked one segment at a time from the root of the document
 * it names, so a link partway along that path is followed too. A link that
 * names its cell relative to the document holding it resolves against that
 * document. A read that fails, and a walk following more links than link
 * resolution follows, return `undefined`.
 *
 * Each value along the way is read with `walk.read`, by default an internal
 * verifier read reactivity does not see, and `walk.visit` is called with the
 * document of each read before the read is made.
 */
const resolveValueThroughLinks = (
  tx: IExtendedStorageTransaction,
  address: CfcAddress,
  walk: {
    read?: IReadOptions;
    visit?: (document: {
      space: MemorySpace;
      id: URI;
      scope: ReturnType<typeof normalizeCellScope>;
    }) => void;
  } = {},
): { held: CfcAddress; stored: boolean } | "absent" | undefined => {
  let document = {
    space: address.space,
    id: address.id as URI,
    scope: normalizeCellScope(address.scope),
  };
  let path: string[] = [];
  let remaining: readonly string[] = canonicalizeLogicalPath(address.path);
  let stored = false;
  // Each turn either follows a link or consumes a segment, so bounding the
  // links followed bounds the walk.
  let hops = 0;
  while (true) {
    walk.visit?.(document);
    let value: FabricValue;
    try {
      value = tx.readValueOrThrow(
        { ...document, path },
        walk.read ?? { meta: INTERNAL_VERIFIER_META },
      );
    } catch {
      return undefined;
    }
    if (isPrimitiveCellLink(value)) {
      if (++hops > MAX_PATH_RESOLUTION_LENGTH) return undefined;
      stored ||= !writtenInTransaction(tx, document, path);
      const next = parseLink(value, { ...document, path });
      document = { space: next.space, id: next.id, scope: next.scope };
      path = [];
      remaining = [...next.path.map(String), ...remaining];
      continue;
    }
    if (remaining.length === 0) {
      return value === undefined
        ? "absent"
        : { held: { ...document, path }, stored };
    }
    const [segment, ...rest] = remaining;
    if (!isWalkableObjectOrArray(value) || !Object.hasOwn(value, segment)) {
      return "absent";
    }
    path = [...path, segment];
    remaining = rest;
  }
};

/**
 * The stored state a write floor weighed for one contribution, besides the
 * transaction's own writes, schema and author.
 */
type FloorEvidence = {
  /**
   * Addresses the floor walked from the root of their documents through every
   * link on the way (`resolveValueThroughLinks`): the sources of the links
   * whose evidence it derived (`linkedSourceEvidence`), and the ancestor
   * links' walks to the floor path, whether they found a value there or not.
   */
  readonly walks: readonly CfcAddress[];

  /** Documents whose stored labels the flow join read. */
  readonly labeled: readonly StoredCfcTarget[];
};

/** `addresses` with each address once, in the order they first appear. */
const distinctAddresses = (
  addresses: Iterable<CfcAddress>,
): CfcAddress[] => {
  const distinct = new Map<string, CfcAddress>();
  for (const address of addresses) {
    const key = stringTupleKey([
      targetKey(address),
      encodePointer(address.path),
    ]);
    if (!distinct.has(key)) distinct.set(key, address);
  }
  return [...distinct.values()];
};

/**
 * The evidence of several contributions as one, or `undefined` where one of
 * them has none.
 */
const joinFloorEvidence = (
  parts: readonly (FloorEvidence | undefined)[],
): FloorEvidence | undefined => {
  const walks: CfcAddress[] = [];
  const labeled: StoredCfcTarget[] = [];
  for (const part of parts) {
    if (part === undefined) return undefined;
    for (const walk of part.walks) walks.push(walk);
    for (const document of part.labeled) labeled.push(document);
  }
  return { walks: distinctAddresses(walks), labeled };
};

/**
 * Whether every document behind `evidence` is one this transaction holds, so
 * that an immediate re-run weighs the same evidence; where it is, makes the
 * run depend on that evidence.
 *
 * The documents are the labeled ones and those each walk reads on its way. A
 * document is held where its root is readable: a read of its `["cfc"]` member
 * returns, with the stored labels or with nothing, rather than failing as it
 * does for a document absent from this transaction's view. A document the
 * replica has not pulled reads the same as one nobody wrote.
 *
 * The floor read the documents' stored labels, and the values along each
 * walk, invisibly to reactivity. Where every document is held they are read
 * again with `FLOOR_EVIDENCE_META`: each document's `["cfc"]` member, and each
 * value along a walk without its children, which is what the walk's course
 * depends on. A writer the floor refuses then runs again when that evidence
 * changes, as a fresh trigger rather than a retry.
 */
const holdFloorEvidence = (
  tx: IExtendedStorageTransaction,
  evidence: FloorEvidence,
): boolean => {
  const documents = new Map<string, StoredCfcTarget>();
  const note = (document: StoredCfcTarget) =>
    documents.set(
      stringTupleKey([
        targetKey(document),
        document.type ?? "application/json",
      ]),
      document,
    );
  for (const document of evidence.labeled) note(document);
  for (const walk of evidence.walks) {
    resolveValueThroughLinks(tx, walk, { visit: note });
  }
  const labelsOf = (document: StoredCfcTarget) => ({
    space: document.space,
    id: document.id as URI,
    scope: normalizeCellScope(document.scope),
    type: document.type ?? "application/json",
    path: ["cfc"],
  });
  for (const document of documents.values()) {
    if (
      tx.read(labelsOf(document), { meta: INTERNAL_VERIFIER_META }).ok ===
        undefined
    ) {
      return false;
    }
  }
  for (const walk of evidence.walks) {
    resolveValueThroughLinks(tx, walk, {
      read: { meta: FLOOR_EVIDENCE_META, nonRecursive: true },
    });
  }
  for (const document of documents.values()) {
    tx.read(labelsOf(document), { meta: FLOOR_EVIDENCE_META });
  }
  return true;
};

/** Whether this transaction wrote at `path` of `document`, or above it. */
const writtenInTransaction = (
  tx: IExtendedStorageTransaction,
  document: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): boolean => {
  const addressPath = ["value", ...path];
  const details = writeDetailsOf(tx, document);
  return [...details].some((detail) =>
    detail.address.id === document.id &&
    normalizeCellScope(detail.address.scope) === document.scope &&
    concretePathHasPrefix(addressPath, detail.address.path.map(String))
  );
};

/**
 * The value this transaction leaves at `target`: its own write where it made
 * one, and what it reads there otherwise.
 *
 * A staged write carrying the value the document already holds records no
 * write detail, so the write log alone answers `undefined` at a path the
 * transaction did touch — the reactivity log's attempted writes carry that
 * path, but not a value to go with it. A gate asking what a path ends the
 * transaction holding reads past that gap; one asking whether the transaction
 * wrote at all reads the write log directly.
 *
 * The fallback reads THROUGH the transaction, which is what lets a gate rest
 * a decision on the answer: a write that changed the path, removed it, or put
 * something else there is the value that comes back, so the fallback reaches
 * only a path the transaction leaves as it found it. It is a runtime-internal
 * verifier read besides, so it stays out of the commit's conflict set and out
 * of reactivity (spec §18.6.2, §8.9.4). An absent path returns `undefined`,
 * as does one that descends through a value with no keys; the read decides
 * both. Any other read failure propagates, so a gate never treats a path it
 * could not read as one holding nothing.
 */
const effectiveValueForTarget = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
    path: readonly string[];
  },
): FabricValue => {
  const written = writeValueForTarget(tx, target);
  if (written !== undefined) {
    return written;
  }
  return tx.readValueOrThrow(target, { meta: INTERNAL_VERIFIER_META });
};

const writeInstallsInitialSchemaDefault = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
  schema: JSONSchema | undefined,
): boolean => {
  // A wildcard path names no single value to compare with the default, and a
  // merged schema node can carry `default` as an own key holding `undefined`,
  // which declares no default. Either would let the comparison below hold
  // vacuously.
  if (
    !isObjectOrArray(schema) || schema.default === undefined ||
    path.includes("*")
  ) {
    return false;
  }
  const pathTarget = { ...target, path };
  // The cast is required: `default` is statically `JSONValue`, whose
  // deeply-readonly, `ReadonlyArray`-based JSON shape is not assignable to
  // `FabricValue` -- though the runtime value is one (a native
  // `Uint8Array`/`Date` default interns to a `FabricPrimitive`).
  return previousWriteValueForTarget(tx, pathTarget) === undefined &&
    !someWriteReplacedValueAt(payloadStateOf(tx, target).writes, path) &&
    valueEqual(
      writeValueForTarget(tx, pathTarget),
      schema.default,
    );
};

const linkedWriteValueForPolicy = (
  tx: IExtendedStorageTransaction,
  baseTarget: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  value: PrimitiveCellLink,
): unknown => {
  const link = parseLink(value, { ...baseTarget, path: [] });
  const linkedTarget = {
    space: link.space,
    id: link.id as URI,
    scope: normalizeCellScope(link.scope),
    path: canonicalizeLogicalPath(link.path),
  };
  const written = writeValueForTarget(tx, linkedTarget);
  if (written !== undefined) {
    return written;
  }

  return tx.readValueOrThrow(linkedTarget, {
    meta: INTERNAL_VERIFIER_META,
  });
};

/**
 * The members of `held` that a path can name: those of a list or a record,
 * and none of a link, which holds no position beneath it (the link test comes
 * first because the legacy representation writes a link as a record), nor of
 * a `FabricSpecialObject`.
 */
const positionMembers = (
  held: unknown,
): Record<string, unknown> | undefined =>
  !isPrimitiveCellLink(held) && isKeyableObjectOrArray(held)
    ? held as Record<string, unknown>
    : undefined;

/**
 * What `held`, the members `positionMembers()` returned, holds at `key`. A
 * list holds its members at its indices and nothing else a path names: its
 * `length` is its own property and not a member.
 */
const memberAt = (
  held: Record<string, unknown> | undefined,
  key: string,
): unknown =>
  held !== undefined && Object.hasOwn(held, key) &&
    (!Array.isArray(held) || isArrayIndexPropertyName(key))
    ? held[key]
    : undefined;

/**
 * Whether `engages` holds for some position `path` names, from `depth` on, at
 * which `value` and `previousValue` differ. It is called with what the
 * position holds and what it held. A `*` segment names every member of a list
 * and every entry of a record, on either side: a member that is gone is a
 * position that holds `undefined`, as is every position beneath a container
 * replaced with something that holds no members. Where the members are the
 * positions, a member there on one side only differs even where it holds
 * `undefined`.
 *
 * A path does not descend through a link: the reference is the value at that
 * slot, so a link holds none of the positions beneath it. The link test comes
 * first because the legacy representation writes a link as a record, which
 * the container question reads as keyable.
 *
 * A path segment never addresses anything inside a `FabricSpecialObject`, so
 * the descent stops at one and does not resolve the segment against its class
 * surface. That covers a `FabricInstance` as well: the descent runs over
 * ordinary stored values, a `FabricError` among them.
 */
const somePositionChanged = (
  value: unknown,
  previousValue: unknown,
  path: readonly string[],
  depth: number,
  engages: (value: unknown, previousValue: unknown) => boolean,
): boolean => {
  // TODO(danfuzz): stopping is an incomplete answer for an instance. No key
  // of its codec contents is reachable by property name, so a pattern path
  // into one resolves to no values and the policy condition it feeds is never
  // evaluated for that content. Fails open.
  if (value === previousValue) return false;
  if (depth === path.length) {
    return !fabricAwareEqual(value, previousValue) &&
      engages(value, previousValue);
  }

  const current = positionMembers(value);
  const previous = positionMembers(previousValue);
  if (current === undefined && previous === undefined) return false;
  const beneath = (key: string): boolean =>
    somePositionChanged(
      memberAt(current, key),
      memberAt(previous, key),
      path,
      depth + 1,
      engages,
    );

  const head = path[depth];
  if (head !== "*") return beneath(head);
  // A key names a member of a list only as an index in its one written
  // form, a non-negative integer below the length: `00`, `-1`, `0.5` and the
  // empty key name none, though each reads as a number.
  //
  // A member that is there on one side only was added or removed, whatever
  // it holds: one that holds `undefined` reads as one that is not there, so
  // where the members are the positions themselves, its presence is the
  // change, and it engages an entry whatever branch the entry is in.
  const present = (held: Record<string, unknown> | undefined, key: string) =>
    held !== undefined &&
    (Array.isArray(held)
      ? isArrayIndexPropertyName(key) && Number(key) < held.length
      : Object.hasOwn(held, key));
  const member = (key: string): boolean => {
    const now = present(current, key);
    if (
      depth + 1 === path.length && now !== present(previous, key) &&
      memberAt(now ? current : previous, key) === undefined
    ) {
      return true;
    }
    return beneath(key);
  };
  const isList = (held: Record<string, unknown> | undefined) =>
    held === undefined || Array.isArray(held);
  if (isList(current) && isList(previous)) {
    const length = Math.max(
      (current as unknown[] | undefined)?.length ?? 0,
      (previous as unknown[] | undefined)?.length ?? 0,
    );
    for (let index = 0; index < length; index++) {
      if (member(String(index))) return true;
    }
    return false;
  }
  // Where a list is on one side and a record on the other, the list's
  // members are still every index below its length: its own keys leave out
  // a hole.
  const keys = (held: Record<string, unknown> | undefined): string[] =>
    held === undefined
      ? []
      : Array.isArray(held)
      ? Array.from(held, (_, index) => String(index))
      : Object.keys(held);
  for (const key of keys(current)) {
    if (member(key)) return true;
  }
  for (const key of keys(previous)) {
    if (!present(current, key) && member(key)) return true;
  }
  return false;
};

/**
 * Whether an attempt at `attempt` engages a position `path` names, from
 * `depth` on, where the document holds `value` at the first `depth` segments
 * of the attempt after the transaction and held `previousValue` there before
 * it. The attempt is above the positions, or at or beneath a member whose own
 * key is `*`, so its segments name the way down as far as they go, and a `*`
 * of `path` past them names every member of a list and every entry of a
 * record, on either side.
 *
 * An attempt at a position, or beneath it, engages the position. An attempt
 * above it engages it where it holds a value on either side, whether or not
 * the transaction leaves it as it found it (§8.10.2.1: "A no-op attempted
 * write (attempted but value unchanged) still participates in write-side
 * verification"); a position that holds nothing on both sides is not
 * written, and neither is one `restated` names, which the caller decides by
 * what it changes. Either way an entry inside a union branch is engaged only
 * by a value of its branch (`engages`). `position` is the way down to
 * `depth`, as the concrete keys walked.
 *
 * The members of each value are those `positionMembers()` and `memberAt()`
 * give.
 */
const attemptEngagesPosition = (
  value: unknown,
  previousValue: unknown,
  path: readonly string[],
  attempt: readonly string[],
  depth: number,
  position: readonly string[],
  engages: (value: unknown, previousValue: unknown) => boolean,
  conditional: boolean,
  restated: (position: readonly string[]) => boolean,
): boolean => {
  if (depth === path.length) {
    if (attempt.length >= path.length) {
      return !conditional || engages(value, previousValue);
    }
    return (value !== undefined || previousValue !== undefined) &&
      !restated(position) && engages(value, previousValue);
  }

  const current = positionMembers(value);
  const previous = positionMembers(previousValue);
  if (current === undefined && previous === undefined) return false;
  const beneath = (key: string): boolean =>
    attemptEngagesPosition(
      memberAt(current, key),
      memberAt(previous, key),
      path,
      attempt,
      depth + 1,
      [...position, key],
      engages,
      conditional,
      restated,
    );

  if (depth < attempt.length) return beneath(attempt[depth]);
  const head = path[depth];
  if (head !== "*") return beneath(head);
  const visited = new Set<string>();
  for (const held of [current, previous]) {
    if (held === undefined) continue;
    const keys = Array.isArray(held)
      ? Array.from(held, (_, index) => String(index))
      : Object.keys(held);
    for (const key of keys) {
      if (visited.has(key)) continue;
      visited.add(key);
      if (beneath(key)) return true;
    }
  }
  return false;
};

const concretePathHasPrefix = (
  path: readonly string[],
  prefix: readonly string[],
): boolean =>
  prefix.length <= path.length &&
  prefix.every((segment, index) => segment === path[index]);

const schemaTypeMatchesValue = (
  type: unknown,
  value: unknown,
): boolean => {
  const types = Array.isArray(type) ? type : [type];
  return types.some((candidate) => {
    switch (candidate) {
      case "array":
        return Array.isArray(value);
      case "boolean":
        return typeof value === "boolean";
      // A `bigint` is an integer, and `integer` is a subtype of `number`, as
      // resolveSchemaForValue() reads both.
      case "integer":
        return (typeof value === "number" && Number.isInteger(value)) ||
          typeof value === "bigint";
      case "null":
        return value === null;
      case "number":
        return typeof value === "number" || typeof value === "bigint";
      case "object":
        return isObjectNotArray(value);
      case "string":
        return typeof value === "string";
      default:
        if (
          typeof candidate === "string" &&
          isFabricPrimitiveSchemaType(candidate)
        ) {
          return value instanceof FabricPrimitive &&
            value.schemaType === candidate;
        }
        return true;
    }
  });
};

// Thrown when a policy `$ref` cannot be resolved against its own document, so
// the value condition cannot be evaluated. It propagates past the matcher's
// boolean combinators, so no `allOf` branch can turn it into "does not
// apply", and is caught at the
// `wildcardPolicyMatchesValue` boundary, which fails closed by treating the
// ifc entry as applying — mirroring the unresolvable-LINK branch (audit S17).
class UnevaluablePolicyRefError extends Error {}

const policySchemaMatchesValue = (
  schema: JSONSchema,
  value: unknown,
  // Schema document whose `$defs` resolves `$ref`s below the root node
  // (generated schemas put named types there, e.g. an array's items
  // `#/$defs/<name>` ref). Threaded through recursion so only a ref that is
  // unresolvable against its own document fails closed.
  root: JSONSchema = schema,
): boolean => {
  // This narrow matcher follows resolveSchemaForValue() in schema.ts except
  // where applying the policy is the safe answer. It is kept local because
  // CFC policy checks must fail closed: on unresolved refs, partial wildcard
  // writes, links below the policy's path (which match any condition), and
  // `oneOf` (which applies when any branch matches, where value resolution
  // selects a branch only when exactly one matches).
  if (typeof schema === "boolean") {
    return schema;
  }
  // A link says nothing about the value it leads to, so it may match any
  // condition, and the entry applies: the same rule `canBranchMatch()` in
  // traverse.ts follows. `wildcardPolicyMatchesValue` follows the one link
  // that stands at the policy's own path; a link below it, such as a
  // pattern result's redirect link to the cell holding a field, is not
  // followed. Checking a link's shape against a `type` or `const` refused
  // the entry for every such value, which dropped the declared label and
  // skipped the entry's write requirements (`writeAuthorizedBy`,
  // `ownerPrincipal`). Following it instead would read every linked
  // document into the commit, and the document a link leads to can change
  // after the commit, so the condition would hold only for that moment.
  if (isPrimitiveCellLink(value)) {
    return true;
  }
  const schemaRoot = root;
  if (typeof schema.$ref === "string") {
    const resolved = ContextualFlowControl.resolveSchemaRefs(
      schema,
      schemaRoot,
    );
    // An unresolvable policy ref (missing/dropped `$def`, or a ref that
    // resolves to itself with no progress) leaves the condition unevaluable.
    // Unlike S17's author-controlled LINK schema, this schema IS the policy we
    // enforce, but the same rule holds: an unevaluable condition must never
    // silently exclude the entry (fail open) — signal it so the boundary fails
    // closed.
    if (resolved === undefined || resolved === schema) {
      throw new UnevaluablePolicyRefError(schema.$ref);
    }
    return policySchemaMatchesValue(
      resolved,
      value,
      cfcSchemaResolvedRoot(
        resolved,
        resolveCfcSchemaRefRoot(schema, schemaRoot),
      ),
    );
  }
  if (
    schema.const !== undefined &&
    !literalMemberMatches(schema.const, value, fabricAwareEqual)
  ) {
    return false;
  }
  if (
    Array.isArray(schema.enum) &&
    !schema.enum.some((candidate) =>
      literalMemberMatches(candidate, value, fabricAwareEqual)
    )
  ) {
    return false;
  }
  if (
    schema.type !== undefined && !schemaTypeMatchesValue(schema.type, value)
  ) {
    return false;
  }
  if (Array.isArray(schema.anyOf)) {
    return schema.anyOf.some((branch) =>
      policySchemaMatchesValue(branch, value, schemaRoot)
    );
  }
  // `oneOf` applies when any branch matches, as `anyOf` does. Requiring
  // exactly one would let a value that matches two branches, such as one
  // holding a link that matches every branch, exclude the entry.
  if (Array.isArray(schema.oneOf)) {
    return schema.oneOf.some((branch) =>
      policySchemaMatchesValue(branch, value, schemaRoot)
    );
  }
  if (Array.isArray(schema.allOf)) {
    return schema.allOf.every((branch) =>
      policySchemaMatchesValue(branch, value, schemaRoot)
    );
  }
  // A link never reaches this arm: it matched above, in whichever form
  // `isPrimitiveCellLink()` recognizes, a `FabricLink` included, rather than
  // having a `properties` condition read off the record a legacy one is
  // written as.
  //
  // A `FabricPrimitive` carries no property for a `properties` condition to
  // read, so it falls past this arm.
  if (isWalkableObjectOrArray(value) && isObjectOrArray(schema.properties)) {
    return Object.entries(schema.properties).every(([key, childSchema]) =>
      value[key] === undefined ||
      policySchemaMatchesValue(childSchema, value[key], schemaRoot)
    );
  }
  if (Array.isArray(value)) {
    // Shared position rule (schema-match.ts): tuple slots condition their
    // exact position, `items` conditions the positions past them. Before
    // prefixItems was handled here, a tuple-shaped condition fell through
    // to `return true` and vacuously matched any array.
    if (
      !arrayMatchesPositionally(
        schema,
        value,
        (childSchema, childValue) =>
          policySchemaMatchesValue(childSchema, childValue, schemaRoot),
      )
    ) {
      return false;
    }
  }
  return true;
};

// Exported for unit testing of the unresolvable-link fail-closed branch (S17).
// Not part of the public CFC surface.
export const wildcardPolicyMatchesValue = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  schema: JSONSchema | undefined,
  value: unknown,
  // Schema document that resolves `$ref`s inside `schema`.
  // `cfcSchemaEntries()` captures an ifc node without the document's
  // `$defs` (those live on the
  // outer root), so a value-condition ref like `items: {$ref: "#/$defs/X"}`
  // only resolves when the root carrying `$defs` is threaded in. Without it the
  // ref is spuriously unevaluable and the entry would fail closed on a perfectly
  // valid policy. Defaults to `schema` for callers whose schema is already
  // self-contained (e.g. the unit-test surface).
  root?: JSONSchema,
): boolean => {
  if (schema === undefined) {
    return true;
  }
  const resolutionRoot = root ?? schema;

  // An unevaluable policy `$ref` (UnevaluablePolicyRefError) fails closed:
  // treat the entry as applying rather than letting a broken/poisoned schema
  // envelope silently exclude its writeAuthorizedBy/maxConfidentiality checks.
  const matches = (candidate: unknown): boolean => {
    try {
      return policySchemaMatchesValue(schema, candidate, resolutionRoot);
    } catch (error) {
      if (error instanceof UnevaluablePolicyRefError) {
        return true;
      }
      throw error;
    }
  };

  if (!isPrimitiveCellLink(value)) {
    return matches(value);
  }

  const linkedValue = linkedWriteValueForPolicy(tx, target, value);
  if (linkedValue !== undefined) {
    return matches(linkedValue);
  }

  // The link's target value is unresolvable, so the policy's value condition
  // cannot be evaluated against real data. The link's embedded schema is
  // author-controlled and must not be trusted to exclude the policy (audit
  // S17): fail closed by treating the entry as applying.
  return true;
};

const ifcEntryAppliesToAttemptedWrite = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
  schema?: JSONSchema,
  // Document root that resolves `$ref`s inside `schema` (see
  // `wildcardPolicyMatchesValue()`). Threaded from
  // `cfcSchemaEntries()` entries, whose
  // captured ifc node lacks the document's `$defs`.
  root?: JSONSchema,
  // Whether the entry sits inside an `anyOf` or `oneOf` branch. Only then does
  // the written value decide whether it applies: the value's shape selects
  // the branch. Any other entry governs its path whatever shape the new value
  // takes, so a value of another type written over it is a change to it.
  conditional = false,
): boolean => {
  const matchesValue = (value: unknown): boolean =>
    !conditional ||
    wildcardPolicyMatchesValue(tx, target, schema, value, root);
  // An entry inside a union branch governs a position that holds a value of
  // its branch, and one that held such a value before the transaction: a
  // write that puts a value of another branch there changes the governed
  // value as much as one that takes it away.
  const engages = (value: unknown, previousValue: unknown): boolean =>
    !conditional ||
    (value !== undefined && matchesValue(value)) ||
    (previousValue !== undefined && matchesValue(previousValue));
  const state = payloadStateOf(tx, target);
  const overlaps = (position: readonly string[]): boolean =>
    state.wroteAtOrAbove(position) || state.wroteAtOrBeneath(position);
  // Whether a position that now holds `value` held, before the transaction,
  // another value the entry's branch governs. A transaction that does not
  // offer the document it found is taken to have found one.
  const heldEngages = (position: readonly string[], value: unknown) => {
    if (!conditional || !overlaps(position)) return false;
    const change = state.change();
    if (change === undefined) return true;
    const held = getValueAtPath(change.before, position);
    return held !== undefined && !fabricAwareEqual(held, value) &&
      matchesValue(held);
  };
  const wildcardIndex = path.indexOf("*");
  if (wildcardIndex === -1) {
    // Owner adoption changes policy while retaining the stored bytes. It is
    // still a policy attempt and must pass every ordinary requirement gate.
    //
    // A write at the path, beneath it, or above it touches it, and a write
    // of the whole document is above every path.
    let touched = writePolicyInputsForDocument(tx, target).some((input) =>
      input.kind === "owner-adoption" && tx.isRuntimeWritePolicyInput(input) &&
      input.target.space === target.space && input.target.id === target.id &&
      normalizeCellScope(input.target.scope) === target.scope &&
      arraysEqual(input.target.path, path)
    ) || overlaps(path);
    const detailedTarget = state.writes.length > 0;
    if (!touched) {
      // The reactivity log's `writes` are derived from the same changes as
      // the write details, and list every ancestor whose shallow structure a
      // change altered, so that shallow readers of it re-run: adding one key
      // lists the object holding it. Such an ancestor was not written, and
      // does not touch the paths beneath it. Where the details describe this
      // target, a write to an ancestor is already among them, so an ancestor
      // found only here is one of those. Where they do not, the log is all
      // there is, and an ancestor in it touches. Attempted writes, elided
      // no-op writes among them, are attempts wherever they sit, and touch in
      // both directions.
      const log = tx.getReactivityLog();
      const reaches = (
        write: IMemorySpaceAddress,
        ancestorTouches: boolean,
      ): boolean => {
        if (write.space !== target.space) {
          return false;
        }
        if (write.id !== target.id) {
          return false;
        }
        if (normalizeCellScope(write.scope) !== target.scope) {
          return false;
        }
        // The reactivity log records the journal's document-rooted paths.
        const writePath = canonicalizeDocumentPath(toDocumentPath(write.path));
        if (writePath === undefined) {
          return false;
        }
        return concretePathHasPrefix(writePath, path) ||
          (ancestorTouches && concretePathHasPrefix(path, writePath));
      };
      touched = log.writes.some((write) =>
        reaches(write, !detailedTarget)
      ) ||
        (log.attemptedWrites ?? []).some((write) => reaches(write, true));
    }
    if (!touched) {
      return false;
    }
    const pathTarget = { ...target, path };
    const value = effectiveValueForTarget(tx, pathTarget);
    if (path.length === 0) {
      return value === undefined || matchesValue(value) ||
        heldEngages(path, value);
    }
    if (value === undefined) {
      // A path left empty was written where a write took a value away.
      return someWriteReplacedValueAt(state.writes, path);
    }
    return matchesValue(value) || heldEngages(path, value);
  }

  // Only a write of the payload names a path of the value. A write to a
  // metadata field such as `result` names none, so a wildcard never takes it
  // for an item. A write beneath a member the pattern names is a write of
  // that member.
  const log = tx.getReactivityLog();
  const logged = (
    writes: readonly IMemorySpaceAddress[],
  ): (readonly string[])[] =>
    writes.flatMap((write) => {
      if (
        write.space !== target.space ||
        write.id !== target.id ||
        normalizeCellScope(write.scope) !== target.scope
      ) {
        return [];
      }
      // The reactivity log records the journal's document-rooted paths.
      const writePath = canonicalizeDocumentPath(toDocumentPath(write.path));
      return writePath === undefined ? [] : [writePath];
    });
  // The attempts a writer marked, each with a read of the address it
  // attempts, whether or not the write changes what is there.
  const marked = logged(log.attemptedWrites ?? []);
  const loggedPaths = [
    ...logged(log.writes),
    ...marked,
    ...state.writes.map((write) => write.path),
  ];
  // The log and the details name a member once for each write at or beneath
  // it, and each member is decided once.
  const attemptedMembers = new Map<string, readonly string[]>();
  for (const writePath of loggedPaths) {
    if (writePath.length < path.length) continue;
    const member = writePath.slice(0, path.length);
    if (pathPatternMatches(path, member) && !member.includes("*")) {
      attemptedMembers.set(JSON.stringify(member), member);
    }
  }
  if (
    attemptedMembers.values().some((member) => {
      const value = effectiveValueForTarget(tx, { ...target, path: member });
      return matchesValue(value) || heldEngages(member, value);
    })
  ) {
    return true;
  }

  const aboveMembers = (written: readonly string[]): boolean =>
    written.length < path.length &&
    pathPatternMatches(path.slice(0, written.length), written);
  // A member whose own key is `*` is not among the members read off the log
  // above, since its path reads as the pattern does, so a write at or
  // beneath it is decided below.
  const atStarMember = (written: readonly string[]): boolean => {
    const member = written.slice(0, path.length);
    return member.length === path.length && member.includes("*") &&
      pathPatternMatches(path, member);
  };

  // An attempt a writer marked above the members, a write of the list or of
  // the whole document among them, attempts each member beneath it that
  // holds a value on either side, changed or not; one at or beneath a member
  // whose own key is `*` attempts that member. The payloads the transaction
  // found and leaves decide which members hold a value. Where it wrote
  // nothing in the document, or does not offer the two, the value at each
  // attempted address is read where the writer read it, and taken to be what
  // the address held before as well: a member the transaction took away was
  // taken away by a write, which the rule for writes below holds to the
  // requirement.
  const markedAttempts = marked.filter((written) =>
    aboveMembers(written) || atStarMember(written)
  );
  if (markedAttempts.length > 0) {
    // TODO(berni): pending https://github.com/commonfabric/specs/pull/67,
    // with no marker of its own while the marker budget is taken. §8.15.4
    // permits a restatement only where the complete stored label envelope is
    // unchanged, and holds the members of a re-staged list slot to every
    // attempt above them; this admits a release that appends a writer to
    // their policy, as the replay waiver does not for a re-staged concrete
    // slot. Decide the two alike, or drop this, when the specs ruling lands.
    //
    // A setup's re-staging of the argument slots the runtime records as
    // carried over from the stored argument is the runtime's own
    // restatement, which holds the members of such a slot, as a raw write
    // does, only where it changes them: that is the rule below for writes.
    const replayedSlots = writePolicyInputsForDocument(tx, target).flatMap((
      input,
    ) =>
      input.kind === "initialization" && input.mode === "replay" &&
        tx.isRuntimeWritePolicyInput(input) &&
        sameDocument(input.target, target)
        ? [canonicalizeLogicalPath(input.target.path)]
        : []
    );
    const restated = (position: readonly string[]) =>
      replayedSlots.some((slot) => concretePathHasPrefix(position, slot));
    const change = state.change();
    if (
      markedAttempts.some((attempt) => {
        if (change !== undefined) {
          return attemptEngagesPosition(
            change.after,
            change.before,
            path,
            attempt,
            0,
            [],
            engages,
            conditional,
            restated,
          );
        }
        const depth = Math.min(attempt.length, path.length);
        const value = tx.readValueOrThrow(
          { ...target, path: attempt.slice(0, depth) },
          { meta: INTERNAL_VERIFIER_META },
        );
        return attemptEngagesPosition(
          value,
          value,
          path,
          attempt,
          depth,
          attempt.slice(0, depth),
          engages,
          conditional,
          restated,
        );
      })
    ) {
      return true;
    }
  }

  // A write the storage layer applied above the members, the whole document
  // included, writes each member the transaction leaves other than it found
  // it: changed, added or removed. For the runtime's own raw write
  // (`setRaw()`, a transaction's direct write), which marks no attempt, those
  // are all the members it writes. They are read off the payload before the
  // transaction and the payload after it, since a write detail describes one
  // address and not the document. A transaction that does not offer the two
  // is taken to have written each member.
  if (
    state.writes.some((write) =>
      aboveMembers(write.path) || atStarMember(write.path)
    )
  ) {
    const change = state.change();
    return change === undefined ||
      somePositionChanged(change.after, change.before, path, 0, engages);
  }

  // For a transaction that offers no write details the log is all there is,
  // and a write it lists above the members is taken to have written each of
  // them.
  return tx.getWriteDetailsForTarget === undefined &&
    tx.getWriteDetails === undefined &&
    loggedPaths.some(aboveMembers);
};

// Epic D4 — per-write read-prefix provenance
// (docs/specs/cfc-write-prefix-provenance.md). Each protected write is gated
// on only the reads that could have fed it: those whose activity-clock
// position (journalIndex) precedes the LAST write attempt whose target
// overlaps the protected path — overlap in EITHER prefix direction, the same
// match as floor applicability (`ifcEntryAppliesToAttemptedWrite`). This is
// a structural precision fact of the journal order in the §8.9.1
// decomposition class, NOT a trusted flow-precision claim: the committed
// value of the subtree at P is fixed by its last overlapping write, so a
// read after it provably did not feed that value (doc §4), and dropping it
// needs no `flow-taint-precision` trust gate. The bound is deliberately NOT
// the write's first attempt (unsound under re-attempts — doc §3's
// counterexample: write P, read R, re-write P = f(R) would exclude R) and
// NOT keyed on the exact address (a later write to P.child re-creates the
// same escape one level down — doc §4).

type WritePrefixBounds = {
  /**
   * Activity-clock bound for a protected path on `target`: the journalIndex
   * of the last write attempt overlapping `path`, or +Infinity when the
   * order is unknown for that path — no logged overlapping attempt (e.g. an
   * attempted-but-unapplied write made the entry applicable) or a backend
   * without the activity clock. +Infinity degrades to transaction-global
   * gating: every read gates, today's conservative behavior — the fallback
   * can only over-gate, never admit a read the sound bound would exclude.
   */
  boundFor(
    target: {
      space: MemorySpace;
      id: URI;
      scope: ReturnType<typeof normalizeCellScope>;
    },
    path: readonly string[],
  ): number;

  /**
   * Stage-0 instrumentation only (docs/specs/cfc-value-level-provenance.md
   * §6): whether the transaction logged ANY value-surface write attempt.
   * False means the order source was absent or empty — every +Infinity
   * bound then degrades for lack of a clock, not for lack of an
   * overlapping attempt. Never consulted by enforcement.
   */
  sawLoggedAttempts(): boolean;
};

const buildWritePrefixBounds = (
  tx: IExtendedStorageTransaction,
): WritePrefixBounds => {
  let byTarget:
    | Map<string, Array<{ path: readonly string[]; journalIndex: number }>>
    | undefined;
  const load = () => {
    if (byTarget !== undefined) return byTarget;
    byTarget = new Map();
    for (const attempt of tx.getWriteAttemptLog?.() ?? []) {
      // Only payload writes finalize user-visible values. A write to one of
      // the document's own members, such as `cfc` or `source`, is runtime
      // bookkeeping — it never rewrites the value at a protected path, so it
      // must not extend the path's prefix (the CFC label persistence in
      // prepareBoundaryCommit itself appends ["cfc"] attempts after
      // verification; counting those would also make the bound depend on
      // prepare-internal activity). A document-root write replaces the whole
      // envelope, value included; it becomes the payload root and overlaps
      // every path in the document.
      const path = canonicalizeDocumentPath(attempt.path);
      if (path === undefined) continue;
      const key = targetKey({
        space: attempt.space,
        id: attempt.id as URI,
        scope: normalizeCellScope(attempt.scope),
      });
      let list = byTarget.get(key);
      if (list === undefined) {
        list = [];
        byTarget.set(key, list);
      }
      list.push({ path, journalIndex: attempt.journalIndex });
    }
    return byTarget;
  };
  return {
    boundFor(target, path) {
      const attempts = load().get(targetKey(target));
      if (attempts === undefined || attempts.length === 0) return Infinity;
      // Wildcard entries bound at their concrete prefix: every write
      // overlapping a concrete instantiation of the pattern also overlaps
      // the concrete prefix, so this can only raise the bound (gate more
      // reads) — conservative.
      const wildcardIndex = path.indexOf("*");
      const probe = wildcardIndex === -1 ? path : path.slice(0, wildcardIndex);
      let bound = -Infinity;
      for (const attempt of attempts) {
        if (
          concretePathHasPrefix(probe, attempt.path) ||
          concretePathHasPrefix(attempt.path, probe)
        ) {
          if (attempt.journalIndex > bound) bound = attempt.journalIndex;
        }
      }
      return bound === -Infinity ? Infinity : bound;
    },
    sawLoggedAttempts() {
      return load().size > 0;
    },
  };
};

// Stage 0 of the value-level-provenance design
// (docs/specs/cfc-value-level-provenance.md §6, SC-24): per-prepare
// precision counters measuring how much the shipped D4 prefix narrows the
// gated-read set versus the pre-D4 transaction-global gate, before any span
// machinery exists. Measurement only: nothing here feeds an enforcement
// decision, the summary is collected exclusively when a hook consumes it,
// and the hook-absent path pays one presence check.

/** How a protected write's activity-clock bound was obtained. */
export type CfcPrefixBoundSource =

  /** A logged overlapping write attempt — the prefix engaged. */
  | "real"
  /**
   * +Infinity fallback: the transaction logged write attempts, but none
   * overlapped this path (e.g. the entry was made applicable by an
   * attempted-but-unapplied write). Transaction-global gating for this
   * write.
   */
  | "infinityFallback"
  /**
   * The transaction logged no ordered write attempt at all — a backend
   * without the activity clock, or a transaction whose only overlapping
   * writes were never applied. Every bound degrades to +Infinity.
   */
  | "clockLess";

/** Per-protected-write detail row of a CfcPrefixProvenanceSummary. */
export type CfcPrefixProvenanceWrite = {
  /** Document id of the protected write's target. */
  id: string;

  /**
   * Protected schema-entry path as an RFC 6901 JSON pointer (e.g. "/out";
   * "" is the root; "~"/"/" in property names escape as "~0"/"~1"), so
   * consumers can recover the exact segments via parsePointer.
   */
  path: string;

  boundSource: CfcPrefixBoundSource;

  /** Gated reads within this write's D4 prefix (post-S7-exemption). */
  prefixGatedReads: number;

  /** What the pre-D4 transaction-global gate would have counted. */
  txGlobalGatedReads: number;

  /** Provenance-only reads within the prefix the S7 exemption excluded. */
  s7ExemptionFires: number;
};

/**
 * Per-prepare D4 precision summary, emitted at most once per
 * prepareBoundaryCommit — and only when at least one protected write
 * (a schema entry with requiredIntegrity or maxConfidentiality applying to
 * an attempted write) was measured.
 */
export type CfcPrefixProvenanceSummary = {
  /** Protected writes measured (may exceed writes.length — see the cap). */
  protectedWrites: number;

  /** Sum of per-write prefix-gated read counts. */
  prefixGatedReads: number;

  /** Sum of per-write pre-D4 transaction-global gated-read counts. */
  txGlobalGatedReads: number;

  /** Bound-source classification counts across protected writes. */
  boundSources: {
    real: number;
    infinityFallback: number;
    clockLess: number;
  };

  /** Total S7 provenance-only exemption fires within prefixes. */
  s7ExemptionFires: number;

  /**
   * Non-internal read activities without an activity-clock position,
   * treated at -Infinity (joining every prefix). Deliberate -Infinity
   * trigger reads and write-destination reads, which join no prefix, are
   * not counted. Same read set for every protected
   * write, so this is per-prepare, not per-write.
   */
  clockLessReads: number;

  /** Per-write detail, capped at CFC_PREFIX_PROVENANCE_MAX_WRITES. */
  writes: CfcPrefixProvenanceWrite[];
};

/** Cap on the per-write detail list in a CfcPrefixProvenanceSummary. */
export const CFC_PREFIX_PROVENANCE_MAX_WRITES = 16;

/** Optional measurement hooks threaded into prepareBoundaryCommit. */
export type CfcPrepareInstrumentation = {
  onPrefixProvenance?: (summary: CfcPrefixProvenanceSummary) => void;
};

const createPrefixProvenanceSummary = (): CfcPrefixProvenanceSummary => ({
  protectedWrites: 0,
  prefixGatedReads: 0,
  txGlobalGatedReads: 0,
  boundSources: { real: 0, infinityFallback: 0, clockLess: 0 },
  s7ExemptionFires: 0,
  clockLessReads: 0,
  writes: [],
});

// Structural-link provenance atoms the runtime mints when a value is
// dereferenced / fetched. They describe HOW a value was obtained, never an
// endorsement an author can require via requiredIntegrity.
//
// `LinkReference` is retired (spec §15.4) and nothing mints it. A label
// stored before the retirement still carries it, and it stays what it was
// there: provenance of a reference, never an endorsement.
const STRUCTURAL_LINK_PROVENANCE_ATOM_TYPES = new Set<string>([
  CFC_ATOM_TYPE.LinkReference,
  CFC_ATOM_TYPE.Origin,
]);

const isNonEndorsementProvenanceAtom = (atom: unknown): boolean =>
  (isObjectOrArray(atom) && typeof atom.type === "string" &&
    STRUCTURAL_LINK_PROVENANCE_ATOM_TYPES.has(atom.type)) ||
  // The current-principal claim family (authored-by / represents-principal) is
  // an identity provenance claim gated separately by
  // currentPrincipalIntegrityReason, never a requiredIntegrity target.
  isCurrentPrincipalClaimAtom(atom);

// A consumed read whose label carries no confidentiality and whose integrity is
// ENTIRELY non-endorsement provenance (a link reference / origin / a
// current-principal claim) is structural plumbing, not a data input. It must
// not gate a requiredIntegrity write: the quantification would otherwise
// false-reject an unrelated protected write (audit S7 — e.g.
// cfc-group-chat-demo's admin grant reads adminRegistry.bootstrapAdmin.subject,
// label [represents-principal, LinkReference], and that lookup fails the admins
// list's requiredIntegrity:[group-chat-admin]). A read carrying ANY
// confidentiality, or any genuine endorsement integrity atom, stays in the gate
// — that keeps the cross-cell prompt-injection screen sound (its briefing reads
// carry confidentiality; its endorsement reads carry real integrity).
//
// D4 scoped this exemption to each write's read prefix (both #4015 follow-ons
// landed — docs/specs/cfc-write-prefix-provenance.md §5): a provenance read
// past the last write overlapping a protected path no longer needs exempting
// (the prefix already excludes it), so the exemption only ever fires for
// provenance reads that could have fed the write. Provenance-only reads still
// count as "the write had labeled input" for the #14 empty-prefix arm — the
// group-chat admin-grant shape (provenance lookup + protected write, no
// endorsed read) must keep committing.
const isProvenanceOnlyConsumedLabel = (label: IFCLabel): boolean => {
  if ((label.confidentiality?.length ?? 0) > 0) return false;
  const integrity = label.integrity ?? [];
  return integrity.length > 0 &&
    integrity.every(isNonEndorsementProvenanceAtom);
};

// Trust context for CONCEPT-valued requiredIntegrity floors (Epic D5): the
// deployment trust closure plus the acting principal, built from tx CFC state
// exactly like `evaluateGatedConfidentiality` — SAME resolver, SAME acting
// principal — so the floor gates and the exchange-rule guards agree on concept
// satisfaction. A concept floor ("minted by a valid GPS measurement") then
// accepts any concrete atom above the concept in THIS user's closure; plain
// (concrete/pattern) floors ignore it (inv-11: concrete integrity portable,
// concept satisfaction acting-principal scoped).
const cfcFloorTrustContext = (
  tx: IExtendedStorageTransaction,
): CfcFloorTrustContext => {
  const state = tx.getCfcState();
  return {
    trustResolver: createTrustResolver(state.trustConfig),
    actingPrincipal: state.trustSnapshot?.actingPrincipal,
  };
};

/**
 * One read `verifyInputRequirements` quantifies over, at its activity-clock
 * position. A read without one (journal-less backend) is treated as
 * preceding every write: it joins every prefix, which is the conservative
 * direction.
 */
type InputRead = Omit<IReadActivity, "journalIndex"> & {
  journalIndex: number;
};

/** Metadata with no marker of its own, which says what it inherits. */
const UNMARKED_METADATA: NonNullable<IReadActivity["meta"]> = Object.freeze(
  {},
);

/**
 * Whether what `meta` says of its reads can no longer change: it is frozen
 * with a prototype that is `Object.prototype` or none. What
 * `Object.prototype` says is compared apart
 * (`InputReadSnapshot.inheritedInternal`).
 */
const classificationIsFixed = (meta: IReadActivity["meta"]): boolean => {
  if (!Object.isFrozen(meta)) return false;
  const prototype = Object.getPrototypeOf(meta);
  return prototype === Object.prototype || prototype === null;
};

/** The reads an `InputReadView` holds, and what they were built from. */
type InputReadSnapshot = {
  // What the reads were copied from: every record the transaction offered,
  // in order, the metadata object each carried, and whether each distinct
  // metadata object classed its reads as the verifier's own. A record keeps
  // its place in the transaction's list while that classification changes,
  // by its metadata being replaced or changed in place.
  // `list` is the object the transaction handed out, and `revision` what it
  // returned on freezing the records of that list, or `undefined` where it
  // froze none.
  list: Iterable<IReadActivity>;
  revision: number | undefined;
  records: readonly IReadActivity[];
  metas: readonly IReadActivity["meta"][];
  // The distinct metadata objects whose classification can change, each
  // with how it classed its reads, and how metadata that carries no marker
  // of its own classed its reads, which is what its prototype says.
  openMetas: readonly (readonly [IReadActivity["meta"], boolean])[];
  inheritedInternal: boolean;
  triggerCount: number;
  reads: readonly InputRead[];
  // The value path each read observes, or `undefined` for a read of one of
  // the document's own members, which observes no payload and so consumes no
  // payload label. Captured before any envelope resolves: backend reads may
  // mutate a caller-owned path array.
  gatePaths: readonly (ValuePath | undefined)[];
  // Stage-0 measurement: the reads lacking a clock position.
  clockLessReads: number;
};

/**
 * The labeled reads a protected entry's input checks quantify over, built
 * from the input reads whose documents resolved to a label with values. The
 * write path's own reads of its destination (`writeDestinationRead`,
 * §18.6.2) are not among them: no program asked for them, and what they
 * return decides which writes are emitted, never a written value. A read the
 * program made of the same place carries no marker and still gates.
 * Returns what the per-entry checks consume: each read's gate path, its
 * effective label, and the labeled locations it consumed, resolved on first
 * ask.
 */
const buildGatedInputReads = (
  tx: IExtendedStorageTransaction,
  reads: readonly InputRead[],
  gatePaths: readonly (ValuePath | undefined)[],
  sourceMetadata: readonly (CfcMetadata | undefined)[],
) => {
  // One path index per document's label map, built for the per-access join
  // the first time it resolves a read of that document.
  const labelIndexes = new Map<CfcMetadata, ConsumedLabelIndex>();
  const labelIndexOf = (metadata: CfcMetadata): ConsumedLabelIndex => {
    let index = labelIndexes.get(metadata);
    if (index === undefined) {
      index = new ConsumedLabelIndex(metadata.labelMap.entries);
      labelIndexes.set(metadata, index);
    }
    return index;
  };
  const gatedReads = reads.flatMap((read, index) => {
    const path = gatePaths[index];
    if (path === undefined) return [];
    const metadata = sourceMetadata[index];
    const selection = {
      nonRecursive: read.nonRecursive,
      consumes: "all" as const,
    };
    let locations: readonly ConsumedLocation[] | undefined;
    return [{
      ...read,
      path,
      label: effectiveReadLabel(metadata, path, selection),
      // The labeled locations the read consumed, as the per-access join
      // reads them (`access-integrity.ts`), resolved on first ask.
      locations: (): readonly ConsumedLocation[] =>
        locations ??= metadata === undefined ? [] : consumedLocations(
          stringTupleKey([
            read.space,
            read.id,
            normalizeCellScope(read.scope),
          ]),
          // Only the entries bearing on the read, so the locations are
          // resolved over them rather than over the whole document.
          consumedEntriesForRead(
            metadata,
            path,
            selection,
            labelIndexOf(metadata),
          ),
          path,
          read.nonRecursive,
        ),
    }];
  }).filter((read) =>
    !isWriteDestinationRead(read.meta) &&
    read.label !== undefined &&
    // A present-but-empty label ({} — no atoms) is the same trust level as
    // an absent one (excluded above); whether metadata materialized an
    // empty entry is a persistence/sync artifact and must not decide gate
    // membership.
    hasLabelValues(read.label)
  );
  // Label-metadata observations (inv-12 Stage 2) join the gate with their
  // pre-resolved §4.6.4.2 population labels. Like trigger reads they have
  // no journal position, so they sit at -Infinity and join EVERY protected
  // write's prefix — the conservative direction for a screen, and only new
  // introspection-using code ever records one (no existing flow regresses).
  // Confidentiality-only records: never provenance-only, never a floor
  // witness.
  for (
    const [index, observation] of tx.getCfcState().labelMetadataObservations
      .entries()
  ) {
    gatedReads.push({
      space: observation.target.space,
      id: observation.target.id as URI,
      scope: normalizeCellScope(observation.target.scope),
      path: canonicalizeLogicalPath(observation.target.path),
      type: "application/json",
      meta: {},
      journalIndex: -Infinity,
      label: { confidentiality: [...observation.confidentiality] },
      locations: () => [
        labelMetadataLocation(observation.confidentiality, index),
      ],
    });
  }
  for (
    const observation of tx.getCfcState().externalContentObservations ?? []
  ) {
    const gateLabel: IFCLabel = {
      confidentiality: observation.flow.confidentiality,
      integrity: observation.consumed.integrity,
    };
    if (!hasLabelValues(gateLabel)) continue;
    gatedReads.push({
      ...observation.source,
      id: observation.source.id as URI,
      path: canonicalizeLogicalPath(observation.source.path),
      type: "application/json",
      meta: {},
      journalIndex: -Infinity,
      label: gateLabel,
      locations: () => observation.locations,
    });
  }
  return gatedReads;
};

/**
 * The reads `verifyInputRequirements` quantifies over, held for one boundary
 * pass. Every target the pass verifies, under each of its verification
 * schemas, asks for the same reads, the same stored envelope behind each,
 * and the same labeled set, and a pass may verify hundreds of targets, so
 * each is built once and reused while what it was built from stands.
 *
 * The reads are the transaction's potentially external read activities,
 * runtime-internal verifier reads excluded, and its trigger reads (§8.9.2 /
 * SC-3, H5): a handler scheduled by a labeled write must satisfy
 * `requiredIntegrity` even if its branch never re-reads that write, so they
 * join the gate when enabled, at `-Infinity`, since their invalidating
 * writes scheduled the run and so logically precede every write in the
 * attempt (doc §4). The view reads the transaction's activity again on
 * every ask, since a record's internal-verifier classification is its
 * metadata's and can change while the record keeps its place. It copies
 * the reads again only when the records differ, one carries another
 * metadata object, or a metadata object classes its reads otherwise than
 * it did, so a read recorded or reclassified during the pass reaches the
 * targets verified after it. Each ask has the transaction freeze the
 * records it lists (`freezeReadActivityRecords`), so a record the view has
 * copied refuses another metadata object, and an ask of a transaction that
 * lists the records it listed classifies each distinct metadata object
 * again and compares no record.
 * The resolver's generation says whether a write retired an envelope the
 * view resolved. The view is deliberately class-blind (`consumes: "all"`):
 * the gate is a screen over everything the transaction consumed, and
 * over-inclusive quantification is the fail-safe direction for it;
 * per-class narrowing of consumers is C4. Provenance-only reads are not
 * filtered here: the S7 exemption is applied per entry, inside that entry's
 * prefix. Distinct from the egress side's consumed set
 * (`collectConsumedLabel`), which stays transaction-global — a sink request
 * records no per-write provenance, so the whole consumed set is the sound
 * over-approximation there (doc §7.4).
 */
export class InputReadView {
  readonly #tx: IExtendedStorageTransaction;
  #reads?: InputReadSnapshot;
  #resolved?: {
    reads: readonly InputRead[];
    generation: number;
    sourceMetadata: readonly (CfcMetadata | undefined)[];
  };
  #gated?: {
    sourceMetadata: readonly (CfcMetadata | undefined)[];
    observationCount: number;
    externalObservationCount: number;
    gatedReads: ReturnType<typeof buildGatedInputReads>;
  };

  #recordsCompared = 0;
  #metadataObjectsClassified = 0;

  /** Binds the view to the transaction whose reads it holds. */
  constructor(tx: IExtendedStorageTransaction) {
    this.#tx = tx;
  }

  /**
   * How many records the asks so far compared with the copy the view held:
   * every record at each ask of a transaction that does not freeze its
   * records or hands out another list, and none otherwise.
   */
  get recordsCompared(): number {
    return this.#recordsCompared;
  }

  /**
   * How many metadata objects the asks so far classified again: at each
   * ask that held a copy, each distinct object of that copy that is not
   * frozen.
   */
  get metadataObjectsClassified(): number {
    return this.#metadataObjectsClassified;
  }

  /**
   * Every read, each carrying a document-rooted path, as a read activity
   * does: the transaction's reads as they stand at this ask, which the
   * envelopes and the labeled set below then describe until the next ask.
   * Counts, per ask, whether the set was copied for it or reused; a boundary
   * pass asks once per schema it verifies a target under.
   */
  reads(): readonly InputRead[] {
    const before = this.#reads;
    const current = this.#current();
    this.#tx.noteCfcPreparationWork(
      current === before ? "inputReadViewsReused" : "inputReadViewsBuilt",
    );
    return current.reads;
  }

  /** How many of the reads the last `reads()` saw lack a clock position. */
  clockLessReads(): number {
    return this.#held().clockLessReads;
  }

  /**
   * The stored envelope of each read's document, in the order of `reads()`,
   * resolved through `resolver` as it stands after its refresh. Resolving
   * propagates an unreadable-envelope refusal, so a transaction that
   * consumed such a document fails closed whether or not anything asks what
   * its label says.
   */
  sourceMetadata(
    resolver: VerifierMetadataResolver,
  ): readonly (CfcMetadata | undefined)[] {
    const { reads } = this.#held();
    const generation = resolver.generation;
    if (
      this.#resolved?.reads !== reads ||
      this.#resolved.generation !== generation
    ) {
      this.#resolved = {
        reads,
        generation,
        sourceMetadata: reads.map((read) =>
          resolver.read(
            read.space,
            read.id,
            normalizeCellScope(read.scope),
            read.type ?? "application/json",
          )
        ),
      };
    }
    return this.#resolved.sourceMetadata;
  }

  /**
   * The labeled reads a protected entry quantifies over, with the
   * transaction's label-metadata and external-content observations joined.
   * Resolving one read's label joins every entry of that document's stored
   * label map that bears on the read path, so the set costs the read count
   * times those maps' sizes, and it is kept until a read, an envelope or an
   * observation it was built from changes.
   */
  gatedReads(
    resolver: VerifierMetadataResolver,
  ): ReturnType<typeof buildGatedInputReads> {
    const sourceMetadata = this.sourceMetadata(resolver);
    const state = this.#tx.getCfcState();
    const observationCount = state.labelMetadataObservations.length;
    const externalObservationCount =
      state.externalContentObservations?.length ?? 0;
    if (
      this.#gated?.sourceMetadata !== sourceMetadata ||
      this.#gated.observationCount !== observationCount ||
      this.#gated.externalObservationCount !== externalObservationCount
    ) {
      this.#gated = {
        sourceMetadata,
        observationCount,
        externalObservationCount,
        gatedReads: buildGatedInputReads(
          this.#tx,
          this.#held().reads,
          this.#held().gatePaths,
          sourceMetadata,
        ),
      };
    }
    return this.#gated.gatedReads;
  }

  /**
   * Helper for `reads()`, which returns the snapshot the view holds while it
   * still stands for the transaction's activity, and otherwise builds one.
   * This is the one place the view reads that activity.
   */
  #current(): InputReadSnapshot {
    const tx = this.#tx;
    const raw = tx.getPotentiallyExternalReadActivities?.() ??
      tx.getReadActivities?.() ?? [];
    const rawList: readonly IReadActivity[] = Array.isArray(raw)
      ? raw
      : [...raw];
    const revision = tx.freezeReadActivityRecords?.();
    const triggers = triggerReadSources(tx);
    const held = this.#reads;
    if (held !== undefined && held.triggerCount === triggers.length) {
      // The transaction says its list holds the records it held, each frozen
      // with the metadata object it had, so only what those objects say can
      // differ.
      const sameRecords = revision !== undefined &&
        revision === held.revision && raw === held.list &&
        rawList.length === held.records.length;
      if (!sameRecords) this.#recordsCompared += rawList.length;
      this.#metadataObjectsClassified += held.openMetas.length;
      if (
        (sameRecords || InputReadView.#sameRecords(held, rawList)) &&
        InputReadView.#classifiedAsHeld(held)
      ) {
        return held;
      }
    }
    let clockLessReads = 0;
    const metas: IReadActivity["meta"][] = [];
    const internalByMeta = new Map<IReadActivity["meta"], boolean>();
    const reads: InputRead[] = [];
    for (const read of rawList) {
      const meta = read.meta;
      metas.push(meta);
      let internal = internalByMeta.get(meta);
      if (internal === undefined) {
        internal = isInternalVerifierRead(meta);
        internalByMeta.set(meta, internal);
      }
      if (internal) continue;
      if (
        read.journalIndex === undefined && !isWriteDestinationRead(meta)
      ) clockLessReads += 1;
      reads.push({ ...read, journalIndex: read.journalIndex ?? -Infinity });
    }
    for (const read of triggers) {
      // A trigger read names a payload path, so its document path is that
      // path under `value`.
      reads.push({
        ...read,
        path: toDocumentPath(["value", ...read.path]),
        journalIndex: -Infinity,
      });
    }
    const openMetas: [IReadActivity["meta"], boolean][] = [];
    for (const entry of internalByMeta) {
      if (!classificationIsFixed(entry[0])) openMetas.push(entry);
    }
    this.#reads = {
      list: raw,
      revision,
      // A copy, so the records compared at the next ask are the ones this
      // snapshot was built from even where the transaction hands out its
      // own growing list.
      records: [...rawList],
      metas,
      openMetas,
      inheritedInternal: isInternalVerifierRead(UNMARKED_METADATA),
      triggerCount: triggers.length,
      reads,
      gatePaths: reads.map((read) => canonicalizeDocumentPath(read.path)),
      clockLessReads,
    };
    return this.#reads;
  }

  /**
   * Helper for the members that describe the reads, which returns the
   * snapshot the last `reads()` saw without reading the transaction's
   * activity again, or builds the first one where nothing has asked yet.
   */
  #held(): InputReadSnapshot {
    return this.#reads ?? this.#current();
  }

  /**
   * Helper for `#current()`, which says whether `held` was built from
   * exactly `records`, each carrying the metadata object it carried. It
   * reads every record, which a record that is not frozen needs: its
   * metadata can be replaced while it keeps its place.
   */
  static #sameRecords(
    held: InputReadSnapshot,
    records: readonly IReadActivity[],
  ): boolean {
    if (records.length !== held.records.length) return false;
    for (let index = 0; index < records.length; index++) {
      const read = records[index];
      if (read !== held.records[index] || read.meta !== held.metas[index]) {
        return false;
      }
    }
    return true;
  }

  /**
   * Helper for `#current()`, which says whether each metadata object of
   * `held` classes its reads as it did. The classification is the metadata
   * object's, which can change in place unless the object is frozen, so
   * each distinct object that is not is classified once per ask. The count
   * of those is what an ask costs: a site that records each read under a
   * metadata object of its own makes that count follow the reads unless it
   * freezes the object.
   */
  static #classifiedAsHeld(held: InputReadSnapshot): boolean {
    if (isInternalVerifierRead(UNMARKED_METADATA) !== held.inheritedInternal) {
      return false;
    }
    for (const [meta, internal] of held.openMetas) {
      if (isInternalVerifierRead(meta) !== internal) return false;
    }
    return true;
  }
}

const verifyInputRequirements = (
  tx: IExtendedStorageTransaction,
  schema: JSONSchema,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  // The target's stored envelope, as the commit read it.
  stored: ReadableStoredCfcEnvelope,
  // Resolves the implementation identities that authored the schema
  // write-policy inputs a claim at a field path governs: the longest-prefix
  // input on this cell, and every input beneath the path. `writeAuthorizedBy`
  // is verified per field against each of them, so two protected fields on the
  // same cell written under different identities are each checked against the
  // correct one, and a write beneath a claimed path answers to the claim.
  identitiesForPath: (
    path: readonly string[],
  ) => readonly (ImplementationIdentity | undefined)[],
  // D4 write-prefix provenance (docs/specs/cfc-write-prefix-provenance.md):
  // the per-path last-overlapping-write bounds each entry's input checks
  // quantify under.
  prefixBounds: WritePrefixBounds,
  metadataResolver: VerifierMetadataResolver,
  // The boundary pass's reads, resolved through `metadataResolver`.
  inputReads: InputReadView,
  // Stage-0 precision counters (docs/specs/cfc-value-level-provenance.md §6),
  // accumulated across the boundary pass. undefined — the default, whenever
  // no onPrefixProvenance hook is installed — skips all measurement.
  provenance?: CfcPrefixProvenanceSummary,
  // A write that changes nothing defers only its writer refusal: a preserved
  // runtime output, or an argument slot a setup replay carries over and
  // leaves as it found it. The persist loop must prove the final envelope unchanged before
  // discarding this reason.
  deferWriterRefusal?: (reason: string, path: readonly string[]) => boolean,
  // A host's policy application writes nothing, so no writer claim governs it
  // (see `writeIsPolicyApplication`).
  policyApplication = false,
  // `verdict` says whether the failure is a VERDICT on the data (see
  // cfc/verdict-reason.ts): every check here is, except a `maxConfidentiality`
  // miss whose policy evaluation could not resolve a manifest or grant — the
  // label was left un-rewritten, so the attempt after the referenced document
  // syncs can fit, and tagging it terminal would strand that write.
): { reason: string; verdict: boolean } | undefined => {
  // The reads this verification quantifies over are the boundary pass's
  // view (`InputReadView`), shared by every target the pass verifies. The
  // ask fixes the reads that the envelopes and the labeled set below
  // describe.
  inputReads.reads();
  // Candidate-read inspection is an extension seam and may expose writes made
  // while producing the current view. Refresh after that inspection so every
  // envelope resolution observes those writes.
  metadataResolver.refresh();
  const schemaEntries = requirementBoundEntries(
    schema,
    inputRequirementBindings(tx, target.space),
  );
  // The stored envelope of each read's document is resolved here, ahead of
  // the label: `storedMetadataFor` refuses an envelope this build cannot
  // interpret, by version or by shape, and a transaction that consumed such
  // a document fails closed whether or not anything asks what its label
  // says. That refusal must not depend on what a target declares, nor on
  // whether the measurement dial is on.
  inputReads.sourceMetadata(metadataResolver);
  if (provenance !== undefined) {
    provenance.clockLessReads = inputReads.clockLessReads();
  }
  // Only the measurement dial, and a schema entry that declares
  // `requiredIntegrity` or `maxConfidentiality` and applies to an attempted
  // write, read the labeled set, so it is resolved where one of them asks.
  const gatedReadsOf = () => inputReads.gatedReads(metadataResolver);

  // Stage-0 measurement: the pre-D4 comparison baseline. Before D4 the gate
  // quantified over every labeled read with the S7 provenance-only exemption
  // applied transaction-globally — so the baseline is the label filter
  // without the prefix condition. The clock-less count describes the read
  // set visible to the latest target, including any reads recorded earlier in
  // preparation. The dial therefore resolves the whole set.
  const txGlobalGatedReads = provenance === undefined ? 0 : gatedReadsOf()
    .filter((read) => !isProvenanceOnlyConsumedLabel(read.label!))
    .length;

  for (const entry of schemaEntries) {
    if (
      !ifcEntryAppliesToAttemptedWrite(
        tx,
        target,
        entry.path,
        entry.schema,
        entry.root,
        entry.conditional === true,
      )
    ) {
      continue;
    }
    const ifc = entry.schema.ifc;
    const unsupportedTrustSensitive = unsupportedTrustSensitiveReason(
      entry.schema,
      entry.path,
    );
    if (unsupportedTrustSensitive !== undefined) {
      return { reason: unsupportedTrustSensitive, verdict: true };
    }
    const disallowedClause = disallowedAuthoredClauseReason(
      entry.schema,
      entry.path,
    );
    if (disallowedClause !== undefined) {
      return { reason: disallowedClause, verdict: true };
    }
    const unboundRequirement = unboundInputRequirementReason(
      entry.schema,
      entry.path,
    );
    if (unboundRequirement !== undefined) {
      return { reason: unboundRequirement, verdict: true };
    }
    const currentPrincipalFailure = currentPrincipalIntegrityReason(
      tx,
      target,
      stored,
      entry.schema,
      entry.path,
    );
    if (currentPrincipalFailure !== undefined) {
      return { reason: currentPrincipalFailure, verdict: true };
    }
    let writeAuthorizedByFailure: string | undefined;
    for (const identity of identitiesForPath(entry.path)) {
      writeAuthorizedByFailure = writeAuthorizedByReason(
        tx,
        entry.schema.ifc.writeAuthorizedBy,
        entry.path,
        target.space,
        identity,
      );
      if (writeAuthorizedByFailure !== undefined) break;
    }
    const setupProjection = setupProjectionSourceMatchesValue(
      tx,
      target,
      entry.path,
    ) || writeIsPatternSetupInitialization(tx, target, entry.path) ||
      writeIsRuntimeInitialization(
        tx,
        target,
        stored,
        entry.path,
        "writeAuthorizedBy",
      ) ||
      writeIsOwnerAdoption(tx, target, entry.path) || policyApplication;
    if (writeAuthorizedByFailure !== undefined && !setupProjection) {
      if (deferWriterRefusal?.(writeAuthorizedByFailure, entry.path) !== true) {
        return { reason: writeAuthorizedByFailure, verdict: true };
      }
    }
    const alternatives = writePolicyAlternatives(ifc);
    if (alternatives !== undefined) {
      const failure = writePolicyAnyOfReason(
        tx,
        target,
        entry.path,
        alternatives,
        identitiesForPath(entry.path),
        {
          writer: setupProjection,
          gesture: policyApplication ||
            setupProjectionSourceMatchesValue(tx, target, entry.path) ||
            writeInstallsInitialSchemaDefault(
              tx,
              target,
              entry.path,
              entry.schema,
            ) ||
            writeIsRuntimeInitialization(
              tx,
              target,
              stored,
              entry.path,
              "uiContract",
            ),
        },
        deferWriterRefusal,
      );
      if (failure !== undefined) return { reason: failure, verdict: true };
    }
    const requiredIntegrity = ifc.requiredIntegrity ?? [];
    const maxConfidentiality = ifc.maxConfidentiality;
    const protectedEntry = requiredIntegrity.length > 0 ||
      maxConfidentiality !== undefined;
    // D4: quantify this entry's input checks over its own read prefix —
    // labeled reads whose clock position precedes the last write attempt
    // overlapping this path. A read at-or-after that write provably did not
    // feed the committed value here (structural fact, doc §4), so it no
    // longer gates this entry. A +Infinity bound (order unknown for this
    // path) keeps every read: transaction-global, the pre-D4 conservative
    // behavior.
    const bound = protectedEntry
      ? prefixBounds.boundFor(target, entry.path)
      : -Infinity;
    // Provenance-only reads (link/origin/current-principal, no
    // confidentiality) are structural plumbing, not endorsable inputs —
    // exempting them stops the quantification from false-rejecting unrelated
    // protected writes (audit S7), now only ever needed for reads WITHIN the
    // prefix. Confidentiality- or endorsement-bearing reads stay, keeping
    // the prompt-injection screen sound.
    const gating = protectedEntry
      ? gatedReadsOf().filter((read) =>
        read.journalIndex < bound &&
        !isProvenanceOnlyConsumedLabel(read.label!)
      )
      : [];
    // Stage-0 precision counters (cfc-value-level-provenance.md §6): what
    // the shipped prefix did for THIS protected write versus the pre-D4
    // transaction-global quantification. Recorded before the entry's own
    // checks so a rejecting write is still measured; nothing below reads
    // these values.
    if (provenance !== undefined && protectedEntry) {
      let inPrefix = 0;
      for (const read of gatedReadsOf()) {
        if (read.journalIndex < bound) inPrefix += 1;
      }
      // Within-prefix reads excluded as provenance-only structural plumbing
      // — exactly where the S7 exemption still fires under D4.
      const s7ExemptionFires = inPrefix - gating.length;
      const boundSource: CfcPrefixBoundSource = bound !== Infinity
        ? "real"
        : prefixBounds.sawLoggedAttempts()
        ? "infinityFallback"
        : "clockLess";
      provenance.protectedWrites += 1;
      provenance.prefixGatedReads += gating.length;
      provenance.txGlobalGatedReads += txGlobalGatedReads;
      provenance.boundSources[boundSource] += 1;
      provenance.s7ExemptionFires += s7ExemptionFires;
      if (provenance.writes.length < CFC_PREFIX_PROVENANCE_MAX_WRITES) {
        provenance.writes.push({
          id: target.id,
          // RFC 6901 escaping, so a consumer can round-trip the pointer to
          // the exact schema-entry segments even when a property name
          // contains "/" or "~" (parsePointer is the inverse).
          path: encodePointer(entry.path),
          boundSource,
          prefixGatedReads: gating.length,
          txGlobalGatedReads,
          s7ExemptionFires,
        });
      }
    }
    // An empty gating set passes here — but it is NOT the pre-D4 vacuous
    // pass (audit #14, "a requiredIntegrity gate whose consumed set is empty
    // passes"). The prefix makes the empty case a sound DELEGATION: with no
    // read that could have fed the write, the only possible endorsement is
    // the one the written value itself carries, and that is exactly what the
    // D3 write floor verifies (same schema entry, same derivation —
    // `verifyWriteFloor` below) under its staged dial. Under
    // `cfcWriteFloor:"enforce"` an empty-prefix floored write with no
    // credited value rejects there ("write floor failed"); rejecting here
    // too would only duplicate that reason, and rejecting UNCONDITIONALLY
    // (dial off/observe) would break the floor's pinned byte-compat rollout
    // — the read-side half of #14 rides the same dial as the write-side
    // half by design.
    if (requiredIntegrity.length > 0 && gating.length > 0) {
      // Coherent satisfaction (§8.10.3, §8.8, Epic B5): each requirement must
      // be met by ONE witness, by its key, that every consumed observation
      // carries, not by a different witness per observation — "each input
      // was screened by someone" is not "the inputs were screened". A whole
      // read is a traversal over primitive observations (§4.6.3), so each
      // location a gated read consumed is one observation, and a witness one
      // location carries and another lacks is no witness for the object. A
      // read none of whose locations is labeled is one observation under its
      // own label. §3.1.6.2's join labels a derived value, not an input
      // check. Quantifies over D4's per-write prefix `gating`, not the
      // transaction-global gate-visible read set.
      const ok = cfcIntegritySatisfiesFloorCoherently(
        gating.flatMap((read) => {
          const locations = read.locations();
          return locations.length === 0
            ? [read.label?.integrity ?? []]
            : locations.map((location) => location.integrity);
        }),
        requiredIntegrity,
        cfcFloorTrustContext(tx),
      );
      if (!ok) {
        return {
          reason: `requiredIntegrity failed at /${entry.path.join("/")}`,
          verdict: true,
        };
      }
    }

    // undefined means no ceiling; a declared (even empty) ceiling is enforced.
    // An empty ceiling is "public only": any consumed confidential atom fails.
    // Quantifies over the same prefix-scoped gating set as requiredIntegrity
    // (a read past the last overlapping write cannot have fed this value);
    // an empty set passes — a ceiling over nothing consumed is genuinely
    // satisfied. `maxConfidentiality` is declared with the D4 `bound` above.
    if (maxConfidentiality !== undefined && gating.length > 0) {
      // The pre-dial membership check, kept verbatim as the `off` path (and
      // the `observe` decision path — observe evaluates but never decides
      // differently) — EXCEPT for commitment forms (inv-12 Stage 1): a
      // consumed label whose clause was persisted committed
      // (`User({digestOf: H(alice)})`) must still fit a plaintext ceiling
      // naming the same principal, independent of the policy-evaluation
      // dial — the deepEqual freeze predates the representation transform
      // and would otherwise reject legitimately-protected cross-space
      // entries (codex/cubic P1 on the Stage 1 PR). Pre-Stage-1 data
      // carries no markers, so the extra arm is byte-inert for it; the
      // containment pre-check keeps the dominant plaintext path a single
      // deepEqual per pair.
      const fitsLegacy = (confidentiality: readonly CfcConfClause[]): boolean =>
        confidentiality.every((value) =>
          maxConfidentiality.some((allowed) =>
            deepEqual(allowed, value) ||
            ((containsCfcFieldCommitment(value) ||
              containsCfcFieldCommitment(allowed)) &&
              commitmentAwareEquals(allowed, value))
          )
        );
      const mode = tx.getCfcState().policyEvaluationMode;
      let ceilingResolutionIncomplete = false;
      const ok = gating.every((read) => {
        const confidentiality = read.label?.confidentiality ?? [];
        if (mode === "off") return fitsLegacy(confidentiality);
        // Evaluate the consumed label to fixpoint (Epic B5). No boundary
        // atoms: this is a write-target input gate, not a sink. A gated
        // WRITE is a consuming site for single-use grants — the ceiling
        // decision persists with the written value — but only under the
        // enforce dial, where this evaluation's outcome IS the decision.
        const outcome = evaluateAccessExchange(
          tx,
          confidentiality,
          read.label?.integrity ?? [],
          read.locations,
          [],
          mode === "enforce" ? "consuming" : "observing",
          // The space the label was read from holds its manifests (atomic
          // persistence, spec §4.4.1). The target may receive its copy only
          // from the commit this gate decides, so a lookup there alone
          // would refuse a cold cross-space copy on every attempt.
          read.space,
        );
        if (mode === "enforce") {
          // Exhaustion fails closed; otherwise subsumption-fit the REWRITTEN
          // label (spec §8.10.3 clause fit — flat ceilings keep their
          // conjunctive meaning through atomsOutsideCeiling). A module manifest
          // that did not resolve fails the gate even where the unrewritten
          // label fits (spec §5.3.2): a rule may drop an alternative, so the
          // manifest's rules could have made the label stricter, and the
          // consultation adds no precondition that would catch a replica that
          // has not received it (§4.4.1, commonfabric/specs#109, pending).
          const fits = outcome.exhausted === false &&
            outcome.resolutionFailures.length === 0 &&
            atomsOutsideCeiling(outcome.confidentiality, maxConfidentiality)
                .length === 0;
          if (
            !fits &&
            (outcome.resolutionFailures.length > 0 ||
              outcome.grantResolutionUnavailable)
          ) {
            // The miss was evaluated over a manifest or grant that did not
            // resolve, so the label kept atoms a rewrite might have cleared:
            // not a verdict (see the return-type note above).
            noteModulePolicyResolutionFailures(
              tx,
              `input requirement /${entry.path.join("/")}`,
              outcome.resolutionFailures,
            );
            ceilingResolutionIncomplete = true;
          }
          return fits;
        }
        // observe: decide exactly as `off` would, diagnose the divergence.
        noteModulePolicyResolutionFailures(
          tx,
          `input requirement /${entry.path.join("/")}`,
          outcome.resolutionFailures,
        );
        const decision = fitsLegacy(confidentiality);
        const rewrittenFits = outcome.exhausted === false &&
          atomsOutsideCeiling(outcome.confidentiality, maxConfidentiality)
              .length === 0;
        if (outcome.exhausted) {
          tx.noteCfcDiagnostic(
            `policy-evaluation(observe): fuel exhausted for input ` +
              `requirement at /${entry.path.join("/")}`,
          );
        } else if (decision !== rewrittenFits) {
          tx.noteCfcDiagnostic(
            `policy-evaluation(observe): rewrite would change ` +
              `maxConfidentiality at /${entry.path.join("/")} from ` +
              `${decision ? "fit" : "reject"} to ${
                rewrittenFits ? "fit" : "reject"
              } (${outcome.firings} firings)`,
          );
        }
        return decision;
      });
      if (!ok) {
        // The short-circuit is sound for the verdict: `.every` stops at the
        // FIRST missing read, so an unresolved read behind it goes
        // unexamined — but a miss whose evaluation fully resolved dooms the
        // write on every attempt by itself (the same complete evaluation
        // re-runs identically, and labels only widen), so unexamined reads
        // cannot soften a deterministic miss into a retryable one.
        return {
          reason: `maxConfidentiality failed at /${entry.path.join("/")}`,
          verdict: !ceilingResolutionIncomplete,
        };
      }
    }
  }
  return undefined;
};

const verifyTrustedEventRequirements = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  // The target's stored envelope, as the commit read it.
  stored: ReadableStoredCfcEnvelope,
  schema: JSONSchema,
  // A UI contract names who may write its path, as `writeAuthorizedBy`
  // does, so its refusal is deferred on the same terms as a writer's.
  deferWriterRefusal?: (reason: string, path: readonly string[]) => boolean,
): string | undefined => {
  for (const entry of uiContractsFromSchema(schema)) {
    if (
      !ifcEntryAppliesToAttemptedWrite(
        tx,
        target,
        entry.path,
        entry.schema,
        entry.root,
        entry.conditional === true,
      )
    ) {
      continue;
    }
    if (setupProjectionSourceMatchesValue(tx, target, entry.path)) {
      continue;
    }
    if (
      writeInstallsInitialSchemaDefault(tx, target, entry.path, entry.schema)
    ) {
      continue;
    }
    // A UI contract gates who may write the value, as `writeAuthorizedBy`
    // does, so a runtime initialization satisfies it on the same terms.
    if (
      writeIsRuntimeInitialization(tx, target, stored, entry.path, "uiContract")
    ) {
      continue;
    }
    if (!trustedEventMatchesContract(tx, target, entry.path, entry.contract)) {
      const reason = `missing trusted-event policy input for ${target.id} at /${
        entry.path.join("/")
      }`;
      if (deferWriterRefusal?.(reason, entry.path) === true) continue;
      return reason;
    }
  }
  return undefined;
};

/**
 * Whether the transaction recorded a trusted event for a write to `path` of
 * `target` whose provenance matches `contract`.
 */
const trustedEventMatchesContract = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
  contract: UiContract,
): boolean =>
  writePolicyInputsForDocument(tx, target).some((input) =>
    input.kind === "trusted-event" &&
    input.target.space === target.space &&
    input.target.id === target.id &&
    input.target.scope === target.scope &&
    pathPatternMatches(path, input.target.path) &&
    recordedTrustedEventProvenanceMatchesUiContract(input.provenance, contract)
  );

const verifyExactCopyRequirements = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  schema: JSONSchema,
): string | undefined => {
  for (const entry of cfcSchemaEntries(schema)) {
    const sourcePath = exactCopySourcePath(entry.schema);
    if (sourcePath === undefined) {
      continue;
    }
    // Only verify a claim whose target path the transaction actually wrote.
    // Without this gate an untouched entry compares undefined to undefined and
    // passes vacuously, accepting the claim (and copying its label) unverified.
    if (
      !ifcEntryAppliesToAttemptedWrite(
        tx,
        target,
        entry.path,
        entry.schema,
        entry.root,
        entry.conditional === true,
      )
    ) {
      continue;
    }
    // Array-item (wildcard) exactCopyOf is unsupported: the per-path value
    // reconstruction matches segments literally, so "*" never resolves against a
    // concrete write and the comparison would pass vacuously. Fail closed
    // (audit W2.15).
    if (entry.path.includes("*") || sourcePath.includes("*")) {
      return `exactCopyOf under an array wildcard is unsupported at /${
        entry.path.join("/")
      }`;
    }
    const targetValue = writeValueForTarget(tx, {
      ...target,
      path: entry.path,
    });
    const sourceValue = writeValueForTarget(tx, {
      ...target,
      path: sourcePath,
    });

    if (!fabricAwareEqual(sourceValue, targetValue)) {
      return `exactCopyOf failed at /${entry.path.join("/")}`;
    }
  }
  return undefined;
};

// §8.3 projection-claim verification, the exactCopyOf discipline applied to
// a sub-path: the written target value must equal the value at
// `from + path` inside the same document, reconstructed from this
// transaction's writes. A claim that cannot be verified (malformed shape,
// wildcard path) fails closed rather than being silently skipped.
const verifyProjectionRequirements = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  schema: JSONSchema,
): string | undefined => {
  for (const entry of cfcSchemaEntries(schema)) {
    const claim = projectionClaimSpec(entry.schema);
    if (claim === undefined) {
      continue;
    }
    // Only verify a claim whose target path the transaction actually wrote
    // (mirrors verifyExactCopyRequirements: an untouched entry compares
    // undefined to undefined and would accept the claim — and copy its
    // label — unverified).
    if (
      !ifcEntryAppliesToAttemptedWrite(
        tx,
        target,
        entry.path,
        entry.schema,
        entry.root,
        entry.conditional === true,
      )
    ) {
      continue;
    }
    if (claim === "malformed") {
      return `malformed projection claim at /${entry.path.join("/")}`;
    }
    const sourcePath = canonicalizeLogicalPath([
      ...claim.source,
      ...claim.field,
    ]);
    // Array-item (wildcard) claims are unsupported for the same reason as
    // exactCopyOf (audit W2.15): the per-path value reconstruction matches
    // segments literally, so "*" never resolves against a concrete write and
    // the comparison would pass vacuously. Fail closed.
    if (entry.path.includes("*") || sourcePath.includes("*")) {
      return `projection claim under an array wildcard is unsupported at /${
        entry.path.join("/")
      }`;
    }
    const targetValue = writeValueForTarget(tx, {
      ...target,
      path: entry.path,
    });
    const sourceValue = writeValueForTarget(tx, {
      ...target,
      path: sourcePath,
    });

    if (!fabricAwareEqual(sourceValue, targetValue)) {
      return `projection claim failed at /${entry.path.join("/")}`;
    }
  }
  return undefined;
};

const derivePersistedLabel = (
  tx: IExtendedStorageTransaction,
  schema: CfcDeclaringSchema,
  schemaLabel: IFCLabel,
  sourceEntryLabels?: Map<string, IFCLabel>,
  owningSpace?: MemorySpace,
  options: LabelMintOptions = {},
): IFCLabel => {
  const mintSchemaIntegrity = options.mintSchemaIntegrity ?? true;
  const ifc = isObjectOrArray(schema) ? schema.ifc : undefined;
  // A claim the schema makes about the current principal resolves to the
  // acting principal, or, where the value is one they are not attributed
  // (`attributeCurrentPrincipal: false`), to nobody and is left out.
  const actingPrincipal = options.attributeCurrentPrincipal === false
    ? undefined
    : tx.getCfcState().trustSnapshot?.actingPrincipal;
  // A value nobody is attributed, at an owner position the piece's recorded
  // creator binds, represents the creator (`LabelMintOptions.bindOwnerTo`).
  const resolveClaims = (values: readonly unknown[] | undefined) =>
    options.attributeCurrentPrincipal === false &&
      options.bindOwnerTo !== undefined
      ? resolveOwnerBindingValues(values, options.bindOwnerTo)
      : resolveCurrentPrincipalLabelValues(values, actingPrincipal);
  const copiedInputLabel = sourceEntryLabels && exactCopySourcePath(schema)
    ? sourceEntryLabels.get(pathKey(exactCopySourcePath(schema)!))
    : undefined;
  // §8.3 projection carry — full confidentiality, scoped integrity (see
  // projectedSourceLabel). A malformed claim carries nothing: verification
  // already rejects it fail-closed, and non-rejecting enforcement modes must
  // not copy a label the claim never earned.
  const projectionClaim = sourceEntryLabels !== undefined
    ? projectionClaimSpec(schema)
    : undefined;
  const projectedInputLabel =
    projectionClaim !== undefined && projectionClaim !== "malformed"
      ? projectedSourceLabel(sourceEntryLabels!, projectionClaim)
      : undefined;
  const addedIntegrity = resolveClaims(
    Array.isArray(ifc?.addIntegrity) ? ifc.addIntegrity : undefined,
  );
  return {
    // Normalize confidentiality clauses on persist (Epic A4): an authored or
    // copied `{anyOf:[…]}` clause is deduped/canonically-ordered/singleton-
    // unwrapped so the stored labelMap entry is canonical and two equivalent
    // clauses coalesce. `normalizeClause` is identity on flat atoms, so flat
    // labels are unchanged. Integrity carries no OR-clauses.
    confidentiality: mergeLabelValues(
      (resolvePolicyOfConfidentiality(
        tx,
        schemaLabel.confidentiality,
        owningSpace,
      ) as readonly CfcConfClause[] | undefined)?.map(normalizeClause),
      (copiedInputLabel?.confidentiality as
        | readonly CfcConfClause[]
        | undefined)
        ?.map(normalizeClause),
      (projectedInputLabel?.confidentiality as
        | readonly CfcConfClause[]
        | undefined)?.map(normalizeClause),
    ),
    integrity: mintSchemaIntegrity
      ? mergeLabelValues(
        resolveClaims(schemaLabel.integrity),
        copiedInputLabel?.integrity,
        projectedInputLabel?.integrity,
        addedIntegrity?.filter((atom) =>
          options.mintValueStamps !== false || !isValueStamp(atom)
        ),
      )
      : mergeLabelValues(
        copiedInputLabel?.integrity,
        projectedInputLabel?.integrity,
      ),
  };
};

/**
 * The atoms `schema` stamps onto the value written through it
 * (`ifc.addIntegrity`), principal claims excepted (`isValueStamp()`). They
 * label the written value and no later one, so they are persisted in the
 * `minted` component.
 */
const valueStampsOf = (
  tx: IExtendedStorageTransaction,
  schema: JSONSchema,
  options: LabelMintOptions,
): readonly CfcAtom[] => {
  const ifc = isObjectOrArray(schema) ? schema.ifc : undefined;
  if (
    options.mintSchemaIntegrity === false || !Array.isArray(ifc?.addIntegrity)
  ) {
    return [];
  }
  return (resolveCurrentPrincipalLabelValues(
    ifc.addIntegrity,
    options.attributeCurrentPrincipal === false
      ? undefined
      : tx.getCfcState().trustSnapshot?.actingPrincipal,
  ) ?? []).filter(isValueStamp);
};

/**
 * One stamp a transaction's own schema names at a position, with the atoms
 * the write's author may mint. `lands` says whether the stamp is minted onto
 * the value written there: a union branch's stamp lands only on a value that
 * takes the branch.
 */
type ValueStamp = IntegrityMint & { readonly lands: boolean };

const OWNING_SPACE_PLACEHOLDER = "__ctOwningSpace";

const resolvePolicyOfConfidentiality = (
  tx: IExtendedStorageTransaction,
  values: readonly unknown[] | undefined,
  owningSpace: MemorySpace | undefined,
): readonly CfcConfClause[] | undefined =>
  values?.map((value) =>
    resolvePolicyOfValue(tx, value, owningSpace) as CfcConfClause
  );

/**
 * Whether `value` is a `PolicyOf` reference as the compiler lowers it: a
 * module policy whose subject is the space owning the document, written as a
 * placeholder, with the identity of the policy it names.
 */
const isOwningSpacePolicyMarker = (
  value: Record<string, unknown>,
): boolean =>
  value.type === CFC_ATOM_TYPE.Policy &&
  value.policyRefKind === "module" &&
  isObjectOrArray(value.subject) &&
  value.subject[OWNING_SPACE_PLACEHOLDER] === true &&
  typeof value.moduleIdentity === "string" &&
  typeof value.symbol === "string" &&
  typeof value.policyDigest === "string";

const resolvePolicyOfValue = (
  tx: IExtendedStorageTransaction,
  value: unknown,
  owningSpace: MemorySpace | undefined,
): unknown => {
  if (Array.isArray(value)) {
    return value.map((entry) => resolvePolicyOfValue(tx, entry, owningSpace));
  }
  if (!isObjectOrArray(value)) return value;
  if (
    value.type === CFC_ATOM_TYPE.Policy &&
    value.policyRefKind === "module"
  ) {
    if (
      !isObjectOrArray(value.subject) ||
      value.subject[OWNING_SPACE_PLACEHOLDER] !== true
    ) {
      throw new Error(
        "cfcPolicyManifest: module policy schema atoms require compiler-lowered PolicyOf",
      );
    }
  }
  if (
    value.type === CFC_ATOM_TYPE.Policy &&
    value.policyRefKind === "module" &&
    isObjectOrArray(value.subject) &&
    value.subject[OWNING_SPACE_PLACEHOLDER] === true
  ) {
    if (
      owningSpace === undefined || typeof value.moduleIdentity !== "string" ||
      typeof value.symbol !== "string" || typeof value.policyDigest !== "string"
    ) {
      throw new Error("cfcPolicyManifest: malformed PolicyOf schema marker");
    }
    const reference = { ...value, subject: owningSpace };
    if (
      !tx.hasCfcPolicyManifest(owningSpace, reference) &&
      !tx.installCfcPolicyManifest(owningSpace, reference)
    ) {
      throw new Error(
        `cfcPolicyManifest: manifest ${value.policyDigest} is not installed in ${owningSpace}`,
      );
    }
    const resolver = createTxCfcModulePolicyResolver(
      tx,
      (candidate) => tx.resolveCfcPolicyManifest(candidate, owningSpace),
    );
    // The exact reference was just proven present or installed above; this is
    // a defensive assertion against an inconsistent transaction adapter.
    if (resolver(reference as never) === undefined) {
      throw new Error("cfcPolicyManifest: PolicyOf reference did not resolve");
    }
    return reference;
  }
  return Object.fromEntries(
    Object.entries(value).map(([key, entry]) => [
      key,
      resolvePolicyOfValue(tx, entry, owningSpace),
    ]),
  );
};

/**
 * The schema annotations that state input requirements (spec §8.10.3): what a
 * value must be screened by, and how confidential it may be, to land where the
 * schema describes.
 */
const INPUT_REQUIREMENT_KEYS = [
  "requiredIntegrity",
  "maxConfidentiality",
] as const;

/**
 * The trusted bindings an attempt's input requirements are instantiated
 * against: the principal it acts for, and the space that owns the document
 * being written.
 */
type InputRequirementBindings = {
  readonly actingPrincipal: string | undefined;
  readonly owningSpace: MemorySpace;
};

/**
 * `value` with each placeholder it holds bound by `bindings`: a
 * `CurrentPrincipal` to the acting principal, and the subject of a lowered
 * `PolicyOf` to the owning space. A placeholder `bindings` cannot bind is left
 * as it is, for `unboundInputRequirementReason()` to refuse.
 */
const bindRequirementPlaceholders = (
  value: JSONValue,
  bindings: InputRequirementBindings,
): JSONValue => {
  if (isCurrentPrincipalPlaceholder(value)) {
    return bindings.actingPrincipal ?? value;
  }
  if (Array.isArray(value)) {
    let changed = false;
    const next = value.map((entry) => {
      const bound = bindRequirementPlaceholders(entry, bindings);
      changed ||= bound !== entry;
      return bound;
    });
    return changed ? next : value;
  }
  if (!isObjectOrArray(value)) return value;
  if (isOwningSpacePolicyMarker(value)) {
    return { ...value, subject: bindings.owningSpace };
  }
  let changed = false;
  const next: Record<string, JSONValue> = {};
  for (const [key, entry] of Object.entries(value)) {
    const bound = bindRequirementPlaceholders(entry as JSONValue, bindings);
    changed ||= bound !== entry;
    next[key] = bound;
  }
  return changed ? next : value;
};

/**
 * The bindings `tx`'s attempt to write a document in `owningSpace` checks its
 * input requirements under. A snapshot naming no principal, an empty one
 * included, binds none, and neither does a run that acts for no one
 * (`servedRunActsForNoOne()`), whatever its snapshot names. A requirement
 * naming the current principal then fails closed.
 */
const inputRequirementBindings = (
  tx: IExtendedStorageTransaction,
  owningSpace: MemorySpace,
): InputRequirementBindings => {
  const snapshot = tx.getCfcState().trustSnapshot;
  return {
    actingPrincipal: !snapshot?.actingPrincipal ||
        servedRunActsForNoOne(tx, snapshot)
      ? undefined
      : snapshot.actingPrincipal,
    owningSpace,
  };
};

/**
 * `ceiling`, a `maxConfidentiality` list, bound by `bindings`. A bare
 * `CurrentPrincipal` where a ceiling names a reader, as a clause or as an
 * alternative of one, names that principal as a reader, `User(<DID>)`, as a
 * database ceiling's does (`row-label-read.ts`).
 */
const bindCeilingClauses = (
  ceiling: readonly JSONValue[],
  bindings: InputRequirementBindings,
): JSONValue => {
  const reader = (value: JSONValue): JSONValue =>
    isCurrentPrincipalPlaceholder(value) &&
      bindings.actingPrincipal !== undefined
      ? cfcAtom.user(bindings.actingPrincipal) as JSONValue
      : bindRequirementPlaceholders(value, bindings);
  let changed = false;
  const bound = ceiling.map((clause) => {
    const next = isOrClause(clause)
      ? { anyOf: clause.anyOf.map((alternative) => reader(alternative)) }
      : reader(clause);
    changed ||= !deepEqual(next, clause);
    return next;
  });
  return changed ? bound : ceiling;
};

/**
 * The entries of `schema` (`cfcSchemaEntries()`), each with the placeholders
 * in the input requirements it declares bound by `bindings`. These are the
 * entries every check of an input requirement walks, so a requirement is
 * compared with what an attempt read or wrote only once it names concrete
 * principals and spaces (spec §8.10.3).
 *
 * A requirement is a check on one attempt, so it binds to that attempt's
 * principal. A declared label is persisted with the value, and binds by the
 * creator rule `creatorBinding()` applies instead. The schema a document
 * stores keeps its requirements symbolic, so each later attempt binds them to
 * itself.
 */
const requirementBoundEntries = (
  schema: JSONSchema,
  bindings: InputRequirementBindings,
): readonly CfcSchemaEntry[] =>
  cfcSchemaEntries(schema).map((entry) => {
    const declared = entry.schema.ifc as Record<string, JSONValue>;
    let ifc = declared;
    for (const key of INPUT_REQUIREMENT_KEYS) {
      const requirement = declared[key];
      if (requirement === undefined) continue;
      const bound = key === "maxConfidentiality" && Array.isArray(requirement)
        ? bindCeilingClauses(requirement, bindings)
        : bindRequirementPlaceholders(requirement, bindings);
      if (bound !== requirement) ifc = { ...ifc, [key]: bound };
    }
    return ifc === declared
      ? entry
      : { ...entry, schema: { ...entry.schema, ifc } as CfcDeclaringSchema };
  });

/**
 * Why the input requirements `schema` declares at `path` cannot be checked, or
 * `undefined` when they can: a placeholder `requirementBoundEntries()` left
 * unbound, a `CurrentPrincipal` in an attempt no principal acts for or a
 * malformed `PolicyOf`. Such a requirement fails closed, whether or not the
 * attempt read anything it would apply to (spec §8.10.3).
 */
const unboundInputRequirementReason = (
  schema: CfcDeclaringSchema,
  path: readonly string[],
): string | undefined => {
  const ifc = schema.ifc as Record<string, unknown>;
  for (const key of INPUT_REQUIREMENT_KEYS) {
    if (holdsRequirementPlaceholder(ifc[key])) {
      return `unbound placeholder in ${key} at /${path.join("/")}`;
    }
  }
  return undefined;
};

const holdsRequirementPlaceholder = (value: unknown): boolean => {
  if (Array.isArray(value)) return value.some(holdsRequirementPlaceholder);
  if (!isObjectOrArray(value)) return false;
  if (
    isCurrentPrincipalPlaceholder(value) ||
    value[OWNING_SPACE_PLACEHOLDER] === true
  ) {
    return true;
  }
  return Object.values(value).some(holdsRequirementPlaceholder);
};

const modulePolicyReferencesIn = (value: unknown): unknown[] => {
  const references: unknown[] = [];
  const visit = (candidate: unknown): void => {
    if (Array.isArray(candidate)) {
      candidate.forEach(visit);
      return;
    }
    if (!isObjectOrArray(candidate)) return;
    if (
      candidate.type === CFC_ATOM_TYPE.Policy &&
      candidate.policyRefKind === "module" &&
      typeof candidate.moduleIdentity === "string" &&
      typeof candidate.symbol === "string" &&
      typeof candidate.policyDigest === "string"
    ) {
      references.push(candidate);
      return;
    }
    Object.values(candidate).forEach(visit);
  };
  visit(value);
  return references;
};

const modulePolicyArtifactKey = (reference: unknown): string => {
  // Every caller iterates modulePolicyReferencesIn(), which returns only
  // records carrying all three string identity fields.
  const candidate = reference as {
    moduleIdentity: string;
    symbol: string;
    policyDigest: string;
  };
  return `${candidate.moduleIdentity}\0${candidate.symbol}\0${candidate.policyDigest}`;
};

const installCarriedPolicyManifests = (
  tx: IExtendedStorageTransaction,
  destination: MemorySpace,
  entries: readonly LabelMapEntry[],
): string[] => {
  const failures: string[] = [];
  const seen = new Set<string>();
  for (const reference of modulePolicyReferencesIn(entries)) {
    const digest = (reference as { policyDigest: string }).policyDigest;
    if (seen.has(digest)) continue;
    seen.add(digest);
    // A cold cross-space copy may know the artifact only through the source
    // space it just read. Resolve first so the runtime verifies and indexes
    // that exact artifact, then atomically install it beside the destination
    // label in this transaction.
    tx.resolveCfcPolicyManifest(reference);
    if (
      !tx.hasCfcPolicyManifest(destination, reference) &&
      !tx.installCfcPolicyManifest(destination, reference)
    ) {
      failures.push(
        `cfcPolicyManifest: manifest ${digest} is not installed in ${destination}`,
      );
    }
  }
  return failures;
};

// Integrity atom families that are concrete evidence minted only by trusted
// runtime code (the InjectionSafe sanitizer, code-identity/provenance minting,
// the harness prompt-slot binder). Untrusted schema authors must not be able to
// self-attach them and then satisfy a requiredIntegrity gate or the
// prompt-injection screen (audit S4). The current-principal claim family
// (authored-by / represents-principal) is gated separately by
// currentPrincipalIntegrityReason and intentionally not listed here.
const RUNTIME_MINTED_INTEGRITY_ATOM_TYPES = new Set<string>([
  CFC_ATOM_TYPE.InjectionSafe,
  CFC_ATOM_TYPE.Builtin,
  // Retired (spec §15.4), and listed so that it stays non-authorable: a
  // pattern that spells its URI in a schema must not persist evidence a
  // stored floor or guard once took from the runtime alone.
  CFC_ATOM_TYPE.LinkReference,
  CFC_ATOM_TYPE.Origin,
  // Hereditary certification must come from the certification process, not
  // a pattern-authored schema — forging it would survive every combination.
  CFC_ATOM_TYPE.PolicyCertified,
  CFC_ATOM_TYPE.PromptSlotBound,
  CFC_ATOM_TYPE.PromptSlotInfluence,
  // Derivation provenance is evidence minted by the flow stage (§8.9.3).
  CFC_ATOM_TYPE.TransformedBy,
  CFC_ATOM_TYPE.UserSurfaceInput,
  // External-ingest provenance is minted by the runtime-internal ingest seam
  // from verified channel metadata only (the split-mint). Gating it here is
  // load-bearing: the payload bytes are authored under the ordinary member
  // identity, so any ExternalIngest atom an attacker smuggles into the payload
  // is stripped — the trusted mark can only come from the builtin mint step.
  CFC_ATOM_TYPE.ExternalIngest,
  // Transport provenance is the fetching host's claim about bytes it received
  // (§5.6.1); a schema that could attach it would claim a transport no fetch
  // observed.
  CFC_ATOM_TYPE.NetworkProvenance,
  // LLM-derivation provenance is minted by the llm builtins at the point
  // model bytes enter the store (Epic D1). Gating it keeps the stamp honest
  // in BOTH directions: pattern code can neither forge it onto values the
  // model never produced nor author schemas that mint it.
  CFC_ATOM_TYPE.LlmDerived,
  // Exchange-rule evidence families (Epic B1, spec §15.4/§10.1): screening
  // verdicts, disclosure/acknowledgment/disclaimer events, assessor
  // judgments, role membership, and boundary context are all minted by
  // trusted runtime surfaces (detectors, the UI runtime, membership lookup,
  // the boundary evaluator). A pattern-authored schema that could self-attach
  // any of them would forge the guard evidence exchange rules fire on —
  // upgrading its own caveat tier or discharging its own material risk.
  CFC_ATOM_TYPE.BoundaryContext,
  CFC_ATOM_TYPE.CaveatAssessment,
  CFC_ATOM_TYPE.CaveatScreened,
  CFC_ATOM_TYPE.DisclaimerAttached,
  CFC_ATOM_TYPE.DisclosureAcknowledged,
  CFC_ATOM_TYPE.DisclosureRendered,
  CFC_ATOM_TYPE.HasRole,
  // Conceptual principals live in trust statements and rule guards, never in
  // carried integrity: concept guards resolve exclusively through the trust
  // closure (exchange-eval), so a literal Concept atom in a value label is
  // meaningless at best and bait for a config that pool-matches it at worst.
  // Belt: schemas cannot mint one.
  CFC_ATOM_TYPE.Concept,
]);

const SYSTEM_STRING_ATOMS: ReadonlySet<string> = new Set(
  CFC_SYSTEM_STRING_ATOMS,
);

const isTransformedByAtom = (atom: unknown): boolean =>
  isObjectOrArray(atom) && atom.type === CFC_ATOM_TYPE.TransformedBy;

const isRuntimeMintedIntegrityAtom = (atom: unknown): boolean =>
  (isObjectOrArray(atom) && typeof atom.type === "string" &&
    RUNTIME_MINTED_INTEGRITY_ATOM_TYPES.has(atom.type)) ||
  // Compile-cache attestation (string-shaped, see CFC_COMPILED_BY_ATOM):
  // marks a stored doc as system-compiler output, which the cache loader
  // then evaluates as trusted bodies — forging it from a pattern-authored
  // schema would be cross-user code injection.
  (typeof atom === "string" && atom.startsWith(CFC_COMPILED_BY_ATOM_PREFIX)) ||
  // System string atoms (see CFC_SYSTEM_STRING_ATOMS): facts only a trusted
  // system writer asserts, such as Loom's verified external identities.
  (typeof atom === "string" && SYSTEM_STRING_ATOMS.has(atom));

/**
 * Drops runtime-minted evidence atoms from a persisted label's integrity unless
 * the write was authored by a trusted builtin (the sanitizer, compile cache,
 * and link/provenance minting all run as builtins). Verified pattern code and
 * unattributed writes may not mint evidence (audit S4).
 */
const gateRuntimeMintedIntegrity = (
  label: IFCLabel,
  authoringIdentity: ImplementationIdentity | undefined,
): IFCLabel => {
  if (authoringIdentity?.kind === "builtin") {
    return label;
  }
  const integrity = label.integrity;
  if (integrity === undefined || integrity.length === 0) {
    return label;
  }
  const filtered = integrity.filter((atom) =>
    !isRuntimeMintedIntegrityAtom(atom)
  );
  if (filtered.length === integrity.length) {
    return label;
  }
  return {
    ...label,
    integrity: filtered.length > 0 ? filtered : undefined,
  };
};

/** Derives the covering schema labels a source projection persists. */
const persistedLabelFromSchemaAtPath = (
  tx: IExtendedStorageTransaction,
  schema: JSONSchema,
  path: readonly string[],
  source: LinkWritePolicyInput["source"],
  checkedSchema: JSONSchema | undefined,
): IFCLabel | undefined => {
  const logicalPath = canonicalizeLogicalPath(path);
  const entries = cfcSchemaEntries(schema);
  const entryLabels = new Map<string, IFCLabel>(
    entries.map((entry) => [pathKey(entry.path), entry.label]),
  );
  const labels: CfcLabelView["entries"] = [];
  const reference = pathHoldsStagedReference(tx, source, logicalPath);
  for (const entry of entries) {
    if (!isPrefix(entry.path, logicalPath)) continue;
    const declarationPath = entry.path.map((segment, index) =>
      segment === "*" ? logicalPath[index] : segment
    );
    // Each declaration contributes what its own value earns. Authorship of a
    // container does not author the content of a reference staged inside it.
    const label = withCheckedPrincipalClaims(
      derivePersistedLabel(
        tx,
        entry.schema,
        entry.label,
        entryLabels,
        source.space,
        labelMintOptionsAt(tx, source, declarationPath),
      ),
      reference || checkedSchema === undefined
        ? []
        : checkedSchemaPrincipalClaims(
          tx,
          checkedSchema,
          linkDocument(source),
          entry.path,
        ),
    );
    if (hasLabelValues(label) || hasPersistedPolicyClaim(entry.schema)) {
      labels.push({ path: entry.path, label });
    }
  }
  return labels.length === 0 ? undefined : joinLabels(
    withoutShadowedPrincipalClaims(labels, logicalPath).map(({ label }) =>
      label
    ),
  );
};

const rootLabelFromSchema = (
  tx: IExtendedStorageTransaction,
  schema: JSONSchema | undefined,
  owningSpace: MemorySpace,
  options: LabelMintOptions = {},
): IFCLabel => {
  if (schema === undefined) {
    return {};
  }
  const root = cfcSchemaEntries(schema).find((entry) =>
    entry.path.length === 0
  );
  return root === undefined ? {} : derivePersistedLabel(
    tx,
    root.schema,
    root.label,
    undefined,
    owningSpace,
    options,
  );
};

/**
 * The result schema a piece's setup wrote as the source doc's ["schema"] meta
 * — visible read-your-writes for a piece instantiated in THIS transaction
 * (e.g. a handler materializing a sub-pattern and linking it into a protected
 * list in one commit), and from storage for a piece set up earlier. A fresh
 * piece has no stored CFC metadata and no schema write-policy input (its value
 * is computed by later actions), but this is the same author-declared shape a
 * pending schema input carries, so the link-label derivation below trusts it
 * the same way; stored CFC metadata still takes precedence when present.
 *
 * The meta is stored in the link spelling — inline, or a `{ "$ref": "cid:…" }`
 * reference whose closure the writer installed with it — and is returned in
 * the inline form every consumer walks, its members resolved through
 * `loadSchemaDocument` exactly as an envelope root's are: space-first with
 * content verification, the registry supplying what the space does not hold
 * (a same-transaction setup registered the closure when it stamped the
 * reference). A member that neither supplies is a broken closure, and the
 * read fails loudly rather than deriving a label from a schema it cannot see.
 */
const setupResultSchemaFor = (
  tx: IExtendedStorageTransaction,
  source: LinkWritePolicyInput["source"],
): JSONSchema | undefined => {
  // Read AT ["schema"], never the whole document: the same commit-time
  // concurrency scoping `storedMetadataFor` above applies here. A path-[]
  // recursive read makes the whole source document a value dependency, so
  // a concurrent write to the source's value — an append to a collection
  // this link points into among them — conflicts the commit. The
  // ["schema"] read depends on that member alone, which such a write
  // leaves undisturbed.
  const schema = tx.readOrThrow({
    space: source.space,
    id: source.id as URI,
    scope: source.scope,
    type: "application/json",
    path: [SCHEMA_META_MEMBER],
  }, {
    meta: FLOOR_EVIDENCE_META,
  });
  if (schema === undefined || schema === null) return undefined;
  return recomposeSchemaRefs(schema as JSONSchema, (hash) => {
    const document = loadSchemaDocument(tx, source.space, hash);
    registerSchemaDocument(hash, document);
    return document;
  });
};

/** Resolves carried reader placeholders against the authoritative link source. */
function bindLinkCurrentPrincipalClauses<Clause>(
  candidate: readonly Clause[],
  stored: readonly Clause[],
): readonly Clause[] | undefined {
  const bound = bindCurrentPrincipalToStoredClauses(candidate, stored);
  if (bound.some(isCurrentPrincipalUserClause)) {
    return undefined;
  }
  return bound;
}

/**
 * `label` with every principal claim removed from its integrity. A link write
 * applies this to what the link value itself carries, its schema and its label
 * view, because pattern code chooses both and the write check
 * `currentPrincipalIntegrityReason` never sees either. A link takes principal
 * claims only from its source's stored label and, for a source this
 * transaction writes, from the schema entries those writes reach
 * (`checkedSchemaPrincipalClaims`).
 */
const withoutPrincipalClaims = (label: IFCLabel): IFCLabel => {
  const integrity = label.integrity;
  if (integrity === undefined) return label;
  const kept = integrity.filter((atom) =>
    principalClaimSpelling(atom) === undefined
  );
  if (kept.length === integrity.length) return label;
  return { ...label, integrity: kept.length > 0 ? kept : undefined };
};

/** Keeps principal claims only on the most specific cover of a source path. */
const withoutShadowedPrincipalClaims = <
  Entry extends { path: readonly string[]; label: IFCLabel },
>(entries: Entry[], path: readonly string[]): Entry[] => {
  if (path.length === 0) return entries;
  let depth = -1;
  for (const entry of entries) {
    if (isPrefix(entry.path, path)) {
      depth = Math.max(depth, entry.path.length);
    }
  }
  if (depth <= 0) return entries;
  return entries.map((entry) =>
    entry.path.length < depth && isPrefix(entry.path, path)
      ? { ...entry, label: withoutPrincipalClaims(entry.label) }
      : entry
  );
};

/** The document a link write's source or target address names. */
const linkDocument = (address: LinkWritePolicyInput["source"]) => ({
  space: address.space,
  id: address.id as URI,
  scope: normalizeCellScope(address.scope),
});

/**
 * The documents this transaction created in `space`, by their `targetKey()`:
 * each it wrote at or directly beneath its root where the slot was known to be
 * absent before. A slot whose earlier presence the transaction cannot tell,
 * or one present and holding `undefined`, is not a creation.
 */
const documentsCreatedIn = (
  tx: IExtendedStorageTransaction,
  space: MemorySpace,
): Set<string> => {
  const created = new Set<string>();
  for (const detail of tx.getWriteDetails?.(space) ?? []) {
    if (detail.address.path.length <= 1 && detail.previousPresent === false) {
      created.add(targetKey({
        space,
        id: detail.address.id,
        scope: normalizeCellScope(detail.address.scope),
      }));
    }
  }
  return created;
};

/** Whether this transaction created the document `address` names. */
const createdInTransaction = (
  tx: IExtendedStorageTransaction,
  address: LinkWritePolicyInput["source"],
): boolean => documentsCreatedIn(tx, address.space).has(targetKey(address));

/**
 * Whether `entry` is store policy a value read consumes: a declared or legacy
 * entry, rather than a per-value link, derived or structure component, and
 * one whose label a value reader of its path is tainted with.
 */
const isDeclaredValuePolicyEntry = (entry: LabelMapEntry): boolean =>
  (entry.origin === undefined || entry.origin === "declared") &&
  readConsumesEntry("value", entry);

/**
 * Binds the `CurrentPrincipal` confidentiality declarations in `schema`, which
 * describes values of the document `key` names, to concrete readers.
 */
type CreatorBinding = (schema: JSONSchema, key: string) => JSONSchema;

/**
 * The `CreatorBinding` for one preparation of `tx`. A declaration binds to the
 * acting principal, except in a new document: one this transaction creates
 * and that holds no envelope yet. A link write in `linkWrites` that places a
 * new document beneath a document stored before this transaction makes that
 * one its parent, and a declaration in the new document binds to the concrete
 * `User` readers the parent's declared policy names at the path the link
 * lands on. A new document placed beneath another new document takes what
 * that one takes, so a chain of them reaches the stored ancestor they all
 * descend from. Readers are gathered across every parent, and a declaration
 * falls to the acting principal only where the parents name none. A writer
 * creating a document under its own private parent therefore binds it to
 * itself, as an acting-principal binding would.
 *
 * The parents are read once, before any target of the transaction is
 * prepared, so a parent's envelope as this preparation rewrites it never
 * decides a binding.
 *
 * @throws as `bindCurrentPrincipalConfidentiality()` does, from the binding.
 */
const creatorBinding = (
  tx: IExtendedStorageTransaction,
  linkWrites: ReadonlyMap<string, readonly LinkWritePolicyInput[]>,
): CreatorBinding => {
  const created = new Map<MemorySpace, Set<string>>();
  const envelopes = new Map<string, StoredCfcEnvelope>();
  const envelopeOf = (address: LinkWritePolicyInput["source"]) => {
    const key = targetKey(address);
    let envelope = envelopes.get(key);
    if (envelope === undefined) {
      envelope = loadStoredCfcEnvelope(tx, linkDocument(address));
      envelopes.set(key, envelope);
    }
    return envelope;
  };
  const isNew = (address: LinkWritePolicyInput["source"]): boolean => {
    let ids = created.get(address.space);
    if (ids === undefined) {
      ids = documentsCreatedIn(tx, address.space);
      created.set(address.space, ids);
    }
    return ids.has(targetKey(address)) && envelopeOf(address).status === "none";
  };
  // Each new document's placements: the new documents it sits beneath, and
  // the stored policy it finds beneath each stored parent.
  const placements = new Map<
    string,
    { parents: string[]; declared: CfcConfClause[] }
  >();
  const placementsOf = (key: string) => {
    let found = placements.get(key);
    if (found === undefined) {
      found = { parents: [], declared: [] };
      placements.set(key, found);
    }
    return found;
  };
  for (const inputs of linkWrites.values()) {
    for (const input of inputs) {
      if (!isNew(input.source)) continue;
      const found = placementsOf(targetKey(input.source));
      if (isNew(input.target)) {
        found.parents.push(targetKey(input.target));
        continue;
      }
      const parent = envelopeOf(input.target);
      if (parent.status !== "loaded") continue;
      const declared = labelForEntriesAtPath(
        parent.metadata.labelMap.entries.filter(isDeclaredValuePolicyEntry),
        canonicalizeLogicalPath(input.target.path),
      )?.confidentiality ?? [];
      for (const clause of declared) {
        found.declared.push(clause as CfcConfClause);
      }
    }
  }
  const inherited = new Map<string, readonly CfcConfClause[]>();
  for (const key of placements.keys()) {
    const clauses: CfcConfClause[] = [];
    const seen = new Set([key]);
    const pending = [key];
    while (pending.length > 0) {
      const found = placements.get(pending.pop()!);
      if (found === undefined) continue;
      for (const clause of found.declared) clauses.push(clause);
      for (const parent of found.parents) {
        if (seen.has(parent)) continue;
        seen.add(parent);
        pending.push(parent);
      }
    }
    if (clauses.length > 0) inherited.set(key, clauses);
  }
  const actingPrincipal = tx.getCfcState().trustSnapshot?.actingPrincipal;
  return (schema, key) => {
    const fromParents = inherited.get(key);
    return bindCurrentPrincipalConfidentiality(
      fromParents === undefined
        ? schema
        : bindCurrentPrincipalToStoredConfidentiality(schema, fromParents),
      actingPrincipal,
    );
  };
};

/**
 * The principal claims a link may take from `schema`, a schema this
 * transaction holds for a document it has not persisted yet: the claims the
 * deepest schema entry covering `path` declares itself, resolved against the
 * acting principal, when a write in this transaction reaches that entry, and
 * none otherwise. `currentPrincipalIntegrityReason` checks an entry only when a
 * write reaches it, so an entry no write reaches holds claims nothing checked.
 * A claim another entry contributes, through a copy or projection, is not
 * taken either.
 *
 * Reaching the entry means the check ran, not that it passed. Only an
 * enforcing mode aborts the commit when a check fails; under `observe` or
 * `disabled` a failed check only keeps the source's own declared label from
 * persisting, so there this returns none. It cannot ask whether the source's
 * check passed instead: link labels are derived while the documents of the
 * transaction are verified one at a time, and the source may not have been
 * verified yet.
 */
const checkedSchemaPrincipalClaims = (
  tx: IExtendedStorageTransaction,
  schema: JSONSchema,
  document: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): readonly CfcAtom[] => {
  if (
    cfcEnforcementStrictness(tx.getCfcState().enforcementMode) <
      CFC_ENFORCING_STRICTNESS
  ) {
    return [];
  }
  const logicalPath = canonicalizeLogicalPath(path);
  let match: ReturnType<typeof cfcSchemaEntries>[number] | undefined;
  for (const entry of cfcSchemaEntries(schema)) {
    if (
      isPrefix(entry.path, logicalPath) &&
      (match === undefined || match.path.length < entry.path.length)
    ) {
      match = entry;
    }
  }
  if (
    match === undefined ||
    !ifcEntryAppliesToAttemptedWrite(
      tx,
      document,
      match.path,
      match.schema,
      match.root,
    )
  ) {
    return [];
  }
  const ifc = match.schema.ifc;
  const declared = [
    ...(Array.isArray(ifc.integrity) ? ifc.integrity : []),
    ...(Array.isArray(ifc.addIntegrity) ? ifc.addIntegrity : []),
  ];
  return (resolveCurrentPrincipalLabelValues(
    declared,
    tx.getCfcState().trustSnapshot?.actingPrincipal,
  ) ?? []).filter((atom) => principalClaimSpelling(atom) !== undefined);
};

/**
 * `label`, derived from a schema this transaction holds for a link's source,
 * with only the principal claims `checkedSchemaPrincipalClaims` allows.
 */
const withCheckedPrincipalClaims = (
  label: IFCLabel,
  checked: readonly CfcAtom[],
): IFCLabel => {
  const stripped = withoutPrincipalClaims(label);
  const kept = (label.integrity ?? []).filter((atom) =>
    principalClaimSpelling(atom) !== undefined &&
    checked.some((claim) => deepEqual(claim, atom))
  );
  return kept.length === 0 ? stripped : {
    ...stripped,
    integrity: [...(stripped.integrity ?? []), ...kept],
  };
};

/**
 * The evidence a link's source holds at the linked path: its stored label
 * there, joined with the label the schemas this transaction holds for the
 * source declare at that path, and with the link's own schema and carried
 * view. A write floor on the receiving slot consults it (CFC §8.2.6: a floor
 * that governs linked contents resolves the current evidence at the target),
 * and nothing persists it: the slot's own label is `linkSlotLabel`, and the
 * source's labels stay with the source (§8.2.5).
 */
const linkedSourceEvidence = (
  tx: IExtendedStorageTransaction,
  input: LinkWritePolicyInput,
  candidateSchemas: ReadonlyMap<string, JSONSchema>,
  authoringIdentity: ImplementationIdentity | undefined,
  metadataResolver: VerifierMetadataResolver,
  valueTargets: ReadonlyMap<string, ValueWriteTarget>,
  linkWrites: ReadonlyMap<string, readonly LinkWritePolicyInput[]>,
  bindCreator: CreatorBinding,
  pendingSourceView?: CfcLabelView,
): {
  label?: IFCLabel;
  reason?: string;
  sourceView?: CfcLabelView;
  unavailable?: true;
} => {
  metadataResolver.refresh();
  // Where the source reaches its value through a link stored before this
  // transaction, the evidence is the label of the document holding the
  // value, at the value's own position: a stored link's slot describes the
  // reference, not what its target holds now (CFC §8.2.6). Links this
  // transaction stages into the source are resolved through the pending
  // source view instead, so only a walk that followed a stored link moves.
  const resolvedSource = resolveValueThroughLinks(tx, input.source);
  if (
    resolvedSource !== undefined && resolvedSource !== "absent" &&
    resolvedSource.stored &&
    (targetKey(resolvedSource.held) !== targetKey(input.source) ||
      !arraysEqual(
        canonicalizeLogicalPath(resolvedSource.held.path),
        canonicalizeLogicalPath(input.source.path),
      ))
  ) {
    return linkedSourceEvidence(
      tx,
      { ...input, source: resolvedSource.held },
      candidateSchemas,
      authoringIdentity,
      metadataResolver,
      valueTargets,
      linkWrites,
      bindCreator,
      pendingSourceView,
    );
  }
  let sourceMetadata = metadataResolver.read(
    input.source.space,
    input.source.id as URI,
    input.source.scope,
    "application/json",
  );
  if (sourceMetadata !== undefined) {
    let envelopeSchema: JSONSchema;
    try {
      envelopeSchema = loadEnvelopeSchema(
        tx,
        input.source.space,
        sourceMetadata,
      );
    } catch (error) {
      // The schema the stored envelope names could not be read in this
      // transaction, so the evidence is undecided rather than short.
      return {
        reason: describeFailure(error),
        unavailable: true,
      };
    }
    try {
      assertStoredPrincipalConfidentialityBound(
        envelopeSchema,
        sourceMetadata.labelMap.entries.map((entry) => entry.label),
      );
    } catch (error) {
      return {
        reason: describeFailure(error),
      };
    }
    sourceMetadata = metadataResolver.linkSource(
      sourceMetadata,
      targetKey(input.source),
      valueTargets.get(targetKey(input.source)),
      linkWrites.get(targetKey(input.source)) ?? [],
    );
  }
  let pendingSourceSchema = candidateSchemas.get(targetKey(input.source)) ??
    setupResultSchemaFor(tx, input.source);
  if (
    pendingSourceSchema !== undefined &&
    cfcSchemaEntries(pendingSourceSchema).some((entry) =>
      entry.label.confidentiality?.some(isCurrentPrincipalUserClause)
    )
  ) {
    pendingSourceSchema = bindCreator(
      sourceMetadata === undefined
        ? pendingSourceSchema
        : mergeCfcSchemaEnvelopes(
          loadSchemaDocument(tx, input.source.space, sourceMetadata.schemaHash),
          pendingSourceSchema,
          { storedSide: "existing" },
        ),
      targetKey(input.source),
    );
  }
  // Only a schema this transaction's writes to the source are checked
  // against can vouch for a principal claim; a setup result schema is not.
  const sourceCandidate = candidateSchemas.get(targetKey(input.source));
  let pendingSourceLabel = pendingSourceSchema !== undefined
    ? persistedLabelFromSchemaAtPath(
      tx,
      pendingSourceSchema,
      input.source.path,
      input.source,
      sourceCandidate,
    )
    : undefined;
  if (pendingSourceSchema === undefined && sourceMetadata === undefined) {
    // Child docs minted by this same write: an array/object entry written
    // into a labeled location is split into its own doc by the data layer,
    // so the link's "source" is a doc this transaction just created to hold
    // an inline value. The writer's schema input covers the TARGET path —
    // derive the label the value would have carried inline. Gated to docs
    // this transaction CREATED (a root-level write with no previous value):
    // a pre-existing doc with persisted labels resolves through its stored
    // CFC metadata above, and one without stored metadata stays fail-closed
    // even when this tx touched one of its fields.
    if (createdInTransaction(tx, input.source)) {
      const targetCandidate = candidateSchemas.get(targetKey(input.target));
      if (targetCandidate !== undefined) {
        pendingSourceSchema = bindCreator(
          targetCandidate,
          targetKey(input.source),
        );
        pendingSourceLabel = persistedLabelFromSchemaAtPath(
          tx,
          pendingSourceSchema,
          input.target.path,
          input.target,
          targetCandidate,
        );
      }
    }
  }
  const linkSchemaLabel = withoutPrincipalClaims(rootLabelFromSchema(
    tx,
    input.linkSchema,
    input.source.space,
    labelMintOptionsAt(
      tx,
      input.target,
      input.target.path,
    ),
  ));
  // Counted without the principal claims a link write never takes from its
  // value, so a view carrying only those does not stand in for the source's
  // labels.
  const hasCarriedLabel =
    input.cfcLabelView?.entries.some((entry) =>
      hasLabelValues(withoutPrincipalClaims(entry.label))
    ) ?? false;
  if (
    sourceMetadata === undefined && pendingSourceSchema === undefined &&
    !hasLabelValues(linkSchemaLabel) && !hasCarriedLabel &&
    pendingSourceView === undefined
  ) {
    // The source holds no evidence at the linked path: no stored labels, no
    // schema this transaction holds for it, and nothing the link declares or
    // carries. The reason ends the derivation that walks through this link,
    // which hands a floor over the slot an absent label, so the floor fails
    // closed and its own failure is what the refusal reports. It names the
    // source document, which is the one holding nothing, and the target
    // location the link was being written into.
    return {
      reason: `link source ${input.source.id} holds no evidence at /${
        input.source.path.join("/")
      }, linked into ${input.target.id} at /${input.target.path.join("/")}`,
    };
  }
  // A pending reference covering this source supplies its author. A stored
  // container's claim cannot become the reference's claim when an obsolete
  // child entry is removed from the source view.
  const sourcePath = canonicalizeLogicalPath(input.source.path);
  const pendingCover =
    pendingSourceView?.entries.some((entry) => entry.path.length === 0) ??
      false;
  let projectionMetadata = sourceMetadata;
  if (sourceMetadata !== undefined && pendingCover) {
    let changed = false;
    const entries = sourceMetadata.labelMap.entries.map((entry) => {
      if (!isPrefix(entry.path, sourcePath)) return entry;
      const label = withoutPrincipalClaims(entry.label);
      if (label === entry.label) return entry;
      changed = true;
      return { ...entry, label };
    });
    if (changed) {
      projectionMetadata = {
        ...sourceMetadata,
        labelMap: { ...sourceMetadata.labelMap, entries },
      };
    }
  }
  // The source path holds a reference where the transaction's final value
  // there is a link: the source's containers then vouch for nothing it
  // reaches. An absent value reads as `undefined`. A read that storage fails
  // for another reason throws, as the read of the source's envelope above
  // does, and the transaction refuses the commit over the crash: no evidence
  // is derived from a document that could not be read.
  const sourceHoldsReference = isPrimitiveCellLink(tx.readValueOrThrow({
    space: input.source.space,
    id: input.source.id as URI,
    scope: input.source.scope,
    path: [...input.source.path],
  }, { meta: INTERNAL_VERIFIER_META }));
  const storedSource = metadataResolver.projection(
    projectionMetadata,
    input.source.path,
    sourceHoldsReference,
  );
  const storedSourceView = storedSource?.view;
  const sourceView = pendingSourceView === undefined
    ? storedSourceView
    : mergeCfcLabelViews([storedSourceView, pendingSourceView]);
  const storedLabel = sourceMetadata === undefined
    ? undefined
    : withoutPrincipalClaims(
      metadataResolver.label(
        sourceMetadata,
        canonicalizeLogicalPath(input.source.path),
      ) ?? {},
    );
  const pendingLabel = joinLabels([
    pendingSourceLabel,
    metadataResolver.cover(pendingSourceView, []),
  ]);
  const sourceLabel = joinLabels([
    storedLabel,
    { integrity: storedSource?.principalClaims },
    pendingLabel,
  ]);
  // What the source stores is evidence as stored: the commit that persisted
  // it held its author to the mint, and a floor on the receiving slot asks
  // whether the linked value carries the endorsement, not who points at it.
  // The rest is author-influenceable — a link value can carry a forged link
  // schema or label view, and a schema this transaction writes the source
  // under is the writer's own — so runtime-minted evidence atoms are gated
  // out of it unless a trusted builtin authored the link write. A link write
  // mints no evidence atom of its own (CFC §15.4).
  const gatedIntegrity = mergeLabelValues(
    storedLabel?.integrity,
    storedSource?.principalClaims,
    gateRuntimeMintedIntegrity(
      {
        integrity: mergeLabelValues(
          pendingLabel.integrity,
          linkSchemaLabel.integrity,
        ),
      },
      authoringIdentity,
    ).integrity,
  );
  const boundLinkConfidentiality = bindLinkCurrentPrincipalClauses(
    linkSchemaLabel.confidentiality ?? [],
    sourceLabel.confidentiality ?? [],
  );
  if (boundLinkConfidentiality === undefined) {
    return {
      reason: verdictReason(
        "Link CurrentPrincipal confidentiality requires a concrete stored reader",
      ),
    };
  }
  // Every accepted link gets root evidence, including one whose only labels
  // are carried descendants. This entry bounds the container's principal
  // claims at the reference slot.
  const label: IFCLabel = {
    confidentiality: mergeLabelValues(
      sourceLabel.confidentiality,
      boundLinkConfidentiality,
    ),
    integrity: gatedIntegrity,
  };
  return { label, sourceView };
};

/**
 * The label a link write persists at its receiving slot: the reference's own
 * restrictions (CFC §8.2.3, §8.12.8). Its confidentiality is the link
 * schema's declared confidentiality, bound to the acting principal where it
 * names the current one, joined with the restriction the written handle
 * carries at its root, which is how the handle was acquired. Its integrity is
 * the link schema's, gated against runtime-minted evidence an author could
 * forge; no evidence atom of the runtime's own (§15.4). Nothing of the source's
 * labels is in it: the source's labels stay with the source and are consumed
 * when the reference is followed (§8.2.4), and the persist loop stamps the
 * creating attempt's flow join at the slot beside the entry where flow
 * labels persist.
 *
 * A handle's carried view below its root describes positions of the target,
 * which the target labels itself, so only the root is read.
 */
const linkSlotLabel = (
  tx: IExtendedStorageTransaction,
  input: LinkWritePolicyInput,
  authoringIdentity: ImplementationIdentity | undefined,
  bindCreator: CreatorBinding,
  metadataResolver: VerifierMetadataResolver,
): { label?: IFCLabel; reason?: string } => {
  const mintOptions = labelMintOptionsAt(
    tx,
    input.target,
    input.target.path,
  );
  let linkSchemaLabel = withoutPrincipalClaims(rootLabelFromSchema(
    tx,
    input.linkSchema,
    input.source.space,
    mintOptions,
  ));
  const carriedRoot = joinLabels(
    (input.cfcLabelView?.entries ?? [])
      .filter((entry) => canonicalizeLogicalPath(entry.path).length === 0)
      .map((entry) => ({ confidentiality: entry.label.confidentiality })),
  );
  // A declaration naming the current principal, in the link's schema or in
  // the handle's carried restriction, is a reader placeholder. The schema is
  // the source's own as often as not, so the reader it names is the one the
  // source stores at the linked path where it stores one; a declaration the
  // source does not resolve binds as a declaration on the receiving document
  // does, and one that resolves neither way refuses the write.
  const needsReader = (label: IFCLabel): boolean =>
    (label.confidentiality ?? []).some(isCurrentPrincipalUserClause);
  if (needsReader(linkSchemaLabel) || needsReader(carriedRoot)) {
    const sourceMetadata = metadataResolver.read(
      input.source.space,
      input.source.id as URI,
      input.source.scope,
      "application/json",
    );
    const stored = sourceMetadata === undefined ? [] : metadataResolver.label(
      sourceMetadata,
      canonicalizeLogicalPath(input.source.path),
    )?.confidentiality ?? [];
    const boundCarried = bindLinkCurrentPrincipalClauses(
      carriedRoot.confidentiality ?? [],
      stored,
    );
    if (boundCarried === undefined) {
      return {
        reason: verdictReason(
          "Link CurrentPrincipal confidentiality requires a concrete reader",
        ),
      };
    }
    carriedRoot.confidentiality = [...boundCarried];
    let boundSchema = bindLinkCurrentPrincipalClauses(
      linkSchemaLabel.confidentiality ?? [],
      stored,
    );
    if (boundSchema === undefined && input.linkSchema !== undefined) {
      linkSchemaLabel = withoutPrincipalClaims(rootLabelFromSchema(
        tx,
        bindCreator(input.linkSchema, targetKey(input.target)),
        input.source.space,
        mintOptions,
      ));
      boundSchema = needsReader(linkSchemaLabel)
        ? undefined
        : linkSchemaLabel.confidentiality ?? [];
    }
    if (boundSchema === undefined) {
      return {
        reason: verdictReason(
          "Link CurrentPrincipal confidentiality requires a concrete reader",
        ),
      };
    }
    linkSchemaLabel = { ...linkSchemaLabel, confidentiality: [...boundSchema] };
  }
  const gatedIntegrity = gateRuntimeMintedIntegrity(
    { integrity: linkSchemaLabel.integrity },
    authoringIdentity,
  ).integrity;
  const own: IFCLabel = {
    confidentiality: mergeLabelValues(
      linkSchemaLabel.confidentiality,
      carriedRoot.confidentiality,
    ),
    integrity: gatedIntegrity,
  };
  // A reference with no restriction of its own persists no entry.
  if (!hasLabelValues(own)) return {};
  return { label: own };
};

/** Result of resolving a link write through its pending reference sources. */
type DerivedLink = {
  /** Integrity and confidentiality at the receiving slot. */
  label?: IFCLabel;

  /** Labels relative to the receiving slot, including descendant paths. */
  entries: CfcLabelView["entries"];

  /** Refusals from any hop in the reference chain. */
  reasons: string[];

  /**
   * The link sources whose stored evidence the derivation weighed, at any hop,
   * each as the address its walk starts from (`holdFloorEvidence`).
   */
  sources: readonly CfcAddress[];

  /** Set where a hop could not read what its evidence rests on. */
  unavailable?: true;
};

/** Resolves recorded links through the references staged into their sources. */
type LinkLabelDeriver = {
  /** Derives the label a recorded link persists at its receiving slot. */
  persisted: (input: LinkWritePolicyInput) => Generator<void, DerivedLink>;

  /**
   * Derives the evidence a recorded link's source holds at the linked path,
   * through the references staged into the source, for a write floor on the
   * receiving slot. Nothing persists it.
   */
  evidence: (input: LinkWritePolicyInput) => Generator<void, DerivedLink>;

  /**
   * Derives the label a recorded link carries at `relativePath` below its
   * receiving slot, `undefined` when the link itself, or its source's label
   * at that path, cannot be derived, beside the link sources the derivation
   * weighed.
   */
  labelAt: (
    input: LinkWritePolicyInput,
    relativePath: readonly string[],
  ) => Generator<
    void,
    { label?: IFCLabel; sources: readonly CfcAddress[]; unavailable?: true }
  >;
};

/** Whether repeated pending sources form a document graph without cycles. */
const hasSharedAcyclicLinkSources = (
  linkWrites: ReadonlyMap<string, readonly LinkWritePolicyInput[]>,
): boolean => {
  if (linkWrites.size < 2) return false;
  const sources = new Set<string>();
  let shared = false;
  for (const inputs of linkWrites.values()) {
    for (const input of inputs) {
      const source = targetKey(input.source);
      if (!linkWrites.has(source)) continue;
      if (sources.has(source)) shared = true;
      sources.add(source);
    }
  }
  if (!shared) return false;

  // A document cycle can make a result depend on the caller's expansion path.
  // Removing every source-free document proves that no such dependency exists.
  const dependents = new Map<string, string[]>();
  const pending = new Map<string, number>();
  for (const [target, inputs] of linkWrites) {
    let count = 0;
    for (const input of inputs) {
      const source = targetKey(input.source);
      if (!linkWrites.has(source)) continue;
      const downstream = dependents.get(source) ?? [];
      downstream.push(target);
      dependents.set(source, downstream);
      count++;
    }
    pending.set(target, count);
  }
  const ready = [...pending].filter(([, count]) => count === 0)
    .map(([key]) => key);
  for (let index = 0; index < ready.length; index++) {
    for (const dependent of dependents.get(ready[index]) ?? []) {
      const remaining = pending.get(dependent)! - 1;
      pending.set(dependent, remaining);
      if (remaining === 0) ready.push(dependent);
    }
  }
  return ready.length === pending.size;
};

/**
 * Resolves staged source references from transaction evidence, independently of
 * which document's metadata has been persisted by preparation. A reference at
 * or above a link's source path supplies the label there; one below it supplies
 * the labels beneath it. Object back-references have a finite label view;
 * pointer chains that never reach an object or scalar refuse derivation.
 * Suspension points separate recursive calls and label-map construction;
 * the preparation driver decides when to yield to the event loop.
 */
const createLinkLabelDeriver = (
  tx: IExtendedStorageTransaction,
  candidates: ReadonlyMap<string, JSONSchema>,
  linkWrites: ReadonlyMap<string, readonly LinkWritePolicyInput[]>,
  identityForInput: (
    input: WritePolicyInput,
  ) => ImplementationIdentity | undefined,
  metadataResolver: VerifierMetadataResolver,
  valueTargets: ReadonlyMap<string, ValueWriteTarget>,
  bindCreator: CreatorBinding,
): LinkLabelDeriver => {
  /** A finite projection and the source values waiting for it to resolve. */
  type RequestedPath = {
    /** Remaining path below the current source. */
    path: readonly string[];

    /** Links whose own source resolution depends on this projection. */
    sources: ReadonlySet<LinkWritePolicyInput>;
  };

  const requestPath = (
    path: readonly string[],
    sources: ReadonlySet<LinkWritePolicyInput> = new Set(),
  ): RequestedPath => ({ path, sources });

  /** The pointer chain and object expansion for one source-label walk. */
  type Walk = {
    /** References since the last descent into a concrete object. */
    aliases: ReadonlySet<LinkWritePolicyInput>;

    /** References whose held children this branch has already expanded. */
    expanded: ReadonlySet<LinkWritePolicyInput>;

    /** Finite paths needed by a source projection, floor, or carried view. */
    requested: readonly RequestedPath[];

    /** Results shared by sibling branches within this metadata snapshot. */
    memo?: Map<LinkWritePolicyInput, DerivedLink>;
  };

  let shareDerivations: boolean | undefined;
  const emptyWalk = (): Walk => {
    shareDerivations ??= hasSharedAcyclicLinkSources(linkWrites);
    return {
      aliases: new Set(),
      expanded: new Set(),
      requested: [],
      // Preparation writes source metadata between public derivation calls.
      // Each call therefore owns its cache, even within one transaction.
      ...(shareDerivations ? { memo: new Map() } : {}),
    };
  };

  // The labels the references staged into the source document bring to the
  // source path, or the refusals of the first one that cannot be derived,
  // beside the link sources the derivations weighed up to there.
  const pendingSourceView = function* (
    input: LinkWritePolicyInput,
    walk: Walk,
  ): Generator<
    void,
    {
      view?: CfcLabelView;
      reasons: string[];
      sources: CfcAddress[];
      unavailable?: true;
    }
  > {
    const views: (CfcLabelView | undefined)[] = [];
    const sources: CfcAddress[] = [];
    const sourcePath = canonicalizeLogicalPath(input.source.path);
    for (const upstream of linkWrites.get(targetKey(input.source)) ?? []) {
      const upstreamPath = canonicalizeLogicalPath(upstream.target.path);
      const covers = concretePathHasPrefix(sourcePath, upstreamPath);
      if (
        !covers && !concretePathHasPrefix(upstreamPath, sourcePath)
      ) continue;
      const relative = sourcePath.slice(upstreamPath.length);
      const prefix = upstreamPath.slice(sourcePath.length);
      const requested = covers
        ? [
          requestPath(relative, walk.aliases),
          ...walk.requested.map((request) => ({
            ...request,
            path: [...relative, ...request.path],
          })),
        ]
        : walk.requested.filter(({ path }) => pathPatternsOverlap(prefix, path))
          .map((request) => ({
            ...request,
            path: request.path.slice(prefix.length),
          }));
      // Held references may lead back to an object already expanded. Follow
      // that edge only as far as an explicitly requested path needs it; an
      // actual read crosses the stored pointer and consumes its own labels.
      if (!covers && walk.expanded.has(upstream) && requested.length === 0) {
        continue;
      }
      const resolved = yield* derive(upstream, {
        aliases: covers ? walk.aliases : new Set(),
        expanded: walk.expanded,
        requested,
        memo: walk.memo,
      });
      for (const source of resolved.sources) sources.push(source);
      if (resolved.reasons.length > 0) {
        return {
          reasons: resolved.reasons,
          sources: distinctAddresses(sources),
          unavailable: resolved.unavailable,
        };
      }
      yield;
      // A downstream hop sees the representation the upstream hop persists,
      // including protected fields when it crosses a space boundary.
      const entries =
        tx.getCfcState().labelMetadataProtectionMode === "enforce" &&
          upstream.source.space !== upstream.target.space
          ? resolved.entries.map((entry) => ({
            ...entry,
            label: transformCfcLabelForCrossSpacePersist(entry.label),
          }))
          : resolved.entries;
      // Pending entries persist as `origin: "link"`, which stored link
      // metadata exposes with the `followRef` observation class.
      const linked: CfcLabelView["entries"] = entries.map((entry) => ({
        ...entry,
        observes: "followRef",
      }));
      if (!covers) {
        // A reference below the source path lands beneath it, and leaves the
        // label at the source path itself alone.
        views.push({
          version: 1,
          entries: linked.map((entry) => ({
            ...entry,
            path: [...prefix, ...entry.path],
          })),
        });
        continue;
      }
      // A reference covering the source path supplies its root by longest
      // prefix, and its entries below the source path rebased onto it.
      const label = metadataResolver.cover({ version: 1, entries }, relative);
      views.push(rebaseCfcLabelView({
        version: 1,
        entries: withoutShadowedPrincipalClaims(linked, relative),
      }, relative));
      if (label !== undefined) {
        views.push({ version: 1, entries: [{ path: [], label }] });
      }
    }
    yield;
    return {
      view: mergeCfcLabelViews(views),
      reasons: [],
      sources: distinctAddresses(sources),
    };
  };

  const derive = function* (
    input: LinkWritePolicyInput,
    walk: Walk,
  ): Generator<void, DerivedLink> {
    const requested = [
      ...walk.requested,
      ...(walk.expanded.has(input)
        ? []
        : input.cfcLabelView?.entries.map((entry) =>
          requestPath(canonicalizeLogicalPath(entry.path))
        ) ?? []),
    ];
    // Resolving a source through an ancestor link may require a projection
    // back into that same source. It is a pointer loop if the source is still
    // waiting for that projection, even when its path grows on each hop.
    if (
      walk.aliases.has(input) ||
      requested.some(({ sources }) => sources.has(input))
    ) {
      return {
        entries: [],
        reasons: [
          verdictReason("cyclic staged reference in link label derivation"),
        ],
        sources: [],
      };
    }
    // Projection requests carry dependencies on the caller's source values.
    // Only an unprojected result can be shared by distinct sibling branches.
    const memo = requested.length === 0 ? walk.memo : undefined;
    const cached = memo?.get(input);
    if (cached !== undefined) {
      tx.noteCfcPreparationWork?.("stagedReferenceCacheHits");
      return cached;
    }
    tx.noteCfcPreparationWork?.("stagedReferenceDerivations");
    yield;
    const pending = yield* pendingSourceView(input, {
      aliases: new Set([...walk.aliases, input]),
      expanded: new Set([...walk.expanded, input]),
      requested,
      memo: walk.memo,
    });
    if (pending.reasons.length > 0) {
      return {
        entries: [],
        reasons: pending.reasons,
        sources: pending.sources,
        unavailable: pending.unavailable,
      };
    }
    yield;
    const identity = identityForInput(input);
    const result = linkedSourceEvidence(
      tx,
      input,
      candidates,
      identity,
      metadataResolver,
      valueTargets,
      linkWrites,
      bindCreator,
      pending.view,
    );
    const sources = distinctAddresses([...pending.sources, input.source]);
    if (result.reason !== undefined) {
      return {
        entries: [],
        reasons: [result.reason],
        sources,
        unavailable: result.unavailable,
      };
    }
    yield;
    // What a downstream hop sees of this one: the label at the linked path
    // and the source's entries beneath it, the runtime-minted evidence an
    // author could have written into a schema or a carried view gated out.
    const entries: CfcLabelView["entries"] = [];
    if (result.label !== undefined && hasLabelValues(result.label)) {
      entries.push({ path: [], label: result.label });
    }
    for (const entry of result.sourceView?.entries ?? []) {
      const gated = gateRuntimeMintedIntegrity(
        cloneLabel(entry.label),
        identity,
      );
      if (!hasLabelValues(gated)) continue;
      entries.push({ path: canonicalizeLogicalPath(entry.path), label: gated });
    }
    // A carried view is the writer's to choose, so a principal claim in it is
    // no evidence of anyone's authorship.
    for (const entry of input.cfcLabelView?.entries ?? []) {
      const gated = withoutPrincipalClaims(
        gateRuntimeMintedIntegrity(cloneLabel(entry.label), identity),
      );
      if (!hasLabelValues(gated)) continue;
      entries.push({ path: canonicalizeLogicalPath(entry.path), label: gated });
    }
    const resolved: DerivedLink = {
      label: result.label,
      entries,
      reasons: [],
      sources,
    };
    memo?.set(input, resolved);
    return resolved;
  };

  const evidence = (
    input: LinkWritePolicyInput,
  ): Generator<void, DerivedLink> => derive(input, emptyWalk());

  // The slot's own label needs no walk: it depends on the link schema, the
  // written handle and the acting principal, never on what the source holds.
  const persisted = function* (
    input: LinkWritePolicyInput,
  ): Generator<void, DerivedLink> {
    const result = linkSlotLabel(
      tx,
      input,
      identityForInput(input),
      bindCreator,
      metadataResolver,
    );
    if (result.reason !== undefined) {
      return { entries: [], reasons: [result.reason], sources: [] };
    }
    yield;
    return {
      label: result.label,
      entries: result.label !== undefined && hasLabelValues(result.label)
        ? [{ path: [], label: result.label }]
        : [],
      reasons: [],
      sources: [],
    };
  };

  // The label below the receiving slot is the source's own label at the
  // matching path, credited only when the link itself derives. The carried
  // view is relative to the receiving slot, so `persisted` checks it against
  // the source path it was written for, never against the nested one.
  const labelAt = function* (
    input: LinkWritePolicyInput,
    relativePath: readonly string[],
  ): Generator<
    void,
    { label?: IFCLabel; sources: readonly CfcAddress[]; unavailable?: true }
  > {
    const derived = yield* derive(input, {
      ...emptyWalk(),
      requested: [requestPath(relativePath)],
    });
    if (derived.reasons.length > 0) {
      return { sources: derived.sources, unavailable: derived.unavailable };
    }
    const nested: LinkWritePolicyInput = {
      ...input,
      source: {
        ...input.source,
        path: [...canonicalizeLogicalPath(input.source.path), ...relativePath],
      },
      target: {
        ...input.target,
        path: [...canonicalizeLogicalPath(input.target.path), ...relativePath],
      },
    };
    const pending = yield* pendingSourceView(nested, emptyWalk());
    const sources = distinctAddresses([
      ...derived.sources,
      ...pending.sources,
    ]);
    if (pending.reasons.length > 0) {
      return { sources, unavailable: pending.unavailable };
    }
    const evidence = linkedSourceEvidence(
      tx,
      nested,
      candidates,
      identityForInput(input),
      metadataResolver,
      valueTargets,
      linkWrites,
      bindCreator,
      pending.view,
    );
    return {
      label: evidence.label,
      sources: distinctAddresses([...sources, nested.source]),
      unavailable: evidence.unavailable,
    };
  };

  return { persisted, evidence, labelAt };
};

const cloneLabel = (label: IFCLabel): IFCLabel => ({
  ...(label.confidentiality !== undefined
    ? { confidentiality: [...label.confidentiality] }
    : {}),
  ...(label.integrity !== undefined ? { integrity: [...label.integrity] } : {}),
});

const coalesceLabelEntries = (
  entries: ReadonlyArray<LabelMapEntry>,
): Array<LabelMapEntry> => {
  // Coalesce per (path, origin, observes): same-component same-class entries
  // at one path merge; entries of different components stay separate so each
  // can follow its own update discipline (declared monotone, link/derived
  // per-value), and entries of different observation classes stay separate
  // so each keeps its own consumers — merging a `value` and a `shape` entry
  // into one covering entry would both widen consumption and destroy the
  // SC-4 grow-vs-replace split (C2).
  const byKey = new Map<string, { entry: LabelMapEntry; labels: IFCLabel[] }>();
  for (const entry of entries) {
    const key = `${entry.origin ?? ""}\u0000${entry.observes ?? ""}\u0000${
      pathKey(entry.path)
    }`;
    const existing = byKey.get(key);
    if (existing === undefined) {
      byKey.set(key, { entry, labels: [entry.label] });
    } else {
      existing.entry = entry;
      existing.labels.push(entry.label);
    }
  }
  return [...byKey.values()].map(({ entry, labels }) => ({
    path: [...entry.path],
    label: joinLabels(labels),
    ...(entry.origin !== undefined ? { origin: entry.origin } : {}),
    ...(entry.observes !== undefined ? { observes: entry.observes } : {}),
  })).sort((left, right) => {
    const leftKey = pathKey(left.path);
    const rightKey = pathKey(right.path);
    if (leftKey !== rightKey) {
      return leftKey < rightKey ? -1 : 1;
    }
    const leftOrigin = left.origin ?? "";
    const rightOrigin = right.origin ?? "";
    if (leftOrigin !== rightOrigin) {
      return leftOrigin < rightOrigin ? -1 : 1;
    }
    const leftObserves = left.observes ?? "";
    const rightObserves = right.observes ?? "";
    return leftObserves < rightObserves
      ? -1
      : leftObserves > rightObserves
      ? 1
      : 0;
  });
};

/**
 * The label-metadata templates (§4.6.4.2) an envelope whose payload entries
 * are `entries` holds: derived from them alone, and coalesced per path,
 * origin and class, as every persist writes them.
 */
export const labelMetadataTemplatesFor = (
  entries: readonly LabelMapEntry[],
): LabelMapEntry[] =>
  coalesceLabelEntries(deriveLabelMetadataTemplateEntries(entries));

/**
 * Whether two envelope spellings decompose to the SAME root document —
 * equality over the content-addressed form, where authored `$defs` names
 * (which recomposition does not preserve) are matching-inert. This is the
 * equality that keeps a reference-carrying envelope idempotent across the
 * store→recompose→re-derive cycle: the recomposed stored schema and the
 * freshly declared candidate differ in definition names alone, and the
 * spelling-sensitive equality would otherwise send them into a merge that
 * respells (and therefore re-hashes) an unchanged envelope. Stored roots
 * carry references with or without the decomposed-write flag — a
 * reference-form declared schema leaves one behind — so this arm is
 * unconditional. A spelling that refuses decomposition simply fails the
 * check and the caller falls through as before.
 */
export const decomposeToSameRoot = (
  left: JSONSchema,
  right: JSONSchema,
): boolean => {
  // Exported for unit testing of the fallback arms; the persist loop's merge
  // is the one production caller.
  if (!isObjectNotArray(left) || !isObjectNotArray(right)) return false;
  try {
    return decomposeSchema(left, { resolveDocument: lookupSchemaDocument })
      .rootRef ===
      decomposeSchema(right, { resolveDocument: lookupSchemaDocument }).rootRef;
  } catch (error) {
    if (error instanceof SchemaNotDecomposableError) return false;
    throw error;
  }
};

/**
 * Whether a write under `candidate` leaves a document's stored envelope as it
 * is, so that no merge runs: the two are equal but for writer stamps, they
 * decompose to the same root document, or the stored envelope covers the
 * candidate's.
 */
const storedEnvelopeUnchangedByCandidate = (
  stored: JSONSchema,
  candidate: JSONSchema,
): boolean =>
  schemasEqualIgnoringWriterStamp(stored, candidate) ||
  decomposeToSameRoot(stored, candidate) ||
  storedSchemaCoversCandidateEnvelope(stored, candidate);

/**
 * What the document held at a logical path before this transaction, and at
 * every position a `*` segment matches, or `undefined` where that can't be
 * told.
 *
 * A write detail's `previousValue` is what the path held when that write was
 * first made, so the shallowest write at or above the path saw the document
 * as it was only if nothing overlapping the path beneath it was attempted
 * first, which the attempt log orders.
 * Elsewhere the transaction left the path as it was, and a read finds it.
 * The answer only ever relaxes a check (see `storedForeignPositions`), so
 * whatever it can't tell is unknown rather than guessed.
 */
const storedValuesAt = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): (path: readonly string[]) => readonly FabricValue[] | undefined => {
  const details = [
    ...writeDetailsOf(tx, target),
  ].filter((write) => sameDocument(write.address, target));
  // A whole-envelope write replaces the value without a value path.
  const envelopeWritten = details.some((write) =>
    write.address.path.length === 0
  );
  const writes = details.filter((write) => write.address.path[0] === "value")
    .map((write) => ({
      path: write.address.path.slice(1).map(String),
      previousValue: write.previousValue,
    }));
  // A whole-envelope write is `envelopeWritten`'s, so only value paths here.
  const attempts = (getTransactionWriteAttempts(tx) ?? []).flatMap(
    (attempt) => {
      if (!sameDocument(attempt, target) || attempt.path[0] !== "value") {
        return [];
      }
      const path = canonicalizeDocumentPath(
        toDocumentPath(attempt.path.map(String)),
      );
      return path === undefined
        ? []
        : [{ path, journalIndex: attempt.journalIndex }];
    },
  );
  const UNKNOWN = Symbol("unknown");
  const valueAt = (
    path: readonly string[],
  ): FabricValue | undefined | typeof UNKNOWN => {
    if (envelopeWritten) return UNKNOWN;
    let index = -1;
    for (const [candidate, write] of writes.entries()) {
      if (
        concretePathHasPrefix(path, write.path) &&
        (index === -1 || write.path.length < writes[index].path.length)
      ) {
        index = candidate;
      }
    }
    if (index !== -1) {
      const covering = writes[index];
      // The write details keep one entry per path, so the attempt log is
      // what orders them.
      const firstAt = (at: (write: readonly string[]) => boolean) =>
        minOf(
          attempts.filter(({ path: attempted }) => at(attempted)).map((
            { journalIndex },
          ) => journalIndex),
        );
      const coveringAt = firstAt((attempted) =>
        arraysEqual(attempted, covering.path)
      );
      const beneathAt = firstAt((attempted) =>
        attempted.length > covering.path.length &&
        concretePathHasPrefix(attempted, covering.path) &&
        (concretePathHasPrefix(attempted, path) ||
          concretePathHasPrefix(path, attempted))
      );
      if (!Number.isFinite(coveringAt) || beneathAt < coveringAt) {
        return UNKNOWN;
      }
      return getValueAtPath(
        covering.previousValue,
        path.slice(covering.path.length),
      ) as FabricValue | undefined;
    }
    // Any failure but absence propagates, as `effectiveValueForTarget`'s does.
    return tx.readValueOrThrow({ ...target, path }, {
      meta: INTERNAL_VERIFIER_META,
    });
  };
  const expand = (
    prefix: readonly string[],
    rest: readonly string[],
  ): FabricValue[] | undefined => {
    if (rest.length === 0) {
      const value = valueAt(prefix);
      if (value === UNKNOWN) return undefined;
      return value === undefined ? [] : [value];
    }
    const [head, ...tail] = rest;
    if (head !== "*") return expand([...prefix, head], tail);
    const container = valueAt(prefix);
    if (container === UNKNOWN) return undefined;
    if (
      !isWalkableObjectOrArray(container) || isPrimitiveCellLink(container)
    ) {
      return [];
    }
    const values: FabricValue[] = [];
    for (const key of Object.keys(container)) {
      const found = expand([...prefix, key], tail);
      if (found === undefined) return undefined;
      for (const value of found) values.push(value);
    }
    return values;
  };
  // What is unknown at a path is unknown beneath it as well, so the answer
  // never turns known again deeper down a recursive definition.
  const cache = new Map<string, readonly FabricValue[] | undefined>();
  const valuesAt = (
    path: readonly string[],
  ): readonly FabricValue[] | undefined => {
    const key = JSON.stringify(path);
    if (!cache.has(key)) {
      cache.set(
        key,
        path.length > 0 && valuesAt(path.slice(0, -1)) === undefined
          ? undefined
          : expand([], path),
      );
    }
    return cache.get(key);
  };
  return valuesAt;
};

/**
 * Whether this transaction is a release of the piece whose store `target`
 * is: one in which the runtime, under its own authorization, records the
 * release marker for the whole document, which it does only in the
 * transaction that sets a piece up, swaps its pattern or repairs its start
 * (`markPieceOwnedStores`). Pattern code can record the same marker, but not
 * the authorization.
 */
const transactionReleasesStore = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): boolean =>
  writePolicyInputsForDocument(tx, target).some((input) =>
    input.kind === "release-program" && tx.isRuntimeWritePolicyInput(input) &&
    sameDocument(input.target, target) &&
    canonicalizeLogicalPath(input.target.path).length === 0
  );

/**
 * The positions of a stored document whose claims beneath belong to another
 * document: those where it holds links and nothing else, and those where it
 * holds nothing but the stored schema puts a writer claim (`writeAuthorizedBy`,
 * `writePolicyAnyOf`, or `uiContract`) at the position itself, which then
 * decides what may come to be held there.
 */
const storedForeignPositions = (
  valuesAt: (path: readonly string[]) => readonly FabricValue[] | undefined,
  storedSchema: JSONSchema | undefined,
): ForeignPositions => {
  const guarded = storedSchema === undefined ? [] : cfcSchemaEntries(
    storedSchema,
  ).filter((entry) =>
    entry.schema.ifc.writeAuthorizedBy !== undefined ||
    entry.schema.ifc.writePolicyAnyOf !== undefined ||
    entry.schema.ifc.uiContract !== undefined
  ).map((entry) => entry.path);
  return {
    holdsForeign: (path) => {
      const values = valuesAt(path);
      if (values === undefined) return false;
      return values.length > 0
        ? values.every(isPrimitiveCellLink)
        : guarded.some((entry) => arraysEqual(entry, path));
    },
    variesBelow: (path) => {
      const values = valuesAt(path);
      // Where they are unknown, nothing at or beneath is foreign.
      if (values === undefined) return false;
      return values.length > 0 ||
        guarded.some((entry) =>
          entry.length >= path.length &&
          path.every((segment, index) => segment === entry[index])
        );
    },
  };
};

/**
 * The merge options of a release of the piece whose store `target` is: what
 * the commit merges a release's candidate with, and what the `setsrc`
 * preflight, which gates the release, has to merge it with too.
 */
export const releaseMergeOptions = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  storedSchema: JSONSchema,
  // The modules of the program the release installs (see
  // `PatternManager.programModuleIdentities`).
  programModules: Iterable<string>,
  // The stored document's foreign positions, where the caller has found them.
  foreign: ForeignPositions = storedForeignPositions(
    storedValuesAt(tx, target),
    storedSchema,
  ),
): ReleaseMergeOptions => {
  const modules = new Set(programModules);
  return {
    beneathStoredLink: beneathForeignPosition(foreign),
    adoptsStamp: (claim) => {
      const stamp = writerClaimStamp(claim);
      return stamp !== undefined && modules.has(stamp.moduleIdentity);
    },
    writePolicyRelease: {
      installs: (moduleIdentity) => modules.has(moduleIdentity),
      succeeds: (successor, predecessor) =>
        moduleSucceeds(tx, target.space, successor, predecessor),
    },
  };
};

/** What {@link releaseMergeOptions} returns. */
export type ReleaseMergeOptions = Pick<
  MergeCfcSchemaEnvelopeOptions,
  "beneathStoredLink" | "adoptsStamp" | "writePolicyRelease"
>;

/**
 * Whether one of `identities` is the writer a stamp names: a verified identity
 * whose module, source file and export (§8.15.1: hash and symbol) are the
 * stamp's own. Such a writer may bring
 * its stamp over an unstamped claim naming it, in any transaction.
 */
const stampIsWriters = (
  identities: Iterable<ImplementationIdentity | undefined>,
) =>
(claim: unknown): boolean => {
  const stamp = writerClaimStamp(claim);
  for (const identity of identities) {
    if (
      stamp !== undefined && identity?.kind === "verified" &&
      identity.moduleIdentity === stamp.moduleIdentity &&
      arraysEqual(identity.bindingPath ?? [], stamp.path) &&
      normalizeIdentitySource(identity.sourceFile) !== undefined &&
      normalizeIdentitySource(identity.sourceFile) ===
        normalizeIdentitySource(stamp.file)
    ) {
      return true;
    }
  }
  return false;
};

/**
 * A release's merge options, with the writers' own stamps adoptable besides:
 * outside a release, the writer a stamp names is the only one that may.
 */
const mergeOptionsForWriters = (
  release: ReleaseMergeOptions,
  writersOwnStamp: (claim: unknown) => boolean,
): ReleaseMergeOptions => ({
  ...release,
  adoptsStamp: (claim) =>
    release.adoptsStamp?.(claim) === true || writersOwnStamp(claim),
});

/** The program modules the runtime named for `target` in this release. */
const releaseProgramModules = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): readonly string[] =>
  writePolicyInputsForDocument(tx, target).flatMap((input) =>
    input.kind === "release-program" && tx.isRuntimeWritePolicyInput(input) &&
      sameDocument(input.target, target) &&
      canonicalizeLogicalPath(input.target.path).length === 0
      ? input.modules
      : []
  );

/** Whether a logical path lies strictly beneath a foreign position. */
const beneathForeignPosition =
  (foreign: ForeignPositions) => (path: readonly string[]): boolean => {
    for (let depth = 0; depth < path.length; depth++) {
      if (foreign.holdsForeign(path.slice(0, depth))) return true;
    }
    return false;
  };

/**
 * Whether a logical path of `target`'s document lies at or beneath a new
 * field: a concrete property the object holding it lacked before the
 * transaction, so that one holding `undefined` is not new, which
 * `storedSchema` declares no policy at or beneath and which overlaps none of
 * `restatedPaths`. A path whose prior state can't be told, which passes
 * through a link, or which reaches a `*` before such a property, lies beneath
 * none.
 */
const atOrBeneathNewField = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  storedSchema: JSONSchema,
  restatedPaths: readonly (readonly string[])[],
) => {
  const declared = cfcSchemaEntries(storedSchema).map((entry) => entry.path);
  // Whether the document held `field` before the transaction. Where nothing
  // the transaction wrote covers it, the object holding it holds it, or not,
  // as it did before.
  const heldBefore = (field: readonly string[]): boolean | undefined => {
    const first = writeDetailsCovering(tx, target, field)[0];
    if (first !== undefined) {
      return previousAtPath(first, field, isPrimitiveCellLink)?.present;
    }
    const holder = tx.readValueOrThrow(
      { ...target, path: field.slice(0, -1) },
      {
        meta: INTERNAL_VERIFIER_META,
      },
    );
    return isWalkableObjectOrArray(holder) && !isPrimitiveCellLink(holder)
      ? Object.hasOwn(holder, field[field.length - 1])
      : undefined;
  };
  return (path: readonly string[]): boolean => {
    for (let depth = 1; depth <= path.length; depth++) {
      if (path[depth - 1] === "*") return false;
      const field = path.slice(0, depth);
      const held = heldBefore(field);
      if (held === undefined) return false;
      if (!held) {
        return !declared.some((entry) => pathPatternsOverlap(field, entry)) &&
          !restatedPaths.some((restated) => pathsOverlap(restated, field));
      }
    }
    return false;
  };
};

/**
 * The envelope a document stores after a write under `candidate`: the stored
 * envelope where the write leaves it unchanged, and the two merged otherwise.
 * Throws what {@link mergeCfcSchemaEnvelopes} throws.
 */
const mergeStoredCfcEnvelope = (
  stored: JSONSchema,
  candidate: JSONSchema,
  options: MergeCfcSchemaEnvelopeOptions,
): JSONSchema =>
  storedEnvelopeUnchangedByCandidate(stored, candidate)
    // An envelope stored before merges left documents in canonical form
    // is rewritten in that form by the first authorized write that leaves
    // its labels unchanged: the canonical document hashes differently, so
    // the idempotence check below does not skip the write. One already in
    // canonical form hashes the same and is kept as it is.
    ? canonicalizeCfcSchemaDocument(stored)
    : mergeCfcSchemaEnvelopes(stored, candidate, {
      ...options,
      storedSide: "existing",
    });

/**
 * The reason the persist loop records when a candidate changes or weakens an
 * `ifc` claim a document's stored envelope fixes (`CfcEnvelopeStabilityError`),
 * marked as that class of refusal and tagged a verdict where the document
 * whose envelope it was compared against is one this transaction holds.
 *
 * The merge runs only over an envelope `loadStoredCfcEnvelope` loaded whole:
 * the metadata read from the document, and every schema document it names,
 * content-verified. The refusal turns on that envelope, the candidate this
 * transaction states, the writers and release modules it records, and, where a
 * release relaxes the merge beneath a link, the values that same document
 * holds. None of it waits on a document the replica may not have pulled, so an
 * immediate re-run states the same candidate against the same envelope and is
 * refused the same way.
 *
 * The envelope was read invisibly to reactivity. Its `["cfc"]` member is read
 * again here visibly, so a writer this verdict refuses runs again when the
 * stored envelope changes, as a fresh trigger rather than a retry. A member
 * that does not read back belongs to a document the transaction does not hold,
 * and the reason stays untagged.
 */
const storedClaimVerdict = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  message: string,
): string =>
  tx.read({ ...target, type: "application/json", path: ["cfc"] }, {
      meta: FLOOR_EVIDENCE_META,
    }).ok === undefined
    ? message
    : verdictReason(envelopeStabilityReason(message));

/**
 * Would a write under `candidate` commit over this stored envelope?
 * `undefined` means yes.
 *
 * This is {@link mergeStoredCfcEnvelope} in dry run — the fast paths the
 * persist loop takes before it merges, then the merge itself through
 * `cfcSchemaMergeIssue` — and it is what `cf piece setsrc --check` drives, so
 * the preflight and the commit cannot part on whether a candidate merges: a
 * fast path the preflight skipped would manufacture a rejection the commit
 * never makes, and one it took alone would hide a rejection the commit does
 * make. Pure: no transaction, no writes.
 */
export const storedCfcEnvelopeMergeIssue = (
  stored: JSONSchema,
  candidate: JSONSchema,
  options: MergeCfcSchemaEnvelopeOptions = {},
): CfcSchemaMergeIssue | undefined =>
  storedEnvelopeUnchangedByCandidate(stored, candidate)
    ? undefined
    : cfcSchemaMergeIssue(stored, candidate, {
      ...options,
      storedSide: "existing",
    });

/**
 * The decomposed spelling of an envelope schema: its root document, ready
 * to ensure. `undefined` keeps the inline spelling — decomposition
 * refused the input, or the root reduced to a `$defs` fragment reference,
 * which `CfcMetadata.schemaHash` (a bare document hash) cannot carry.
 * Registering the closure makes every member resolvable in-session;
 * ensuring the root then stages the whole closure through the shared
 * schema-document staging, so the documents ride the same transaction as
 * the metadata that references them (the write-side delivery guarantee
 * the commit boundary enforces). Exported for unit testing of the
 * fallback arms; the metadata build is the one production caller.
 */
export const decomposeEnvelopeRoot = (
  schema: JSONSchema,
): { rootHash: string; rootDocument: JSONSchema } | undefined => {
  if (!isObjectNotArray(schema)) return undefined;
  let decomposed: ReturnType<typeof decomposeSchema>;
  try {
    decomposed = decomposeSchema(schema, {
      resolveDocument: lookupSchemaDocument,
    });
  } catch (error) {
    if (error instanceof SchemaNotDecomposableError) return undefined;
    throw error;
  }
  const parsed = parseExternalSchemaRef(decomposed.rootRef);
  if (parsed === undefined || parsed.defName !== undefined) return undefined;
  for (const [hash, document] of decomposed.documents) {
    registerSchemaDocument(hash, document);
  }
  // The closure holds every document it references, the root's included.
  return {
    rootHash: parsed.taggedHash,
    rootDocument: decomposed.documents.get(parsed.taggedHash)!,
  };
};

// Exported for unit testing of the S5 mismatch refusal; the persist loop is
// the one production caller.
export const ensureSchemaDocument = (
  tx: IExtendedStorageTransaction,
  space: MemorySpace,
  schemaHash: string,
  schema: JSONSchema,
): void => {
  // Defense in depth: the content address must be the canonical hash of the
  // schema it names. A mismatch is a programming error in the caller; refuse it
  // rather than write a self-inconsistent cid: document (audit S5).
  const actualHash = internSchemaAsTaggedHashString(schema);
  if (actualHash !== schemaHash) {
    throw new Error(
      `cid schema document hash mismatch: claimed ${schemaHash}, actual ${actualHash}`,
    );
  }
  // The envelope document rides the SAME staging path as link-schema
  // documents: registration makes it resolvable in-session — content
  // re-verified against the hash, and `loadSchemaDocument` falls back to
  // exactly this registration where no replica holds the cid: document
  // (a frame delivers `/cfc` metadata without its schemaHash refs, and a
  // speculative run's staged copy retires with its layer) — and the
  // closure staging brings the per-transaction dedupe, the
  // confirmed-persistence elision, and dependency recursion. The read
  // side stays space-FIRST with verification: the registry supplies only
  // what the space does not hold, never replaces what it does.
  registerSchemaDocument(schemaHash, schema);
  tx.stageSchemaDocClosure(space, schemaHash);
};

// Exported for unit testing of the read-side content-address verification (S5).
export const loadSchemaDocument = (
  tx: IExtendedStorageTransaction,
  space: MemorySpace,
  schemaHash: string,
): JSONSchema => {
  const id = `cid:${schemaHash}`;
  const existing = tx.readOrThrow({
    space,
    id: id as URI,
    type: "application/json",
    path: [],
  }, {
    meta: INTERNAL_VERIFIER_META,
  });
  if (!isObjectOrArray(existing) || existing.value === undefined) {
    // The replica does not hold the document — but content addressing
    // makes resolution location-indifferent: the realm's schema-document
    // registry holds only content VERIFIED against its hash at
    // registration (delivery, link/traverse resolution, local staging),
    // so a registered copy IS the stored document. Stored metadata can
    // legitimately reference a document this client never fetched as a
    // doc — a frame delivers `/cfc` metadata without carrying its
    // schemaHash refs — and refusing there killed the commit on a
    // resolution gap, not a policy (silently, in the worker: the
    // name-draft triage's flagged "missing or unreadable" class).
    const registered = lookupSchemaDocument(schemaHash);
    if (registered !== undefined) {
      return registered;
    }
    throw new Error(`stored schemaHash ${schemaHash} is missing or unreadable`);
  }
  const schema = existing.value as JSONSchema;
  // The cid: document is content-addressed but stored on an unverified write
  // path that any same-space writer can reach. Re-derive its canonical hash and
  // reject a value that does not match the address it was loaded from; the
  // loaded schema drives label derivation for other principals' writes, so a
  // poisoned schema must not be trusted (audit S5).
  const actualHash = internSchemaAsTaggedHashString(schema);
  if (actualHash !== schemaHash) {
    throw new Error(
      `cid schema document hash mismatch for ${schemaHash}: content hashes to ${actualHash}`,
    );
  }
  return schema;
};

/**
 * Whether a stored envelope root declares a definition map anywhere — at the
 * root or as a nested scope below it. A decomposed root never does: the
 * decomposition strips the root's `$defs` into documents of their own and
 * refuses a nested one. A root that does is therefore the inline spelling of
 * a merged envelope, whose `cid:` references are ones the confidential merge
 * minted to keep a reference bound to the definition map of the document it
 * came from (`resolveConfidentialSchema` in `./schema-merge.ts`).
 */
const declaresDefinitionScope = (root: JSONSchema): boolean =>
  anySchema(
    root,
    (node) => isObjectNotArray(node.schema) && node.schema.$defs !== undefined,
    { includeDefs: true, includeUnused: true },
  );

/**
 * The envelope schema in the INLINE form every consumer walks. A
 * self-contained root is returned as stored, spelling untouched. A root
 * carrying `$ref: cid:` members is resolved by one read policy: every
 * referenced document is loaded or the envelope is unreadable (fail
 * closed). Members resolve through `loadSchemaDocument`: space-FIRST
 * with content verification, the registry supplying only what the space
 * does not hold — a registered copy was itself hash-verified at
 * registration, so content addressing makes it the stored document.
 * Each verified member is then registered, so in-session resolvers (the
 * decompose-root equality below among them) can supply the closure.
 *
 * What is returned depends on which spelling the root is. A decomposed
 * write, or the root a reference-form declared schema left behind, is
 * recomposed. A root that declares a definition map of its own is already
 * the inline spelling the writer merged and stored: it is returned as
 * stored, its references resolving through the registry exactly as they did
 * for the writer. Recomposing it would be wrong twice over — recomposition
 * reads a document's `$defs` as a cyclic group's members, and it moves every
 * referenced definition into the root's map, where a reference inside a
 * nested definition scope would no longer find it.
 */
const loadEnvelopeSchema = (
  tx: IExtendedStorageTransaction,
  space: MemorySpace,
  metadata: CfcMetadata,
): JSONSchema => {
  const root = loadSchemaDocument(tx, space, metadata.schemaHash);
  if (!containsExternalSchemaRef(root)) return root;
  const load = (hash: string): JSONSchema => {
    const document = hash === metadata.schemaHash
      ? root
      : loadSchemaDocument(tx, space, hash);
    registerSchemaDocument(hash, document);
    return document;
  };
  if (declaresDefinitionScope(root)) {
    // `load` throws on a document it cannot produce, so the walk either
    // reaches the whole closure or fails closed; it reports no misses.
    walkSchemaDocumentClosure({
      roots: [metadata.schemaHash],
      load: (hash) => ({ kind: "verified", schema: load(hash) }),
    });
    return root;
  }
  return internSchema(
    recomposeSchema(formatExternalSchemaRef(metadata.schemaHash), load),
  );
};

/**
 * The stored CFC schema envelope at rest for one document, as the commit path
 * sees it.
 *
 * Why one function: this is the gatherer BOTH the real commit path (the merge
 * loop in `prepareBoundaryCommit` below) and the `cf piece setsrc --check`
 * preflight call, so the two cannot disagree about what a document carries or
 * about what counts as a failure. The failure taxonomy is part of the
 * contract:
 *
 * - `none` — the document stores no CFC metadata, so the envelope merge never
 *   runs for it at commit time and there is genuinely nothing to reject.
 * - `loaded` — the metadata's `schemaHash` resolved to a content-verified
 *   schema document; `metadata` rides along for callers (the commit path) that
 *   also need the stored label map.
 * - `unreadable` — metadata EXISTS but its envelope cannot be loaded or carries
 *   an unresolved stored creator (missing cid document, content-hash mismatch,
 *   or persisted CurrentPrincipal confidentiality). The commit path records `reason` and
 *   rejects the write in enforcing modes, so a preflight must report it as a
 *   blocker and never as "nothing stored" — treating it as absent is exactly
 *   how a check green-lights an update the real commit then refuses.
 *
 * A metadata READ failure (the transaction itself erroring) still propagates:
 * that is an operational failure of the caller's transaction, not a property
 * of the document, and both paths fail loudly on it today.
 */
export type StoredCfcEnvelope =
  | { readonly status: "none" }
  | {
    readonly status: "loaded";
    readonly schema: JSONSchema;
    readonly metadata: CfcMetadata;
  }
  | { readonly status: "unreadable"; readonly reason: string };

/** A stored envelope that could be read: loaded, or absent. */
type ReadableStoredCfcEnvelope = Exclude<
  StoredCfcEnvelope,
  { status: "unreadable" }
>;

export const loadStoredCfcEnvelope = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: string;
    scope?: Parameters<typeof normalizeCellScope>[0];
  },
  type: MediaType = "application/json",
): StoredCfcEnvelope => {
  let metadata: CfcMetadata | undefined;
  try {
    metadata = storedMetadataFor(
      tx,
      target.space,
      target.id as URI,
      normalizeCellScope(target.scope),
      type,
    );
  } catch (error) {
    // An envelope this build cannot interpret is a property of the DOCUMENT,
    // not of the caller's transaction, so it lands in the unreadable arm of
    // the taxonomy; a transaction read failure keeps propagating.
    if (error instanceof StoredCfcMetadataError) {
      return { status: "unreadable", reason: error.message };
    }
    throw error;
  }
  if (metadata === undefined) return { status: "none" };
  try {
    const schema = loadEnvelopeSchema(tx, target.space, metadata);
    assertStoredPrincipalConfidentialityBound(
      schema,
      metadata.labelMap.entries.map((entry) => entry.label),
    );
    return {
      status: "loaded",
      schema,
      metadata,
    };
  } catch (error) {
    return {
      status: "unreadable",
      // Untagged, so retryable: the schema document could not be read in
      // this transaction. A CID CONTENT mismatch is a different animal — it
      // is deterministic, and tagged as a verdict where it is detected.
      reason: describeFailure(error),
    };
  }
};

/** The part of a read the consumed-label collection keys on. */
type ConsumedReadAddress = Pick<
  IReadActivity,
  "space" | "id" | "scope" | "type" | "nonRecursive"
>;

/**
 * A path segment no stored entry names, which only a `*` entry matches.
 * {@link collectConsumedLabel} resolves the label of a container's contents
 * at it.
 */
const UNNAMED_MEMBER = "\u0000";

/**
 * One read of a document's payload, as {@link collectConsumedLabel} reports
 * it to a boundary that has to fit each read on its own.
 */
export type ConsumedPayloadRead = {
  readonly space: MemorySpace;
  readonly id: URI;
  readonly scope: ReturnType<typeof normalizeCellScope>;

  /** The payload path the read was made at. */
  readonly path: ValuePath;

  /**
   * The confidentiality in force at `path`: what the stored entries at and
   * above it resolve to, an entry replacing the one above it within its
   * component (`labelForEntriesAtPath()`). These are the clauses that hold
   * for what the read took in at `path` itself. Empty where nothing stored
   * covers the read.
   */
  readonly covering: readonly CfcConfClause[];

  /**
   * For a read that took in what lies below `path`, the confidentiality in
   * force over each part of it: the contents at `path`, which an entry that
   * applies at `path` alone does not speak for, and each labeled path below
   * with its own contents. An entry there can replace a clause of
   * `covering`, as one on a field released from a private record does. None
   * for a read of the value at `path` alone.
   */
  readonly parts: readonly (readonly CfcConfClause[])[];

  /**
   * Whether any stored entry labels something the read could have taken in:
   * one at or above `path`, or one below it. Where this is false, nothing
   * stored says anything about who may read what was read.
   */
  readonly labeled: boolean;
};

/**
 * Join confidentiality and integrity across the transaction's non-internal
 * labeled reads, retaining each source in first-seen order for refusal details.
 * A sink request can depend on any handler read, so the consumed set is
 * transaction-global (docs/specs/cfc-write-prefix-provenance.md §7.4).
 */
const collectConsumedLabelImpl = (
  tx: IExtendedStorageTransaction,
  options: {
    /**
     * Read each consumed document's stored labels so that reactivity sees
     * them: a consumer run again on what it read (a sink) is then run again
     * when a label alone moves. Off, as the prepare pass reads them.
     */
    subscribe?: boolean;
  } = {},
): {
  confidentiality: readonly CfcConfClause[];
  integrity: readonly CfcAtom[];
  modulePolicySpaces: ReadonlyMap<string, ReadonlySet<MemorySpace>>;

  /**
   * Every (clause, read) pair this transaction consumed, in first-seen order.
   * This is the provenance a sink ceiling's refusal needs to name an
   * offending INPUT rather than only an offending atom
   * (`cfc/refusal-detail.ts`). A gate matches into it by `deepEqual`, the
   * same structural identity the union above dedups by; the gates'
   * fits-decisions themselves stay transaction-global and read only that
   * union. Writer-fit names the flow join's own sources instead, which leave
   * out the entries a read's observation class does not consume.
   */
  sources: readonly ConsumedAtomSource[];

  /**
   * Every labeled location the transaction consumed, as the release gates
   * evaluate exchange rules over them (`access-integrity.ts`), resolved on
   * first ask: one location at a time, then over their class-aware join,
   * never over the union above.
   */
  locations: () => readonly ConsumedLocation[];

  /**
   * Every read of a document's payload the transaction made, of a labeled
   * document or not, each with what covers it, resolved on first ask. The
   * union above is a join, which holds the clauses of the most restricted
   * part read and says nothing of a part with no label, so a boundary that
   * vouches for who else can read what it shows fits these instead. A
   * read that observes a reference and none of the content is left out: a
   * link-resolution probe, and a read of a slot the transaction followed a
   * reference out of. So are a scheduler's dependency reads and reads of a
   * content-addressed document, which hold no value a pattern wrote.
   */
  payloadReads: () => readonly ConsumedPayloadRead[];
} => {
  tx.noteCfcConsumedLabelWalk?.();
  const atoms: unknown[] = [];
  const modulePolicySpaces = new Map<string, Set<MemorySpace>>();
  const { sources, note: noteSource } = consumedAtomSources();
  // Collection is synchronous and read-only. Share one validated metadata
  // snapshot per document here; another collection observes its current view.
  const labelIndexes = new Map<string, ConsumedLabelIndex | undefined>();
  // The payload reads, each with the entries of the document it read, for
  // `payloadReads()`.
  const labelEntries = new Map<string, readonly LabelMapEntry[]>();
  const payloadReadsSeen: {
    read: ConsumedReadAddress & Pick<IReadActivity, "space" | "id">;
    path: ValuePath;
  }[] = [];
  // The slots the transaction has followed a reference out of so far, which
  // `payloadReads()` leaves out.
  const followedSoFar = [...tx.getCfcState().dereferenceTraces];
  // Integrity evidence riding the same consumed entries, pooled the way the
  // confidentiality union is. The release gates evaluate rules over
  // `locations()` instead, and use this union only to tell whether any
  // integrity was consumed at all.
  const integrityAtoms: CfcAtom[] = [];
  // What each observation consumed, for `locations()`.
  const observations: {
    document: string;
    entries: LabelMapEntry[];
    path: ValuePath;
    nonRecursive: boolean | undefined;
  }[] = [];
  const otherLocations: ConsumedLocation[] = [];
  // The label index of the document a read names, or `undefined` when the
  // document has no label metadata.
  const labelsOf = (
    read: ConsumedReadAddress,
  ): ConsumedLabelIndex | undefined => {
    const scope = normalizeCellScope(read.scope);
    const type = read.type ?? "application/json";
    const metadataKey = stringTupleKey([read.space, read.id, scope, type]);
    if (!labelIndexes.has(metadataKey)) {
      const metadata = storedMetadataFor(
        tx,
        read.space,
        read.id,
        scope,
        type,
        options.subscribe ? SUBSCRIBED_ENVELOPE_META : INTERNAL_VERIFIER_META,
      );
      labelEntries.set(metadataKey, metadata?.labelMap.entries ?? []);
      labelIndexes.set(
        metadataKey,
        metadata === undefined
          ? undefined
          : new ConsumedLabelIndex(metadata.labelMap.entries, {
            onQuery: (wildcard) =>
              tx.noteCfcPreparationWork?.(
                wildcard ? "overlapWildcardQueries" : "overlapConcreteQueries",
              ),
          }),
      );
    }
    return labelIndexes.get(metadataKey);
  };
  // Collects what a read at the logical `path` consumes from `labels`.
  const collectAt = (
    read: ConsumedReadAddress,
    labels: ConsumedLabelIndex,
    path: ValuePath,
    nonRecursive: boolean | undefined,
  ): void => {
    // A recursive read at `path` observes the value at `path` and everything
    // below it, so its confidentiality is the union of every labelMap entry
    // that is an ancestor-or-equal of `path` (a label that applies to it) OR a
    // DESCENDANT of `path` (a label on a field inside the value just read).
    // labelAtPath alone would only see the ancestor — so reading a whole object
    // and sending one confidential field would slip the ceiling (review on
    // #3993). A nonRecursive read sees ONLY the value at `path`, so it counts
    // ancestor-or-equal entries but NOT descendants — counting those would
    // false-reject valid commits (review round 2 on #3993).
    const consumed: LabelMapEntry[] = [];
    for (const { entry, path: entryPath } of labels.overlapping(path)) {
      // CONCRETE structure entries label only the container node's shape:
      // an ancestor structure entry does not apply to a read strictly
      // below it (same exact-path rule as `labelAtPath`); as a descendant
      // of a recursive read it does apply (the read materializes the
      // shape). `*`-path templates (template-population §3.2) exist to be
      // consumed at matching child paths, so they take the generic
      // ancestor-or-equal arm — this collector stays additive; templates
      // just participate. An `enumerate` entry takes the exact-path rule
      // too, as it does in `labelAtPath`.
      const overlapsRead = appliesAtItsPathOnly(
          entry,
          isRuntimeMintedTemplate({ origin: entry.origin, path: entryPath }),
        )
        ? (entryPath.length === path.length
          ? isPrefix(entryPath, path)
          : nonRecursive !== true && isPrefix(path, entryPath))
        : (isPrefix(entryPath, path) ||
          (nonRecursive !== true && isPrefix(path, entryPath)));
      if (!overlapsRead) continue;
      consumed.push(entry);
      const contributed = entry.label.confidentiality ?? [];
      for (const atom of contributed) atoms.push(atom);
      for (const atom of contributed) {
        noteSource(atom, {
          space: read.space,
          id: read.id,
          scope: normalizeCellScope(read.scope),
          path,
        } as CfcAddress, entryPath);
      }
      for (
        const reference of modulePolicyReferencesIn(
          entry.label.confidentiality,
        )
      ) {
        const key = modulePolicyArtifactKey(reference);
        const spaces = modulePolicySpaces.get(key) ?? new Set<MemorySpace>();
        spaces.add(read.space);
        modulePolicySpaces.set(key, spaces);
      }
      for (const atom of entry.label.integrity ?? []) {
        integrityAtoms.push(atom);
      }
    }
    if (consumed.length > 0) {
      observations.push({
        document: stringTupleKey([
          read.space,
          read.id,
          normalizeCellScope(read.scope),
        ]),
        entries: consumed,
        path,
        nonRecursive,
      });
    }
  };
  for (const read of tx.getReadActivities?.() ?? []) {
    if (isInternalVerifierRead(read.meta)) continue;
    const labels = labelsOf(read);
    // A read of one of the document's own members observes no payload.
    const path = canonicalizeDocumentPath(read.path);
    if (path === undefined) continue;
    const payload = !isLinkResolutionProbe(read.meta) &&
      !isSchedulerDependencyRead(read.meta) &&
      !read.id.startsWith("cid:");
    if (payload) payloadReadsSeen.push({ read, path });
    const lengthOf = isLinkResolutionProbe(read.meta)
      ? undefined
      : nativeLengthParent(tx, read);
    const lengthPath = lengthOf === undefined
      ? undefined
      : canonicalizeDocumentPath(lengthOf);
    // A read of a `length` observes which members its array has, so it is a
    // shape read of the array as well.
    if (payload && lengthPath !== undefined) {
      payloadReadsSeen.push({
        read: { ...read, nonRecursive: true },
        path: lengthPath,
      });
    }
    if (labels === undefined) continue;
    collectAt(read, labels, path, read.nonRecursive);
    if (lengthPath !== undefined) collectAt(read, labels, lengthPath, true);
  }
  // §8.9.2 / SC-3 (H5): a handler scheduled by a confidential write must not
  // egress past a sink ceiling just because its branch never re-read that
  // write. Empty when the trigger-read gate is off. A trigger names the read
  // whose change scheduled the run; a trigger read of a `length` also charges
  // its parent as a shape read (`triggerReadLengthParent`), as the journal's
  // read of that `length` does.
  for (const read of triggerReadSources(tx)) {
    // The change that scheduled the run is a payload read too, though the
    // run never read it again.
    payloadReadsSeen.push({
      read,
      path: canonicalizeLogicalPath(read.path),
    });
    // A probe's trigger, read shallowly at its slot, is no read of a
    // `length`.
    const lengthOf = read.nonRecursive
      ? undefined
      : triggerReadLengthParent(read.path);
    if (lengthOf !== undefined) {
      payloadReadsSeen.push({
        read: { ...read, nonRecursive: true },
        path: lengthOf,
      });
    }
    const labels = labelsOf(read);
    if (labels === undefined) continue;
    collectAt(
      read,
      labels,
      canonicalizeLogicalPath(read.path),
      read.nonRecursive,
    );
    if (lengthOf !== undefined) {
      collectAt(read, labels, lengthOf, true);
    }
  }
  // Label-metadata observations (inv-12 Stage 2): the introspection
  // surface's records enter the egress consumed set with their §4.6.4.2
  // population-rule labels — a request assembled after inspecting protected
  // label metadata is gated exactly like one assembled after reading the
  // protected value. Confidentiality only: a metadata observation carries no
  // evidence, so it contributes nothing to the exchange evaluator's guard
  // pool.
  for (
    const [index, observation] of tx.getCfcState().labelMetadataObservations
      .entries()
  ) {
    for (const atom of observation.confidentiality) atoms.push(atom);
    for (const atom of observation.confidentiality) {
      noteSource(atom, observation.target, observation.target.path);
    }
    otherLocations.push(
      labelMetadataLocation(observation.confidentiality, index),
    );
  }
  for (
    const observation of tx.getCfcState().externalContentObservations ?? []
  ) {
    for (const location of observation.locations) {
      otherLocations.push(location);
    }
    for (const atom of observation.consumed.confidentiality ?? []) {
      atoms.push(atom);
    }
    for (const atom of observation.consumed.integrity ?? []) {
      integrityAtoms.push(atom);
    }
    for (const source of observation.sources) {
      noteSource(source.atom, source.read, source.labelPath);
      for (const reference of modulePolicyReferencesIn(source.atom)) {
        const key = modulePolicyArtifactKey(reference);
        const spaces = modulePolicySpaces.get(key) ?? new Set<MemorySpace>();
        spaces.add(source.read.space);
        modulePolicySpaces.set(key, spaces);
      }
    }
  }
  let locations: readonly ConsumedLocation[] | undefined;
  let payloadReads: readonly ConsumedPayloadRead[] | undefined;
  const documentKey = (
    address: {
      space: MemorySpace;
      id: string;
      scope?: ConsumedReadAddress["scope"];
    },
  ) =>
    stringTupleKey([
      address.space,
      address.id,
      normalizeCellScope(address.scope),
    ]);
  const resolvePayloadReads = (): ConsumedPayloadRead[] => {
    const followed = new Set(
      followedSoFar.map((trace) =>
        stringTupleKey([
          documentKey(trace.source),
          pathKey(canonicalizeLogicalPath(trace.source.path)),
        ])
      ),
    );
    const resolved: ConsumedPayloadRead[] = [];
    for (const { read, path } of payloadReadsSeen) {
      if (followed.has(stringTupleKey([documentKey(read), pathKey(path)]))) {
        continue;
      }
      const entries = labelEntries.get(
        stringTupleKey([
          read.space,
          read.id,
          normalizeCellScope(read.scope),
          read.type ?? "application/json",
        ]),
      ) ?? [];
      // What the read observed decides which entries speak for it, as it
      // does for the labels the read consumes: an entry that labels only
      // which reference sits in a slot says nothing of a value.
      const shape = read.nonRecursive === true ? "shape" : "value";
      const speaking = entries.filter((entry) =>
        readConsumesEntry(shape, entry)
      );
      // The label in force at a path is what the entries at and above it
      // resolve to, an entry replacing the one above it within its component.
      const inForce = (at: readonly string[]): CfcConfClause[] => {
        const clauses: CfcConfClause[] = [];
        for (
          const clause of labelForEntriesAtPath(speaking, at)
            ?.confidentiality ?? []
        ) {
          clauses.push(clause);
        }
        return uniqueCfcAtoms(clauses);
      };
      // A member no entry names: a segment only a `*` entry matches. The
      // label in force there is the label of a container's contents, which
      // leaves out an entry that applies at the container's own path alone,
      // and for a `*` path it is the label of an item no sibling's entry
      // speaks for.
      const unnamed = (at: readonly string[]) =>
        at.map((segment) => segment === "*" ? UNNAMED_MEMBER : segment);
      const parts: CfcConfClause[][] = [];
      if (read.nonRecursive !== true) {
        const below = new Map<string, readonly string[]>();
        for (const entry of speaking) {
          if (entry.path.length > path.length && isPrefix(path, entry.path)) {
            below.set(pathKey(entry.path), entry.path);
          }
        }
        parts.push(inForce([...path, UNNAMED_MEMBER]));
        for (const at of below.values()) {
          parts.push(inForce(unnamed(at)));
          parts.push(inForce([...unnamed(at), UNNAMED_MEMBER]));
        }
      }
      resolved.push({
        space: read.space,
        id: read.id,
        scope: normalizeCellScope(read.scope),
        path,
        labeled: entries.some((entry) =>
          isPrefix(entry.path, path) || isPrefix(path, entry.path)
        ),
        covering: inForce(path),
        parts,
      });
    }
    return resolved;
  };
  // Structural dedup (deep-equal) — the same dedup the rest of CFC uses.
  return {
    payloadReads: () => payloadReads ??= resolvePayloadReads(),
    confidentiality: uniqueCfcAtoms(atoms),
    integrity: uniqueCfcAtoms(integrityAtoms),
    modulePolicySpaces,
    sources,
    locations: () =>
      locations ??= [
        ...observations.flatMap(({ document, entries, path, nonRecursive }) =>
          consumedLocations(document, entries, path, nonRecursive)
        ),
        ...otherLocations,
      ],
  };
};

/**
 * The refusal a sink's ceiling states about `offending`, with the reads that
 * carried each clause.
 *
 * The reason text is the pairing key between a recorded detail and the reason
 * that refused, so the two are built together rather than assembled twice.
 */
const sinkCeilingRefusal = (
  sink: string,
  offending: readonly unknown[],
  sources: readonly ConsumedAtomSource[],
): CfcRefusalDetail => {
  // Name the offending atom(s) so an observe-mode diagnostic identifies the
  // exact (sink, atom) pair that needs a ceiling entry (review on #3993).
  const offendingAtoms = offending.map(renderCfcAtom);
  return {
    gate: "sink-ceiling",
    sink,
    offendingAtoms,
    ...describeRefusalInputs(offending, sources),
    reason: `sink-request confidentiality exceeds ceiling for ${sink}: ` +
      offendingAtoms.join(", "),
  };
};

/**
 * What `ceiling` refuses about everything `released` has read, as the §8.12.4
 * sink gate would state it, or `undefined` when it refuses nothing.
 *
 * The commit boundary answers this question for the sink requests a
 * transaction records, which covers an egress a pattern performs. An egress
 * the HOST performs — a tool answering a model with what a piece computed —
 * has no request to record and no commit to gate, so it asks here instead:
 * read what it is about to release through a transaction, and measure that
 * transaction's consumed join against the ceiling the destination carries.
 * Both routes measure the same join against the same membership predicate,
 * so a host gate cannot admit a flow the boundary refuses.
 *
 * `attributedTo` is the read set the refusal is EXPLAINED in terms of, which
 * a host narrows to the reads its caller can act on. A clause carried by no
 * read of `attributedTo` is reported as unattributed. Passing one transaction
 * for both asks the boundary's own question.
 *
 * The join is what `released` has read, and a label on a field is consumed
 * where that field is read: a read that resolves a document root and stops
 * there counts entries at or above it only. A caller measuring a release
 * therefore walks the value it is about to hand over.
 *
 * The membership predicate is the one `verifySinkRequestCeilings` fits with,
 * so a clause outside a ceiling here is outside it there. The join is what
 * `released` read, with no exchange-rule rewriting applied to it, so a clause
 * a policy evaluation would have discharged is refused here.
 *
 * Neither transaction is committed, written, or recorded against.
 */
export const describeSinkReleaseRefusal = (
  released: IExtendedStorageTransaction,
  attributedTo: IExtendedStorageTransaction,
  sink: string,
  ceiling: readonly CfcConfClause[],
): CfcRefusalDetail | undefined => {
  const offending = atomsOutsideCeiling(
    collectConsumedLabel(released).confidentiality,
    ceiling,
  );
  return offending.length === 0 ? undefined : sinkCeilingRefusal(
    sink,
    offending,
    collectConsumedLabel(attributedTo).sources,
  );
};

/** Looks up the manifest of a module policy in `space`. */
type ManifestLookup = (
  reference: CfcModulePolicyRefAtom,
  space: MemorySpace,
) => unknown;

/**
 * A manifest lookup for one pass of exchange evaluations, which resolves each
 * module policy once per space rather than once per evaluation. A resolution
 * reads the manifest document and adds its reads to the journal, so a pass
 * that evaluates at every location of a long list
 * otherwise pays that per location. Absences are kept too. Sound only while the
 * pass installs no manifest: a pass that does must take a new lookup after it.
 */
const passManifestLookup = (
  tx: IExtendedStorageTransaction,
): ManifestLookup => {
  const resolved = new Map<string, unknown>();
  // A lookup is not an observation of the manifest: the manifest is bound by
  // its digest rather than by the commit (§4.4.1, commonfabric/specs#109,
  // pending), and like every other policy lookup it reads under
  // `internalVerifierRead`. Read plainly, a flow join that made it would walk
  // the manifest document as an unlabeled input, whose empty integrity ends the
  // hereditary meet.
  const resolve = (
    reference: CfcModulePolicyRefAtom,
    space: MemorySpace,
  ): unknown =>
    tx.runWithAmbientReadMeta(
      internalVerifierRead,
      () => tx.resolveCfcPolicyManifest(reference, space),
    );
  return (reference, space) => {
    const key = stringTupleKey([
      space,
      reference.policyDigest,
      reference.moduleIdentity,
      reference.symbol,
    ]);
    if (!resolved.has(key)) resolved.set(key, resolve(reference, space));
    return resolved.get(key);
  };
};

/**
 * Runs the exchange-rule evaluator over one gated confidentiality set under
 * the transaction's policy snapshot + trust config (Epic B5). Pure wiring:
 * the snapshot/trust/acting-principal come from tx CFC state; `boundary` is
 * the site-specific `BoundaryContext` pool. Exhaustion reports through the
 * `exhausted` flag with the ORIGINAL confidentiality (never a partial
 * rewrite) — the caller decides whether that fails closed (enforce) or is a
 * diagnostic (observe).
 *
 * `consumption` is the single-use-grant seam (design §2.2): the two callers
 * — the sink-request egress ceiling and the input-requirement gate on gated
 * writes — are exactly the sites where an evaluation outcome changes a
 * persisted/egress decision inside a writing transaction's prepare, so they
 * pass `"consuming"` when (and only when) the policy-evaluation dial is
 * `enforce` (the rewritten label IS the decision there; under `observe` the
 * decision is the raw label and the evaluation is diagnostics-only, which
 * must never spend a grant). Every other evaluation site (the render
 * ceiling's display boundary, hand-built contexts) never states a consuming
 * context, so single-use grants are unsatisfiable there — fail closed.
 * Claims registered by a consuming resolution are staged into receipt
 * writes at the end of `prepareBoundaryCommit` (the same pass), so
 * consumption commits atomically with the release.
 *
 * `admitsRule`, when given, restricts the evaluation to the rules it admits.
 * `manifestFor` looks up a module policy's manifest; a caller that evaluates
 * many times within one pass passes one `passManifestLookup()` to them all.
 */
const evaluateGatedConfidentiality = (
  tx: IExtendedStorageTransaction,
  confidentiality: readonly CfcConfClause[],
  integrity: readonly CfcAtom[],
  boundary: readonly CfcAtom[],
  consumption: CfcGrantConsumptionContext,
  destinationSpace:
    | MemorySpace
    | ((reference: unknown) => MemorySpace | undefined),
  admitsRule?: (rule: ExchangeRule) => boolean,
  manifestFor: ManifestLookup = passManifestLookup(tx),
): {
  confidentiality: readonly CfcConfClause[];
  exhausted: boolean;
  firings: number;
  resolutionFailures: readonly {
    readonly reference: unknown;
    readonly reason: string;
  }[];

  /** A grant lookup could not be read; see `createTxCfcGrantResolver`. */
  grantResolutionUnavailable: boolean;
} => {
  const state = tx.getCfcState();
  const grantAvailability = { unavailable: false };
  const result = evaluateExchangeRules(
    { confidentiality: [...confidentiality] },
    state.policySnapshot,
    {
      integrity,
      boundary,
      trustResolver: createTrustResolver(state.trustConfig),
      actingPrincipal: state.trustSnapshot?.actingPrincipal,
      // Grant resolution for policyState guards (§8.12.7 route 2a): the
      // closure captures the transaction, point-reads grant documents under
      // internalVerifierRead (lookups never taint), and records each
      // consulted address+digest into the prepare state for the B5-style
      // digest binding. Rides the same cfcPolicyEvaluation dial as the rest
      // of this evaluation — this function only runs when the dial is on.
      grantResolver: createTxCfcGrantResolver(tx, {
        availability: grantAvailability,
      }),
      grantConsumption: consumption,
      ...(admitsRule === undefined ? {} : { admitsRule }),
      modulePolicyResolver: createTxCfcModulePolicyResolver(
        tx,
        (reference) => {
          const space = typeof destinationSpace === "function"
            ? destinationSpace(reference)
            : destinationSpace;
          return space === undefined
            ? undefined
            : manifestFor(reference, space);
        },
      ),
    },
  );
  return {
    confidentiality: result.exhausted
      ? confidentiality
      : result.label.confidentiality ?? [],
    exhausted: result.exhausted,
    firings: result.firings.length,
    resolutionFailures: result.resolutionFailures,
    grantResolutionUnavailable: grantAvailability.unavailable,
  };
};

/**
 * Evaluates the exchange rules over what one access consumed, as a release
 * gate does (`access-integrity.ts`): the value-intrinsic rules at each
 * location `locations` returns, matched against that location's own evidence
 * (`exchangeEachObservation()`), then every other rule over the join. An
 * evaluation that runs out of fuel leaves `confidentiality` as read and marks
 * the outcome exhausted. The other arguments are
 * `evaluateGatedConfidentiality()`'s.
 *
 * With no rule that could fire, or no integrity consumed for a rule to
 * match, the access is evaluated as consumed, with `pooled` as its
 * integrity, and its locations are not resolved: that evaluation decides
 * alike.
 */
const evaluateAccessExchange = (
  tx: IExtendedStorageTransaction,
  confidentiality: readonly CfcConfClause[],
  pooled: readonly CfcAtom[],
  locations: () => readonly ConsumedLocation[],
  boundary: readonly CfcAtom[],
  consumption: CfcGrantConsumptionContext,
  destinationSpace:
    | MemorySpace
    | ((reference: unknown) => MemorySpace | undefined),
): ReturnType<typeof evaluateGatedConfidentiality> => {
  if (
    confidentiality.length === 0 || pooled.length === 0 ||
    ((tx.getCfcState().policySnapshot?.records.length ?? 0) === 0 &&
      modulePolicyReferencesIn(confidentiality).length === 0)
  ) {
    return evaluateGatedConfidentiality(
      tx,
      confidentiality,
      pooled,
      boundary,
      consumption,
      destinationSpace,
    );
  }
  let exhausted = false;
  let firings = 0;
  const failures: ReturnType<
    typeof evaluateGatedConfidentiality
  >["resolutionFailures"][number][] = [];
  const manifestFor = passManifestLookup(tx);
  const access = exchangeEachObservation(
    confidentiality,
    locations(),
    (clauses, evidence) => {
      const outcome = evaluateGatedConfidentiality(
        tx,
        clauses,
        evidence,
        [],
        "observing",
        destinationSpace,
        admitsRulesOfKind("value-intrinsic"),
        manifestFor,
      );
      exhausted ||= outcome.exhausted;
      firings += outcome.firings;
      for (const failure of outcome.resolutionFailures) {
        failures.push(failure);
      }
      return outcome.confidentiality;
    },
  );
  const joined = evaluateGatedConfidentiality(
    tx,
    access.confidentiality,
    access.integrity,
    boundary,
    consumption,
    destinationSpace,
    admitsRulesOfKind("not-value-intrinsic"),
    manifestFor,
  );
  exhausted ||= joined.exhausted;
  for (const failure of joined.resolutionFailures) failures.push(failure);
  return {
    ...joined,
    confidentiality: exhausted ? confidentiality : joined.confidentiality,
    exhausted,
    firings: firings + joined.firings,
    resolutionFailures: failures.filter((failure, index) =>
      failures.findIndex((other) => deepEqual(other, failure)) === index
    ),
  };
};

const noteModulePolicyResolutionFailures = (
  tx: IExtendedStorageTransaction,
  site: string,
  failures: readonly {
    readonly reference: unknown;
    readonly reason: string;
  }[],
): void => {
  const mode = tx.getCfcState().policyEvaluationMode;
  for (const failure of failures) {
    const reference = isObjectOrArray(failure.reference)
      ? failure.reference
      : undefined;
    const digest = typeof reference?.policyDigest === "string"
      ? ` digest ${reference.policyDigest}`
      : "";
    tx.noteCfcDiagnostic(
      `policy-evaluation(${mode}): module policy ${failure.reason}${digest} at ${site}`,
    );
  }
};

// §5.2.1 / §7.3-7.5 egress gate: a recorded sink-request input whose sink
// declares a confidentiality ceiling must not carry confidentiality outside it.
// Rides the standard observe→enforce path (a reason invalidates prepare, which
// the commit gate turns into a reject only in enforcing modes).
const verifySinkRequestCeilings = (
  tx: IExtendedStorageTransaction,
): string[] => {
  const state = tx.getCfcState();
  const ceilings = state.sinkMaxConfidentiality;
  if (ceilings === undefined) return [];
  const gatedSinks = new Map<string, readonly CfcConfClause[]>();
  for (const input of state.writePolicyInputs) {
    if (input.kind !== "sink-request") continue;
    // Own-property lookup only: a sink named like an Object.prototype member
    // ("constructor", "hasOwnProperty", …) must mean "no ceiling declared",
    // not resolve an inherited function (review on #3993).
    const ceiling = Object.hasOwn(ceilings, input.sink)
      ? ceilings[input.sink]
      : undefined;
    if (ceiling !== undefined) gatedSinks.set(input.sink, ceiling);
  }
  if (gatedSinks.size === 0) return [];
  const consumed = collectConsumedLabel(tx);
  if (consumed.confidentiality.length === 0) return [];
  const mode = state.policyEvaluationMode;
  const reasons: string[] = [];
  for (const [sink, ceiling] of gatedSinks) {
    let effective = consumed.confidentiality;
    // Whether the fits-decision below is a pure function of this
    // transaction's data — a VERDICT (see verdict-reason.ts). Two things
    // make it not, both enforce-mode availability holes in the rewrite: a
    // module policy manifest that did not resolve, and a grant lookup that
    // could not be read — either might carry the discharge that admits the
    // request on an attempt that resolves it. `off` and `observe` decide on
    // the raw label every time, so their refusal is always a verdict.
    let verdict = true;
    if (mode !== "off") {
      // Boundary context for this release site (spec §8.10.5 / §15.4): the
      // sink name plus its class, read off the sink inventory so a rule
      // scoped to one class fires at that class's sinks and no other.
      const boundary = [
        cfcAtom.boundaryContext("sink", sink),
        cfcAtom.boundaryContext("sinkClass", sinkClassOf(sink)),
      ];
      // The sink egress gate is a consuming site for single-use grants
      // (design §2.2) under the enforce dial — the rewritten label decides
      // whether the request flushes past the ceiling. Observe evaluates for
      // diagnostics only and must never spend a grant.
      const destinationSpace = (reference: unknown) => {
        const key = modulePolicyArtifactKey(reference);
        const spaces = [...(consumed.modulePolicySpaces.get(key) ?? [])]
          .sort();
        if (spaces.length === 0) return undefined;
        // SPEC-PENDING https://github.com/commonfabric/specs/pull/109
        // Every consumed label origin must carry its own exact local copy. A
        // copy is bound by its digest, and a missing one fails the release
        // below, so no origin takes a precondition (§4.4.1,
        // commonfabric/specs#109, pending).
        for (const space of spaces) {
          if (tx.resolveCfcPolicyManifest(reference, space) === undefined) {
            return undefined;
          }
        }
        return spaces[0];
      };
      const outcome = evaluateAccessExchange(
        tx,
        consumed.confidentiality,
        consumed.integrity,
        consumed.locations,
        boundary,
        mode === "enforce" ? "consuming" : "observing",
        destinationSpace,
      );
      if (mode === "enforce") {
        if (outcome.exhausted) {
          // Fail closed (invariant 6): a rule set that cannot converge
          // disables exchange, it never silently downgrades to a partial
          // rewrite or to the raw label.
          reasons.push(
            `cfc policy evaluation exhausted fuel for sink-request ${sink}`,
          );
          continue;
        }
        if (outcome.resolutionFailures.length > 0) {
          // A manifest that did not resolve fails the release even where the
          // unrewritten label fits (spec §5.3.2; §4.4.1,
          // commonfabric/specs#109, pending), as the write gate does.
          // Retryable: the manifest may arrive.
          noteModulePolicyResolutionFailures(
            tx,
            `sink-request ${sink}`,
            outcome.resolutionFailures,
          );
          reasons.push(
            `cfcPolicyManifest: module policy did not resolve for ` +
              `sink-request ${sink}`,
          );
          continue;
        }
        effective = outcome.confidentiality;
        verdict = !outcome.grantResolutionUnavailable;
      } else {
        // observe: decide exactly as `off` would; diagnose what enforce
        // would have done differently.
        noteModulePolicyResolutionFailures(
          tx,
          `sink-request ${sink}`,
          outcome.resolutionFailures,
        );
        const rewrittenOffending = outcome.exhausted
          ? undefined
          : atomsOutsideCeiling(outcome.confidentiality, ceiling);
        const rawOffending = atomsOutsideCeiling(
          consumed.confidentiality,
          ceiling,
        );
        if (outcome.exhausted) {
          tx.noteCfcDiagnostic(
            `policy-evaluation(observe): fuel exhausted for sink-request ` +
              `${sink}`,
          );
        } else if (
          (rawOffending.length > 0) !== (rewrittenOffending!.length > 0)
        ) {
          tx.noteCfcDiagnostic(
            `policy-evaluation(observe): rewrite would change sink-request ` +
              `ceiling for ${sink} from ${
                rawOffending.length > 0 ? "reject" : "fit"
              } to ${
                rewrittenOffending!.length > 0 ? "reject" : "fit"
              } (${outcome.firings} firings)`,
          );
        }
      }
    }
    // Same membership semantics as cfcObservationFitsCeiling (shared helper),
    // so the egress gate and the observation fits-test cannot drift.
    const offending = atomsOutsideCeiling(effective, ceiling);
    if (offending.length > 0) {
      const detail = sinkCeilingRefusal(sink, offending, consumed.sources);
      reasons.push(verdict ? verdictReason(detail.reason) : detail.reason);
      // The remedy channel (cfc/refusal-detail.ts): which reads carried the
      // clauses this ceiling refused. Recorded for every mode — an observe-mode
      // rollout wants the same answer a refusal does, and the commit boundary
      // keeps only the details whose reason actually refused.
      tx.recordCfcRefusalDetail?.(detail);
    }
  }
  return reasons;
};

// Applied write paths at/under `path` on this target, from the storage-level
// write details. Used by the write floor to detect plain-data descendant
// writes that link contributions do not cover. Deliberately NOT the
// reactivity log (`ifcEntryAppliesToAttemptedWrite`'s second source): an
// attempted-but-unapplied write lands no value — the floor's per-path value
// probe excludes it anyway — and the structural skip decision still falls
// back to `ifcEntryAppliesToAttemptedWrite`, which consults the log.
const attemptedWritePathsUnder = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  path: readonly string[],
): (readonly string[])[] => {
  const out: (readonly string[])[] = [];
  for (const write of tx.getWriteDetails?.(target.space) ?? []) {
    if (
      write.address.id !== target.id ||
      normalizeCellScope(write.address.scope) !== target.scope ||
      write.address.path[0] !== "value"
    ) {
      continue;
    }
    const writePath = write.address.path.slice(1).map((entry) => String(entry));
    if (concretePathHasPrefix(writePath, path)) out.push(writePath);
  }
  return out;
};

/**
 * A floor-declaring path a write fails, and what decided the failure besides
 * the transaction's own writes, schema and author.
 */
type WriteFloorFailure = {
  /** The untagged refusal reason. */
  reason: string;

  /**
   * The stored state that decided the failure, joined over every contribution
   * that missed the floor, and empty where the transaction's own data alone
   * decided it. `undefined` where one of them rests on something this
   * transaction could not read, or on a label no document holds.
   */
  evidence: FloorEvidence | undefined;
};

/**
 * Epic D3 — the write-side `requiredIntegrity` FLOOR (§8.12.4.1 / SC-18),
 * dual of the read-side gate in `verifyInputRequirements`: where that gate
 * quantifies over the transaction's consumed reads, the floor tests the
 * WRITTEN VALUE's integrity at each floor-declaring path. Per SC-18 the floor
 * is a minimum (above-floor writes pass); an overwrite is checked against the
 * declared floor only — never the prior value's integrity, no meet across
 * successive writes; a value with no (or only forged-then-stripped) integrity
 * on a floor-declaring path fails.
 *
 * What credits the value (mirrors what this commit persists at the path):
 * - the schema-derived label — `addIntegrity` mints plus `exactCopyOf` and
 *   `projection` carries, evidence-gated by the write's authoring identity
 *   (a pattern cannot forge runtime-minted evidence to pass its own floor).
 *   A mint credits only where the store keeps it, and the store keeps no
 *   stamp at a position holding a reference: a link written at the path, or
 *   above it, is credited by the declared label and the source's evidence
 *   alone, while a link beneath a container the write stamps is covered by
 *   that stamp;
 * - each link written at/under the path — the linked source's own label, the
 *   D2 by-reference contract on the write side. Every link must individually
 *   satisfy the floor (one endorsed sibling never launders another);
 * - the flow hereditary meet, when flow labels are on (`value` contributions
 *   carry the per-tx derived integrity).
 *
 * Scope (v1, exact-match membership — D5 upgrades to pattern/concept):
 * a wildcard (`*`) floor entry — one declared on every element of a list or
 * every value of a record — is held against the references written at the
 * positions it covers, each to the linked source's own label, and is
 * otherwise read-gate-only: a plain value written at such a position is
 * held to it by the per-element read gate. Unlike `writeAuthorizedBy` there
 * is NO pattern-setup escape — the floor is a value requirement, so a setup
 * that writes a floored path must itself mint the required integrity
 * (`addIntegrity`), fail-closed; a pure delete (no written value) is not a
 * floored write — the floor governs values, not absence.
 */
const verifyWriteFloor = function* (
  tx: IExtendedStorageTransaction,
  schema: JSONSchema,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  ctx: {
    identityForPath: (
      path: readonly string[],
    ) => ImplementationIdentity | undefined;
    linkWriteInputs: readonly LinkWritePolicyInput[];
    linkLabels: LinkLabelDeriver;
    flowIntegrity: readonly CfcAtom[];
    // The documents whose stored labels `flowIntegrity` was read from
    // (`deriveFlowJoin`): empty where the flow join credits nothing, and
    // `undefined` where it weighed a label no document holds.
    flowLabelSources: readonly StoredCfcTarget[] | undefined;
    // The stamp decision persistence consumes too (`ValueStamp`): a floor
    // is credited only by a stamp the decision names at its path, with the
    // atoms the write's author may mint.
    valueStamps: readonly ValueStamp[];
  },
): Generator<void, WriteFloorFailure[]> {
  const failures: WriteFloorFailure[] = [];
  // Built once per verify (not per entry/contribution): the closure and acting
  // principal are tx-wide. Concept floors on the written value resolve through
  // it; plain floors ignore it (Epic D5).
  const trust = cfcFloorTrustContext(tx);
  const entries = requirementBoundEntries(
    schema,
    inputRequirementBindings(tx, target.space),
  );
  const entryLabels = new Map<string, IFCLabel>(
    entries.map((entry) => [pathKey(entry.path), entry.label]),
  );
  for (const entry of entries) {
    const floor = Array.isArray(entry.schema.ifc.requiredIntegrity)
      ? entry.schema.ifc.requiredIntegrity
      : [];
    if (floor.length === 0) continue;
    if (entry.path.includes("*")) {
      // A reference written at a position the wildcard covers places the
      // linked value there, and the floor is a requirement on that value: a
      // list of endorsed assertions admits a pointer to an assertion only
      // when the assertion itself carries the endorsement. The declared
      // integrity at the entry credits it, gated as a concrete path's would
      // be; a reference written above or below the covered position is left
      // to the read gate with the plain values.
      for (const input of ctx.linkWriteInputs) {
        const linkPath = canonicalizeLogicalPath(input.target.path);
        if (
          linkPath.length !== entry.path.length ||
          !entry.path.every((segment, index) =>
            segment === "*" || segment === linkPath[index]
          )
        ) {
          continue;
        }
        const derived = yield* ctx.linkLabels.evidence(input);
        const declared = gateRuntimeMintedIntegrity(
          { integrity: entry.label.integrity },
          ctx.identityForPath(linkPath),
        ).integrity ?? [];
        if (
          !cfcIntegritySatisfiesFloor(
            [...declared, ...(derived.label?.integrity ?? [])],
            floor,
            trust,
          )
        ) {
          // Besides the transaction's own schema and author, the link's
          // evidence decided the miss. A source that lacks the atom and one
          // this transaction does not hold both reach the floor as a label
          // short of it, so the refusal is a verdict only where every source
          // the evidence weighed is held and read, and the commit boundary
          // decides that (cfc/verdict-reason.ts).
          failures.push({
            reason: `write floor failed at /${
              linkPath.join("/")
            } (requiredIntegrity, §8.12.4.1)`,
            evidence: derived.unavailable
              ? undefined
              : { walks: derived.sources, labeled: [] },
          });
        }
      }
      continue;
    }
    // Floor applicability is STRUCTURAL — did anything land at/under the floor
    // path, or does a link cover it? It must never hinge solely on the
    // value-conditioned `ifcEntryAppliesToAttemptedWrite`, whose schema/value
    // matcher can return false for values that genuinely landed (e.g. a nested
    // link sigil at a typed slot) and would silently skip the floor — letting
    // unendorsed data through (review). The value-conditioned check remains
    // only as a widening fallback for ancestor-write shapes the structural
    // sources miss; over-applying a floor to a non-matching union arm
    // over-rejects (fail-closed), never leaks.
    const linksHere = ctx.linkWriteInputs.filter((input) =>
      concretePathHasPrefix(
        canonicalizeLogicalPath(input.target.path),
        entry.path,
      )
    );
    // A link written at a strict ANCESTOR swaps the whole container: the value
    // now living at the floor path is the linked source's value at the
    // corresponding nested path (for a fresh doc it reconstructs as
    // `undefined`, so this must not depend on the value matcher either).
    const ancestorLinks = ctx.linkWriteInputs.filter((input) => {
      const linkPath = canonicalizeLogicalPath(input.target.path);
      return linkPath.length < entry.path.length &&
        concretePathHasPrefix(entry.path, linkPath);
    });
    const writesUnder = attemptedWritePathsUnder(tx, target, entry.path);
    if (
      linksHere.length === 0 && ancestorLinks.length === 0 &&
      writesUnder.length === 0 &&
      !ifcEntryAppliesToAttemptedWrite(
        tx,
        target,
        entry.path,
        entry.schema,
        entry.root,
        entry.conditional === true,
      )
    ) {
      continue;
    }

    // The label this commit persists at the path: schema integrity +
    // `addIntegrity` mints + `exactCopyOf`/`projection` carries,
    // evidence-gated so a pattern author cannot forge runtime-minted atoms
    // to satisfy their own floor.
    const mint = labelMintOptionsAt(tx, target, entry.path, entry.schema);
    const declared = derivePersistedLabel(
      tx,
      entry.schema,
      entry.label,
      entryLabels,
      target.space,
      { ...mint, mintValueStamps: false },
    );
    // A stamp credits the floor where it lands on the written value. The
    // floor applies structurally, whichever branch of a union the value
    // takes, so the stamps the floor's own branch names credit it as well,
    // provided the writer's schema names them: a branch that both requires
    // and stamps an atom is satisfied by a write through it. A stamp another
    // branch names, which the value does not take, credits nothing.
    const stampsHere = ctx.valueStamps.filter((stamp) =>
      arraysEqual(stamp.path, entry.path)
    );
    const ownStamps = valueStampsOf(tx, entry.schema, mint);
    const base = mergeLabelValues(
      gateRuntimeMintedIntegrity(declared, ctx.identityForPath(entry.path))
        .integrity,
      stampsHere.filter((stamp) => stamp.lands)
        .flatMap((stamp) => stamp.integrity),
      stampsHere.flatMap((stamp) => stamp.integrity).filter((atom) =>
        ownStamps.some((own) => deepEqual(own, atom))
      ),
    ) ?? [];

    // A stamp credits a contribution only where the store keeps it, which is
    // never at a position holding a reference (`reconcileMintedEntries`). A
    // link at the floor path, or above it, leaves no value there to stamp,
    // so its contribution is judged against the declared label alone; a link
    // strictly beneath a container the write stamps is covered by that
    // persisted stamp, as the minted list of a roster covers the references
    // its roles hold.
    const declaredBase =
      gateRuntimeMintedIntegrity(declared, ctx.identityForPath(entry.path))
        .integrity ?? [];
    // One contribution per link written at/under the floor path (each linked
    // value must individually carry the floor), plus one `value` contribution
    // when plain data was written (crediting the flow meet when available).
    // Each carries what the store keeps at its position to credit it, and the
    // evidence that decided it, or none where that rests on something this
    // transaction could not read, or on a label no document holds
    // (`WriteFloorFailure`).
    const contributions: {
      integrity: readonly CfcAtom[];
      credit: readonly CfcAtom[];
      evidence: FloorEvidence | undefined;
    }[] = [];
    // The ancestor links' walks that found nothing at the floor path. They
    // decide whether the written value is all that lands there.
    const absentWalks: CfcAddress[] = [];
    for (const input of linksHere) {
      const derived = yield* ctx.linkLabels.evidence(input);
      // An underivable link (`reasons` set, `label` undefined) contributes empty
      // integrity — it fails the floor, fail-closed.
      const atSlot = arraysEqual(
        canonicalizeLogicalPath(input.target.path),
        entry.path,
      );
      contributions.push({
        integrity: derived.label?.integrity ?? [],
        credit: atSlot ? declaredBase : base,
        evidence: derived.unavailable
          ? undefined
          : { walks: derived.sources, labeled: [] },
      });
    }
    for (const input of ancestorLinks) {
      // Re-point the derivation at the floor path INSIDE the linked source:
      // the value at the floor path is source.path + (floor − linkPath), so
      // the credit is the source's own label at that nested path (an endorsed
      // nested value passes; an unendorsed one fails, fail-closed), derived
      // through the references this transaction stages on the way. Where the
      // source reaches the value through a link stored before this
      // transaction, the credit is the label of the document holding the
      // value, at the value's own position, and that label alone: a stored
      // link's label describes whatever its target held when the link was
      // written, which says nothing of the value there now. A source holding
      // nothing there brings no value to the floor path, and absence is not a
      // floored value.
      const linkPath = canonicalizeLogicalPath(input.target.path);
      const relative = entry.path.slice(linkPath.length);
      const walked = {
        ...input.source,
        path: [...canonicalizeLogicalPath(input.source.path), ...relative],
      };
      const resolved = resolveValueThroughLinks(tx, walked);
      if (resolved === "absent") {
        absentWalks.push(walked);
        continue;
      }
      const at = yield* (resolved?.stored === true
        ? ctx.linkLabels.labelAt({ ...input, source: resolved.held }, [])
        : ctx.linkLabels.labelAt(input, relative));
      contributions.push({
        integrity: at.label?.integrity ?? [],
        credit: declaredBase,
        evidence: at.unavailable ? undefined : {
          walks: distinctAddresses([walked, ...at.sources]),
          labeled: [],
        },
      });
    }
    const written = writeValueForTarget(tx, { ...target, path: entry.path });
    // A value contribution exists when plain data lands at/under the floor
    // path, judged three ways (any one suffices, fail-closed):
    // - the reconstructed value at the path is not pure link structure
    //   (plain/mixed data written at or above the path);
    // - some attempted write at/under the path carries a value and is not
    //   covered by a link input — the descendant-only mixed case (one child a
    //   link, a sibling plain data) where the parent may reconstruct as
    //   pure-link or undefined and would otherwise be judged by the link
    //   contributions alone (review). The per-path value probe keeps DELETE
    //   details (no value) out;
    // - nothing else contributed at all (a value-shaped write with no link
    //   inputs — e.g. a raw sigil smuggled without link policy inputs), so the
    //   floor is still evaluated, fail-closed.
    const descendantValueWrite = writesUnder.some((writePath) =>
      !linksHere.some((input) =>
        concretePathHasPrefix(
          writePath,
          canonicalizeLogicalPath(input.target.path),
        )
      ) &&
      writeValueForTarget(tx, { ...target, path: writePath }) !== undefined
    );
    // Nothing landed anywhere: a pure delete/clear — absence is not a floored
    // value (the floor governs values written, not removals).
    if (
      written === undefined && !descendantValueWrite &&
      contributions.length === 0
    ) {
      continue;
    }
    const valueWritten =
      (written !== undefined && !isPureLinkStructure(written)) ||
      descendantValueWrite ||
      contributions.length === 0;
    if (valueWritten) {
      contributions.push({
        integrity: ctx.flowIntegrity,
        credit: base,
        evidence: ctx.flowLabelSources === undefined
          ? undefined
          : { walks: absentWalks, labeled: ctx.flowLabelSources },
      });
    }

    const misses = contributions.filter(({ integrity, credit }) =>
      !cfcIntegritySatisfiesFloor([...credit, ...integrity], floor, trust)
    );
    if (misses.length > 0) {
      failures.push({
        reason: `write floor failed at /${
          entry.path.join("/")
        } (requiredIntegrity, §8.12.4.1)`,
        evidence: joinFloorEvidence(misses.map(({ evidence }) => evidence)),
      });
    }
  }
  return failures;
};

/** Runs every boundary check synchronously. */
export const prepareBoundaryCommit = (
  tx: IExtendedStorageTransaction,
  instrumentation?: CfcPrepareInstrumentation,
): string[] => {
  const steps = prepareBoundaryCommitSteps(tx, instrumentation);
  let step = steps.next();
  while (!step.done) step = steps.next();
  return step.value;
};

/** Runs boundary checks with suspension points between targets and link steps. */
export function* prepareBoundaryCommitSteps(
  tx: IExtendedStorageTransaction,
  instrumentation?: CfcPrepareInstrumentation,
): Generator<void, string[]> {
  // WATCH(cfc-verdict): every reason recorded here decides whether the commit
  // is retried. A reason that says policy REFUSED this data — deterministic,
  // so an identical re-run refuses identically — must be wrapped in
  // `verdictReason(...)` to make the rejection terminal. Everything else is
  // left untagged and stays retryable: an input this transaction did not
  // have, a resolution that failed, a prepared state that drifted. Untagged
  // is the safe default deliberately; see cfc/verdict-reason.ts for why, and
  // for what getting it wrong in each direction costs.
  const reasons: string[] = [];
  const state = tx.getCfcState();
  // D4: per-target last-overlapping-write bounds over the ordered write-
  // attempt log, built once for the whole boundary pass. Each protected
  // write's input checks quantify over the reads in ITS prefix (see
  // verifyInputRequirements); the egress ceiling deliberately does not
  // (collectConsumedLabel stays transaction-global).
  const prefixBounds = buildWritePrefixBounds(tx);
  // Stage-0 precision counters (cfc-value-level-provenance.md §6): the
  // summary is allocated only when a hook will consume it — the default
  // path pays this one presence check.
  const prefixProvenance = instrumentation?.onPrefixProvenance !== undefined
    ? createPrefixProvenanceSummary()
    : undefined;
  // A write that reaches a document's reserved siblings of `value` from
  // outside the runtime's privileged persistence scope forges the ["cfc"]
  // metadata that drives CFC derivation for other writes (audit S18), or moves
  // data through a surface this pass excludes from its own accounting. Each was recorded at the extended-tx
  // write chokepoint; surface one fail-closed reason apiece so it rejects in
  // enforce mode and diagnoses in observe, uniformly with every other reason
  // here.
  for (const target of state.unprivilegedSystemWrites ?? []) {
    reasons.push(
      verdictReason(
        `unprivileged write to protected runtime surface ${target}`,
      ),
    );
  }
  for (const reason of pieceCreatorRecordReasons(tx)) {
    reasons.push(verdictReason(reason));
  }
  const identityForInput = (
    input: WritePolicyInput,
  ): ImplementationIdentity | undefined =>
    // Honor the identity captured when the input was recorded, even when that
    // is undefined. Falling back to the transaction's current identity would
    // let a write recorded before any identity was set borrow a trusted
    // identity established later in the same transaction (audit S13). Every
    // recorded input is registered in this map, so a missing key cannot occur
    // for a real input; an unattributed write must fail closed.
    state.writePolicyInputIdentities.get(input);
  const generatedOutputPaths = generatedOutputPathsByTarget(
    state.writePolicyInputs,
  );
  const storedSchemas = new Map<string, JSONSchema | undefined>();
  const storedSchemaFor = (key: string): JSONSchema | undefined => {
    if (!storedSchemas.has(key)) {
      // An envelope that cannot be read stores no schema here; the persist
      // loop below loads it again and records why it could not.
      const stored = loadStoredCfcEnvelope(tx, targetFromKey(key));
      storedSchemas.set(
        key,
        stored.status === "loaded" ? stored.schema : undefined,
      );
    }
    return storedSchemas.get(key);
  };
  const candidates = candidateSchemasByTarget(
    state.writePolicyInputs,
    identityForInput,
    generatedOutputPaths,
    storedSchemaFor,
  );
  // The schemas this transaction's writers brought themselves, which are the
  // ones that stamp the values they write (`ifc.addIntegrity`). A schema the
  // document stores, standing in for a writer that brought none, stamps
  // nothing: a stamp is the stamping write's own.
  const stampingSchemas = candidateSchemasByTarget(
    state.writePolicyInputs.filter((input) =>
      input.kind !== "schema" || input.storedSchema !== true
    ),
    identityForInput,
    generatedOutputPaths,
    storedSchemaFor,
  );
  const schemaInputPaths = schemaInputPathsByTarget(state.writePolicyInputs);
  const writeAuthorIdentities = writePolicyIdentitiesByTarget(
    state.writePolicyInputs,
    identityForInput,
  );
  const nonBuiltinWrites = nonBuiltinWritePathsByTarget(state.nonBuiltinWrites);
  const linkWrites = linkWritesByTarget(state.writePolicyInputs);
  const currentLinkWrites = yield* currentLinkWritesByTarget(tx, linkWrites);
  // S16 flow labels: the per-tx conservative join. In `persist` mode every
  // value write target gets a `derived` component carrying it; in `observe`
  // mode it only feeds diagnostics. Derivation never rejects.
  const flowMode = state.flowLabelsMode;
  const flowPersist = flowMode === "persist";
  // Inv-12 Stage 1 (SC-25): the cross-space label-metadata representation
  // dial. The flow join collects which spaces contributed label content, so
  // the per-target predicates below can tell a same-space join from one that
  // consumed foreign labels: the label-metadata protection dial reads it for
  // its cross-space eligibility, and the writer-fit measurement reads it to
  // decide whether a computed target's exemption applies.
  const labelProtectionMode = state.labelMetadataProtectionMode;
  const valueTargets = valueWriteTargets(tx);
  const flowTargets = flowMode === "off"
    ? undefined
    : withRestatedResultWirings(tx, valueTargets);
  // H4 (SC-18b): the writer-fit misfit REJECTS only at `enforce-strict`;
  // every mode below persists-and-flags, so `enforce-explicit` keeps the
  // shipped behavior where the derived component is a measurement, not a
  // write ceiling (§8.12.4, enforcement-matrix §4).
  const writerFitRejects = cfcEnforcementStrictness(state.enforcementMode) >=
    cfcEnforcementStrictness("enforce-strict");
  const flowJoin: ReturnType<typeof deriveFlowJoin> = flowMode === "off"
    ? {
      confidentiality: [],
      integrity: [],
      declaredOnward: [],
      declaredOnwardAt: new Map(),
    }
    : deriveFlowJoin(tx, {
      collectLabeledSpaces: true,
      collectLabelSources: flowPersist,
      // Read provenance for a writer-fit refusal's remedy channel: which
      // reads carried each clause into the join the misfit is measured on.
      // A rejecting mode records it as the join runs and matches it only
      // when a write is refused; persist-and-flag diagnostics need only the
      // atoms.
      collectSources: writerFitRejects,
    });
  const joinConfidentiality = flowJoin.confidentiality;
  // The join's own sources, and not the egress collector's: that one counts
  // every entry a read overlaps, whatever its observation class, so it can
  // name a read whose entries the join left out. The join is the same for
  // every write of the transaction, so its refusals name the same reads, and
  // `attribution` says whether those account for every offending clause.
  const refusalSources = (): readonly ConsumedAtomSource[] =>
    flowJoin.sources?.() ?? [];
  const flowIntegrity = flowJoin.integrity;
  // The join's derivation provenance alone, for the membership stamps below.
  // `deriveFlowJoin` mints it only when every write of this transaction was
  // authored under one identity, so each stamp carrying it names the one
  // function that computed what it labels.
  const flowTransformedBy = flowIntegrity.filter(isTransformedByAtom);
  const flowLabeledSpaces = flowJoin.labeledSpaces;
  const flowHasJoin = joinConfidentiality.length > 0 ||
    flowIntegrity.length > 0;
  // What the reads declared onward consumed counts as taint to land: the
  // persist loop runs and lands it on the target even when the join itself
  // is empty. The value stamps below mint from the join alone (`flowHasJoin`).
  const flowHasLabels = flowHasJoin || flowJoin.declaredOnward.length > 0;
  // A build-decided result wiring's membership is stamped from what the
  // transaction had read when its setup began, the trigger reads among it
  // (§8.9.1.3): the program, chosen by that, and the piece's identity fixed
  // which reference sits at each slot, so nothing the setup itself read
  // decided it.
  const resultWirings = resultWiringsByTarget(tx);
  const wiringConfidentialityAt = new Map<number, CfcConfClause[]>();
  const wiringConfidentiality = (setupBegan: number): CfcConfClause[] => {
    let confidentiality = wiringConfidentialityAt.get(setupBegan);
    if (confidentiality === undefined) {
      confidentiality = flowMode === "off"
        ? []
        : deriveFlowJoin(tx, { journalBefore: setupBegan }).confidentiality;
      wiringConfidentialityAt.set(setupBegan, confidentiality);
    }
    return confidentiality;
  };
  if (
    flowMode === "observe" &&
    flowTargets !== undefined &&
    flowTargets.size > 0 &&
    flowHasLabels
  ) {
    tx.noteCfcDiagnostic(
      `flow-labels(observe): would derive ${joinConfidentiality.length} ` +
        `confidentiality / ${flowIntegrity.length} integrity atom(s) onto ` +
        `${flowTargets.size} written doc(s)`,
    );
  }
  for (const [key, target] of valueTargets) {
    if (candidates.has(key)) {
      continue;
    }
    const existing = storedMetadataFor(
      tx,
      target.space,
      target.id,
      target.scope,
      target.type,
    );
    if (existing === undefined) {
      continue;
    }
    if (!metadataAppliesToAnyPath(existing, target.paths)) {
      continue;
    }
    const linkWriteInputs = linkWrites.get(key) ?? [];
    if (
      linkWriteInputs.length > 0 &&
      linkWritesCoverCfcAffectedPaths(
        existing,
        target.paths,
        linkWriteInputs,
      )
    ) {
      continue;
    }
    reasons.push(
      // Untagged, so retryable: the schema's write-policy input is not
      // available in this transaction yet.
      `missing schema write-policy input for ${target.id}`,
    );
  }
  const targetKeys = new Set([...candidates.keys(), ...linkWrites.keys()]);
  // Only the strict rung's runtime-owned admission asks whether a target is
  // a store the runtime owns, and only where the flow join is stamped. Lower
  // rungs keep their persist-and-flag diagnostic and the same derived stamps.
  const askRuntimeOwnership = flowPersist && writerFitRejects;
  // A vouched ingest writes its provenance mark even when the payload write
  // carries no schema candidate and flow labels are off, so the ingest target
  // must enter the persist loop on its own. The anchor is the cell the helper
  // declared, not whatever the value diff happened to touch (an array append
  // diffs to `[...P,"N"]`/`[...P,"length"]`, never `P`).
  const ingestStamp = externalIngestStamp(tx);
  const ingestKey = ingestStamp !== undefined
    ? targetKey({
      space: ingestStamp.target.space,
      scope: normalizeCellScope(ingestStamp.target.scope),
      id: ingestStamp.target.id,
    })
    : undefined;
  if (ingestKey !== undefined) {
    targetKeys.add(ingestKey);
  }
  // (S16) Result containers a list coordinator (filter/flatMap) declared this
  // tx: re-derive their `structure` label from J every reconcile, decoupled
  // from value writes. Membership taint (the predicate-result reads the
  // coordinator consumed) settles on a later pass than the container's root
  // value write, and incremental changes are slot/no-op writes that never
  // re-stamp the root — so without this the taint never lands. Only when there
  // IS taint (flowHasLabels): a transient empty-J reconcile must NOT clear a
  // correct prior structure label (resume/loading), so we leave the container
  // off the persist loop then (fail-safe: keep the existing label).
  const structureContainerPaths = new Map<string, readonly string[]>();
  if (flowPersist && flowHasLabels) {
    for (const addr of tx.getCfcState().structureContainers) {
      const containerKey = targetKey(addr);
      structureContainerPaths.set(
        containerKey,
        canonicalizeLogicalPath(addr.path),
      );
      targetKeys.add(containerKey);
    }
  }
  if (flowPersist && flowTargets !== undefined) {
    // Flow targets enter the persist loop when there is taint to attach or
    // stale per-value components (derived/link) to replace under a written
    // path. Docs with neither stay on the fast path.
    for (const [key, target] of flowTargets) {
      if (targetKeys.has(key)) {
        continue;
      }
      if (flowHasLabels) {
        targetKeys.add(key);
        continue;
      }
      const existingMeta = storedMetadataFor(
        tx,
        target.space,
        target.id,
        target.scope,
        target.type,
      );
      const existingEntries = existingMeta?.labelMap.entries ?? [];
      const writtenPrefixes = new PathPrefixIndex();
      for (const written of target.paths) writtenPrefixes.add(written);
      if (
        existingEntries.some((entry) =>
          (entry.origin === "derived" || entry.origin === "link" ||
            entry.origin === "structure") &&
          writtenPrefixes.hasPrefixOf(entry.path)
        ) ||
        // A stamp naming the function that computed what it labels stops
        // naming it once anything else writes at, above, or below its path
        // (`carriedStampLabel`), so a write BELOW such a stamp admits the
        // document too, even from a transaction that read nothing: without
        // this a writer with an empty join could add content under another
        // function's `TransformedBy`.
        existingEntries.some((entry) =>
          (entry.origin === "derived" || entry.origin === "structure") &&
          entry.label.integrity?.some(isTransformedByAtom) === true &&
          writtenPrefixes.overlaps(transformedByProbePath(entry))
        ) ||
        // Stage B healing, the template-ONLY arm (cubic P2 on the Stage B
        // PR): an envelope holding label-metadata templates and no payload
        // entry has nothing a written path could cover, so it would never
        // re-enter this loop — and its templates describe entries that no
        // longer exist. Admit it so the re-derivation writes the healed
        // (empty) label map. Envelopes with any payload entry heal through
        // the ordinary covering-write arm above (the re-derivation rebuilds
        // templates whenever payload entries are re-persisted).
        (existingEntries.length === 0 &&
          (existingMeta?.labelMap.documentEntries?.length ?? 0) > 0)
      ) {
        targetKeys.add(key);
      }
    }
  }
  // A link-origin entry labels the pointer that stood at its path when the
  // entry was minted, so a payload write that replaced that pointer leaves it
  // describing one the document no longer holds. Such a document enters the
  // persist loop whatever the flow-label mode and whatever the flow join, and
  // the loop drops the entry there (`linkCleared`).
  // The containers whose membership this transaction re-derives, whose `*`
  // templates carry the join to every slot (`ownRestampContainerPaths`).
  const ownRestamps = ownRestampContainerPaths(tx);
  for (const [key, target] of valueTargets) {
    if (targetKeys.has(key)) {
      continue;
    }
    const existingEntries = storedMetadataFor(
      tx,
      target.space,
      target.id,
      target.scope,
      target.type,
    )?.labelMap.entries ?? [];
    if (
      existingEntries.some((entry) =>
        (entry.origin === "link" &&
          linkEntryPointerReplaced(tx, target, entry.path)) ||
        // A minted entry labels the value its write left, so a write that
        // changed that value takes the entry with it (`minted-integrity.ts`).
        (entry.origin === MINTED_ORIGIN &&
          mintedEntryReached(
            canonicalizeLogicalPath(entry.path),
            target.paths,
          ))
      )
    ) {
      targetKeys.add(key);
    }
  }
  const bindCreator = creatorBinding(tx, currentLinkWrites);
  const metadataResolver = new VerifierMetadataResolver(tx);
  const inputReads = new InputReadView(tx);
  const linkLabels = createLinkLabelDeriver(
    tx,
    candidates,
    currentLinkWrites,
    identityForInput,
    metadataResolver,
    valueTargets,
    bindCreator,
  );
  // Every target a read was declared onward to must be stamped below; one
  // that is not would leave the read's membership label nowhere.
  const landedOnward = new Set<string>();
  for (const key of targetKeys) {
    yield;
    const candidateSchema = candidates.get(key);
    const schema = candidateSchema ?? emptySchemaObject();
    const undefinedCandidate = candidateSchema === undefined;
    const target = targetFromKey(key);
    const { space, id, scope } = target;
    const isIngestTarget = ingestKey !== undefined && key === ingestKey;
    // Inv-12 Stage 1 (SC-25; spec §4.6.4.1): the per-target cross-space
    // predicate. An entry is ELIGIBLE for the representation transform when
    // the observations that fed it originate OUTSIDE this target's space:
    //
    // - link-origin entries (the slot's own label, the carried in-value
    //   `cfcLabelView` root among its parts) when the link SOURCE's space
    //   differs from the target's — the reference names a document of
    //   that space, and its restriction may name readers there;
    // - flow-derived stamps (`derived`/`structure` value/shape/enumerate)
    //   when any labeled flow observation came from another space. The join
    //   is one per-tx union with no per-atom attribution, so a single
    //   foreign labeled contribution makes the WHOLE stamped entry eligible
    //   — ambiguous provenance fails toward protection.
    // - runtime-owned declarations retained for transaction-only markers:
    //   these come from the flow join, not an authored schema, so the same
    //   cross-space protection applies.
    //
    // NOT eligible (persist verbatim): AUTHORED `declared` entries (schema
    // policy — the schema document replicates to the destination anyway, so
    // transforming the mirror entries would protect nothing), carried-
    // forward existing entries (already at rest in this doc; migration
    // never rewrites persisted envelopes), the value stamps this tx's own
    // schema mints (`minted` — no observation feeds them at all), and the
    // local external-ingest mark (minted from this tx's own channel stamp —
    // no cross-space observation feeds it; its atoms commit like any others
    // if they later flow into a foreign target through the join).
    const crossSpaceEligible = labelProtectionMode !== "off"
      ? new Set<LabelMapEntry>()
      : undefined;
    const flowJoinIsCrossSpace = flowLabeledSpaces !== undefined &&
      [...flowLabeledSpaces].some((labeled) => labeled !== space);
    // Every document that contributed a clause to the join belongs to this
    // target's own space. An unknown provenance is not local: the spaces are
    // collected on every prepare that derives a join, so their absence means
    // there was no join to collect them from.
    const flowJoinIsLocal = flowLabeledSpaces !== undefined &&
      !flowJoinIsCrossSpace;
    const markFlowStampEntry = (entry: LabelMapEntry): LabelMapEntry => {
      if (flowJoinIsCrossSpace) crossSpaceEligible?.add(entry);
      return entry;
    };
    // ONE gatherer decides what this document stores — the same function the
    // `setsrc --check` preflight calls — so the commit path and the preflight
    // cannot drift apart on whether an unreadable envelope counts as "nothing
    // stored". `unreadable` records the load failure as a rejection reason
    // exactly as the inline catches here always did.
    const stored = loadStoredCfcEnvelope(tx, { space, id, scope });
    if (stored.status === "unreadable") {
      reasons.push(stored.reason);
      continue;
    }
    const existing = stored.status === "loaded" ? stored.metadata : undefined;
    // Only a release of the piece relaxes claim preservation beneath its
    // links; every other writer keeps each stored claim everywhere.
    const foreignPositions = transactionReleasesStore(tx, { space, id, scope })
      ? storedForeignPositions(
        storedValuesAt(tx, { space, id, scope }),
        stored.status === "loaded" ? stored.schema : undefined,
      )
      : undefined;
    let storedSchema: JSONSchema | undefined;
    let mergedSchema = schema;
    // What a release may do to the stored envelope, where it merges one;
    // nothing outside one.
    let release: ReleaseMergeOptions | undefined;
    if (stored.status === "loaded" && undefinedCandidate) {
      storedSchema = stored.schema;
      mergedSchema = storedSchema;
    } else if (stored.status === "loaded") {
      storedSchema = stored.schema;
      release = foreignPositions === undefined
        ? undefined
        : releaseMergeOptions(
          tx,
          { space, id, scope },
          storedSchema,
          releaseProgramModules(tx, { space, id, scope }),
          foreignPositions,
        );
      try {
        mergedSchema = mergeStoredCfcEnvelope(storedSchema, schema, {
          generatedOutputPaths: generatedOutputPaths.get(key),
          ...mergeOptionsForWriters(
            release ?? {},
            stampIsWriters(writeAuthorIdentities.get(key)?.values() ?? []),
          ),
        });
      } catch (error) {
        // Tag the additive-required migration incompatibility with a stable
        // token so the default-root runnability backstop can key on THIS class
        // (recoverable by rolling forward) and leave every other CFC rejection
        // fail-closed. Only the recorded reason is tagged; the human-readable
        // message is preserved verbatim after the token. Schema-LOAD failures
        // are handled above by the shared gatherer and record their bare
        // message as before.
        reasons.push(
          error instanceof CfcSchemaMigrationError
            ? `${CFC_SCHEMA_MIGRATION_INCOMPATIBLE_REASON}: ${error.message}`
            : error instanceof CfcEnvelopeStabilityError
            ? storedClaimVerdict(tx, { space, id, scope }, error.message)
            : error instanceof Error
            ? error.message
            : `schema merge failed for ${id}`,
        );
        continue;
      }
    }

    try {
      mergedSchema = bindCreator(mergedSchema, key);
    } catch (error) {
      reasons.push(verdictReason(
        describeFailure(error),
      ));
      continue;
    }
    // The merged envelope is what this commit persists, so a stored claim it
    // lost would stop binding every later writer. Refuse the write instead.
    if (storedSchema !== undefined && mergedSchema !== storedSchema) {
      const dropped = droppedStoredClaim(
        storedSchema,
        mergedSchema,
        foreignPositions,
        release?.writePolicyRelease,
      );
      if (dropped !== undefined) {
        reasons.push(verdictReason(dropped));
        continue;
      }
    }
    // The join as this document stores it, which a reclassification its
    // schema declares changes; everything below measures and stamps this.
    let flowConfidentiality: readonly CfcConfClause[];
    try {
      flowConfidentiality = reclassifiedFlowConfidentiality(
        tx,
        target,
        {
          declaring: stampingSchemas.get(key),
          stored: storedSchema,
          merged: mergedSchema,
          identities: writeAuthorIdentities.get(key),
          writtenPaths: valueWritePathsOf(tx, { space, id, scope }),
        },
        joinConfidentiality,
      );
    } catch (error) {
      reasons.push(describeFailure(error));
      continue;
    }

    const linkWriteInputs = linkWrites.get(key) ?? [];
    // The full stored-to-candidate merge validates migrations above. Its
    // affected claims overlay the candidate for input verification; the
    // policy-only fragment does not carry a document's required-field shape.
    const linkClaims = storedSchema !== undefined && linkWriteInputs.length > 0
      ? schemaClaimsForLinkWrites(
        undefinedCandidate ? storedSchema : mergedSchema,
        linkWriteInputs,
      )
      : undefined;
    // A fragment holding no claim overlays nothing, and the merge is left
    // out: it would re-check the candidate's own shape, which the merge
    // above has already admitted where it admits it at all.
    const verificationSchema = linkClaims === undefined
      ? schema
      : undefinedCandidate
      ? linkClaims
      : isObjectOrArray(linkClaims) && Object.keys(linkClaims).length === 0
      ? schema
      : mergeCfcSchemaEnvelopes(
        schema,
        linkClaims,
        {
          generatedOutputPaths: generatedOutputPaths.get(key),
          storedSide: "candidate",
        },
      );
    // A value write's candidate is the writer's own schema whenever that
    // schema declares a label, so it can omit a requirement the document
    // stores: a `writeAuthorizedBy`, a `uiContract`, a floor, a copy claim.
    // The write therefore answers to the stored envelope as well as to the
    // candidate, entry by entry wherever it touches one: the whole envelope,
    // and the envelope taken at each path the write went through. The stored
    // envelope is read as stored rather than through the merge, so no defect
    // in how the two combine can remove a stored requirement from the check.
    // A write that puts links answers to the overlay above, whose write
    // policies are the stored ones, with their stored stamps; it answers to
    // the writer's own schema beside it, so that its writer is held to the
    // alternatives and stamps the writer's schema lists, as a value write is.
    // Each schema can add requirements; none removes another's.
    const verificationSchemas: readonly JSONSchema[] =
      storedSchema !== undefined && !undefinedCandidate
        ? [
          verificationSchema,
          ...(verificationSchema === schema ? [] : [schema]),
          storedSchema,
          ...storedEnvelopesAtWrittenPaths(
            storedSchema,
            schemaInputPaths.get(key) ?? [],
          ),
        ]
        : [verificationSchema];
    const firstFailure = <T>(
      verify: (schema: JSONSchema, index: number) => T | undefined,
    ): T | undefined => {
      for (const [index, schema] of verificationSchemas.entries()) {
        const failure = verify(schema, index);
        if (failure !== undefined) return failure;
      }
      return undefined;
    };

    // The identity a schema's runtime-minted evidence is gated by at a path:
    // the schema input's, unless a write another identity made overlaps the
    // path (`nonBuiltinWritePathsByTarget()`), where it is none.
    const nonBuiltin = nonBuiltinWrites.get(key) ?? [];
    const mintingIdentityForPath = (
      path: readonly string[],
    ): ImplementationIdentity | undefined =>
      nonBuiltin.some((written) => pathsOverlap(written, path))
        ? undefined
        : identityForSchemaPath(writeAuthorIdentities.get(key), path);

    // The stamps this transaction's own schemas name for the values it
    // writes, decided once: floor enforcement and persistence consume the
    // same branch selection and the same author-gated atoms.
    const valueStamps: ValueStamp[] = [];
    const stampingSchema = stampingSchemas.get(key);
    if (stampingSchema !== undefined) {
      for (const entry of cfcSchemaEntries(stampingSchema)) {
        const path = canonicalizeLogicalPath(entry.path);
        const integrity = gateRuntimeMintedIntegrity(
          {
            integrity: [
              ...valueStampsOf(
                tx,
                entry.schema,
                labelMintOptionsAt(tx, target, entry.path),
              ),
            ],
          },
          mintingIdentityForPath(path),
        ).integrity ?? [];
        if (integrity.length === 0) continue;
        valueStamps.push({
          path,
          integrity,
          lands: ifcEntryAppliesToAttemptedWrite(
            tx,
            target,
            entry.path,
            entry.schema,
            entry.root,
            entry.conditional === true,
          ),
        });
      }
    }

    let deferredWriterRefusal: string | undefined;
    const deferredWriterPaths: (readonly string[])[] = [];
    // A preserved runtime output's deferral is discarded only by SC-11's
    // proof that the whole envelope is unchanged, never by the replay waiver
    // below, which keeps the stored schema over a candidate spelled another
    // way.
    let deferredPreservedOutput = false;
    const writtenValuePaths = valueWritePathsOf(tx, target);
    const policyApplication = writeIsPolicyApplication(
      tx,
      target,
      (path) => identityForSchemaPath(writeAuthorIdentities.get(key), path),
    );
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/67
    // TODO(danfuzz): Restating a replayed argument slot admits more than
    // §8.15.4 permits, and runs by default rather than behind the dial
    // `cfc-spec-correspondence.md` step 4 asks for, by Dan's decision. Drop
    // this, or put it behind a dial, when the specs ruling lands.
    //
    // A refusal of the writer a path names, by `writeAuthorizedBy` or by a UI
    // contract, is deferred where the write changes nothing there.
    const deferWriterRefusal = stored.status === "loaded"
      ? (reason: string, path: readonly string[]): boolean => {
        if (
          writeReplaysArgumentSlot(tx, target, path) &&
          writeLeavesPathUnchanged(tx, target, path)
        ) {
          deferredWriterPaths.push(path);
        } else if (
          path.length === 0 && writePreservesRuntimeOutput(tx, target)
        ) {
          deferredPreservedOutput = true;
        } else {
          return false;
        }
        deferredWriterRefusal ??= reason;
        return true;
      }
      : undefined;
    const requirementFailure = firstFailure((schema, index) =>
      verifyInputRequirements(
        tx,
        schema,
        target,
        stored,
        (path) =>
          identitiesForClaimPath(
            writeAuthorIdentities.get(key),
            path,
            writtenValuePaths,
          ),
        prefixBounds,
        metadataResolver,
        inputReads,
        // The precision counters measure each protected write once.
        index === 0 ? prefixProvenance : undefined,
        deferWriterRefusal,
        policyApplication,
      )
    );
    // A verification failure records a reason (which rejects the whole commit
    // in enforcing modes) and skips persisting this target's declared label.
    // But the external-ingest MARK is runtime-authored provenance, orthogonal
    // to whether the payload satisfies its schema — it must still persist in the
    // non-rejecting modes the ingest path runs in (the mint runs even under
    // `disabled`, see runtime.ts). So the ingest target is exempt from the
    // skip: enforcing modes still abort the tx via the recorded reason (nothing
    // persists), while `disabled`/`observe` commit with the mark intact. The
    // DECLARED label is still skipped for a failed ingest target (see
    // ingestVerificationFailed below), so a non-rejecting commit stores only the
    // runtime's mark, never the payload's unverified policy metadata.
    let ingestVerificationFailed = false;
    if (requirementFailure) {
      reasons.push(
        requirementFailure.verdict
          ? verdictReason(requirementFailure.reason)
          : requirementFailure.reason,
      );
      if (!isIngestTarget) continue;
      ingestVerificationFailed = true;
    }
    const trustedEventFailure = policyApplication
      ? undefined
      : firstFailure((schema) =>
        verifyTrustedEventRequirements(
          tx,
          target,
          stored,
          schema,
          deferWriterRefusal,
        )
      );
    if (trustedEventFailure) {
      reasons.push(verdictReason(trustedEventFailure));
      if (!isIngestTarget) continue;
      ingestVerificationFailed = true;
    }

    // Copy-claim verification: exactCopyOf and its §8.3 sub-path
    // generalization share one failure branch — both are "the written value
    // must equal a claimed source value" checks.
    const exactCopyFailure = firstFailure((schema) =>
      verifyExactCopyRequirements(tx, target, schema) ??
        verifyProjectionRequirements(tx, target, schema)
    );
    if (exactCopyFailure) {
      reasons.push(verdictReason(exactCopyFailure));
      if (!isIngestTarget) continue;
      ingestVerificationFailed = true;
    }

    // Epic D3 (§8.12.4.1 / SC-18): the write-side requiredIntegrity floor —
    // the WRITTEN VALUE's integrity must satisfy each floor-declaring entry.
    // `observe` diagnoses; `enforce` records a reason (rejecting the commit
    // under the enforcing enforcement modes, mirroring requirementFailure).
    if (state.writeFloorMode !== "off") {
      let floorFailures: WriteFloorFailure[] = [];
      for (const schema of verificationSchemas) {
        const failures = yield* verifyWriteFloor(tx, schema, target, {
          identityForPath: mintingIdentityForPath,
          // A commit that stores none of its payload's claims stores none
          // of its stamps either, so they credit nothing.
          valueStamps: ingestVerificationFailed ? [] : valueStamps,
          linkWriteInputs: currentLinkWrites.get(key) ?? [],
          linkLabels,
          // Only PERSISTED flow integrity may credit the floor: `observe` mode
          // computes the join for diagnostics but stores nothing on the value,
          // so crediting it would let a plain write pass a floor with
          // integrity that never lands (codex/cubic review). Only `persist`
          // writes the derived component.
          flowIntegrity: flowPersist ? flowIntegrity : [],
          flowLabelSources: flowPersist ? flowJoin.labelSources : [],
        });
        if (failures.length > 0) {
          floorFailures = failures;
          break;
        }
      }
      if (floorFailures.length > 0) {
        if (state.writeFloorMode === "enforce") {
          // A failure is a verdict where every contribution that missed the
          // floor was decided by the transaction's own data and by stored
          // state in documents it holds, which `holdFloorEvidence` makes the
          // run depend on.
          for (const failure of floorFailures) {
            reasons.push(
              failure.evidence !== undefined &&
                holdFloorEvidence(tx, failure.evidence)
                ? verdictReason(failure.reason)
                : failure.reason,
            );
          }
          if (!isIngestTarget) continue;
          ingestVerificationFailed = true;
        } else {
          for (const failure of floorFailures) {
            tx.noteCfcDiagnostic(`write-floor(observe): ${failure.reason}`);
          }
        }
      }
    }

    const schemaAndHash = internSchema(mergedSchema, true);
    const mergedSchemaEntries = cfcSchemaEntries(schemaAndHash.schema);
    const mergedSchemaEntryLabels = new Map<string, IFCLabel>(
      mergedSchemaEntries.map((entry) => [
        pathKey(entry.path),
        entry.label,
      ]),
    );
    const mergedSchemaEntrySchemas = new Map<string, CfcDeclaringSchema>(
      mergedSchemaEntries.map((entry) => [
        pathKey(entry.path),
        entry.schema,
      ]),
    );
    const flowTarget = flowPersist ? flowTargets?.get(key) : undefined;
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/98
    // A result wiring a setup restates, on a document holding data beside
    // references, without writing its root
    // (`withRestatedResultWirings`). Its derived value entries, at the root
    // and below it, are replaced by one at the root (below), as a write of
    // the root would replace them, but the root is not a written path: no
    // existence entry records a creation this attempt did not make, and the
    // membership entries below it keep what the writes there left.
    const restatedDataRoot = flowTarget !== undefined &&
      resultWirings.has(key) &&
      flowTarget.paths.some((path) => path.length === 0) &&
      !(valueTargets.get(key)?.paths.some((path) => path.length === 0) ??
        false) &&
      !isPureLinkStructure(flowTarget.valuesByPath.get(pathKey([])));
    // A served event's processed claim takes nothing of the attempt's reads
    // (§6.2.2; `CFC_STRUCTURAL_PROVENANCE_PROCESSED_CLAIM`), so its path is
    // neither stamped with the join nor measured against the store.
    const flowWrittenPaths = (flowTarget?.paths ?? []).filter((path) =>
      !(restatedDataRoot && path.length === 0) &&
      !isProcessedClaimPath(
        tx,
        target,
        path,
        flowTarget?.valuesByPath.get(pathKey(path)),
      )
    );
    const flowWrittenPrefixes = new PathPrefixIndex();
    for (const path of flowWrittenPaths) flowWrittenPrefixes.add(path);
    const flowWrittenValues = flowTarget?.valuesByPath;
    const valueTarget = valueTargets.get(key);
    // Pre-transaction snapshots (and slot presence at each recorded path)
    // per written path, for the §8.12.8 re-mint-on-recreation probe below.
    // Gated on flowPersist like the written paths: with nothing
    // re-minting, refusing a frozen entry's carry would erase the
    // existence history rather than replace it.
    const flowPreviousValues = flowTarget?.previousValuesByPath;
    const flowPreviousPresence = flowTarget?.previousPresentByPath;
    // The Wave 2 grow-only ratchet stood in for the missing default
    // transition: with flow labels persisting, taint rides the derived
    // component instead, and only legacy (untagged) entries keep the
    // ratchet. Folding link/derived atoms into freshly declared entries
    // would otherwise ratchet per-value taint into the monotone store
    // policy forever.
    const existingConfidentiality = (existing?.labelMap.entries ?? [])
      .filter((e) => !flowPersist || e.origin === undefined)
      .filter((e) => (e.label.confidentiality?.length ?? 0) > 0)
      .map((e) => ({
        path: canonicalizeLogicalPath(e.path),
        confidentiality: e.label.confidentiality as readonly unknown[],
      }));
    // When an ingest target failed verification we keep the runtime's mark
    // (appended below) but drop the payload's declared policy label — a
    // non-rejecting commit must not store claims that didn't verify.
    // A value initialized on nobody's behalf (`labelMintOptionsAt`) leaves
    // the claim the stored label makes at its path about a principal: the
    // claim is carried forward as it stands, so a replayed setup or a
    // preserved output changes no attribution, and a source update by another
    // principal strips none.
    const existingPrincipalClaims = new Map<string, readonly CfcAtom[]>();
    for (const e of existing?.labelMap.entries ?? []) {
      if (e.origin !== "declared" && e.origin !== undefined) continue;
      const claims = (e.label.integrity ?? []).filter((atom) =>
        isCurrentPrincipalClaimAtom(atom) && typeof atom.subject === "string"
      );
      if (claims.length > 0) {
        existingPrincipalClaims.set(
          pathKey(e.path),
          claims as readonly CfcAtom[],
        );
      }
    }
    const remintedDeclaredPaths = new Map<string, readonly string[]>();
    // A commit that stores none of its payload's declared claims stores none
    // of its value stamps either: both come from a schema that did not verify.
    let mintsValueStamps = !ingestVerificationFailed;
    const persistedLabelEntries: LabelMapEntry[] = ingestVerificationFailed
      ? []
      : mergedSchemaEntries
        .flatMap((entry) => {
          if (
            !ifcEntryAppliesToAttemptedWrite(
              tx,
              target,
              entry.path,
              entry.schema,
              entry.root,
              entry.conditional === true,
            )
          ) {
            return [];
          }
          if (
            entry.schema.ifc.confidentiality !== undefined ||
            entry.schema.ifc.integrity !== undefined
          ) {
            remintedDeclaredPaths.set(pathKey(entry.path), entry.path);
          }
          const mint = labelMintOptionsAt(
            tx,
            target,
            entry.path,
            entry.schema,
          );
          const derived = gateRuntimeMintedIntegrity(
            derivePersistedLabel(
              tx,
              entry.schema,
              entry.label,
              mergedSchemaEntryLabels,
              target.space,
              { ...mint, mintValueStamps: false },
            ),
            mintingIdentityForPath(entry.path),
          );
          const carriedClaims = mint.attributeCurrentPrincipal === false
            ? existingPrincipalClaims.get(
              pathKey(entry.path),
            )
            : undefined;
          // Store confidentiality is grow-only (§8.12.1): a re-write of a path must
          // not drop confidentiality the labelMap already carried beyond the schema
          // (e.g. link-derived or carried-view atoms). Reads use longest-prefix
          // matching, so a new child entry shadows an ancestor — merge prior
          // confidentiality from this path AND every ancestor of it, not just an
          // exact-path match (audit S9, review follow-up). Integrity is left as
          // derived (freshly gated) — it must not regrow.
          const prior = existingConfidentiality
            .filter((e) => isPrefix(e.path, entry.path))
            .flatMap((e) => e.confidentiality);
          const label = {
            ...derived,
            ...(prior.length > 0
              ? {
                confidentiality: mergeLabelValues(
                  derived.confidentiality,
                  prior,
                ),
              }
              : {}),
            ...(carriedClaims !== undefined
              ? {
                integrity: mergeLabelValues(derived.integrity, carriedClaims),
              }
              : {}),
          };
          // C5: an authored `ifc.observes` classes the declared entry (the
          // sqlite null-origin merge declares `observes:"value"` this way).
          // Anything but the four class values — including the absent
          // default — mints a covering entry: over-taint, fail-safe, and
          // wire-identical for pre-C readers.
          const observes = declaredObservesClass(entry.schema);
          return hasLabelValues(label) || hasPersistedPolicyClaim(entry.schema)
            ? [{
              path: entry.path,
              label,
              origin: "declared" as const,
              ...(observes !== undefined ? { observes } : {}),
            }]
            : [];
        });
    // WP5 (§8.12.1/§8.12.8; docs/specs/cfc-persisted-declassification.md §4
    // item 3): the declared-component monotonicity gate. Each declared entry
    // this walk is about to persist replaces the stored declared entry at
    // the same path (the carry-forward below skips replaced paths), so this
    // is where a schema-minted store policy changes — compare against the
    // stored entries per canUpdateStoreLabel before it does. The stored
    // metadata was read above under the internal-verifier meta
    // (storedMetadataFor), so the gate consumes no additional reads. Under
    // `enforce` a violation records fail-closed reasons and skips persisting
    // this target's labels (mirroring requirementFailure — the stored,
    // stronger entries stay in place under non-rejecting enforcement modes;
    // an ingest target keeps only the runtime's mark); under `observe` it
    // diagnoses and persists today's bytes; `off` runs nothing.
    if (state.declaredMonotonicityMode !== "off" && existing !== undefined) {
      const proposedDeclaredPathKeys = new Set(
        persistedLabelEntries
          .filter((entry) => entry.origin === "declared")
          .map((entry) => pathKey(entry.path)),
      );
      const proposedEntries = [
        ...persistedLabelEntries,
        ...[...remintedDeclaredPaths.entries()].flatMap(([key, path]) =>
          proposedDeclaredPathKeys.has(key)
            ? []
            : [{ path, label: {}, origin: "declared" as const }]
        ),
      ];
      const monotonicityViolations = collectDeclaredMonotonicityViolations({
        space,
        docId: id,
        storedEntries: existing.labelMap.entries,
        proposedEntries,
        exemption: state.declaredWideningExemption,
      });
      if (monotonicityViolations.length > 0) {
        if (state.declaredMonotonicityMode === "enforce") {
          for (const violation of monotonicityViolations) {
            reasons.push(verdictReason(violation));
          }
          if (!isIngestTarget) continue;
          // Mirror ingestVerificationFailed above: the runtime's ingest mark
          // (appended below) still persists in non-rejecting modes, but the
          // non-monotone declared claims must not.
          persistedLabelEntries.length = 0;
          remintedDeclaredPaths.clear();
          mintsValueStamps = false;
        } else {
          for (const violation of monotonicityViolations) {
            tx.noteCfcDiagnostic(
              `declared-monotonicity(observe): ${violation}`,
            );
          }
        }
      }
    }
    const persistedLabelEntryKeys = new Set(
      persistedLabelEntries.map((entry) => pathKey(entry.path)),
    );
    const currentLinkInputs = currentLinkWrites.get(key) ?? [];
    const currentLinkWriteInputs = new Set(currentLinkInputs);
    const currentLinkWritePaths = new Set(
      [...currentLinkWriteInputs].map((input) => pathKey(input.target.path)),
    );
    // §8.12.4 residency, which both writer-fit measurements below join onto
    // each path's declared ceiling: the whole-value destination fit and the
    // per-path fit of the join. `Space(<this space>)` is one clause, so a
    // flow clause listing the target's own space among its alternatives fits
    // a document stored there. The other residency clauses below join the
    // same ceiling beside its declared policy. The atom's audience is the
    // space's reader set — §4.9.3 resolves it against the space's ACL, the
    // same document that decides who receives a replica — so it already
    // contains every principal the stored bytes reach, and the guarantee is
    // as strong as the deployment's ACL posture. The flow stamp below
    // persists the full join, leaving the egress and display gates the
    // unchanged label.
    //
    // An unbound document also admits `PersonalSpace(<this space>)`, whose
    // readers are resolved from the same ACL. This is the own-space rule
    // proposed in https://github.com/commonfabric/specs/pull/71; its gap from
    // the pinned specification is recorded in the CFC enforcement matrix.
    // Bound instances do not gain that clause, even when the serving
    // context cannot identify their principal.
    //
    // A `user` or `session` document is one principal's instance, and
    // `User(<that principal>)` joins the space's clause there: they are the
    // instance's whole audience (`scopedResidencyPrincipal` names them). A
    // `PersonalSpace` label whose owner is that principal fits the clause, in
    // plaintext or as the owner's `{digestOf}` commitment, because
    // `clauseSubsumes` reads a personal space's owner as one of its readers.
    // So an instance holds its own user's personal data, and a personal
    // space owned by anyone else still misfits it.
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/68
    // TODO(mathpirate): The `User` clause admits more than §8.12.4 states at
    // the pinned specs commit, and runs by default rather than behind a dial,
    // on the CFC owner's ruling for this case. Remove this marker once the pin
    // holds that ruling.
    const residencyCeiling = residencyCeilingOf(tx, space, scope);
    // Whole-value write destinations stamped as written
    // (`assertedValueRootPaths`). They join the written prefixes here, so the
    // per-value entries beneath them are replaced and the attribution of any
    // stamp overlapping them is withdrawn, as for a write of the whole value.
    // They are not written paths for the re-creation probe: the diff's own
    // writes beneath them are, with the before-values that probe needs.
    let rootCeilings:
      | { paths: (readonly string[])[]; index: PathIndex }
      | undefined;
    const assertedRoots = flowPersist && flowTransformedBy.length > 0 &&
        flowWrittenPaths.length > 0
      ? assertedValueRootPaths(
        tx,
        { space, id, scope },
        flowWrittenPaths,
        (root) => {
          if (flowConfidentiality.length === 0) return true;
          // The declared entries this write re-mints and those the document
          // already stores: a ceiling beneath the root need not apply to any
          // path this transaction wrote. Indexed once per document, so each
          // measured path resolves by walking its own segments.
          rootCeilings ??= (() => {
            const entries = [
              ...persistedLabelEntries,
              ...(existing?.labelMap.entries ?? []),
            ].filter((entry) =>
              (entry.origin === undefined || entry.origin === "declared") &&
              readConsumesEntry("value", entry)
            );
            return {
              paths: entries.map((entry) =>
                canonicalizeLogicalPath(entry.path)
              ),
              index: pathIndexOf(entries),
            };
          })();
          const { paths, index } = rootCeilings;
          const measured = new Map<string, readonly string[]>([
            [pathKey(root), root],
          ]);
          for (const path of paths) {
            if (path.length > root.length && isPrefix(root, path)) {
              measured.set(pathKey(path), path);
            }
          }
          return [...measured.values()].every((path) =>
            atomsOutsideCeiling(flowConfidentiality, [
              ...(labelForEntriesAtPath(indexedEntriesAt(index, path), path)
                ?.confidentiality ?? []) as readonly CfcConfClause[],
              ...residencyCeiling,
            ]).length === 0
          );
        },
        flowPreviousPresence,
      )
      : [];
    for (const root of assertedRoots) flowWrittenPrefixes.add(root);
    let flowCleared = false;
    let remintCleared = false;
    let linkCleared = false;
    // Stage B: stored label-metadata templates this persist drops (they are
    // re-derived from the FINAL payload entry set below). Tracked so a
    // TEMPLATE-ONLY stale envelope — a mixed-version writer cleared the
    // payload entries while carrying the unknown-origin templates forward —
    // heals: dropping them counts as a clear, so an empty final label map
    // is WRITTEN rather than short-circuited into keeping the stale bytes
    // (cubic P2 on the Stage B PR). When the final entries are non-empty
    // the flag is inert — the SC-11 canonical comparison decides as usual.
    let droppedLabelMetadataTemplates = false;
    // SC-4 (C3, disciplines settled with the spec 2026-07-06 — freeze-at-
    // creation, specs branch cfc/existence-freeze-at-creation): existence
    // never shrinks, but it does not grow either. When a clear drops a
    // DERIVED entry under a written path, its confidentiality is collected
    // here and folded into the written path's `observes:"shape"` entry —
    // the departed subtree's existence history. MEMBERSHIP stamps
    // (`origin:"structure"`, `observes:"enumerate"`) are exempt:
    // §8.12.8's replace-on-overwrite is normative for recomputed
    // membership, and pooling them re-imports the label creep it rejects.
    // Frozen existence entries (`origin:"structure"`, `observes:"shape"`)
    // are never cleared at all (handled before the clears below). Legacy
    // covering structure entries (pre-C2: membership and existence
    // conflated) still pool once — the migration freeze absorbs them into
    // the container's frozen existence entry, conservatively. Link entries
    // are excluded: they label the pointer, and folding them into content
    // shape would re-smear the pointer/content split.
    const clearedExistence: Array<{
      path: readonly string[];
      confidentiality: readonly CfcConfClause[];
    }> = [];
    // Only pre-class LEGACY entries (no `observes`) pool: they conflated
    // existence with content/membership, and the one-time migration absorb
    // below freezes their accumulated confidentiality into the path's
    // shape entry. Post-C2 entries never pool — value/enumerate replace,
    // shape freezes.
    const poolsExistence = (entry: LabelMapEntry): boolean =>
      entry.observes === undefined &&
      (entry.origin === "derived" || entry.origin === "structure");
    // §8.12.8 re-mint-on-recreation: delete + re-create is a FRESH creation
    // event — the frozen existence entry does not survive it, and carrying
    // the stale creation join would UNDERSTATE the re-created path's
    // existence channel (the direction the spec forbids; the deletion arm
    // alone merely over-taints, the fail-safe direction). A path was
    // re-created by this transaction when some recorded write covering it
    // shows the per-path TRANSITION absent-before → present-after: recorded
    // writes land at the deepest still-existing ancestor (the
    // materialization point), so a deep write into a deleted subtree
    // reports there and the relative probes recover the transition at the
    // entry's own path. Absent-before alone is not enough — a covering
    // overwrite that still omits the path leaves it deleted, which is the
    // deletion arm (the frozen entry stays, over-tainting until a
    // re-creation).
    //
    // Presence is distinct from value (the storage patch layer's contract:
    // a slot HOLDING `undefined` is present), so the probes walk own-key
    // presence rather than compare values to `undefined` — treating an
    // undefined-valued slot as absent would misread an ordinary overwrite
    // of it as a re-creation and REPLACE the frozen entry at the
    // overwriting join, an under-taint (cubic/codex review on this PR).
    // At the recorded path itself (empty relative path) the walk cannot
    // decide, so the write detail's `previousPresent` flag does — with
    // `previousValue` definedness as the fallback for transactions that
    // do not provide the flag (the journal-derived details). Residual on
    // the POST side only: an explicit-`undefined` WRITE at an
    // exactly-recorded deleted path still reads absent-after (the detail
    // has no value-presence flag), so the stale entry carries — the
    // pre-fix direction, not a new under-taint.
    const presentAtPath = (
      base: unknown,
      path: readonly string[],
    ): boolean => {
      let current: unknown = base;
      for (const key of path) {
        if (
          (Array.isArray(current) || isObjectOrArray(current)) &&
          Object.hasOwn(current as object, key)
        ) {
          current = (current as Record<string, unknown>)[key];
        } else {
          return false;
        }
      }
      return path.length > 0 || current !== undefined;
    };
    const recreatedExistencePaths: (readonly string[])[] = [];
    const recreatedAt = (entryPath: readonly string[]): boolean =>
      flowWrittenPaths.some((written) => {
        if (!isPrefix(written, entryPath)) {
          return false;
        }
        const rel = entryPath.slice(written.length);
        const writtenKey = pathKey(written);
        const presentBefore = rel.length === 0
          ? flowPreviousPresence?.get(writtenKey) ?? false
          : presentAtPath(flowPreviousValues?.get(writtenKey), rel);
        if (presentBefore) {
          return false;
        }
        return presentAtPath(flowWrittenValues?.get(writtenKey), rel);
      });
    // A `TransformedBy` atom on a flow stamp names the function that computed
    // what the stamp labels, and holds only while nothing else writes there.
    // A write at, above, or below a carried stamp's path (for a `*` template,
    // its container's) changes what the stamp labels, so the carried stamp
    // keeps only the `TransformedBy` atoms this transaction's join carries as
    // well: attribution meets across the writers of a path. Membership stamps
    // survive a slot write that adds a key, which is what makes this
    // necessary rather than merely tidy.
    const carriedStampLabel = (
      entry: LabelMapEntry,
      entryPath: readonly string[],
    ): IFCLabel => {
      const integrity = entry.label.integrity;
      if (
        !flowPersist ||
        (entry.origin !== "derived" && entry.origin !== "structure") ||
        integrity === undefined || !integrity.some(isTransformedByAtom)
      ) {
        return entry.label;
      }
      if (
        !flowWrittenPrefixes.overlaps(
          transformedByProbePath({ origin: entry.origin, path: entryPath }),
        )
      ) {
        return entry.label;
      }
      const kept = integrity.filter((atom) =>
        !isTransformedByAtom(atom) ||
        flowTransformedBy.some((minted) => deepEqual(minted, atom))
      );
      const { integrity: _dropped, ...rest } = entry.label;
      return kept.length > 0 ? { ...rest, integrity: kept } : rest;
    };
    // Label-metadata population templates (template-population Stage B,
    // spec §4.6.4.2) are a pure function of the payload entries in this same
    // envelope: never carried forward — re-derived below from the FINAL
    // payload entry set, so they replace on overwrite and clear with the
    // entries they describe by construction (and a stale template left by a
    // mixed-version writer heals on the next persist here).
    droppedLabelMetadataTemplates =
      (existing?.labelMap.documentEntries?.length ?? 0) > 0;
    // What decides whether the envelope written below says where its
    // writers' stamps sit (`CfcStampPlacement`): the stamps carried over from
    // an envelope that did not say it, and whether this transaction stamps a
    // slot beside a reference it anchored there.
    const carriedUnplacedStampPaths: (readonly string[])[] = [];
    let placesSlotStamp = false;
    // Where the per-value entries beneath the elements of an array this
    // transaction rewrote go: each follows the element it labels.
    const elementPlacement = flowPersist && flowTarget !== undefined &&
        existing !== undefined
      ? elementEntryPlacements(
        tx,
        { space, id, scope },
        flowTarget,
        flowWrittenPrefixes,
        existing.labelMap.entries,
      )
      : undefined;
    for (const entry of existing?.labelMap.entries ?? []) {
      const entryPath = canonicalizeLogicalPath(entry.path);
      const key = pathKey(entryPath);
      // Minted entries are reconciled as a set, below, against what this
      // transaction wrote.
      if (entry.origin === MINTED_ORIGIN) continue;
      // RUNTIME-MINTED shape-class (existence) entries survive every
      // overwrite of a still-existing path (freeze-at-creation): not the
      // flow-clear, not a link write replacing the slot, not a declared
      // re-mint. Origin-scoped to derived/structure: a DECLARED
      // observes:"shape" entry is policy, not measurement — it keeps the
      // declared component's own discipline (grow-only re-mint through
      // the schema walk) and must not be captured by the freeze carry
      // (review on this PR). `*`-path TEMPLATES are excluded too: the
      // shape-class membership template records CURRENT shape under
      // replace-from-criteria (template-population §3.1/§3.2), so
      // freezing it here would both unhinge it from the criteria and
      // accumulate stale J forever through the coalesce join.
      // RE-CREATION does not carry (§8.12.8, normative): a frozen entry
      // on a path this transaction deleted-and-re-created (`recreatedAt`
      // above) records a destroyed incarnation — the entry falls through
      // to the flow-clear (shape-class entries never pool) and a
      // replacement mints below at this attempt's join, REPLACING the
      // stale one. Known residual: deletion itself leaves the frozen
      // entry in place until a re-creation (over-taint, the fail-safe
      // direction).
      if (
        (entry.origin === "derived" || entry.origin === "structure") &&
        entry.observes === "shape" &&
        !isRuntimeMintedTemplate({ origin: entry.origin, path: entryPath })
      ) {
        if (recreatedAt(entryPath)) {
          recreatedExistencePaths.push(entryPath);
        } else {
          persistedLabelEntries.push({
            path: entryPath,
            label: cloneLabel(carriedStampLabel(entry, entryPath)),
            ...(entry.origin !== undefined ? { origin: entry.origin } : {}),
            observes: "shape",
          });
          continue;
        }
      }
      // An entry beneath an element that moved goes with it, and one beneath
      // an element the write removed goes with that (`elementEntryPlacements`).
      // A moved entry is carried as an untouched path's is, at its new path;
      // the index it leaves takes the entries of whichever element moved
      // there, or the paths the diff wrote there are cleared as usual.
      const placement = elementPlacement !== undefined &&
          isPerValueElementEntry(entry)
        ? elementPlacement(entryPath)
        : { kind: "kept" as const };
      if (placement.kind !== "kept") {
        flowCleared = true;
        if (placement.kind === "moved") {
          const movedLabel = carriedStampLabel(entry, placement.path);
          if (
            existing?.stampPlacement !== "committed" &&
            isWriterStamp({ ...entry, label: movedLabel })
          ) {
            carriedUnplacedStampPaths.push(placement.path);
          }
          if (hasLabelValues(movedLabel)) {
            persistedLabelEntries.push({
              path: [...placement.path],
              label: cloneLabel(movedLabel),
              ...(entry.origin !== undefined ? { origin: entry.origin } : {}),
              ...(entry.observes !== undefined
                ? { observes: entry.observes }
                : {}),
            });
          }
        } else if (
          poolsExistence(entry) &&
          (entry.label.confidentiality?.length ?? 0) > 0
        ) {
          clearedExistence.push({
            path: entryPath,
            confidentiality: entry.label.confidentiality!,
          });
        }
        continue;
      }
      // A declared entry minted at a slot labels the position, not the
      // pointer the slot holds, so a link-origin entry there stays until its
      // own pointer is replaced (`linkEntrySuperseded` below).
      if (
        (entry.origin !== "link" &&
          (persistedLabelEntryKeys.has(key) ||
            remintedDeclaredPaths.has(key))) ||
        currentLinkWritePaths.has(key)
      ) {
        if (
          remintedDeclaredPaths.has(key) &&
          !persistedLabelEntryKeys.has(key)
        ) {
          remintCleared = true;
        }
        // A link-origin entry at a slot this transaction writes a link to
        // labels the pointer that stood there; the link written now mints
        // its own entry below, or none, so the envelope changes either way.
        if (entry.origin === "link") {
          linkCleared = true;
        }
        // A link write replacing a previously content-labeled path — or a
        // declared entry re-minting at the same path — drops the old
        // derived entries here, through a different skip than the
        // flow-clear below; their existence history still folds into the
        // SC-4 pool like any other clear.
        if (
          flowPersist &&
          poolsExistence(entry) &&
          (entry.label.confidentiality?.length ?? 0) > 0
        ) {
          clearedExistence.push({
            path: entryPath,
            confidentiality: entry.label.confidentiality!,
          });
        }
        continue;
      }
      // A fresh ingest re-mints the ExternalIngest mark for this doc below, so
      // never carry the prior one forward — its payload digest is stale. The
      // anchor is an ancestor of the element-wise-diffed writes, so the
      // flow-style "written path covers entry" clear never fires for it;
      // drop it by origin instead.
      if (isIngestTarget && entry.origin === "external-ingest") {
        continue;
      }
      // A link-origin entry labels the pointer its slot held: a label of the
      // element there rather than of the position. A payload write that
      // replaced that pointer takes the entry with it whatever the flow-label
      // mode (`linkEntryPointerReplaced`), so a rewritten list keeps no
      // position carrying the labels of an element that has left it. The
      // link write storing the element now at the position mints that
      // element's own entries below, so an element keeps its labels at every
      // position it moves to.
      if (
        entry.origin === "link" &&
        linkEntrySuperseded(
          tx,
          valueTarget,
          entryPath,
          currentLinkInputs,
        )
      ) {
        linkCleared = true;
        continue;
      }
      // Per-value components track the current value: a write at-or-above
      // them replaced that value, so stale derived/structure entries under
      // any written path are dropped (fresh ones for this tx are appended
      // below). Declared and legacy entries are never cleared here, and
      // link-origin entries are cleared above.
      //
      // `*`-path templates clear only under a write that covers their
      // CONTAINER (template-population §3.1 "cleared on covering writes"):
      // `isPrefix`'s bidirectional wildcard would let a bare SLOT write
      // (["1"]) "cover" the ["*"] template — but a slot write replaces one
      // child, not the membership, and clearing there (with no re-mint;
      // slot writes stamp nothing) would open an unlabeled window until
      // the next declared reconcile. The container-anchored enumerate
      // stamp survives slot writes for exactly the same reason (exact-path
      // never matches a deeper write), so the twins match its discipline.
      const clearProbePath = isRuntimeMintedTemplate({
          origin: entry.origin,
          path: entryPath,
        }) && entryPath[entryPath.length - 1] === "*"
        ? entryPath.slice(0, -1)
        : entryPath;
      // SPEC-PENDING https://github.com/commonfabric/specs/pull/98
      // A restated data root replaces the derived value entries at and below
      // it (`restatedDataRoot`); its existence entry was carried above.
      if (
        flowPersist &&
        (entry.origin === "derived" || entry.origin === "structure") &&
        (flowWrittenPrefixes.hasPrefixOf(clearProbePath) ||
          (restatedDataRoot && entry.origin === "derived" &&
            entry.observes !== "shape"))
      ) {
        flowCleared = true;
        if (
          poolsExistence(entry) &&
          (entry.label.confidentiality?.length ?? 0) > 0
        ) {
          clearedExistence.push({
            path: entryPath,
            confidentiality: entry.label.confidentiality!,
          });
        }
        continue;
      }
      const schemaEntry = mergedSchemaEntrySchemas.get(key);
      const carriedLabel = carriedStampLabel(entry, entryPath);
      if (
        existing?.stampPlacement !== "committed" &&
        isWriterStamp({ ...entry, label: carriedLabel })
      ) {
        carriedUnplacedStampPaths.push(entryPath);
      }
      if (
        hasLabelValues(carriedLabel) ||
        (schemaEntry !== undefined && hasPersistedPolicyClaim(schemaEntry))
      ) {
        // Carry-forward of an untouched path preserves the entry's
        // component and consumption class (legacy entries stay legacy;
        // covering entries stay covering).
        persistedLabelEntries.push({
          path: entryPath,
          label: cloneLabel(carriedLabel),
          ...(entry.origin !== undefined ? { origin: entry.origin } : {}),
          ...(entry.observes !== undefined ? { observes: entry.observes } : {}),
        });
      }
    }
    for (const input of linkWriteInputs) {
      const result = yield* linkLabels.persisted(input);
      for (const reason of result.reasons) reasons.push(reason);
      // Every attempted link is checked; only the final reference contributes
      // labels to the value this transaction stores at the slot.
      if (!currentLinkWriteInputs.has(input)) continue;
      const slotPath = canonicalizeLogicalPath(input.target.path);
      for (const entry of result.entries) {
        const persisted: LabelMapEntry = {
          path: [...slotPath, ...entry.path],
          label: entry.label,
          origin: "link",
        };
        if (input.source.space !== space) crossSpaceEligible?.add(persisted);
        persistedLabelEntries.push(persisted);
      }
      // The creating attempt's join is part of the reference's own
      // restriction (CFC §8.2.3): which reference the slot holds was decided
      // under everything the attempt observed. Where flow labels persist, the
      // join's confidentiality is stamped at the slot as a pointer-class
      // structure entry of its own, beside the link entry that holds what
      // the reference declares and carries: the two are read alike, by a
      // probe of the slot, and stay apart because the stamp is what the
      // attempt derived, which label metadata introspection may observe,
      // while the link entry is authored. A slot of a container this
      // transaction stamps as a whole, a coordinator's declared container or
      // a pure-link structure it wrote, is left to that container's `*`
      // template, which carries the same join to every child. The flow
      // stage leaves recorded link slots to this.
      if (
        flowPersist && flowConfidentiality.length > 0 &&
        !(slotPath.length > 0 &&
          ownRestamps.get(key)?.has(pathKey(slotPath.slice(0, -1))))
      ) {
        persistedLabelEntries.push(markFlowStampEntry({
          path: [...slotPath],
          label: { confidentiality: [...flowConfidentiality] },
          origin: "structure",
          observes: "followRef",
        }));
      }
    }

    if (flowPersist && (flowHasLabels || clearedExistence.length > 0)) {
      // Attach the per-tx join at each written path. Within one tx every
      // write carries the same join, so deeper written paths are redundant
      // with a shallower written ancestor and are collapsed away (§4.6.4
      // operational guidance). Last-write-wins per path is trivially
      // satisfied for the same reason.
      //
      // A written reference is a selection made under what the attempt
      // observed (CFC §8.2.3), so the join's confidentiality reaches its
      // slot on the pointer-class stamp the link loop above mints beside
      // the link entry, or on the `*` template of the container it sits in.
      // The join's integrity stays off the slot: it certifies what the attempt
      // computed, not what its pointer reaches (§3.7.2). A routing
      // transaction that observed nothing but its own wiring, as the list
      // builtins' coordinators do under the machinery marker, has an empty
      // join to leave.
      //
      // Pure-link-structure writes split per the pointer/content rule:
      // the slots take the `*` templates minted below rather than a
      // covering stamp, and the container SHAPE (which slots exist — a
      // filter's membership decision, §8.5.6.1/SC-7) was computed by this
      // tx, so each container node gets an exact-path `structure` stamp
      // with J. Shape observers (reading the container itself, length,
      // enumeration) join it; slot pointer reads below it don't.
      const seenFlowPaths = new Set<string>();
      const derivedStampPaths: (readonly string[])[] = [];
      const structureStampPaths: (readonly string[])[] = [];
      const seenStructurePaths = new Set<string>();
      for (const path of flowWrittenPaths) {
        const flowKey = pathKey(path);
        if (seenFlowPaths.has(flowKey)) {
          continue;
        }
        seenFlowPaths.add(flowKey);
        // A recorded link write carries the join at its slot, above.
        if (currentLinkWritePaths.has(flowKey)) {
          continue;
        }
        const written = flowWrittenValues?.get(flowKey);
        if (isPureLinkStructure(written)) {
          // A restated result wiring is written at its root beside the slots
          // its setup wrote, so a container can arrive twice.
          const containers: (readonly string[])[] = [];
          pureLinkContainerPaths(written, path, containers);
          for (const container of containers) {
            const containerKey = pathKey(container);
            if (seenStructurePaths.has(containerKey)) continue;
            seenStructurePaths.add(containerKey);
            structureStampPaths.push(container);
          }
          continue;
        }
        derivedStampPaths.push(path);
      }
      // H4 writer-fit (SC-18b, §8.12.4 `canWrite`): the per-tx join landing
      // below as this target's `derived` value component is the measurement
      // of the written value's actual taint, and canWrite demands it fit the
      // target's write ceiling at each path where it lands — the store's
      // DECLARED policy component joined with `residencyCeiling`. The
      // policy component is the declared + legacy entries only — link/
      // derived/structure entries are per-value data components (§8.12.8),
      // not store policy — and of those, only the entries a VALUE read
      // consumes (C0 §4 class selection: covering/value/shape/enumerate; a
      // declared `observes:"followRef"` entry is pointer policy that value
      // readers never consume, so it must not admit a value write — bot
      // review on this PR). Resolution is the same per-component
      // longest-prefix rule reads use, so the fit test measures exactly the
      // declared floor a value reader of the path is tainted with. Only the
      // CURRENT join is measured: shape/existence atoms are historical
      // (SC-4 freeze-at-creation) and measuring them would permanently
      // misfit clean overwrites of a store created under taint.
      // A schema declaring a covering policy in this same tx passes by
      // construction — §8.12.5's monotone-safe upgrade route; the other outs
      // are writing to a fitting store, writing to a store whose space the
      // clause already names or to a scoped instance of the principal it
      // names, and not writing. Link-covered writes carry per-slot link
      // labels instead of the join and are outside this v1 check, as is the
      // pure-link-structure shape channel.
      // Whether an alternative names a CONTAINER audience — the readers of
      // some space, resolved from that space's ACL — other than this
      // document's own. `PersonalSpace(owner)` is the second spelling
      // (§4.9.4 calls the two forms "the two `Space(...)` atoms"), and its
      // space is the owner's: §3.6.4 makes that principal its sole owner,
      // and the space's id is that principal. A person-audience clause is
      // not one of these: `User(alice)` is honored by the reader check
      // whoever holds the bytes, so it needs no replica set to agree. An
      // owner that crossed a space boundary arrives as its `{digestOf}`
      // commitment, which answers this equality question the same way
      // (§4.6.4.1).
      const namesAnotherSpace = (alternative: unknown): boolean => {
        if (!isObjectOrArray(alternative)) return false;
        const atom = alternative as {
          type?: unknown;
          id?: unknown;
          owner?: unknown;
        };
        if (atom.type === CFC_ATOM_TYPE.Space) return atom.id !== space;
        if (atom.type === CFC_ATOM_TYPE.PersonalSpace) {
          return !commitmentAwareEquals(atom.owner as FabricValue, space);
        }
        return false;
      };
      const declaredPolicyEntries = flowConfidentiality.length > 0
        ? persistedLabelEntries.filter(isDeclaredValuePolicyEntry)
        : [];
      // Whether runtime ownership can admit a misfit at a rung that would
      // reject. Lifetime enrollment and authenticated piece setup keep the
      // misfit solely in derived stamps.
      // `cfc-enforcement-matrix.md` §4 states the admission boundary; the
      // remaining conditions are checked below.
      //
      // The route ACTS on the runtime's claim rather than measuring it, which
      // is why the transaction answers only for markers that arrived carrying
      // the runtime's authorization. `recordCfcWritePolicyInput` is on the
      // public transaction interface, so an input's own fields say only what
      // its recorder wrote. The two sibling markers in this file
      // corroborate against transaction state instead, which suits a claim
      // about a write that has already happened; this one is a claim about
      // whose write it is.
      const runtimeOwnedStore = askRuntimeOwnership &&
        tx.isRuntimeOwnedStore(
          target.space,
          id,
          runtimeWritePolicyAuthorization,
        );
      // SC-4, freeze-at-creation form: a path's shape (existence) entry is
      // minted ONCE — at creation, or at the one-time migration of legacy
      // pre-class entries (whose accumulated confidentiality is absorbed
      // here, conservatively over-attributed to this first stamping) — and
      // is carried verbatim ever after. Consumed pool indices are tracked
      // so legacy conf not covered by a stamp still lands below.
      const attachedExistence = new Set<number>();
      // Clause-aware dedup: the fold is where STORED bytes (a peer may have
      // persisted {anyOf:["B","A"]}) meet this tx's normalized derivation
      // ({anyOf:["A","B"]}). uniqueCfcAtoms is deepEqual-based, so byte-
      // permuted forms of one clause would both survive — a doubled clause
      // list and one spurious envelope rewrite (the SC-11 churn class).
      // normalizeClause each clause first; non-clause atoms pass through.
      const foldedUnique = (atoms: readonly CfcConfClause[]): CfcConfClause[] =>
        uniqueCfcAtoms(
          atoms.map((atom) => normalizeClause(atom as CfcConfClause)),
        );
      const frozenConfidentialityFor = (
        path: readonly string[],
      ): CfcConfClause[] => {
        const atoms: CfcConfClause[] = [...flowConfidentiality];
        clearedExistence.forEach((cleared, index) => {
          if (isPrefix(path, cleared.path)) {
            attachedExistence.add(index);
            for (const atom of cleared.confidentiality) atoms.push(atom);
          }
        });
        return foldedUnique(atoms);
      };
      // §8.12.8 re-mint-on-recreation, mint half: each frozen entry the
      // carry refused (its path was deleted and re-created this tx) is
      // REPLACED at its own path with this attempt's join — placed at the
      // entry's path, not the recorded write's, because a covering write
      // may re-create a deeper path while still existing itself (its own
      // frozen entry carries, so no stamp-loop mint would land there).
      // Pushed before the stamp loops so their exact-path existence checks
      // see the replacement and do not double-mint. An empty join mints
      // nothing (confidentiality-only encoding): a cleanly re-created
      // path's existence is public, and pre-deletion observations stay
      // protected by the reads journaled while the path existed.
      for (const path of recreatedExistencePaths) {
        const replacement = frozenConfidentialityFor(path);
        if (replacement.length > 0) {
          persistedLabelEntries.push(markFlowStampEntry({
            path,
            label: { confidentiality: replacement },
            origin: "derived",
            observes: "shape",
          }));
        }
      }
      // (S16) A declared list-coordinator container re-derives its MEMBERSHIP
      // stamp (origin structure, observes enumerate — replace-from-criteria,
      // §8.12.8-normative per #4546) from J this reconcile even with no value
      // write: drop the carried-forward enumerate entry at the exact container
      // path and re-stamp it below with the current J. The `*`-child class
      // templates minted beside it (template-population §3.1) follow the same
      // replace-from-criteria discipline, so the carried template twins at
      // [...container, "*"] are dropped and re-minted too — leaving them would
      // coalesce-JOIN with the fresh mints and accumulate stale J forever.
      // The frozen existence entry (observes shape, concrete path) and legacy
      // covering entries are left in place — deleting the frozen entry would
      // make the stamp loop re-mint it from the CURRENT join, silently
      // unfreezing it; legacy entries await the write-path migration absorb.
      const structureContainerPath = structureContainerPaths.get(key);
      if (structureContainerPath !== undefined) {
        const containerPathKey = pathKey(structureContainerPath);
        const containerTemplateKey = pathKey([
          ...structureContainerPath,
          "*",
        ]);
        let kept = 0;
        for (const candidateEntry of persistedLabelEntries) {
          if (
            candidateEntry.origin === "structure" &&
            ((candidateEntry.observes === "enumerate" &&
              pathKey(candidateEntry.path) === containerPathKey) ||
              pathKey(candidateEntry.path) === containerTemplateKey)
          ) {
            continue;
          }
          persistedLabelEntries[kept++] = candidateEntry;
        }
        persistedLabelEntries.length = kept;
        if (
          !structureStampPaths.some((p) => pathKey(p) === containerPathKey)
        ) {
          structureStampPaths.push(structureContainerPath);
        }
      }
      // Each path a read was declared onward to lands here: its MEMBERSHIP
      // stamp is replaced from this attempt's join and what went onward,
      // whether or not the path itself was written (an incremental
      // reconcile writes slots, never the root), so a row whose label
      // arrives later reaches the container's membership. Its slot
      // templates are the root write's, as before: a coordinator's later
      // reconciles read their own children through the plumbing, and a
      // template re-minted from that join would carry every child's label
      // onto every slot.
      const onwardStampPaths: (readonly string[])[] = [];
      for (const onward of flowJoin.declaredOnwardAt.values()) {
        if (targetKey(onward.target) !== key) continue;
        const onwardPath = canonicalizeLogicalPath(onward.target.path);
        const onwardPathKey = pathKey(onwardPath);
        let kept = 0;
        for (const candidateEntry of persistedLabelEntries) {
          if (
            candidateEntry.origin === "structure" &&
            candidateEntry.observes === "enumerate" &&
            pathKey(candidateEntry.path) === onwardPathKey
          ) {
            continue;
          }
          persistedLabelEntries[kept++] = candidateEntry;
        }
        persistedLabelEntries.length = kept;
        if (!structureStampPaths.some((p) => pathKey(p) === onwardPathKey)) {
          onwardStampPaths.push(onwardPath);
        }
      }
      // Writer-fit measures the documents a schema could have declared a
      // policy on, which leaves out two id classes and a document the runtime
      // marked as undeclarable alike (`isDeclarablePolicyStore`). The
      // measurement is skipped on each at every rung, so none raises a
      // strict reject nor a persist-and-flag diagnostic. A skipped document
      // stays a flow stamp target in the loop below, so the join still lands
      // on it as the `derived` component.
      if (flowConfidentiality.length > 0) {
        // The other arm of the declarability question, asked per target the
        // way the id classes are: whether the runtime named this document as
        // one no schema declares a policy on. Marked as the write was made,
        // on this transaction, which is the only one that measures it.
        const markedUndeclarable = tx.isUndeclarablePolicyStore(
          target.space,
          id,
          runtimeWritePolicyAuthorization,
        );
        const measuredPaths =
          isDeclarablePolicyStore(id, flowJoinIsLocal, markedUndeclarable)
            ? derivedStampPaths
            : [];
        const measuredPrefixes = new PathPrefixIndex();
        for (const path of measuredPaths) measuredPrefixes.add(path);
        // SC-18c error contract: a stable reason naming the rule, the target
        // path, and the offending clause(s), so a flag names exactly what
        // the store would need to declare or the write would need to drop.
        const noteMisfit = (
          path: readonly string[],
          offending: readonly unknown[],
          rule: string,
        ): void => {
          const offendingAtoms = offending.map(renderCfcAtom);
          const misfit =
            `writer-fit confidentiality misfit for ${id} at /${
              path.join("/")
            } (${rule}): ` + offendingAtoms.join(", ");
          if (writerFitRejects) {
            tx.recordCfcRefusalDetail?.({
              gate: "writer-fit",
              target: {
                space: target.space,
                id,
                scope: target.scope,
                path: [...path],
              } as CfcAddress,
              offendingAtoms,
              ...describeRefusalInputs(offending, refusalSources()),
              reason: misfit,
            });
            reasons.push(verdictReason(misfit));
          } else {
            tx.noteCfcDiagnostic(`writer-fit(persist-and-flag): ${misfit}`);
          }
        };
        for (const path of measuredPaths) {
          // Deeper paths are covered by the write at a measured ancestor.
          if (
            path.length > 0 && measuredPrefixes.hasPrefixOf(path.slice(0, -1))
          ) {
            continue;
          }
          // Absent declared entries resolve to the EMPTY ceiling ("public
          // store"), never the undefined "no ceiling" — a tainted write to
          // an undeclared store is the canonical misfit, and fitting it
          // by default would hollow the rule out. The residency clause is
          // then the whole ceiling, so only the target's own space audience
          // fits, or a scoped instance's own principal. Clause membership is
          // the shared subsumption predicate of the egress/observation
          // gates, so writer-fit cannot drift from what a ceiling admits —
          // and the ungrantable read-failed marker
          // stays outside every ceiling, the residency clause included (a
          // poisoned measurement never proves fit).
          const declaredCeiling =
            labelForEntriesAtPath(declaredPolicyEntries, path)
              ?.confidentiality ?? [];
          const offending = atomsOutsideCeiling(
            flowConfidentiality,
            [
              ...declaredCeiling as readonly CfcConfClause[],
              ...residencyCeiling,
            ],
          );
          if (
            offending.length > 0 && runtimeOwnedStore &&
            // A schema that declares at this exact path owns the store's
            // policy there; widening it from the join would make the walk's
            // own re-mint non-monotone on the next write and brick the path
            // under the declared-monotonicity gate. That store's route 2 is
            // the author's, in the schema.
            !remintedDeclaredPaths.has(pathKey(path)) &&
            // The read-failed marker is ungrantable: a measurement the
            // runtime could not take proves nothing about the audience, so
            // it is outside every ceiling including one that names it.
            // Declaring it would both admit a poisoned measurement and
            // write a clause no reader can ever satisfy.
            !offending.some(clauseBearsReadFailedMarker) &&
            // A container clause is honored by a replica set, not by a
            // reader check: §4.9.3 resolves it against that space's ACL,
            // the document that also decides who holds the bytes. A store
            // in THIS space cannot keep a promise made to another space's
            // readers, which is why residency admits a clause naming another
            // space only in its `PersonalSpace(owner)` spelling, and only
            // into a scoped instance of that owner; another space's `Space`
            // atom stays refused. Declaring a foreign one would put the
            // bytes in front of this space's members under a promise made to
            // somebody else's, so the route leaves that write to the refusal
            // below.
            // A clause residency admits is not reachable here: residency
            // covers it, so it is never offending.
            !offending.some((clause) =>
              clauseAlternatives(clause as CfcConfClause).some(
                namesAnotherSpace,
              )
            )
          ) {
            const derivedOnly = tx.usesDerivedRuntimeOwnedStoreLabels(
              target.space,
              id,
              runtimeWritePolicyAuthorization,
            );
            // A live enrollment or a piece setup claim keeps this attempt's
            // misfit solely in the derived stamps below:
            // https://github.com/commonfabric/specs/pull/78
            // A generic transaction-only marker can describe a handoff to
            // authored clients, including an AgentRun record or an anchored child;
            // retain its declaration until those lifecycles are covered.
            if (!derivedOnly) {
              persistedLabelEntries.push(markFlowStampEntry({
                path,
                label: {
                  confidentiality: foldedUnique([
                    ...declaredCeiling as readonly CfcConfClause[],
                    ...offending as readonly CfcConfClause[],
                  ]),
                },
                origin: "declared",
              }));
            }
            tx.noteCfcDiagnostic(
              `writer-fit(runtime-owned-store-${
                derivedOnly ? "derived" : "declared"
              }): ${id} at /${path.join("/")} (§8.12.5): ${
                offending.map(renderCfcAtom).join(", ")
              }`,
            );
            continue;
          }
          if (offending.length > 0) {
            // What the store would need to declare (§8.12.5).
            noteMisfit(path, offending, "canWrite, §8.12.4");
          }
        }
      }
      // Whole-value destinations stamp after the writer-fit measurement,
      // which `assertedValueRootPaths` already answered for them.
      // A destination the diff wrote empty first was classified by that
      // write as pure link structure; its whole value is not, so it stamps
      // here all the same, and the membership stamps beneath it give way.
      const derivedStampKeys = new Set(derivedStampPaths.map(pathKey));
      // The roots that are slots holding a reference anchoring stored for
      // this writer: a stamp at one sits beside the reference its attempt
      // placed.
      const anchoredSlots = assertedRoots.length === 0
        ? undefined
        : recordedReferences(tx, { space, id, scope });
      for (const root of assertedRoots) {
        if (derivedStampKeys.has(pathKey(root))) continue;
        derivedStampKeys.add(pathKey(root));
        derivedStampPaths.push(root);
      }
      const derivedPrefixes = new PathPrefixIndex();
      for (const path of derivedStampPaths) derivedPrefixes.add(path);
      const frozenShapePaths = new Set(
        persistedLabelEntries.filter((entry) =>
          (entry.origin === "derived" || entry.origin === "structure") &&
          entry.observes === "shape"
        ).map((entry) => pathKey(entry.path)),
      );
      for (const path of derivedStampPaths) {
        // Deeper stamped paths are redundant with a stamped ancestor; only
        // collapse against paths that actually receive a covering entry.
        if (
          path.length > 0 && derivedPrefixes.hasPrefixOf(path.slice(0, -1))
        ) {
          continue;
        }
        // C2 persist split (C0 §5/§8): the per-tx join lands as two
        // per-class entries instead of one covering entry. The `value`
        // entry carries the full J and keeps §8.12.8 replace-on-overwrite;
        // the `shape` (existence) entry carries confidentiality only —
        // existence is a confidentiality channel (SC-4: "this path was
        // once written"), and integrity there would be joined by the
        // grow-on-overwrite above, which for integrity claims is an
        // over-claim (integrity meets, never joins). A class-unaware
        // reader consuming both as covering entries sees today's label or
        // a wider one — additively safe, no dial (C0 §9).
        if (flowHasJoin) {
          const stamp = markFlowStampEntry({
            path,
            label: {
              ...(flowConfidentiality.length > 0
                ? { confidentiality: [...flowConfidentiality] }
                : {}),
              ...(flowIntegrity.length > 0
                ? { integrity: [...flowIntegrity] }
                : {}),
            },
            origin: "derived",
            observes: "value",
          });
          persistedLabelEntries.push(stamp);
          if (anchoredSlots?.has(pathKey(path)) && isWriterStamp(stamp)) {
            placesSlotStamp = true;
          }
        }
        // Freeze-at-creation: mint the existence entry only when the path
        // has none (creation / legacy migration); a carried frozen entry
        // pushed above wins — as does a re-creation replacement minted
        // above at the entry's own path — and later writes to a
        // still-existing path add no existence information (a writer
        // conditional on existence journals that observation itself,
        // §8.10.1/§8.9.2).
        // Only a runtime-minted existence entry suppresses the mint: a
        // DECLARED observes:"shape" entry is store policy for the shape
        // channel, not a record that creation happened — both coexist as
        // separate components (review on this PR).
        const hasShapeEntry = frozenShapePaths.has(pathKey(path));
        if (!hasShapeEntry) {
          const shapeConfidentiality = frozenConfidentialityFor(path);
          if (shapeConfidentiality.length > 0) {
            frozenShapePaths.add(pathKey(path));
            persistedLabelEntries.push(markFlowStampEntry({
              path,
              label: { confidentiality: shapeConfidentiality },
              origin: "derived",
              observes: "shape",
            }));
          }
        }
      }
      // SPEC-PENDING https://github.com/commonfabric/specs/pull/98
      // A restated data root's value entry is re-derived from the attempt's
      // join, as the setup's write of the root would set it (§8.9.1.3); the
      // stale ones, at and below the root, were cleared above. It is not
      // measured against the store, as the membership stamps are not, and
      // mints no existence entry.
      if (restatedDataRoot && flowHasJoin) {
        persistedLabelEntries.push(markFlowStampEntry({
          path: [],
          label: {
            ...(flowConfidentiality.length > 0
              ? { confidentiality: [...flowConfidentiality] }
              : {}),
            ...(flowIntegrity.length > 0
              ? { integrity: [...flowIntegrity] }
              : {}),
          },
          origin: "derived",
          observes: "value",
        }));
      }
      for (const path of onwardStampPaths) {
        const at = declaredOnwardKey({ ...targetFromKey(key), path });
        const onward = flowJoin.declaredOnwardAt.get(at)?.confidentiality ?? [];
        landedOnward.add(at);
        const membershipConfidentiality = uniqueCfcAtoms([
          ...flowConfidentiality,
          ...onward,
        ]);
        if (membershipConfidentiality.length > 0) {
          persistedLabelEntries.push(markFlowStampEntry({
            path,
            label: {
              confidentiality: [...membershipConfidentiality],
              ...(flowTransformedBy.length > 0
                ? { integrity: [...flowTransformedBy] }
                : {}),
            },
            origin: "structure",
            observes: "enumerate",
          }));
        }
      }
      // SPEC-PENDING https://github.com/commonfabric/specs/pull/88
      // A build-decided result wiring's membership carries what the
      // transaction had read when its setup began (§8.9.1.3), and no
      // `TransformedBy`: the runtime placed its
      // references, not the function the join would name. Its frozen
      // existence entry keeps the whole join, and so does a container a
      // coordinator declared here, whose membership its selection decided.
      const wiring = resultWirings.get(key);
      const wiringNarrowed = wiring?.buildDecided === true;
      const isDeclaredContainer = (path: readonly string[]) =>
        structureContainerPath !== undefined &&
        pathKey(structureContainerPath) === pathKey(path);
      const membershipJoinAt = (path: readonly string[]) =>
        wiring !== undefined && wiringNarrowed && !isDeclaredContainer(path)
          ? wiringConfidentiality(wiring.setupBegan)
          : flowConfidentiality;
      const membershipTransformedByAt = (path: readonly string[]) =>
        wiringNarrowed && !isDeclaredContainer(path) ? [] : flowTransformedBy;
      // A container this transaction reaches only by restating a result
      // wiring existed before it and was not written by it, so no existence
      // entry is minted there: one would record a creation this attempt did
      // not make.
      const restatedRoot = resultWirings.has(key) &&
        !(valueTarget?.paths.some((written) => written.length === 0) ?? false);
      const writtenHere = new PathPrefixIndex();
      for (const written of valueTarget?.paths ?? []) writtenHere.add(written);
      const reachedByRestatementAlone = (path: readonly string[]) =>
        restatedRoot && !writtenHere.hasPrefixOf(path) &&
        !isDeclaredContainer(path);
      for (const path of structureStampPaths) {
        const at = declaredOnwardKey({ ...targetFromKey(key), path });
        const membershipJoin = membershipJoinAt(path);
        const membershipTransformedBy = membershipTransformedByAt(path);
        // A covering derived stamp at-or-above already labels the shape;
        // structure stamps don't cover each other (exact-path semantics),
        // so they only collapse against derived ancestors-or-equal. A path a
        // read was declared onward to keeps its membership stamp: the
        // covering stamp carries the join, not what went onward.
        if (
          derivedPrefixes.hasPrefixOf(path) &&
          !flowJoin.declaredOnwardAt.has(at)
        ) {
          continue;
        }
        // C2: structure stamps state their class explicitly. Pre-C2
        // structure entries (absent `observes`) stay covering — unchanged
        // compat; the flow join is unaffected either way since value reads
        // consume the `shape` class too (C0 §4).
        // MEMBERSHIP stamp: the container's current selection, recomputed
        // from this attempt's journal — §8.12.8 replace-on-overwrite is
        // normative for it, so it carries the current J only, never the
        // pool. Labs-axis mapping note: the `observes` axis is read-op
        // shaped, so "enumerate" here approximates the spec's container-
        // level `iterate.{order,count}` classes. It carries J's
        // confidentiality and, when the flow stage minted one, J's
        // `TransformedBy`, so a reader of the node has the derivation
        // evidence an exchange rule matches (`carriedStampLabel` withdraws
        // it once another writer touches the container).
        // What a read declared onward onto this container consumed at its
        // own path lands here, on the membership alone: a coordinator's
        // list read sends its list's membership label to its container
        // (`declaredOnwardRead`), replaced from the join each reconcile
        // like the rest of the stamp. The per-item part of that read is in
        // J already, so the slot templates below need nothing of it.
        const onward = flowJoin.declaredOnwardAt.get(at)?.confidentiality ??
          [];
        landedOnward.add(at);
        const membershipConfidentiality = onward.length === 0
          ? membershipJoin
          : uniqueCfcAtoms([...membershipJoin, ...onward]);
        if (membershipConfidentiality.length > 0) {
          persistedLabelEntries.push(markFlowStampEntry({
            path,
            label: {
              confidentiality: [...membershipConfidentiality],
              ...(membershipTransformedBy.length > 0
                ? { integrity: [...membershipTransformedBy] }
                : {}),
            },
            origin: "structure",
            observes: "enumerate",
          }));
        }
        // `*`-child CLASS TEMPLATES (template-population §3.1, closing the
        // SC-4/SC-8 residuals): the same J, minted once per class at
        // [...container, "*"] — O(1) in the container's size where the
        // spec's per-child `shape` encoding (§8.5.6.1) needed O(n).
        //  - `shape`: a per-child existence probe ("is /items/3
        //    present?", §8.10.1.1) consumes the membership decision;
        //  - `value`: materializing the reference scalar at a slot
        //    (§4.6.3 ref-container rule) consumes it too;
        //  - `followRef`: a slot-pointer probe/deref consumes the
        //    assignment J — WHICH element the reader resolves through
        //    was decided by it (inv-9) — while `shape`/`value` templates
        //    stay out of probes (readConsumesEntry), keeping blind
        //    pass-through clean of content taint. All three carry ONLY
        //    the membership J's confidentiality, plus J's `TransformedBy`
        //    when the flow stage minted one (like the enumerate stamp),
        //    never the container's content label. They are minted only
        //    when J has confidentiality: an integrity-only join has
        //    nothing to release, so it leaves the container unstamped.
        // Same replace-from-criteria discipline as the enumerate stamp:
        // dropped + re-minted from the current J each reconcile, cleared
        // (never pooled — `poolsExistence` requires a class-less entry)
        // on covering writes.
        //
        // BOTH ROUTES mint (design §3.1): declared coordinator containers
        // (the S16 `recordCfcStructureContainer` hook — filter/flatMap
        // results, the §8.5.6.1/SC-7 membership subjects) and every
        // container node of a generic pure-link-structure value write.
        // Stage A shipped the declared route only, because generic mints
        // put templates on the runtime's own builder/coordination plumbing
        // (alias shells, internal arrays) and the op-instantiation
        // machinery's reads of those docs' child paths (slot scalars,
        // `length`) had no distinguishing journal shape — each reconcile's
        // J smeared into the next op's action chain (measured: the phase-B
        // pointwise map suite; the SC-8 remainder). Those wiring reads now
        // carry the `machineryRead` marker and skip template consumption
        // in `deriveFlowJoin` (they keep every other consumption), which
        // is what lets the generic route mint: a hand-built pure-link
        // container's membership/assignment J is consumable by genuine
        // application probes without feeding the runtime's own plumbing
        // traffic.
        if (
          flowHasLabels && membershipJoin.length > 0
        ) {
          frozenShapePaths.add(pathKey([...path, "*"]));
          tx.noteCfcPreparationWork?.("flowTemplateContainers");
          tx.noteCfcPreparationWork?.("flowTemplateEntriesMinted", 3);
          for (const observes of ["shape", "value", "followRef"] as const) {
            persistedLabelEntries.push(markFlowStampEntry({
              path: [...path, "*"],
              label: {
                confidentiality: [...membershipJoin],
                ...(membershipTransformedBy.length > 0
                  ? { integrity: [...membershipTransformedBy] }
                  : {}),
              },
              origin: "structure",
              observes,
            }));
          }
        }
        // FROZEN existence entry (freeze-at-creation, §8.12.8): minted
        // once — at the first labeled stamping of this container
        // (creation, or migration of pre-existing data, over-attributing
        // conservatively) — carrying the creating attempt's join plus any
        // cleared legacy covering structure confidentiality at-or-below
        // (the one-time migration absorb). Never grown, replaced only by
        // re-creation after deletion (a fresh creation event — the carry
        // refuses the stale entry and the replacement above re-mints at
        // this attempt's join); a carried entry above wins.
        const hasFrozenExistence = frozenShapePaths.has(pathKey(path));
        if (!hasFrozenExistence && !reachedByRestatementAlone(path)) {
          const frozen = frozenConfidentialityFor(path);
          if (frozen.length > 0) {
            frozenShapePaths.add(pathKey(path));
            persistedLabelEntries.push(markFlowStampEntry({
              path,
              label: { confidentiality: frozen },
              origin: "structure",
              observes: "shape",
            }));
          }
        }
      }
      // Legacy migration conf not absorbed by any stamp path (a link write
      // replaced the slot, a declared entry re-minted at the path, or the
      // tx had no label of its own): the shallowest written path covering
      // the cleared legacy entry — or, when none does (a declared re-mint
      // without a write there), the entry's own path — receives the frozen
      // shape entry so the existence history survives the migration. One that
      // a restated data root cleared, where no write covers it, takes the
      // legacy confidentiality alone: a restatement is not a creation, so the
      // restating attempt's join reaches no existence entry (§8.9.1.3).
      const leftoverByPath = new Map<
        string,
        { path: readonly string[]; atoms: CfcConfClause[] }
      >();
      clearedExistence.forEach((cleared, index) => {
        if (attachedExistence.has(index)) {
          return;
        }
        let shallowest: readonly string[] | undefined;
        for (const written of flowWrittenPaths) {
          if (
            isPrefix(written, cleared.path) &&
            (shallowest === undefined || written.length < shallowest.length)
          ) {
            shallowest = written;
          }
        }
        const anchor = shallowest ?? cleared.path;
        const key = pathKey(anchor);
        const bucket = leftoverByPath.get(key) ?? {
          path: anchor,
          atoms: restatedDataRoot && shallowest === undefined
            ? []
            : [...flowConfidentiality],
        };
        for (const atom of cleared.confidentiality) bucket.atoms.push(atom);
        leftoverByPath.set(key, bucket);
      });
      for (const bucket of leftoverByPath.values()) {
        persistedLabelEntries.push(markFlowStampEntry({
          path: canonicalizeLogicalPath(bucket.path),
          label: { confidentiality: foldedUnique(bucket.atoms) },
          origin: "derived",
          observes: "shape",
        }));
      }
    }

    // The stamps that land are reconciled with the ones the document stores.
    const storedMintedEntries = (existing?.labelMap.entries ?? [])
      .filter((entry) => entry.origin === MINTED_ORIGIN)
      .map((entry) => ({
        ...entry,
        path: canonicalizeLogicalPath(entry.path),
      }));
    const mintedEntries = reconcileMintedEntries({
      existing: storedMintedEntries,
      mints: mintsValueStamps ? valueStamps.filter((stamp) => stamp.lands) : [],
      changedPaths: valueTarget?.paths ?? [],
      attemptedPaths: writtenValuePaths,
      value: () =>
        tx.readValueOrThrow({ space, id, scope, path: [] }, {
          meta: INTERNAL_VERIFIER_META,
        }),
    });
    for (const entry of mintedEntries) persistedLabelEntries.push(entry);
    const mintedCleared = storedMintedEntries.length > 0 &&
      mintedEntries.length === 0;

    if (isIngestTarget && ingestStamp !== undefined) {
      // The split-mint is derived only from trusted host metadata stamped on
      // the transaction, touching zero attacker bytes. A vouched-channel stamp
      // names the grant and its audience; the weaker fetch stamp names only
      // the immutable source the host read. Pushed with a runtime origin, so
      // it bypasses `gateRuntimeMintedIntegrity`; a smuggled payload atom is
      // still stripped by that gate. The declared target anchors either form.
      persistedLabelEntries.push({
        path: canonicalizeLogicalPath(ingestStamp.target.path),
        label: {
          integrity: [
            ingestStamp.kind === "fetch"
              ? cfcAtom.externalFetchIngest(
                ingestStamp.pinnedSource,
                ingestStamp.receivedAt,
                ingestStamp.valueDigest,
              )
              : cfcAtom.externalIngest(
                ingestStamp.channel,
                ingestStamp.audience,
                ingestStamp.receivedAt,
                ingestStamp.valueDigest,
              ),
          ],
        },
        origin: "external-ingest",
      });
    }

    // Inv-12 Stage 1 (SC-25): apply the classification-governed
    // representation transform to every cross-space-eligible entry, BEFORE
    // coalescing (so post-transform duplicates dedup structurally) and
    // before the SC-11 canonical comparison below (so re-deriving an
    // unchanged label stays a no-op against the TRANSFORMED stored form —
    // equality is computed post-transform, per the §4.6.4 no-op rule).
    // `enforce` persists the transformed entries; `observe` persists
    // verbatim and emits one structured divergence diagnostic per target —
    // the rollout metric; `off` never reaches here (no entry is eligible).
    if (crossSpaceEligible !== undefined && crossSpaceEligible.size > 0) {
      let divergent = 0;
      for (let i = 0; i < persistedLabelEntries.length; i++) {
        const entry = persistedLabelEntries[i];
        if (!crossSpaceEligible.has(entry)) continue;
        const transformed = transformCfcLabelForCrossSpacePersist(entry.label);
        // Copy-on-write transform: same reference back = nothing to commit
        // in this entry (already-committed forms pass through idempotently).
        if (transformed === entry.label) continue;
        divergent += 1;
        if (labelProtectionMode === "enforce") {
          persistedLabelEntries[i] = { ...entry, label: transformed };
        }
      }
      if (labelProtectionMode === "observe" && divergent > 0) {
        tx.noteCfcDiagnostic(
          `label-metadata-protection(observe): would transform ${divergent} ` +
            `cross-space label entr${divergent === 1 ? "y" : "ies"} for ${id}`,
        );
      }
    }

    // A writer claim binds every later writer of its position from the
    // moment the envelope declaring it persists, whether or not the position
    // holds a value yet: write authority is a property of the schema, not
    // the value (normative CFC §8.15.3). The schema walk above mints an
    // entry only where the attempted write reaches a value
    // (`ifcEntryAppliesToAttemptedWrite`), so a claimed position still
    // absent — a pattern input declared `WriteAuthorizedBy` with no default,
    // or one a sibling's default was written beside — got none. A writer
    // through a schema declaring nothing then found the path policy-free
    // (`storedCfcMetadataAppliesToPath` reads the label map, not the schema)
    // and never reached the claim; and a document whose only policy is such
    // a claim persisted no envelope at all, since nothing below writes an
    // empty label map. Every position of the schema this commit persists at
    // which a writer claim holds whatever value is written there
    // (`writerClaimedPositions`) is therefore marked in the final payload
    // set, by a declared entry with an empty label, wherever no declared
    // entry at the position or above it already routes a write there.
    //
    // Only a writer claim (`writeAuthorizedBy`, `writePolicyAnyOf`) is marked.
    // A copy claim (`exactCopyOf`, `projection`) is verified when its target
    // is written, and an unwritten target keeps no entry
    // (cfc-projection.test.ts); an input floor and a UI contract gate what a
    // write brings, which §8.15 does not make a property of an absent
    // position. A claim on one branch of a union is not marked either: which
    // branch a position takes is decided by the value written there, so a
    // position holding nothing is on no branch — and an envelope persisted
    // for it ahead of a value would meet every later writer of another branch
    // with the merge's refusal of divergent branch ifc. A union every branch
    // of which carries the claim is marked: no value written there escapes it.
    //
    // The marker is what routes a writer's later write, so what already
    // routes one decides where it goes: a declared entry (or a legacy one,
    // origin-less) at the position or at an ancestor, since
    // `storedCfcMetadataAppliesToPath` reads prefixes both ways. That test
    // is literal, so this one is too (`concretePathHasPrefix`): a declared
    // `*` entry routes no concrete write, and does not stand in for a marker
    // at a tuple slot beneath it. A derived, structure or link entry does
    // not count: a link write discounts the link-origin entries at its slot,
    // and flow stamps are cleared by later writes. Under an ancestor's
    // declared entry no marker is minted: the ancestor routes the write, and
    // the marker would only add a more specific entry to the declared
    // component's longest-prefix resolution.
    //
    // A claim on the items of a container (`list/*`) is marked at the
    // container, which routes a write of the container and of any item; the
    // claim itself is then verified through the stored schema, as for any
    // routed write. A claim INSIDE each item (`items/*/claim`) is not marked
    // at the container: it is a position of the item, which has its own
    // document when items are anchored or linked and its own entries when
    // written inline, and a container marked for it would make every link
    // of an item into the list a policy write demanding the item's metadata
    // (the list builtin's link of a new sub-piece was refused so). A payload
    // whose policy did not verify keeps no declared entry either.
    if (!ingestVerificationFailed) {
      const declaredPaths = persistedLabelEntries
        .filter((entry) =>
          entry.origin === "declared" || entry.origin === undefined
        )
        .map((entry) => canonicalizeLogicalPath(entry.path));
      const declaredAtOrAbove = (path: readonly string[]): boolean =>
        declaredPaths.some((declared) => concretePathHasPrefix(path, declared));
      for (const claimedPath of writerClaimedPositions(schemaAndHash.schema)) {
        const wildcard = claimedPath.indexOf("*");
        if (wildcard !== -1 && wildcard !== claimedPath.length - 1) continue;
        const path = canonicalizeLogicalPath(
          wildcard === -1 ? claimedPath : claimedPath.slice(0, wildcard),
        );
        if (declaredAtOrAbove(path)) continue;
        declaredPaths.push(path);
        persistedLabelEntries.push({
          path,
          label: {},
          origin: "declared",
        });
      }
    }

    // The §4.6.4 redundant-entry collapse, ahead of the template derivation
    // so a dropped entry takes its label-metadata templates with it. It runs
    // on the final payload set, so it reaches carried-forward entries as well
    // as this attempt's mints: a document that accumulated redundant
    // per-value entries under an earlier build sheds them on its next
    // persist.
    const collapsedLabelEntries = collapseRedundantEntries(
      persistedLabelEntries,
    );

    // Stage B (template-population §5/§6; spec §4.6.4.2): derive the
    // label-metadata population templates from the FINAL payload entries —
    // after every clear/carry/mint AND after the Stage-1 representation
    // transform above, so template label content is byte-identical to the
    // payload labels it describes (the transform applies to templates by
    // construction: they copy post-transform bytes — one transform, both
    // sinks). Deterministic per payload-entry set, so the SC-11 canonical
    // comparison below still skips unchanged recomputes; coalescing next
    // joins the per-entry population labels of same-path payload entries
    // (the C2 value/shape split) into one per-path template, which is what
    // the per-path §4.6.4.1 metadata addressing requires. No new dial: the
    // templates describe whatever payload entries the existing dials
    // persisted.
    const templateEntries = labelMetadataTemplatesFor(collapsedLabelEntries);

    const manifestFailures = installCarriedPolicyManifests(
      tx,
      space,
      collapsedLabelEntries,
    );
    if (manifestFailures.length > 0) {
      for (const failure of manifestFailures) reasons.push(failure);
      continue;
    }

    const coalescedLabelEntries = coalesceLabelEntries(collapsedLabelEntries);

    if (
      coalescedLabelEntries.length === 0 && !flowCleared && !remintCleared &&
      !linkCleared && !mintedCleared && !droppedLabelMetadataTemplates
    ) {
      if (deferredWriterRefusal !== undefined) {
        reasons.push(verdictReason(deferredWriterRefusal));
      }
      continue;
    }

    // The flag decides only the stored SPELLING: decomposed root when it
    // asks for it and the schema decomposes to a bare root, the inline
    // form otherwise. Reading resolves references whenever the stored
    // root carries them, so both spellings are the same envelope.
    const envelopeRoot = state.decomposedEnvelopes
      ? decomposeEnvelopeRoot(schemaAndHash.schema)
      : undefined;
    // The flag decides the envelope VERSION the same way: version 2 names
    // each label above the inline limit by content-addressed document,
    // version 1 holds every label inline, and reading resolves either to
    // the same metadata (`docs/specs/content-addressed-cfc-labels.md`).
    //
    // The envelope says where its writers' stamps sit when the stored one
    // said it or this transaction stamped a slot beside a reference it
    // anchored, and no stamp carried over from an envelope that did not say
    // it stands at a slot holding a reference: every stamp this runtime
    // persists is beside the value its attempt committed
    // (`SpaceReplica.#commitReadActivities`, CFC §8.10.2.2), and a carried
    // one is only as good as the envelope it came from. The carried stamps'
    // slots are read only where the answer turns on them.
    const stampsPlaced =
      (existing?.stampPlacement === "committed" || placesSlotStamp) &&
      coalescedLabelEntries.some(isWriterStamp) &&
      !carriedUnplacedStampPaths.some((path) =>
        isPrimitiveCellLink(
          tx.readValueOrThrow({ space, id, scope, path: [...path] }, {
            meta: INTERNAL_VERIFIER_META,
          }),
        )
      );
    let metadata: CfcMetadata = {
      version: selectedEnvelopeVersion(state),
      schemaHash: envelopeRoot?.rootHash ?? schemaAndHash.taggedHashString,
      labelMap: {
        version: 1,
        entries: coalescedLabelEntries,
        ...(templateEntries.length > 0
          ? { documentEntries: templateEntries }
          : {}),
      },
      ...(stampsPlaced ? { stampPlacement: "committed" as const } : {}),
    };

    // SC-11 idempotence: skip the envelope write when the derived metadata is
    // canonically identical to what is already stored. Re-deriving an unchanged
    // label must not rewrite the `["cfc"]` doc — that would bump the document
    // revision and churn the sync/conflict machinery on every recompute. This
    // is load-bearing once `cfcFlowLabels:"persist"` attaches a derived
    // component to EVERY value write (H2): the common case is a rerun that
    // reads the same inputs and derives the same labels, which must be a no-op.
    // `canonicalizeCfcMetadata` sorts entries + canonicalizes clauses, so the
    // comparison is order-insensitive and matches `cfcLabelViewsEqual`
    // semantics. The storage layer's raw deep-equal write elision does NOT
    // subsume this: a canonically-equal rebuild can differ from the stored
    // form byte-wise (entry order, OR-clause alternative order), and SC-11
    // demands equality over the canonical form (§4.1.3 c14n).
    //
    // Checked BEFORE ensureSchemaDocument so a skipped target writes nothing
    // at all: canonical equality implies metadata.schemaHash ===
    // existing.schemaHash, and that schema document was already loaded (and
    // content-verified) via loadSchemaDocument above — it exists, so there is
    // nothing to ensure.
    //
    // Two exceptions to the skip, each in one direction and each rewriting
    // a document at most once per version, on its next persist. An envelope
    // whose labels are unchanged is rewritten where the writer selects a
    // later version than the stored one, which is how a store migrates; a
    // stored envelope of a later version is left alone, so writers on
    // different settings sharing a document do not rewrite it at each other
    // (SC-11). And an envelope that does not say where its stamps sit is
    // rewritten once this one can say it, which is how a stamp at a
    // reference slot comes to count as an input witness
    // (`CfcStampPlacement`).
    const migrates = existing !== undefined &&
      (existing.version < metadata.version ||
        (existing.stampPlacement !== "committed" &&
          metadata.stampPlacement === "committed"));
    // A preserved runtime output does not carry the migration: its waiver
    // holds only while nothing about the envelope changes, and an envelope
    // spells the same labels as its rewrite in a later version. Refusing
    // here instead would refuse every re-run of the initializer, since a
    // refused commit never migrates the envelope; the document migrates on
    // its next authorized write.
    if (
      existing !== undefined &&
      (!migrates || deferredWriterRefusal !== undefined) &&
      deepEqual(
        canonicalizeCfcMetadata(existing),
        canonicalizeCfcMetadata(metadata),
      )
    ) {
      metadataResolver.didPrepare(key);
      continue;
    }

    // A write whose writer refusal was deferred changed no bytes at the
    // protected paths. It modifies nothing there, and is admitted, when the
    // envelope it would store leaves those paths as they were too: every
    // label at, above or below each one unchanged, and the same policy
    // claims throughout, the schema around them perhaps spelled another way
    // — as a runtime replaying a piece's setup spells what the creating
    // runtime spelled inline. The stored schema is kept: writing another
    // spelling of it is the writer's to do. Labels elsewhere in the document
    // are not the writer policy's to guard, and persist as for any write.
    // In a release, the claims beneath a position holding links describe
    // the documents linked there, which the release may re-describe; they
    // govern nothing in this document, so they are not compared.
    // Nor are the claims at a field the write adds beside those paths, which
    // the document held nothing at and the stored envelope declares nothing
    // at or beneath: they govern a value the setup initializes. Where any are
    // left out, the merged envelope, which declares them, is stored in place
    // of the stored one; in a release it re-describes the claims beneath
    // links too, as any release's merged envelope does. In the comparison
    // that leaves those out, in a release, a position whose write policy the
    // release extended with alternatives it may append counts as unchanged
    // too, and the merged envelope, which holds them, is stored.
    let keepsStoredSchema = false;
    // TODO(danfuzz): Leaving out the positions beneath links applies the
    // link-position rule of commonfabric/specs pull request 52, in its
    // sections "Claims Beneath a Link Position" and "Release". The ruling
    // this waits on is commonfabric/specs pull request 67, which depends on
    // 52, through the marker at the restatement deferral this waiver
    // discharges. Like that deferral, leaving out those positions and the
    // ones at new fields admits more than §8.15.4 permits, and runs by
    // default ahead of the ruling by Dan's decision.
    const governsNothingHere = foreignPositions === undefined
      ? () => false
      : beneathForeignPosition(foreignPositions);
    if (
      deferredWriterRefusal !== undefined && !deferredPreservedOutput &&
      existing !== undefined && storedSchema !== undefined
    ) {
      const storedEntries = canonicalizeCfcMetadata(existing).labelMap.entries;
      const derivedEntries = canonicalizeCfcMetadata(metadata).labelMap.entries;
      const entriesAt = (
        entries: readonly LabelMapEntry[],
        path: readonly string[],
      ) => entries.filter((entry) => pathsOverlap(entry.path, path));
      // Whether the envelope leaves the deferred paths as they were, the
      // positions `omitted` names left out. The stored schema is the one
      // kept where nothing but foreign positions is left out, so the labels
      // derived here must be the ones it declares. Equal claims can lay out
      // differently — a rest claim is a label position only beside no named
      // property — so the positions both schemas declare are compared whole,
      // not at the deferred paths alone.
      //
      // Given `release`, a position whose policy differs from the stored one
      // only by write-policy alternatives that release appended counts as
      // unchanged (`ifcDiffersOnlyByReleaseAppend()`), except a position
      // whose path is unknown, or that is at, above or beneath a deferred
      // path, which is compared exactly.
      const leavesDeferredPaths = (
        omitted: (path: readonly string[]) => boolean,
        release?: WritePolicyRelease,
      ): boolean => {
        const declaredPositions = (schema: JSONSchema) =>
          cfcSchemaEntries(schema).filter((entry) => !omitted(entry.path))
            .map((entry) => ({
              path: encodePointer(entry.path),
              ifc: withoutUndefinedMembers(
                entry.schema.ifc,
              ),
              at: entry.path,
            })).sort((left, right) => utf8Compare(left.path, right.path));
        const storedPositions = declaredPositions(storedSchema);
        const derivedPositions = declaredPositions(schemaAndHash.schema);
        // A position whose path is unknown, or that overlaps a deferred
        // path, is compared exactly.
        const samePolicy = release === undefined ? undefined : (
          left: unknown,
          right: unknown,
          path: readonly string[] | undefined,
        ) =>
          path === undefined ||
            deferredWriterPaths.some((deferred) => pathsOverlap(path, deferred))
            ? deepEqual(left, right)
            : ifcDiffersOnlyByReleaseAppend(left, right, release);
        return cfcSchemaPoliciesEqual(
          storedSchema,
          schemaAndHash.schema,
          omitted,
          samePolicy,
        ) &&
          storedPositions.length === derivedPositions.length &&
          storedPositions.every((position, i) => {
            const derived = derivedPositions[i];
            return position.path === derived.path &&
              (samePolicy === undefined
                ? deepEqual(position.ifc, derived.ifc)
                : samePolicy(position.ifc, derived.ifc, position.at));
          }) &&
          deferredWriterPaths.every((path) =>
            deepEqual(
              entriesAt(storedEntries, path),
              entriesAt(derivedEntries, path),
            )
          );
      };
      if (leavesDeferredPaths(governsNothingHere)) {
        deferredWriterRefusal = undefined;
        keepsStoredSchema = true;
      } else {
        const newField = atOrBeneathNewField(
          tx,
          { space, id, scope },
          storedSchema,
          deferredWriterPaths,
        );
        // TODO(danfuzz): Taking a position whose policy differs only by the
        // write-policy alternatives this transaction's release appended for
        // an unchanged one (commonfabric/specs pull request 96, "Release")
        // admits more than §8.15.4 permits. It is commonfabric/specs pull
        // request 67 as amended, in §8.15.4's replayed-setup restatement, and
        // waits on that ruling through the marker at the restatement deferral
        // this waiver discharges, running by default ahead of it by Dan's
        // decision of 2026-11-17. The stored envelope is not kept then: the
        // merged one, which holds the appended alternatives, is stored.
        if (
          leavesDeferredPaths(
            (path) => governsNothingHere(path) || newField(path),
            release?.writePolicyRelease,
          )
        ) {
          deferredWriterRefusal = undefined;
        }
      }
      if (keepsStoredSchema) {
        // The stored spelling is kept whole, its envelope version included;
        // a store of an earlier version migrates on its next authorized
        // write. `writeStoredCfcEnvelope` says which version a stored
        // version 3 is written in.
        metadata = {
          ...metadata,
          version: existing.version,
          schemaHash: existing.schemaHash,
        };
        if (
          deepEqual(
            canonicalizeCfcMetadata(existing),
            canonicalizeCfcMetadata(metadata),
          )
        ) {
          metadataResolver.didPrepare(key);
          continue;
        }
      }
    }

    // A repeated initializer may reuse its reference only when SC-11 proved
    // the entire envelope unchanged. Changed schemas or labels require the
    // ordinary writer authority, even when no value bytes changed.
    if (deferredWriterRefusal !== undefined) {
      reasons.push(verdictReason(deferredWriterRefusal));
      continue;
    }

    if (keepsStoredSchema) {
      // The stored schema document is already in place: it was loaded,
      // content-verified, above.
    } else if (envelopeRoot === undefined) {
      ensureSchemaDocument(
        tx,
        space,
        schemaAndHash.taggedHashString,
        schemaAndHash.schema,
      );
    } else {
      ensureSchemaDocument(
        tx,
        space,
        envelopeRoot.rootHash,
        envelopeRoot.rootDocument,
      );
    }
    writeStoredCfcEnvelope(tx, { space, id, scope }, metadata);
    metadataResolver.didPrepare(key);
  }
  if (flowPersist) {
    for (const [at, onward] of flowJoin.declaredOnwardAt) {
      // An attempt that wrote nothing to the target derived nothing from the
      // read to land; the target's stamp stands as it was.
      if (!targetKeys.has(targetKey(onward.target))) continue;
      if (landedOnward.has(at)) continue;
      throw new Error(
        "declared-onward read landed nowhere: this attempt did not stamp " +
          `${onward.target.id} at /${onward.target.path.join("/")}`,
      );
    }
  }
  for (const reason of verifySinkRequestCeilings(tx)) reasons.push(reason);
  // Single-use grant consumption (design §2.2): stage every claim the
  // consuming gates above registered — the receipt write plus its
  // create-only mark — into THIS transaction, inside this step's privileged
  // scope (the receipt is reserved-namespace policy state; the unprivileged
  // arm is the S18 gate). After every gate so all resolutions are registered;
  // before the return so a claim that cannot
  // stage fails closed as a prepare reason. The staged write rides the
  // releasing commit: consumption is atomic with the release, a failed
  // commit consumes nothing (spec §6.5.2 no-consume-on-failure), and the
  // create-only race loser dies as a permanent `receipt-exists` rejection.
  for (const reason of flushCfcGrantConsumptionClaims(tx)) reasons.push(reason);
  // Stage-0 summary: at most once per prepare, and only when a protected
  // write was measured — a prepare that gated nothing has no precision to
  // report.
  if (prefixProvenance !== undefined && prefixProvenance.protectedWrites > 0) {
    instrumentation!.onPrefixProvenance!(prefixProvenance);
  }
  return reasons;
}

/**
 * The envelope version commit preparation writes for a document whose labels
 * it derived: version 1 with `contentAddressedLabels` off, and otherwise
 * version 3 with `labelTableEnvelopes` on and version 2 with it off.
 */
const selectedEnvelopeVersion = (
  state: Readonly<CfcTxState>,
): CfcMetadata["version"] => {
  if (!state.contentAddressedLabels) return 1;
  return state.labelTableEnvelopes ? 3 : 2;
};

/**
 * Writes `metadata` as the envelope stored at the reserved `["cfc"]` member of
 * `target`, in the stored spelling of its `version`. Version 3 is written
 * only by a transaction with `labelTableEnvelopes` on: one with it off writes
 * version-3 metadata, which it holds where it resolved a stored version-3
 * envelope and kept that version, in version 2, which holds the same labels,
 * inline or by reference, as a list of entries. The schema document
 * `metadata.schemaHash` names must already be in place or staged. Called
 * inside the runtime's privileged persistence scope: the write is the
 * runtime's own bookkeeping, and from outside that scope it is recorded as an
 * unprivileged write to a protected surface.
 */
export const writeStoredCfcEnvelope = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  metadata: CfcMetadata,
): void => {
  const { space, id, scope } = target;
  // A version-2 envelope stages a label document for every label above the
  // inline limit into THIS transaction, so the commit carries what the
  // envelope references (the write-side obligation the commit boundary
  // enforces); the staging dedupes per transaction and elides documents the
  // space's server already holds.
  // The stored label map holds the payload entries and the document-rooted
  // ones together, in one list or as the rows of one tree; readers decode
  // them apart again.
  const storedEntries = [
    ...metadata.labelMap.entries,
    ...(metadata.labelMap.documentEntries ?? []),
  ];
  const stampPlacement = metadata.stampPlacement === undefined
    ? {}
    : { stampPlacement: metadata.stampPlacement };
  const stage = (content: IFCLabel): string =>
    tx.stageContentAddressedDocument(
      space,
      content as unknown as FabricValue,
    );
  let storedEnvelope: StoredCfcMetadata;
  if (metadata.version === 1) {
    storedEnvelope = {
      version: 1,
      schemaHash: metadata.schemaHash,
      labelMap: { version: 1, entries: storedEntries },
      ...stampPlacement,
    };
  } else if (
    metadata.version === 3 && tx.getCfcState().labelTableEnvelopes
  ) {
    // Read as the persist read the envelope it derived these labels
    // against, so the names kept are the ones that envelope holds.
    const stored = readStoredTreeEnvelope(tx, target, {
      meta: INTERNAL_VERIFIER_META,
    });
    storedEnvelope = {
      version: 3,
      schemaHash: metadata.schemaHash,
      labelMap: storedLabelTree(storedEntries, stage, stored?.labelMap.labels),
      ...stampPlacement,
    };
    // A stored tree is changed in place, by the members that differ. A
    // transaction that has written this envelope already, or the whole
    // document, writes it whole: the envelope read above need not hold that
    // write (a verifier read is served from the durable document in some
    // transactions), so what differs from it is not what differs from the
    // envelope the transaction leaves.
    if (stored !== undefined && !writesStoredEnvelope(tx, target)) {
      writeStoredTreeMembers(tx, target, stored, storedEnvelope);
      return;
    }
  } else {
    storedEnvelope = {
      version: 2,
      schemaHash: metadata.schemaHash,
      labelMap: {
        version: 1,
        entries: storedLabelMapEntries(storedEntries, stage),
      },
      ...stampPlacement,
    };
  }
  tx.writeOrThrow({
    space,
    id,
    scope,
    type: "application/json",
    path: ["cfc"],
    // System-owned embedded metadata write. Boundary evaluation is driven by
    // user-surface reads/writes plus explicit policy inputs, not by recursive
    // attempted-target tracking of this internal metadata update.
  }, storedEnvelope);
};

/**
 * Helper for {@link writeStoredCfcEnvelope}, which says whether `tx` holds a
 * write of `target`'s whole document, or one at or beneath its `["cfc"]`
 * member.
 */
const writesStoredEnvelope = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
): boolean => {
  for (const write of writeDetailsOf(tx, target)) {
    if (
      sameDocument(write.address, target) &&
      (write.address.path.length === 0 || write.address.path[0] === "cfc")
    ) {
      return true;
    }
  }
  return false;
};

/**
 * How many characters the member writes of a persist have to take before
 * it writes the rows of a label map whole instead. Writing `rows` whole
 * conflicts with every other writer of a row of the document, so a persist
 * does it only for a write of this size or more, where the whole of `rows`
 * is the smaller of the two: a small tree is always changed by member,
 * though its rows written whole would be a few hundred characters fewer.
 */
const ROWS_WHOLE_FLOOR = 4096;

/**
 * How many labels that no row names a persist leaves in a stored label map
 * before it asks whether to write the envelope whole. A member write adds
 * labels and removes none, so a document whose labels keep changing would
 * gather the ones it no longer uses without bound. A persist that would
 * leave more unused labels than this, and more than the labels in use,
 * writes the envelope whole, which holds the labels in use and no other.
 * So the label map a persist leaves holds no more unused labels than
 * sixteen, or than the labels it uses where those are more.
 *
 * Both conditions limit how often the envelope is written whole, since
 * that write restates every row and conflicts with every other writer of
 * the document's label map. Sixteen unused labels take about two kilobytes
 * at most: a label held inline is 128 bytes of JSON at most, and one held
 * by reference is 63. A document that drops one label at each write then
 * writes its envelope whole once in seventeen writes. A document that uses
 * more labels than sixteen writes it whole only once it has dropped as
 * many labels as it uses, so the size of the whole write is spread over
 * that many member writes.
 */
const UNUSED_LABELS_FLOOR = 16;

/**
 * Helper for {@link writeStoredCfcEnvelope}, which takes the version-3
 * envelope `stored` that `target` holds to `next` by writing the members
 * that differ: `schemaHash` and `stampPlacement` where they changed, and of
 * the label map the labels, rows and nodes {@link labelTreeWrites} names
 * (`docs/specs/cfc-stored-envelope.md`, "Changing a tree in place"). Every
 * row the two envelopes share is left as the store holds it, whatever
 * another writer has made of it since.
 *
 * Where writing the rows and nodes that differ would take more than
 * {@link ROWS_WHOLE_FLOOR} characters and more than the whole of `rows`
 * does, it writes `rows` whole. Where the member writes would leave more
 * than {@link UNUSED_LABELS_FLOOR} labels that no row names, and more than
 * the labels `next` holds, it writes the envelope whole as `next`, which
 * holds none.
 *
 * Before it writes anything it reads, with {@link labelMemberWriteRead},
 * each row it writes or removes, each node it removes, and the node of each
 * value path `tx` wrote in the document, or the whole of `rows` or of the
 * envelope where it writes that. It also reads `schemaHash` and
 * `stampPlacement`, and where it changes either of the two it reads the
 * whole envelope instead of the rows. The commit carries those reads, so
 * the store refuses it where another writer first changed one of those
 * members, or anything above or beneath one, and the persist runs again on
 * the tree that writer left. The node of a written value path is read
 * because the rows at and beneath it describe the value the transaction
 * replaced: one that another writer added there, and that `stored` does not
 * hold, would otherwise stay beside a value it was not derived for. A label
 * is added without a read: two writers that add one label add the same
 * content under the same name.
 */
const writeStoredTreeMembers = (
  tx: IExtendedStorageTransaction,
  target: {
    space: MemorySpace;
    id: URI;
    scope: ReturnType<typeof normalizeCellScope>;
  },
  stored: StoredTreeEnvelope,
  next: StoredTreeEnvelope,
): void => {
  const at = (...path: string[]) => ({
    space: target.space,
    id: target.id,
    scope: target.scope,
    type: "application/json" as const,
    path: ["cfc", ...path],
  });
  const writes = labelTreeWrites(stored.labelMap, next.labelMap);
  if (
    writes.unusedLabels > UNUSED_LABELS_FLOOR &&
    writes.unusedLabels > Object.keys(next.labelMap.labels).length
  ) {
    // The envelope replaces every row and label the store holds, so the
    // commit has to have seen all of them: another writer's row may name a
    // label this write drops.
    tx.readOrThrow(at(), { meta: labelMemberWriteRead });
    tx.writeOrThrow(at(), next);
    return;
  }
  const rowsWhole = writes.size.members > ROWS_WHOLE_FLOOR &&
    writes.size.members > writes.size.whole;

  // The rows this persist leaves were derived beside the schema the stored
  // envelope names and what it says of its stamps. A persist that changes
  // either member says something of every row, so its commit has to have
  // seen all of them. One that changes neither reads both, so that it runs
  // again where another writer changed one first.
  const changesEnvelopeMember = stored.schemaHash !== next.schemaHash ||
    stored.stampPlacement !== next.stampPlacement;
  if (changesEnvelopeMember) {
    tx.readOrThrow(at(), { meta: labelMemberWriteRead });
  } else {
    tx.readOrThrow(at("schemaHash"), { meta: labelMemberWriteRead });
    tx.readOrThrow(at("stampPlacement"), { meta: labelMemberWriteRead });
  }

  // The members to read, each as its path beneath `rows`. A read of a member
  // covers everything beneath it, so a path beneath another is left out, and
  // none is read where the envelope was.
  const reads: (readonly string[])[] = changesEnvelopeMember
    ? []
    : rowsWhole
    ? [[]]
    : [
      ...writes.nodes,
      ...writes.rows.map(({ path }) => path),
    ];
  for (
    const write of rowsWhole || changesEnvelopeMember
      ? []
      : writeDetailsOf(tx, target)
  ) {
    if (
      sameDocument(write.address, target) &&
      write.address.path[0] === "value"
    ) {
      reads.push(labelTreeNodePath(write.address.path.slice(1).map(String)));
    }
  }
  const read = new Set<string>();
  for (const path of reads.sort((a, b) => a.length - b.length)) {
    let covered = false;
    for (let length = 0; length <= path.length && !covered; length++) {
      covered = read.has(JSON.stringify(path.slice(0, length)));
    }
    if (covered) continue;
    read.add(JSON.stringify(path));
    tx.readOrThrow(at("labelMap", "rows", ...path), {
      meta: labelMemberWriteRead,
    });
  }

  if (stored.schemaHash !== next.schemaHash) {
    tx.writeOrThrow(at("schemaHash"), next.schemaHash);
  }
  if (stored.stampPlacement !== next.stampPlacement) {
    if (next.stampPlacement === undefined) {
      tx.writeOrThrow(at("stampPlacement"), undefined, { delete: true });
    } else {
      tx.writeOrThrow(at("stampPlacement"), next.stampPlacement);
    }
  }
  for (const [name, label] of Object.entries(writes.labels)) {
    tx.writeOrThrow(at("labelMap", "labels", name), label as FabricValue);
  }
  if (rowsWhole) {
    tx.writeOrThrow(
      at("labelMap", "rows"),
      next.labelMap.rows as unknown as FabricValue,
    );
    return;
  }
  for (const path of writes.nodes) {
    tx.writeOrThrow(at("labelMap", "rows", ...path), undefined, {
      delete: true,
    });
  }
  for (const { path, row } of writes.rows) {
    if (row === undefined) {
      tx.writeOrThrow(at("labelMap", "rows", ...path), undefined, {
        delete: true,
      });
    } else {
      tx.writeOrThrow(at("labelMap", "rows", ...path), row as FabricValue);
    }
  }
};

/**
 * The §8.12.4 residency clauses a document of `scope` in `space` admits beside
 * its declared policy: the space's own audience, its personal space for an
 * unbound document, and a scoped instance's own principal. The writer-fit
 * measurement's comments say what each clause rests on.
 */
const residencyCeilingOf = (
  tx: IExtendedStorageTransaction,
  space: MemorySpace,
  scope: ReturnType<typeof normalizeCellScope>,
): readonly CfcConfClause[] => {
  const scopedReader = scope === "user" || scope === "session"
    ? scopedResidencyPrincipal(tx)
    : undefined;
  return [
    cfcAtom.space(space),
    ...(scope === "space" ? [cfcAtom.personalSpace(space)] : []),
    ...(scopedReader === undefined ? [] : [cfcAtom.user(scopedReader)]),
  ];
};

/**
 * Whether the flow join of `tx` is foreign to a served event's processed
 * claim on a stream in `space`: whether it carries a clause the stream's
 * entries document, whose ceiling is its residency alone, doesn't admit.
 * §6.2.2 claims the processed cell apart from the handler, so its claim says
 * the same thing whatever the handler then does; the serving loop keeps that
 * where the claim shares the handler's transaction by recording, under a
 * foreign join, the same withheld outcome for every outcome
 * (https://github.com/commonfabric/specs/pull/94). Which labels the handler's
 * reads found is label metadata, so this reads no value the join protects.
 */
export const processedClaimJoinIsForeign = (
  tx: IExtendedStorageTransaction,
  space: MemorySpace,
): boolean => {
  const { confidentiality } = deriveFlowJoin(tx);
  return confidentiality.length > 0 &&
    atomsOutsideCeiling(
        confidentiality,
        residencyCeilingOf(tx, space, "space"),
      ).length > 0;
};

const cfcLogger = getLogger("cfc", { enabled: false });

/**
 * Derives the transaction flow join and records its preparation span.
 *
 * Exported so tests can supply transaction state containing a `cid:` trigger
 * read that bypassed `addCfcTriggerReads` and verify its exclusion. A live
 * transaction exposes sealed state through the read-only `getCfcState()` view.
 */
export const deriveFlowJoin: typeof deriveFlowJoinImpl = (tx, options) => {
  const started = performance.now();
  try {
    return deriveFlowJoinImpl(tx, options);
  } finally {
    cfcLogger.time(started, "deriveFlowJoin");
  }
};

/** Collects consumed labels and records its preparation span. */
export const collectConsumedLabel: typeof collectConsumedLabelImpl = (
  tx,
  options,
) => {
  const started = performance.now();
  try {
    return collectConsumedLabelImpl(tx, options);
  } finally {
    cfcLogger.time(started, "collectConsumedLabel");
  }
};

/**
 * What `tx` has observed so far that its flow join weighs (spec §8.9.2): the
 * addresses of its journal reads and its trigger reads, each once and rooted
 * at the stored document as `addCfcTriggerReads()` takes them, and its
 * label-metadata observations. The write path's reads of its own destination
 * are left out, since the join weighs none of their confidentiality. A read
 * `tx` declared onward is kept whole, so the membership at its own path, which
 * the join leaves to the declared target, is carried too: an over-taint.
 *
 * A run that `tx` decided on, set up or started later in a transaction of its
 * own, carries these, because what `tx` observed decided that the run
 * happens. Given to that transaction as trigger reads, the addresses are read
 * where `triggerReadAt()` says, at their labels when it runs: a probe as the
 * probe observed it, and any other read recursively, which for a read `tx`
 * took shallowly is an over-taint. External content `tx` observed is not
 * among them, since only the transaction its receipt names may record it.
 */
export const flowJoinObservationsOf = (
  tx: IExtendedStorageTransaction,
): {
  reads: IMemorySpaceAddress[];
  labelMetadata: CfcLabelMetadataObservation[];
} => {
  const reads = new Map<string, IMemorySpaceAddress>();
  forEachFlowObservation(
    tx,
    (space, id, scope, _type, logicalPath, observation) => {
      if (observation.writeDestination) return false;
      const key = stringTupleKey([
        targetKey({ space, id, scope }),
        pathKey(logicalPath),
      ]);
      if (!reads.has(key)) {
        reads.set(key, {
          space,
          id,
          scope,
          path: ["value", ...logicalPath],
        });
      }
      return false;
    },
  );
  return {
    reads: [...reads.values()],
    labelMetadata: [...tx.getCfcState().labelMetadataObservations],
  };
};
