import type { ProgramResolver, Source } from "@commonfabric/js-compiler";
import { getLogger } from "@commonfabric/logger";
import { stringTupleKey } from "@commonfabric/collections/string-tuple-key";
import { utf8Compare } from "@commonfabric/text/utf8";

import {
  brandTrustedPattern,
  getArtifactEntryRef,
  getLeastArtifactEntryRef,
  getPatternProgram,
  getPatternSourcePath,
  isKeylessPatternIdentity,
  isTrustedBuilderArtifact,
  isTrustedPattern,
  KEYLESS_PATTERN_IDENTITY_PREFIX,
  resolveOriginal,
  setArtifactEntryRef,
  setPatternProgram,
  setPatternSourcePath,
} from "./builder/pattern-metadata.ts";
import { namesInstances } from "./builder/instance-name.ts";
import type { Module, Pattern } from "./builder/types.ts";
import { readStoredCfcMetadata } from "./cfc/metadata.ts";
import type { CfcMetadata } from "./cfc/types.ts";
import { ColdLoadNegativeMemo } from "./cold-load-negative-memo.ts";
import {
  isPatternCoverageCacheRuntimeVersion,
  moduleByteCacheRuntimeVersion,
  storedSourceByteCacheVersion,
} from "./compilation-cache/cache-variants.ts";
import {
  buildSourceDocs,
  type ClosureLoadTally,
  compileCacheClosureHoldsStamp,
  type CompileCacheStampRepair,
  COMPILED_INTEGRITY_ATOM,
  compiledDocKey,
  deriveModulePredecessors,
  getCompileCacheRuntimeVersion,
  loadCompiledClosure,
  loadSourceClosure,
  loadVerifiedSourceClosure,
  MODULE_SUCCESSION_MOVES,
  MODULE_SUCCESSION_RULES,
  type ModuleDelegationMap,
  moduleDelegationsFromDocs,
  planCompileCacheWriteChunks,
  repairCompileCacheStamps,
  ROOT_LINK_SPECIFIER,
  sourceClosureNeedsParser,
  type SourceDoc,
  sourceDocKey,
  stageModuleDelegations,
  verifySourceDocs,
  writeSourceAndCompiledDocs,
  writeSourceAnnotation,
  writeSourceDocs,
} from "./compilation-cache/cell-cache.ts";
import {
  composeRecordedEdges,
  type StampedEdges,
} from "./module-delegations.ts";
import {
  replaySuccession,
  type SuccessionTransition,
} from "./succession-replay.ts";
import { createRef } from "./create-ref.ts";
import {
  delegatedCarriageOf,
  waveRunContextOf,
  waveSettlementOf,
} from "./executor/wave.ts";
import {
  deterministicCompileError,
  isDeterministicCompileFailure,
} from "./harness/compile-failure.ts";
import {
  compilerStack,
  ensureCompilerStack,
} from "./harness/deferred-compiler-stack.ts";
import { cacheableModuleFromArtifact } from "./harness/engine.ts";
import type {
  CacheableModule,
  CompiledModuleArtifact,
  EvaluateResult,
  Exports,
  RuntimeProgram,
  TypeScriptHarnessProcessOptions,
} from "./harness/types.ts";
import type { PatternCoverageCollector } from "./pattern-coverage.ts";
import { snapshotQueryResult } from "./query-result-proxy.ts";
import type { MemorySpace, Runtime, ServerRunInfo } from "./runtime.ts";
import type { PatternManagerSizes } from "./runtime-sizes.ts";

import {
  type FabricRef,
  isFabricImportSpecifier,
  parseFabricRef,
  pinnedIdentity,
} from "./sandbox/fabric-import-specifier.ts";
import {
  type CachedCompiledModule,
  DATA_FILE_SPECIFIER,
  deriveModuleRecordFields,
  SOURCE_ROOT_SPECIFIER,
  type SourcePackageIdentity,
} from "./sandbox/module-record-compiler.ts";
import type {
  CommitError,
  IExtendedStorageTransaction,
} from "./storage/interface.ts";
import { isPermanentAuthorizationRefusal } from "./storage/rejection.ts";
import { fromURI, toURI } from "./uri-utils.ts";

/**
 * The delegated carriage (`protocol.md` §2b) that a cross-space cache
 * writeback rides: captured verbatim from the TRIGGERING run's wave context
 * (the provisioning handler / demanded run) at `replicatePatternToSpace`
 * and threaded to the writeback stamps, where it applies only to writes
 * FOREIGN to the serving manager's home space.
 */
export type WritebackDelegation = NonNullable<ServerRunInfo["delegated"]>;

/**
 * Writes a compiled closure back to a space's compile cache: the shape of
 * `PatternManager`'s own write-back, and of the writer a test supplies in
 * its place.
 */
export type CompileCacheWriter = (
  space: MemorySpace,
  modules: CacheableModule[],
  entryIdentity: string,
  opts: { runtimeVersion: string },
  moduleDelegations?: ModuleDelegationMap,
  delegated?: WritebackDelegation,
) => Promise<void>;

declare const preparedSourceUpdateBrand: unique symbol;

/** Verified, operation-local authority for one source transition. */
export interface PreparedSourceUpdate {
  readonly [preparedSourceUpdateBrand]: true;
}

type SourceUpdatePreparation = {
  space: MemorySpace;
  previousEntryIdentity: string;
  entryIdentity: string;
  runtimeVersion: string | undefined;

  /**
   * The delegations the update grants the candidate's modules, closed over
   * `edges` (`composeRecordedEdges()`). The update's transaction is
   * pinned to them, and they are registered and staged once it commits.
   */
  delegations: ModuleDelegationMap;

  /**
   * The edges the piece's member records once the update commits: the
   * previous record's, and the ones this update derives, stamped with the
   * position it records them at.
   */
  edges: StampedEdges;

  /**
   * Whether `edges` hold every earlier source update of the piece re-derived
   * under this runtime's succession rules, so that the member records them
   * (`#replayedSuccession()`).
   */
  rederived: boolean;

  /**
   * What the piece's `pieceSourceDelegations` member records for the
   * previous pattern, as the caller read it before preparing. The transition
   * checks that the member still holds it.
   */
  recordedPrevious: PieceSourceRecord;

  /**
   * The hold tokens (`IStorageManager.holdDocument()`) of the candidate's
   * source documents, kept for as long as the preparation is. The transition
   * verifies the candidate's source closure synchronously, inside its own
   * transaction (`applyPieceSourceTransition()`), which reads only documents
   * already loaded, so a release pass between preparing and that commit must
   * leave them loaded.
   */
  documentHolds: readonly object[];
};

/**
 * What a piece's `pieceSourceDelegations` member records for a pattern, read
 * for a transition that records the member: `delegations`, the closed
 * delegations of the modules of that pattern's closure, which a start
 * registers; `edges`, every delegation edge the piece's history recorded,
 * each with the history positions it was recorded at; and `position`, one
 * past the piece's history length as read, which the next transition stamps
 * the edges it records with. The history only grows, and every transition, a
 * source update or not, appends to it, so `position` exceeds every stamp
 * already recorded.
 */
export type PieceSourceRecord = {
  delegations: ModuleDelegationMap;
  edges: StampedEdges;
  position: number;

  /**
   * The revision of the succession rules the member says `edges` re-derive
   * the piece's earlier source updates under (`MODULE_SUCCESSION_RULES`), or
   * `undefined` where it says none.
   */
  successionRules?: number;

  /**
   * How many pattern moves the table those rules matched with recorded
   * (`MODULE_SUCCESSION_MOVES`), or `undefined` where the member says none.
   */
  successionMoves?: number;

  /**
   * The piece's earlier transitions, each with the position it recorded at,
   * which a source update made under later succession rules than
   * `successionRules`, or with more moves than `successionMoves`, re-derives
   * (`replaySuccession()`). Read from the history, whatever the member holds;
   * absent where it has none.
   */
  transitions?: readonly SuccessionTransition[];
};

/**
 * A record that records nothing, read at `position`, over the piece's earlier
 * `transitions`.
 */
export function emptyPieceSourceRecord(
  position: number,
  transitions: readonly SuccessionTransition[] = [],
): PieceSourceRecord {
  return {
    delegations: new Map(),
    edges: new Map(),
    position,
    ...(transitions.length === 0 ? {} : { transitions }),
  };
}

/** A canonical key for `delegations`, equal for equal maps. */
function moduleDelegationsKey(delegations: ModuleDelegationMap): string {
  return JSON.stringify(
    [...delegations].map(([identity, predecessors]) =>
      [identity, [...predecessors].sort(utf8Compare)] as const
    ).sort(([a], [b]) => utf8Compare(a, b)),
  );
}

/** A canonical key for `edges`, stamps included, equal for equal edges. */
function stampedEdgesKey(edges: StampedEdges): string {
  return JSON.stringify(
    [...edges].map(([identity, predecessors]) =>
      [
        identity,
        [...predecessors].map(([predecessor, { at, terminal }]) =>
          [
            predecessor,
            [...at].sort((a, b) => a - b),
            [...terminal].sort((a, b) => a - b),
          ] as const
        ).sort(([a], [b]) => utf8Compare(a, b)),
      ] as const
    ).sort(([a], [b]) => utf8Compare(a, b)),
  );
}

/**
 * A canonical key for `record`'s member fields, equal for records equal in
 * all four. The position and the transitions are left out: both are read
 * from the history, and the transition refuses a history whose last revision
 * is not the one the preparation read (`samePieceSourceSnapshot()`), so they
 * cannot differ where this key is compared.
 */
function pieceSourceRecordKey(record: PieceSourceRecord): string {
  return JSON.stringify([
    moduleDelegationsKey(record.delegations),
    stampedEdgesKey(record.edges),
    record.successionRules ?? null,
    record.successionMoves ?? null,
  ]);
}

const logger = getLogger("pattern-manager");

// Cap for `#parkedFailedReplications` (distinct WANTED identities with at least
// one parked failed replication). Parks only exist while a real supply failure
// is outstanding, so the cap is a safety net against a pathological session,
// not a working-set bound; eviction is loud
// (`closure-replication-park-evicted`) and costs at most one lost heal, never a
// wrong copy (the evicted failure already logged its one-shot
// `closure-replication-failed` line).
const MAX_PARKED_FAILED_REPLICATIONS = 64;

// Bound for the in-memory identity->module cache. Higher than the pattern cache
// because a single bundle contributes one entry per module (a big space-root
// bundle is ~10 modules), and entries are cheap (a reference to an already-live
// namespace).
const MAX_EVALUATED_MODULE_CACHE_SIZE = 1000;

/**
 * How many cold compiles' output the pattern manager holds for the repairs it
 * still owes (`PatternManager.#retainedCompiles`). Each is one closure's
 * modules: their source, emitted code and source maps.
 */
export const MAX_RETAINED_COMPILES = 8;

/**
 * Deletes the oldest entries of `map`, in insertion order, until it holds at
 * most `cap`, and returns the keys it deleted, oldest first.
 */
function evictOldest<K, V>(map: Map<K, V>, cap: number): K[] {
  const evicted: K[] = [];
  for (const key of map.keys()) {
    if (map.size <= cap) break;
    map.delete(key);
    evicted.push(key);
  }
  return evicted;
}

/**
 * How many times one session writes an entry's closure back into a space
 * that refuses it before leaving the space to a later session's loads. The
 * store retries a transient failure inside each attempt, so a failure that
 * recurs across attempts is one the session cannot write past; a refusal for
 * want of a grant (`isGrantRefusal()`), which no attempt can supply, spends
 * the whole count at once.
 */
const MAX_COMPILE_CACHE_WRITE_BACK_FAILURES = 3;

/**
 * The compiler's hoist namespace. `builder-call-hoisting` mints
 * `__cfPattern_<n>` (n counting from 1) for the anonymous sub-patterns it
 * derives, and registers them through `__cfReg` — never as exports.
 * Registration refuses an AUTHORED builder-artifact export under these names,
 * which is what lets everything downstream that must tell a derived hoist
 * from an authored artifact — the pattern-update gates among them — read
 * provenance from the spelling alone: a `__cfPattern_<n>` in the artifact
 * index can only be the transformer's.
 *
 * What is PROHIBITED here is deliberately wider than what the compiler
 * MINTS, and wider than what a consumer recognizes as a hoist (the gate's
 * `isDerivedHoistSymbol` matches `_1` upward, since that is what actually
 * gets emitted). `_0` and `_01` are minted by nothing, so reserving them
 * costs authors nothing real — and leaving them authorable would leave the
 * confusable spellings, the ones a reader cannot tell from a hoist at a
 * glance, as the only ones anybody could take. A prohibition may safely
 * exceed the convention it protects; a recognizer may not.
 */
const RESERVED_HOIST_EXPORT = /^__cfPattern_\d+$/;

/**
 * Throw if any module in an evaluated bundle exports a builder artifact in
 * the reserved hoist namespace.
 *
 * A whole-bundle pre-pass rather than a check inside the registration loop,
 * so a refused bundle registers nothing at all: a module rejected after its
 * neighbors were indexed would leave the session holding half a bundle.
 * Only artifacts are checked — `#indexArtifact` admits nothing else, so a
 * plain value under such a name can never be resolved as a hoist.
 */
function assertNoReservedHoistExports(
  exportsByIdentity: ReadonlyMap<string, Record<string, unknown>>,
): void {
  for (const [identity, exports] of exportsByIdentity) {
    for (const exportName of Object.keys(exports)) {
      if (
        RESERVED_HOIST_EXPORT.test(exportName) &&
        isTrustedBuilderArtifact(exports[exportName])
      ) {
        throw new Error(
          `module ${identity} exports the builder artifact ` +
            `"${exportName}": the __cfPattern_<n> names are the compiler's ` +
            `own hoist namespace, and an authored artifact under one reads ` +
            `as a derived hoist wherever provenance matters — export it ` +
            `under another name`,
        );
      }
    }
  }
}

/** Whether copying source bytes would discard a meaningful stored CFC label. */
export function sourceCfcMetadataProhibitsCrossSpaceCopy(
  metadata: CfcMetadata | undefined,
): boolean {
  return metadata?.labelMap.entries.some((entry) => {
    const confidentiality = entry.label.confidentiality ?? [];
    const integrity = entry.label.integrity ?? [];
    if (confidentiality.length > 0) return true;
    if (integrity.length === 0) return false;
    return entry.path.length !== 1 ||
      entry.path[0] !== "delegatedModuleIdentities" ||
      integrity.some((atom) => atom !== COMPILED_INTEGRITY_ATOM);
  }) ?? false;
}

/**
 * Returns `error` as a throwable `Error`: the error itself when it is one, and
 * otherwise a new `Error` carrying its `message` and `name`, with `error` as
 * its `cause`. Exported for testing.
 */
export function throwableStorageError(error: CommitError): Error {
  if (error instanceof Error) return error;
  return Object.assign(new Error(error.message), {
    name: error.name,
    cause: error,
  });
}

type RefusalShape = Parameters<typeof isPermanentAuthorizationRefusal>[0];

/**
 * Whether `error`, a replication's failure, is its target space refusing the
 * write for want of a grant (`isPermanentAuthorizationRefusal`), as the error
 * says itself or through the storage error `throwableStorageError` raised it
 * from.
 */
function isGrantRefusal(
  error: RefusalShape & { cause?: RefusalShape },
): boolean {
  return isPermanentAuthorizationRefusal(error) ||
    isPermanentAuthorizationRefusal(error?.cause);
}

/**
 * Returns the key under which a compile-cache write-back is tracked: one
 * slot per space, runtime version, and entry identity, so a remembered
 * write-back for one entry point says nothing about another. Exported for
 * testing.
 */
export function compileCachePersistenceSlotKey(
  space: MemorySpace,
  entryIdentity: string,
  opts: { runtimeVersion: string },
): string {
  return stringTupleKey([space, opts.runtimeVersion, entryIdentity]);
}

function compileCacheClosureSignature(
  moduleIdentities: readonly string[],
  moduleDelegations: ModuleDelegationMap = new Map(),
): string {
  return JSON.stringify({
    modules: [...new Set(moduleIdentities)].sort(),
    delegations: [...moduleDelegations]
      .map(([identity, predecessors]) => [
        identity,
        [...predecessors].sort(),
      ])
      .sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0),
  });
}

/**
 * Helper for `PatternManager.#compileViaCellCache()`, which returns `modules`
 * as the module byte cache keeps them: the entry, `entryIdentity`, listing the
 * identity of every module in their order, and with `deriveRecordSurfaces`
 * each code module carrying its record surface, derived from its body where
 * the compile did not carry it. The derivation needs the compiler stack,
 * which the compile has loaded.
 */
function modulesForByteCache(
  modules: readonly CacheableModule[],
  entryIdentity: string,
  options: { deriveRecordSurfaces: boolean },
): CacheableModule[] {
  const programModules = modules.map((module) => module.identity);
  return modules.map((module) => {
    const derived = options.deriveRecordSurfaces && !module.isData &&
        (module.exportNames === undefined ||
          module.starTargetSpecs === undefined ||
          module.importSpecs === undefined)
      ? deriveModuleRecordFields(module.js)
      : undefined;
    if (derived === undefined && module.identity !== entryIdentity) {
      return module;
    }
    return {
      ...module,
      ...(derived === undefined ? {} : {
        exportNames: derived.exportNames,
        starTargetSpecs: derived.starTargetSpecs,
        importSpecs: derived.importSpecs,
      }),
      ...(module.identity === entryIdentity ? { programModules } : {}),
    };
  });
}

/** A module byte cache entry holding what rebuilding its module needs. */
type DescribedArtifact = CompiledModuleArtifact & {
  filename: string;
  imports: readonly { specifier: string; targetIdentity: string }[];
};

/**
 * Helper for `PatternManager.compilePatternFromModuleByteCache()`, which
 * returns whether `artifact` holds the fields `cacheableModuleFromArtifact()`
 * needs to rebuild its module.
 */
function isDescribedArtifact(
  artifact: CompiledModuleArtifact,
): artifact is DescribedArtifact {
  return artifact.filename !== undefined && artifact.imports !== undefined &&
    (artifact.isData === true ||
      (artifact.sourceImports !== undefined &&
        artifact.importSpecs !== undefined &&
        artifact.exportNames !== undefined &&
        artifact.starTargetSpecs !== undefined));
}

/**
 * Helper for `PatternManager.compilePatternFromModuleByteCache()`, which
 * returns the byte cache's entries `artifacts` for the modules `order` lists,
 * which a compile of the program whose entry is `entryIdentity` emitted, in
 * that order; or, where they cannot stand in for those modules, why not.
 *
 * The identities checked later, recomputed from the sources read for the
 * modules, cover the bytes and import edges of each module, and the name of
 * each code module the entry reaches, but not the names of the data files or
 * of the modules nothing reaches. So each data file must be named as the
 * module reading it names it, and each module nothing reaches must be one the
 * runtime supplies, such as the helper the compile injects, which is read
 * under its name from the runtime itself. A program naming a fabric import or
 * a source root is refused, as is one listing a module twice, whose names one
 * entry of the cache cannot hold.
 */
function describedProgramModules(
  order: readonly string[],
  artifacts: ReadonlyMap<string, CompiledModuleArtifact>,
  entryIdentity: string,
): [string, DescribedArtifact][] | string {
  if (new Set(order).size !== order.length) {
    return "the program lists a module twice";
  }
  const described: [string, DescribedArtifact][] = [];
  // The name each data file's reader gives it, by the file's identity.
  const dataNames = new Map<string, string>();
  for (const identity of order) {
    const artifact = artifacts.get(identity)!;
    if (!isDescribedArtifact(artifact)) {
      return `the cache lacks a field of module ${identity}`;
    }
    for (const edge of artifact.imports) {
      if (
        isFabricImportSpecifier(edge.specifier) ||
        edge.specifier.startsWith(SOURCE_ROOT_SPECIFIER)
      ) {
        return `module ${artifact.filename} names a fabric import or a ` +
          "source root";
      }
      if (!edge.specifier.startsWith(DATA_FILE_SPECIFIER)) continue;
      const name = `/${edge.specifier.slice(DATA_FILE_SPECIFIER.length)}`;
      if ((dataNames.get(edge.targetIdentity) ?? name) !== name) {
        return `data file ${edge.targetIdentity} is read under two names`;
      }
      dataNames.set(edge.targetIdentity, name);
    }
    described.push([identity, artifact]);
  }
  for (const [identity, artifact] of described) {
    const name = dataNames.get(identity);
    if ((artifact.isData === true) !== (name !== undefined)) {
      return `module ${artifact.filename} is data to some but not all readers`;
    }
    if (name !== undefined && name !== artifact.filename) {
      return `data file ${artifact.filename} is read as ${name}`;
    }
  }
  const reached = new Set<string>();
  const pending = [entryIdentity];
  while (pending.length > 0) {
    const identity = pending.pop()!;
    if (reached.has(identity)) continue;
    reached.add(identity);
    for (const edge of artifacts.get(identity)?.imports ?? []) {
      pending.push(edge.targetIdentity);
    }
  }
  const unreached = described.find(([identity, artifact]) =>
    !reached.has(identity) && artifact.filename.startsWith("/")
  );
  if (unreached !== undefined) {
    return `the entry does not reach module ${unreached[1].filename}`;
  }
  return described;
}

/**
 * Helper for `PatternManager.compilePatternFromModuleByteCache()`, which
 * returns the module `PatternManager.#tryWarmLoadByIdentity()` evaluates for
 * a compiled document holding what `module` holds.
 */
function cachedCompiledModuleOf(module: CacheableModule): CachedCompiledModule {
  return {
    identity: module.identity,
    filename: module.filename,
    code: module.js,
    ...(module.isData ? { isData: true } : {}),
    ...(module.sourceMap !== undefined
      ? { sourceMap: module.sourceMap as never }
      : {}),
    ...(module.exportNames !== undefined
      ? { exportNames: module.exportNames }
      : {}),
    ...(module.starTargetSpecs !== undefined
      ? { starTargetSpecs: module.starTargetSpecs }
      : {}),
    ...(module.importSpecs !== undefined
      ? { importSpecs: module.importSpecs }
      : {}),
    ...(module.builderSourceSites !== undefined
      ? { builderSourceSites: module.builderSourceSites }
      : {}),
    // Source-package edges are identity edges, and no module record
    // resolves them.
    imports: module.imports.filter((edge) =>
      !edge.specifier.startsWith(SOURCE_ROOT_SPECIFIER) &&
      !edge.specifier.startsWith(DATA_FILE_SPECIFIER)
    ),
  };
}

function expectedSourceClosureIdentities(
  modules: readonly CacheableModule[],
  entryIdentity: string,
): Set<string> {
  const docs = buildSourceDocs(modules, entryIdentity);
  const reachable = new Set<string>();
  const pending = [entryIdentity];
  while (pending.length > 0) {
    const identity = pending.pop()!;
    if (reachable.has(identity)) continue;
    reachable.add(identity);
    for (const imp of docs.get(identity)?.imports ?? []) {
      pending.push(imp.identity);
    }
  }
  return reachable;
}

function closureIncludesModuleDelegations(
  docs: ReadonlyMap<
    string,
    { readonly delegatedModuleIdentities?: readonly string[] }
  >,
  required: ModuleDelegationMap,
): boolean {
  for (const [identity, predecessors] of required) {
    const stored = new Set(docs.get(identity)?.delegatedModuleIdentities ?? []);
    for (const predecessor of predecessors) {
      if (!stored.has(predecessor)) return false;
    }
  }
  return true;
}

function compileCacheRecoveryKey(
  space: MemorySpace,
  entryIdentity: string,
): string {
  return stringTupleKey([space, entryIdentity]);
}

function cacheEntriesIncludePatternCoverage(
  entries: Iterable<{ readonly patternCoverageSpans?: unknown }>,
): boolean {
  for (const entry of entries) {
    if (!Array.isArray(entry.patternCoverageSpans)) return false;
  }
  return true;
}

/**
 * Re-derive a stored module's fabric edges from the module specifiers its
 * SOURCE text names (source docs deliberately do not store them as links):
 * the list its compiled document attests, or a parse of the source when it
 * has none. Unpinned specifiers are skipped: they carry no target identity to
 * link, and they cannot legitimately occur here — the cell-cache write path
 * refuses to persist modules with unpinned fabric imports
 * (`assertNoUnpinnedFabricImports`), so a skip only ever drops an edge from
 * data that predates that guard.
 *
 * Parsing needs the compiler stack, which the caller loads when some module
 * carries no attested list. Exported for testing.
 */
export function fabricImportRefsFromSource(
  doc: SourceDoc,
  attestedImports: readonly string[] | undefined,
): CacheableModule["imports"] {
  const specifiers = attestedImports ?? (() => {
    const { collectImportSpecifiers, ts } = compilerStack();
    const source: Source = { name: doc.filename, contents: doc.code };
    return collectImportSpecifiers(source, ts.ScriptTarget.ES2023);
  })();
  const refs: CacheableModule["imports"] = [];
  const seen = new Set<string>();
  for (const specifier of specifiers) {
    let ref: FabricRef | undefined;
    try {
      ref = parseFabricRef(specifier);
    } catch {
      continue;
    }
    if (ref === undefined) continue;
    const targetIdentity = pinnedIdentity(ref);
    if (targetIdentity === undefined) continue;
    const key = `${specifier}\0${targetIdentity}`;
    if (seen.has(key)) continue;
    seen.add(key);
    refs.push({ specifier, targetIdentity });
  }
  return refs;
}

/**
 * Returns `imports` without repeats: the first of each specifier and target
 * pair, in order. Exported for testing.
 */
export function uniqueCacheableImports(
  imports: CacheableModule["imports"],
): CacheableModule["imports"] {
  const seen = new Set<string>();
  const out: CacheableModule["imports"] = [];
  for (const imp of imports) {
    const key = `${imp.specifier}\0${imp.targetIdentity}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(imp);
  }
  return out;
}

/**
 * The authored filenames a document's source-package edges point at, for one
 * edge kind — {@link SOURCE_ROOT_SPECIFIER} for attached source entry points,
 * {@link DATA_FILE_SPECIFIER} for attached data files. An edge whose target is
 * not in the closure contributes nothing.
 */
function sourcePackagePaths(
  owner: { imports: readonly { specifier: string; identity: string }[] },
  docsByIdentity: ReadonlyMap<string, { filename: string }>,
  specifierPrefix: string,
): string[] {
  return owner.imports
    .filter((edge) => edge.specifier.startsWith(specifierPrefix))
    .map((edge) => docsByIdentity.get(edge.identity)?.filename)
    .filter((filename): filename is string => filename !== undefined);
}

/**
 * A closure-replication read failure whose remedy is SUPPLY: the wanted
 * identity's closure was readable in no space this manager can reach
 * (heuristic origin dry, fallback map dry or every candidate incomplete).
 * Carries the WANTED identity — the identity whose read failed, which for
 * a dependency-recursion frame is the DEPENDENCY's identity, not the
 * entry's (`#replicateClosures()` re-enters with it as `entryIdentity`) —
 * so the failure-registration site can park under the identity a future
 * supply record will name (see `#parkedFailedReplications`).
 *
 * The class deliberately does NOT set `this.name`, so `String(error)` in the
 * `closure-replication-failed` line reads `Error: <reason>`, exactly as it
 * does for a plain `Error` carrying the same reason. That is the form
 * `verification-coverage.md` quotes the line in.
 */
class ClosureReplicationSupplyError extends Error {
  constructor(reason: string, readonly wantedIdentity: string) {
    super(reason);
  }
}

/** One closure replication `#issueReplication()` runs, and what a parked
 * failed one keeps (see `#parkedFailedReplications`): enough to re-issue the
 * ENTRY's full replication — fresh ticket, fresh visited set — when a
 * matching supply records. `delegated` is the original §2b carriage; the
 * accept gate's delegated admission validates completeness, not freshness
 * (engine-wave-sink's protocol.md §2b row), so a late re-issue is the same
 * admission shape as the fire-and-forget original. `copyForLoad` marks a copy
 * a load served from memory issued on its own
 * (`#copyClosureForLoadFromMemory()`), whose target may be a space the
 * session may only read. */
type ClosureReplication = {
  entryIdentity: string;
  fromSpace: MemorySpace;
  toSpace: MemorySpace;
  delegated: WritebackDelegation | undefined;
  copyForLoad: boolean;
};

/** What a serving wave decides about a transaction it accepted
 * (`waveSettlementOf()`). */
type WaveSettlement = Awaited<
  NonNullable<ReturnType<typeof waveSettlementOf>>
>;

/** A shared compilation and the spaces requesting its durable closure. */
type ProgramCompilation = {
  /** Compile and initial persistence completion shared by all callers. */
  readonly promise: Promise<Pattern>;

  /** Spaces whose closures are registered for replication on completion. */
  readonly spaces: Set<MemorySpace>;
};

/** What a cold compile takes in: a verified source closure and its context. */
type ColdCompilationInput = {
  /** Content identity of the closure's entry module. */
  readonly entryIdentity: string;

  /** Authored filename of the entry module. */
  readonly entryFilename: string;

  /** The verified closure's modules, as the compiler takes them. */
  readonly sourceFiles: Source[];

  /** The source-package edges the closure's modules carry. */
  readonly sourcePackages: readonly SourcePackageIdentity[];

  /** The attached data files among `sourceFiles`. */
  readonly dataFiles: readonly string[];

  /** Where the compile resolves fabric imports. */
  readonly space: MemorySpace;

  /** The collector instrumenting the compile, when coverage is on. */
  readonly patternCoverage: PatternCoverageCollector | undefined;
};

/** What one cold compile yields: the compiled module set and its evaluation. */
type ColdCompilationResult = {
  /** The compiled modules, as the compile cache stores them. */
  readonly modules: CacheableModule[];

  /** The evaluation of those modules. */
  readonly result: EvaluateResult;
};

/**
 * A cold compile's output, held for a repair still owed: what a write-back of
 * it into a space takes. The modules are the same bytes in every space; the
 * delegations are writer authority the one space's source closure
 * authenticated, and are written into that space alone.
 */
type RetainedCompile = {
  /** The compiled modules, as the compile cache stores them. */
  readonly modules: CacheableModule[];

  /** The module delegations the verified source closure carried. */
  readonly moduleDelegations: ModuleDelegationMap;

  /** The space whose verified source closure carried those delegations. */
  readonly delegationsSpace: MemorySpace;

  /** The cache variant the modules compiled under. */
  readonly cacheOpts: { runtimeVersion: string };
};

/**
 * A cold compile and evaluation in flight, shared by every space loading its
 * entry identity.
 */
type ColdCompilation = {
  /** Settles with the compiled module set and its evaluation. */
  readonly promise: Promise<ColdCompilationResult>;

  /** Whether the compile step finished, so a later failure is evaluation's. */
  compiled: boolean;
};

/**
 * What a by-identity load's timing row names: the pattern, and how many
 * documents its closure read refused, when it refused any.
 */
function byIdentityLoadDetail(
  entryIdentity: string,
  symbol: string,
  tally: ClosureLoadTally,
): string {
  const name = `${entryIdentity}#${symbol}`;
  return tally.dropped === 0 ? name : `${name} dropped=${tally.dropped}`;
}

/**
 * Records the timing row of a by-identity load the in-memory artifact index
 * served, begun at `loadStart`: outcome `memory` beside the storage-backed
 * outcomes, naming the pattern, so a capture counts the loads that read no
 * storage as well as the ones that did.
 */
function recordLoadFromMemory(
  entryIdentity: string,
  symbol: string,
  loadStart: number,
): void {
  logger.timeDetailed(
    () => `${entryIdentity}#${symbol}`,
    loadStart,
    "compile-cache",
    "load-by-identity",
    "memory",
  );
}

/**
 * Helper for the program caches, which hashes a detached program in its
 * compilation context. Space-aware compilation uses a separate entry because it
 * resolves fabric imports in that space and can produce a durable closure.
 */
function programCompilationKey(
  program: RuntimeProgram,
  space?: MemorySpace,
): string {
  return toURI(
    createRef(
      { src: program, spaceScoped: space !== undefined },
      "pattern source",
    ),
  );
}

/**
 * Helper for `#byteCacheBodiesOrTurn()`, which names the turn at a cold
 * compile of `identities` under `runtimeVersion`: the same for every compile
 * of the same modules, in whatever order they are listed, and fixed in length.
 */
function compileTurnKey(
  runtimeVersion: string,
  identities: readonly string[],
): string {
  return toURI(
    createRef(
      { runtimeVersion, identities: [...identities].sort() },
      "compile turn",
    ),
  );
}

export class PatternManager {
  #runtime: Runtime;

  readonly #sourceUpdates = new WeakMap<
    PreparedSourceUpdate,
    SourceUpdatePreparation
  >();

  /** Cold previews whose next ordinary load must repair the durable cache. */
  readonly #unpersistedPatternRecoveries = new Set<string>();

  /**
   * Maps each storage slot written during this `PatternManager` session to its
   * complete module set. One slot can hold only one closure shape at a time.
   */
  readonly #persistedCompileCacheClosures = new Map<string, string>();

  /**
   * In-flight writes by storage slot. Writes to one storage slot are
   * serialized, and requests for the same closure share the write that is
   * already running.
   */
  #inProgressCompileCacheWrites = new Map<
    string,
    { closureSignature: string; persistence: Promise<void> }
  >();

  /**
   * The writer a test supplies in place of the compile-cache write-back;
   * `undefined` means the manager's own.
   */
  #compileCacheWriter: CompileCacheWriter | undefined = undefined;

  /**
   * How many write-backs of an entry's closure into a space failed this
   * session, by `(space, entryIdentity)`. While the count is under
   * `MAX_COMPILE_CACHE_WRITE_BACK_FAILURES`, a load of the entry there repairs
   * the space (`#owedRepair()`): from the retained compile when one is held
   * (`#retainedCompiles`), else by the storage path, whose cold arm compiles
   * and writes back. A write-back that lands clears the entry.
   */
  readonly #failedCompileCacheRecoveries = new Map<string, number>();

  /**
   * Cold compiles' output held for repairs still owed, by entry identity: a
   * compile whose write-back a preview deferred, or whose write-back failed,
   * leaves its output here, and the load that repairs a space persists these
   * bytes rather than compiling again. Bounded FIFO at
   * `MAX_RETAINED_COMPILES`; an evicted entry costs the repairing load a
   * recompile, never a wrong closure. Entries live for the session.
   */
  readonly #retainedCompiles = new Map<string, RetainedCompile>();

  /**
   * Write-backs in flight through `#issueCacheRepair()`, by
   * `(space, entryIdentity)`. The loads served from memory while one runs
   * issue none of their own, so a write-back that fails counts once against
   * the session's attempts for the space, however many loads awaited it.
   */
  readonly #inProgressCacheRepairs = new Map<string, Promise<void>>();

  /** Compilations in progress, keyed by program content and compilation context. */
  readonly #inProgressCompilations = new Map<string, ProgramCompilation>();

  /**
   * Single-flight dedup for the expensive tail of `loadPatternByIdentity()`
   * (storage closure read plus SES evaluation), keyed by
   * `${space}\0${identity}`. Boot references the same entry several times at
   * once (one load per referencing piece or system pattern); without this every
   * concurrent miss would run its own full closure evaluation. Followers await
   * the leader and then resolve their own symbol from the indexes the leader's
   * evaluation populated — the same path a load arriving after completion
   * takes.
   */
  readonly #inProgressByIdentityLoads = new Map<
    string,
    Promise<Pattern | undefined>
  >();

  /**
   * Cold compiles in flight, keyed by entry identity and compile-cache runtime
   * version. A verified source closure is content-addressed and the bytes it
   * compiles to are a function of it and the compiler alone, so every load of
   * one identity that misses while another's compile runs — in another space,
   * or the preview and ordinary loads of one space — shares the leader's
   * compile and SES evaluation through this map and writes the result back
   * into its own space, as `#inProgressCompilations` lets program compiles
   * do. A finished compile stays until every by-identity load of its identity
   * that was in flight when it finished has settled, so a load whose storage
   * reads outlast the compile still finds it; a failed one leaves at once, so
   * a load retrying on its own behalf never meets it again. Each entry runs
   * inside a by-identity load registered in `#inProgressByIdentityLoads`,
   * which is where the durability barrier sees it.
   */
  readonly #inProgressColdCompiles = new Map<string, ColdCompilation>();

  /**
   * Session-local negative memo for compile failures that are deterministic
   * over a fully loaded, Merkle-verified source closure. Verification failure,
   * absent or incomplete storage, resolution, and evaluation remain retryable.
   * Keyed by `${space}\0${entryIdentity}` and `runtimeVersion` so a version
   * bump re-opens the attempt. Bounded FIFO to cap memory.
   */
  #coldLoadNegativeMemo = new ColdLoadNegativeMemo();

  /**
   * Compiled patterns keyed by program content and compilation context.
   * Requests with and without a space use separate entries; identical programs
   * within a context share compilation. With CFC enforcement, a space-aware
   * entry also records the space holding its closure, so a cross-space cache
   * hit can replicate it into the requested space for fresh-runtime reloads.
   */
  #compiledByContent = new Map<
    string,
    { pattern: Pattern; space?: MemorySpace }
  >();

  /**
   * _The_ in-memory reverse index for content-addressed builder artifacts:
   * module identity → (symbol → live value). The single source for
   * `artifactFromIdentitySync()` (the inverse of the forward
   * `valueToEntryRef()`), populated by _one_ path (`#indexArtifact()`) from
   * _both_ a module's `__cfReg` registrations (hoists and non-exported
   * top-level) _and_ its exports — so callers never look in two places.
   * Session-lifetime, deliberately unbounded: the sync resolution the list
   * builtins and refs-only pattern JSON depend on must never lose an artifact
   * whose module evaluated this session. Entries are live builder artifacts of
   * evaluated modules — the same order of retention the engine's strong
   * implementation index already committed to for their implementation
   * functions. A keyless pattern has no module, and a serving runtime drops its
   * entry through {@link forgetKeylessPattern} when it releases the piece.
   *
   * The forward value → `{identity, symbol}` map lives at module level in
   * `builder/pattern-metadata.ts`
   * (`setArtifactEntryRef()`/`getArtifactEntryRef()`) so builder-layer copy
   * sites can carry refs onto derived copies without a `PatternManager` handle.
   */
  readonly #addressableByIdentity = new Map<string, Map<string, unknown>>();

  /** See {@link keepKeylessPattern}. */
  readonly #keptKeylessIdentities = new Set<string>();

  /**
   * Bound for the module-_namespace_ cache (`#modulesByIdentity`) only; its
   * misses recover through the async storage-backed load. An instance field so
   * tests can shrink it.
   */
  #maxEvaluatedModuleCacheSize = MAX_EVALUATED_MODULE_CACHE_SIZE;

  /** ESM content-addressed compile-cache instrumentation. */
  #esmCacheStats = { hits: 0, misses: 0, byIdentityHits: 0 };

  /**
   * In-memory identity → module-namespace cache. Populated for _every_ module
   * of an evaluated ESM bundle (keyed by prefix-free content identity), so a
   * by-identity load of a sub-pattern reuses the already-live module from its
   * parent's bundle instead of re-reading the closure from storage and
   * re-evaluating it in SES. Content-addressed, so a hit is always the same
   * bytes — never stale. Bounded (FIFO) to cap memory.
   */
  readonly #modulesByIdentity = new Map<string, { exports: Exports }>();

  /**
   * Program entry module identity → the identities of every module that
   * program evaluated with, and the source file each was evaluated from, from
   * the latest evaluation that ran it as its main module. A release of a
   * pattern reads it to say which modules' writer stamps the release's schema
   * can carry (see `programModuleIdentities`), and a review of an update to it
   * what delegations that update proposes (see
   * `proposedSourceUpdateDelegations`).
   */
  readonly #programModules = new Map<string, {
    readonly identities: ReadonlySet<string>;
    readonly filenames: ReadonlyMap<string, string>;
  }>();

  /**
   * In-flight compiled-cache write-backs; awaited by
   * `flushCompileCacheWrites()` for graceful shutdown and deterministic tests.
   * Cold compile write-backs are awaited by `compilePattern()`; recovery and
   * replication paths may still run in the background.
   */
  readonly #compileCacheWrites = new Set<Promise<unknown>>();

  /**
   * The watches on what the serving waves decide about committed write-backs
   * (`#watchCacheWriteDurability()`). Kept apart from `#compileCacheWrites`:
   * a watch resolves only when its wave commits or is abandoned, so a barrier
   * awaited from inside that wave, `flushCompileCacheWrites()` or the
   * scheduler's pending-commit barrier, would wait on the wave it is in.
   * `compileCacheWriteOutcomesSettled()` is the wait for these.
   */
  readonly #compileCacheWriteOutcomes = new Set<Promise<unknown>>();

  /**
   * Closure write-backs that replication must observe before reading its origin
   * space. Tracked separately because the replication promise also lives in
   * `#compileCacheWrites` and cannot await itself.
   */
  readonly #pendingCacheWriteBacks = new Set<Promise<unknown>>();

  /**
   * Spaces a closure persist is in flight into, by module identity — every
   * identity of the persisting set, as `#persistedClosureSpaces` records
   * them once the persist is durable — with the count of persists into each.
   * A load served from memory consults both (`#copyClosureForLoadFromMemory()`):
   * a space in either needs no copy, and a space in either can be a copy's
   * origin, since a replication awaits the in-flight persists before it
   * reads. A space leaves an identity's entry when the last persist into it
   * under that identity settles, whichever way it settled.
   */
  readonly #closurePersistsInFlight = new Map<
    string,
    Map<MemorySpace, number>
  >();

  /**
   * Copies issued for loads served from memory, by `(space, identity)` for
   * every module the copied program evaluated with — one copy per space
   * and program for the session. A copy that fails for want of a supplier
   * parks and re-issues as any replication does; one whose write fails
   * logs once, and a later session that writes the closure supplies the
   * space. Growth: bounded by the spaces × the module identities of the
   * programs copied into them.
   */
  readonly #closureCopiesIssued = new Set<string>();

  /**
   * In-flight replications keyed by _target_ space, ordered by a monotonic
   * ticket. A replication's origin may itself be mid-supply by an earlier
   * replication _into_ it (e.g. the content-cache hit's fire-and-forget sibling
   * ahead of the runner's cross-space child replication in one handler run); a
   * one-shot origin read would then fail with nothing ever re-issuing it, and
   * the target space's demanded roots would park `pattern-unloadable` forever.
   * The sibling lives in `#compileCacheWrites`, the one set the origin read
   * must _not_ await wholesale (it would await itself), so replications also
   * register _here_ and the read awaits only the _strictly older_ entries
   * targeting its origin — registration order keeps the await graph acyclic (no
   * from/to mutual wait), and genuine absence still throws loudly after the
   * awaited siblings settle.
   */
  #replicationsIntoSpace = new Map<
    MemorySpace,
    Set<{ ticket: number; settled: Promise<unknown> }>
  >();

  #nextReplicationTicket = 0;

  /**
   * Spaces this manager _durably_ persisted an entry's closure into (recorded
   * at the two tracked persists' success, and forgotten when a serving wave
   * withdraws a write it had accepted — `#watchCacheWriteDurability()`;
   * session-lifetime otherwise — a later slot invalidation forces a re-verify
   * on read, and the fallback read re-verifies fail-closed anyway, so a stale
   * record costs one failed read, never a wrong copy). These are
   * `#replicateClosures()`' _fallback origins_: the caller-named origin is a
   * provenance heuristic — the in-memory artifact index serves patterns with
   * no per-space persist, so a running piece's space can lack the closure
   * entirely — while the closure is content-addressed, so
   * any recorded persist target holds a complete, integrity-gated closure
   * under each variant recorded for it.
   * A load served from memory consults it too, with
   * `#closurePersistsInFlight`, to tell whether its own space holds the
   * closure and which space to copy it from
   * (`#copyClosureForLoadFromMemory()`).
   * Each space maps to the compile-cache runtime versions the compiled
   * closure was written there under, so that a replication reads an origin
   * under a variant the origin holds; a persist of the source closure alone
   * adds none.
   * Growth: bounded by the module identities × spaces this manager actually
   * persisted × the variants it wrote there.
   */
  #persistedClosureSpaces = new Map<string, Map<MemorySpace, Set<string>>>();

  /**
   * The stamp repairs of closures, by `stringTupleKey([space, identity])`,
   * that this session has under way or refused, each resolving to its
   * outcome, or to `undefined` where it threw. A preparation that finds a
   * repair under way waits for it rather than starting another. A refusal
   * stands until the records change, so it is not tried again here. Any other
   * outcome is forgotten once reached: a conflict is a race the next load may
   * win, and a session refused write access may be granted it.
   */
  #stampRepairs = new Map<
    string,
    Promise<CompileCacheStampRepair | undefined>
  >();

  /**
   * Failed replications _parked_ for event-driven re-supply (the one supplier
   * timing no await can see is a supplier that has not _started_ by consult
   * time, so the failure parks and the supply's own _record_ re-issues it).
   * Keyed by the _wanted_ identity — the identity whose _read_ failed, which
   * for a dependency-recursion frame is the _dependency_'s identity, not the
   * entry's: the dependency's supplier records the dependency's own module
   * identities, so an entry-keyed registry would miss exactly that record
   * event. The inner map keys by (entry, from, to) so a re-registration after a
   * failed re-issue _replaces_ its predecessor instead of accumulating. Entries
   * drop at wake time — one wake per matching persist event; a re-issue that
   * fails again re-parks and waits for the _next_ record, so there is no
   * self-clocking loop — and otherwise die with the session. Growth:
   * FIFO-capped at `MAX_PARKED_FAILED_REPLICATIONS` wanted keys (loud
   * eviction); a stale park costs one wasted loud re-issue on a matching
   * record, never a wrong copy (the re-issue re-runs the full verified,
   * fail-closed read). The cap bounds _wanted keys_ only — the inner (entry,
   * from, to) map is deliberately not capped in its own right: filling one
   * takes that many _distinct_ real supply failures for a single identity, each
   * carrying its own loud failure and park line, and _one_ matching record
   * wakes the whole set at once.
   */
  #parkedFailedReplications = new Map<
    string,
    Map<string, ClosureReplication>
  >();

  /**
   * Records a durable closure persist's target, and the compile-cache
   * `runtimeVersion` its compiled closure was written under when it wrote
   * one, for `#replicateClosures()`' fallback-origin read — under EVERY module
   * identity of the persisted set, not just the persist call's entry: the
   * write functions persist one addressable doc per module, and the
   * replicated entry is routinely a MODULE of a larger compiled closure
   * (a pattern served from the in-memory index carries its own module's
   * identity while the space was supplied by its importer's persist).
   *
   * Also the WAKE for `#parkedFailedReplications`: a recorded supply re-issues
   * every parked failed replication WANTING the recorded identity. Skip
   * parks whose `toSpace` is the recorded space — a record for the child
   * itself cannot feed the read (the fallback loop skips `toSpace`), and
   * the re-issue's own success records into its `toSpace`, so this filter
   * is also what keeps a heal from waking itself. A record into a park's
   * `fromSpace` DOES wake it: the re-issue's PRIMARY read consults that
   * space. The re-issue is fire-and-forget via `queueMicrotask`: this
   * method runs inside the persistence promise a compile AWAITS, so the
   * hook must add neither latency nor a throw to that chain.
   */
  #recordPersistedClosureSpaces(
    identities: Iterable<string>,
    space: MemorySpace,
    runtimeVersion: string | undefined,
  ): void {
    for (const identity of identities) {
      let spaces = this.#persistedClosureSpaces.get(identity);
      if (spaces === undefined) {
        spaces = new Map();
        this.#persistedClosureSpaces.set(identity, spaces);
      }
      let versions = spaces.get(space);
      if (versions === undefined) {
        versions = new Set();
        spaces.set(space, versions);
      }
      if (runtimeVersion !== undefined) versions.add(runtimeVersion);
      const parked = this.#parkedFailedReplications.get(identity);
      if (parked === undefined) continue;
      for (const [key, record] of [...parked]) {
        if (record.toSpace === space) continue;
        parked.delete(key);
        queueMicrotask(() => {
          try {
            logger.warn("closure-replication-reissued", () => [
              `entry=${record.entryIdentity}`,
              `wanted=${identity}`,
              `from=${record.fromSpace}`,
              `to=${record.toSpace}`,
              `trigger=persist-record:${space}`,
            ]);
            this.#issueReplication(record, { wantedIdentity: identity });
            // deno-coverage-ignore-start -- nothing in the re-issue path
            // throws synchronously: the replication is an `async` call
          } catch (error) {
            // Defensive: a future edit that does throw here must surface
            // loudly rather than as an unhandled microtask error.
            logger.error("closure-replication-reissue-error", () => [
              `entry=${record.entryIdentity}`,
              `wanted=${identity}`,
              String(error),
            ]);
          }
          // deno-coverage-ignore-stop
        });
      }
      if (parked.size === 0) this.#parkedFailedReplications.delete(identity);
    }
  }

  /**
   * Forgets that `space` holds the closure modules `identities` name, as
   * `#recordPersistedClosureSpaces()` recorded it. A module another persist
   * wrote there durably is forgotten with them, which costs a later write of
   * it that changes nothing.
   */
  #forgetPersistedClosureSpace(
    identities: Iterable<string>,
    space: MemorySpace,
  ): void {
    for (const identity of identities) {
      const spaces = this.#persistedClosureSpaces.get(identity);
      if (spaces === undefined) continue;
      spaces.delete(space);
      if (spaces.size === 0) this.#persistedClosureSpaces.delete(identity);
    }
  }

  /**
   * Helper for the tracked persists, which watches what the serving waves do
   * with the transactions a write-back of `identities` into `space` committed
   * (`settlements`). A serving runtime's commit resolves once a wave accepts
   * the transaction, and the wave can still withdraw it when it commits, so
   * the persist recorded a write that may not land. A withdrawn write is a
   * failed one: the space is forgotten as a holder of the closure, and, for
   * a write the runtime made as itself (`retained`), the space is owed the
   * repair a failed write-back is owed, paid from the retained compile by the
   * next load in the space (`#owedRepair()`). A withdrawal acts even when a
   * later write recorded the space meanwhile: that write may have changed
   * nothing, read against the replica the withdrawn write had already
   * changed, so it holds nothing on its own; and when it did land, acting
   * costs one write back that changes nothing. Tracked in
   * `#compileCacheWriteOutcomes` until the waves have decided.
   */
  #watchCacheWriteDurability(
    space: MemorySpace,
    entryIdentity: string,
    identities: readonly string[],
    settlements: readonly Promise<WaveSettlement>[],
    retained: RetainedCompile | undefined,
  ): void {
    if (settlements.length === 0) return;
    const watch = Promise.all(settlements).then((outcomes) => {
      const withdrawal = outcomes.find((outcome) => outcome.error !== undefined)
        ?.error;
      if (withdrawal === undefined) return;
      this.#forgetPersistedClosureSpace(identities, space);
      if (retained !== undefined) {
        this.#persistedCompileCacheClosures.delete(
          compileCachePersistenceSlotKey(
            space,
            entryIdentity,
            retained.cacheOpts,
          ),
        );
        this.#retainCompile(entryIdentity, retained);
        const recoveryKey = compileCacheRecoveryKey(space, entryIdentity);
        this.#failedCompileCacheRecoveries.set(
          recoveryKey,
          (this.#failedCompileCacheRecoveries.get(recoveryKey) ?? 0) + 1,
        );
      }
      logger.warn("compile-cache-writeback-withdrawn", () => [
        `entry=${entryIdentity}`,
        `space=${space}`,
        withdrawal.message,
      ]);
    });
    this.#compileCacheWriteOutcomes.add(watch);
    watch.finally(() => this.#compileCacheWriteOutcomes.delete(watch));
  }

  /**
   * Registers a failed replication: parks `record` under `wantedIdentity` so
   * a future matching supply record re-issues it (see
   * `#parkedFailedReplications` and the wake in
   * `#recordPersistedClosureSpaces()`).
   *
   * With `checkRecordedSupply` (first-time failures only — never the re-park of
   * a failed re-issue), consult `#persistedClosureSpaces` ONCE for the wanted
   * identity and re-issue IMMEDIATELY when a usable record already exists: the
   * record EVENT has already passed and may never recur (a supplier that
   * completed entirely inside the failing attempt's read window records before
   * the failure registers, and parking then would wait for an event that
   * already happened). Usable means any recorded space except `toSpace` (the
   * fallback read skips the target; a record into the attempt's own `fromSpace`
   * IS usable — the re-issue's primary read consults it). The check is skipped
   * for failed re-issues because their read just consulted this very map — an
   * immediate retry could only spin on state it already read; the next matching
   * record wakes them instead. So immediate re-issues are bounded by original
   * failures, wake re-issues by matching persist events — no timers, no
   * polling, no self-clocking loop anywhere.
   */
  #registerFailedReplication(
    wantedIdentity: string,
    record: ClosureReplication,
    checkRecordedSupply: boolean,
  ): void {
    if (checkRecordedSupply) {
      let usable = false;
      for (
        const space of this.#persistedClosureSpaces.get(wantedIdentity)
          ?.keys() ?? []
      ) {
        if (space !== record.toSpace) {
          usable = true;
          break;
        }
      }
      if (usable) {
        logger.warn("closure-replication-reissued", () => [
          `entry=${record.entryIdentity}`,
          `wanted=${wantedIdentity}`,
          `from=${record.fromSpace}`,
          `to=${record.toSpace}`,
          "trigger=recorded-at-registration",
        ]);
        this.#issueReplication(record, { wantedIdentity });
        return;
      }
    }
    let parked = this.#parkedFailedReplications.get(wantedIdentity);
    if (parked === undefined) {
      parked = new Map();
      this.#parkedFailedReplications.set(wantedIdentity, parked);
      for (
        const oldest of evictOldest(
          this.#parkedFailedReplications,
          MAX_PARKED_FAILED_REPLICATIONS,
        )
      ) {
        logger.warn("closure-replication-park-evicted", () => [
          `wanted=${oldest}`,
          `cap=${MAX_PARKED_FAILED_REPLICATIONS}`,
        ]);
      }
    }
    parked.set(
      `${record.entryIdentity}\0${record.fromSpace}\0${record.toSpace}`,
      record,
    );
    logger.warn("closure-replication-parked", () => [
      `entry=${record.entryIdentity}`,
      `wanted=${wantedIdentity}`,
      `from=${record.fromSpace}`,
      `to=${record.toSpace}`,
    ]);
  }

  /** Constructs an instance serving `runtime`. */
  constructor(runtime: Runtime) {
    this.#runtime = runtime;
  }

  //
  // Instance members
  //

  /**
   * The in-flight and cached compilation tables, the retained compiles, the
   * spaces recorded as holding each closure, the module-cache bound, the
   * compile-cache writer a test may supply, and the four closure steps that
   * a test drives directly; a replication driven here runs under a fresh
   * ticket, as one issued by the manager does.
   */
  get accessForTestingOnly(): {
    readonly addressableByIdentity: Map<string, Map<string, unknown>>;
    compileCacheWriter: CompileCacheWriter | undefined;
    readonly compileCacheWrites: Set<Promise<unknown>>;
    readonly inProgressByIdentityLoads: Map<
      string,
      Promise<Pattern | undefined>
    >;
    readonly inProgressCompilations: Map<string, ProgramCompilation>;
    maxEvaluatedModuleCacheSize: number;
    readonly modulesByIdentity: Map<string, { exports: Exports }>;
    readonly persistedClosureSpaces: ReadonlyMap<
      string,
      ReadonlyMap<MemorySpace, ReadonlySet<string>>
    >;
    readonly persistedCompileCacheClosures: Map<string, string>;
    readonly retainedCompiles: Map<string, RetainedCompile>;
    hasStoredCompileCacheClosure(
      space: MemorySpace,
      modules: readonly CacheableModule[],
      entryIdentity: string,
      opts: { runtimeVersion: string },
      moduleDelegations?: ModuleDelegationMap,
    ): Promise<boolean>;
    persistCompileCacheTracked(
      space: MemorySpace,
      modules: CacheableModule[],
      entryIdentity: string,
      opts: { runtimeVersion: string },
      moduleDelegations?: ModuleDelegationMap,
      delegated?: WritebackDelegation,
    ): Promise<void>;
    replicateClosures(
      entryIdentity: string,
      fromSpace: MemorySpace,
      toSpace: MemorySpace,
      visited?: Set<string>,
      delegated?: WritebackDelegation,
    ): Promise<void>;
  } {
    // deno-lint-ignore no-this-alias
    const outerThis = this;
    return {
      addressableByIdentity: this.#addressableByIdentity,
      get compileCacheWriter() {
        return outerThis.#compileCacheWriter;
      },
      set compileCacheWriter(value) {
        outerThis.#compileCacheWriter = value;
      },
      compileCacheWrites: this.#compileCacheWrites,
      inProgressByIdentityLoads: this.#inProgressByIdentityLoads,
      inProgressCompilations: this.#inProgressCompilations,
      get maxEvaluatedModuleCacheSize() {
        return outerThis.#maxEvaluatedModuleCacheSize;
      },
      set maxEvaluatedModuleCacheSize(value) {
        outerThis.#maxEvaluatedModuleCacheSize = value;
      },
      modulesByIdentity: this.#modulesByIdentity,
      persistedClosureSpaces: this.#persistedClosureSpaces,
      persistedCompileCacheClosures: this.#persistedCompileCacheClosures,
      retainedCompiles: this.#retainedCompiles,
      hasStoredCompileCacheClosure: (
        space,
        modules,
        entryIdentity,
        opts,
        moduleDelegations,
      ) =>
        this.#hasStoredCompileCacheClosure(
          space,
          modules,
          entryIdentity,
          opts,
          moduleDelegations,
        ),
      persistCompileCacheTracked: (
        space,
        modules,
        entryIdentity,
        opts,
        moduleDelegations,
        delegated,
      ) =>
        this.#persistCompileCacheTracked(
          space,
          modules,
          entryIdentity,
          opts,
          moduleDelegations,
          delegated,
        ),
      replicateClosures: (
        entryIdentity,
        fromSpace,
        toSpace,
        visited,
        delegated,
      ) =>
        this.#replicateClosures(
          entryIdentity,
          fromSpace,
          toSpace,
          visited,
          delegated,
          this.#nextReplicationTicket++,
        ),
    };
  }

  /**
   * Counters for the ESM content-addressed compile cache:
   * - `byIdentityHits`: warm loads served directly by entry identity (no
   *   resolve, no compile — the fast path);
   * - `hits`: warm loads that still resolved but reused cached bodies (skipped
   *   only the TS compile);
   * - `misses`: cold compiles (also written back).
   */
  getCompileCacheStats(): {
    hits: number;
    misses: number;
    byIdentityHits: number;
  } {
    return { ...this.#esmCacheStats };
  }

  /**
   * The version a compile in this runtime caches its compiled code under: the
   * build's compile-cache runtime version, with the suffix of this runtime's
   * instance naming mode and of `options.patternCoverage`. `undefined` when the
   * build has no compile-cache runtime version, in which case no compiled code
   * is cached at all.
   */
  async compileCacheRuntimeVersion(
    options: { patternCoverage: boolean },
  ): Promise<string | undefined> {
    return moduleByteCacheRuntimeVersion(
      await getCompileCacheRuntimeVersion(),
      {
        patternCoverage: options.patternCoverage,
        instanceNames: namesInstances(this.#runtime.experimental),
      },
    );
  }

  /** The sizes of the in-memory compiled-code caches. */
  getSizes(): PatternManagerSizes {
    return {
      compiledPrograms: this.#compiledByContent.size,
      evaluatedModules: this.#modulesByIdentity.size,
      indexedModules: this.#addressableByIdentity.size,
      inProgressCompilations: this.#inProgressCompilations.size,
    };
  }

  /**
   * Resolve once all in-flight compiled-cache write-backs have settled: their
   * transactions committed, which on a serving runtime is a wave's acceptance.
   * What the waves then decide is `compileCacheWriteOutcomesSettled()`'s.
   */
  async flushCompileCacheWrites(): Promise<void> {
    await Promise.allSettled([...this.#compileCacheWrites]);
  }

  /**
   * Resolve once every serving wave holding a committed write-back has
   * decided it, and a withdrawal has been acted on
   * (`#watchCacheWriteDurability()`). Awaited only once the waves in question
   * can commit: from inside one of them it waits on itself.
   */
  async compileCacheWriteOutcomesSettled(): Promise<void> {
    await Promise.allSettled([...this.#compileCacheWriteOutcomes]);
  }

  /**
   * Whether any pattern work that produces or persists PROGRAM DOCS is in
   * flight: a by-identity load (whose cold-load arm recompiles and RE-PERSISTS
   * a space's program closure) or a compile-cache write-back (which IS the
   * program-materialization commit). Consulted by the client durability barrier
   * (`Scheduler.idleWithPendingCommits`): the barrier's contract is "once it
   * resolves, tearing the page down loses no writes", and a program commit
   * issued from a post-arrival load chain is exactly a write a reload would
   * otherwise kill. Three registries cover the chains end to end:
   * `#inProgressCompilations` registers SYNCHRONOUSLY at `compileOrGetPattern`
   * — which `compile-and-run` launches as a FLOATING promise, so nothing else
   * holds the scheduler while TypeScript compiles — and its promise resolves
   * only after `compilePattern` has awaited persistence; the single-flight load
   * slot registers in the load's first awaits (before any storage read); and
   * the persistence slot registers at `#persistCompileCacheTracked` entry. A
   * chain running when the barrier's fixpoint drains is visible through
   * whichever registry currently holds it.
   */
  hasPendingPatternWork(): boolean {
    return this.#inProgressCompilations.size > 0 ||
      this.#inProgressByIdentityLoads.size > 0 ||
      this.#compileCacheWrites.size > 0;
  }

  /**
   * Settle every currently-registered in-progress compilation,
   * by-identity load, and compile-cache write-back (failures SETTLE —
   * allSettled by contract: they are the original caller's to surface,
   * never the barrier's to hang on). Work registered WHILE awaiting is
   * the caller's to re-check: the scheduler barrier re-evaluates from
   * scratch after each settle, the same joint-fixpoint structure
   * pending commits use, so a chain that registers its follow-on work
   * mid-await is seen by the next pass.
   */
  async pendingPatternWorkSettled(): Promise<void> {
    await Promise.allSettled([
      ...Array.from(
        this.#inProgressCompilations.values(),
        ({ promise }) => promise,
      ),
      ...this.#inProgressByIdentityLoads.values(),
      ...this.#compileCacheWrites,
    ]);
  }

  /**
   * Attach a rehydration `program` to a hand-built pattern object (one with no
   * module-scope entry ref). Source-bearing tests/builtins that construct a
   * Pattern in hand use it to associate the pattern's source, so that
   * `getPatternProgram` (and thus `getPatternProgramBySync`) returns it. No-op
   * when the pattern already carries a program. Walks to the derivation root so
   * a copy inherits the association.
   */
  associatePatternProgram(
    pattern: Pattern | Module,
    src: RuntimeProgram | string,
  ): void {
    const root = resolveOriginal(pattern as Pattern);
    if (getPatternProgram(root)) return;
    if (typeof src === "string") {
      setPatternProgram(root, {
        main: "/main.tsx",
        files: [{ name: "/main.tsx", contents: src }],
      });
    } else {
      setPatternProgram(root, src);
    }
  }

  /**
   * Give a hand-built pattern a content-addressed `{ identity, symbol }` pointer
   * and index it so `artifactFromIdentitySync` / `loadPatternByIdentity` resolve
   * it in-session — the manual analog of what `compilePattern` does for an ESM
   * pattern. The caller asserts trust for `pattern` (same host-trust model as
   * `Runtime.unsafeTrustPattern`); the pattern is branded so it is treated as a
   * verified-loaded pattern. SESSION-ONLY: there is no source/compiled closure
   * behind a synthetic identity, so a fresh-runtime reload of such a pointer is
   * unrecoverable. Intended for runner internals and tests that exercise the
   * by-identity resume path without a compiled bundle.
   */
  associatePatternIdentity(
    pattern: Pattern,
    ref: { identity: string; symbol: string },
  ): void {
    brandTrustedPattern(pattern);
    this.#indexArtifact(ref.identity, ref.symbol, pattern);
  }

  /**
   * The session pointer for a KEYLESS (hand-built) pattern — one with no
   * content-addressed entry ref (it never went through an ESM compile). The
   * identity is a CONTENT hash of the pattern's structure (`createRef`), so two
   * structurally-identical hand-built patterns share one identity: a lift that
   * returns the same sub-pattern shape on every run does not churn its result
   * cell's pointer. The pattern is branded + indexed so
   * `artifactFromIdentitySync` / `loadPatternByIdentity` resolve it.
   * SESSION-ONLY (no source/compiled closure behind a hand-built structure
   * hash).
   */
  ensureKeylessPatternIdentity(
    pattern: Pattern,
  ): { identity: string; symbol: string } {
    const root = resolveOriginal(pattern);
    const existing = getArtifactEntryRef(root);
    if (existing) {
      // An identity another pattern of the same structure was released under.
      if (
        PatternManager.isKeylessPatternIdentity(existing.identity) &&
        !this.#addressableByIdentity.has(existing.identity)
      ) this.associatePatternIdentity(root, existing);
      return existing;
    }
    // Mint-site tripwire: the sanctioned keyless population is runtime-BUILT
    // pattern values — the transformer hoists all source-authored
    // lift()/handler() code to cf:module, so a COMPILED pattern reaching this
    // mint means its content-addressed association went missing (a registration
    // that never ran, or a ref lost to shadowing). The source path is stamped
    // by the same module-indexing loop that assigns entry refs
    // (`registerEvaluatedModules`), so "has a source path, needs a mint" is
    // that bug surfacing — count it and say so loudly.
    if (getPatternSourcePath(root) !== undefined) {
      this.keylessMintAnomalies++;
      logger.warn("keyless-mint-missing-association", () => [
        "minting a session keyless identity for a MODULE-INDEXED pattern",
        `(source ${getPatternSourcePath(root)}) — its content-addressed`,
        "association is missing; this should never happen for compiled code",
      ]);
    }
    const identity = `${KEYLESS_PATTERN_IDENTITY_PREFIX}${
      fromURI(toURI(createRef(root, "pattern")))
    }`;
    const ref = { identity, symbol: "default" };
    this.associatePatternIdentity(root, ref);
    return ref;
  }

  /**
   * Drops a keyless pattern's index entry once nothing will ask for it. A start
   * that later names the identity finds what a fresh session finds. An identity
   * that is not keyless stays, since a module's artifacts last the session, and
   * so does one {@link keepKeylessPattern} names.
   */
  forgetKeylessPattern(identity: string): void {
    if (
      PatternManager.isKeylessPatternIdentity(identity) &&
      !this.#keptKeylessIdentities.has(identity)
    ) this.#addressableByIdentity.delete(identity);
  }

  /**
   * Indexes a keyless pattern a piece that keeps running was started from, for
   * the rest of the session. Results of one structure share an identity, so
   * another such result's release would otherwise take the entry away.
   */
  keepKeylessPattern(pattern: Pattern): void {
    this.#keptKeylessIdentities.add(
      this.ensureKeylessPatternIdentity(pattern).identity,
    );
  }

  /**
   * Count of keyless mints that hit a module-indexed pattern (see the
   * tripwire in {@link ensureKeylessPatternIdentity}). Always expected to be
   * zero; test suites assert on it to prove the runtime keyless population is
   * runtime-built values only.
   */
  keylessMintAnomalies = 0;

  /**
   * Session-side resolution hints for _keyless_ list-builtin ops, keyed by the
   * node's immutable inputs-doc address (`<space>\0<id>`). A keyless op's
   * durable inputs carry its full embedded graph (the never-durable contract
   * forbids the keyless `$patternRef` sentinel there), but the embedded
   * round-trip corrupts nested output-alias defer levels, so the _same_ session
   * that instantiated the node resolves the pristine artifact through this map
   * instead. Entries are session-lifetime like the artifact index; a fresh
   * session re-instantiates the node and re-registers. Content-addressed key,
   * so two structurally identical nodes share one (equally valid) entry.
   */
  #keylessOpRefsByInputsDoc = new Map<
    string,
    { identity: string; symbol: string }
  >();

  /** Record that the node whose immutable inputs doc is `inputsDocKey`
   * carries a keyless op resolvable in-session as `ref` (already minted and
   * indexed via {@link ensureKeylessPatternIdentity}). */
  registerKeylessOpResolution(
    inputsDocKey: string,
    ref: { identity: string; symbol: string },
  ): void {
    this.#keylessOpRefsByInputsDoc.set(inputsDocKey, ref);
  }

  /** The pristine in-session artifact for a keyless op registered under
   * `inputsDocKey`, or undefined (no registration this session — the reader
   * is not the instantiating session, so the embedded graph is all there
   * is). */
  keylessOpPatternFor(inputsDocKey: string): Pattern | undefined {
    const ref = this.#keylessOpRefsByInputsDoc.get(inputsDocKey);
    if (!ref) return undefined;
    const live = this.artifactFromIdentitySync(ref.identity, ref.symbol);
    return live !== undefined && isTrustedPattern(live)
      ? live as Pattern
      : undefined;
  }

  /**
   * Make a cross-space child piece independently loadable from its own space. A
   * fresh runtime navigating to a `Factory.inSpace(...)` child loads pattern
   * artifacts from the CHILD's space — but the parent bundle's compile-cache
   * write-back targets the space the parent compiled into, so without this copy
   * the child space has nothing to load from. Replicates the content-addressed
   * source + compiled closures into `toSpace` when the pattern carries an
   * artifact entry ref (the by-identity reload path — the only one a
   * `{ identity, symbol }` piece pointer can take).
   *
   * Closure replication is fire-and-forget (tracked in `#compileCacheWrites`,
   * awaited by `flushCompileCacheWrites`): the child is loadable in-session
   * regardless, this only affects fresh runtimes. A failure is logged and
   * retried on the next child creation and on the next persist event — never on
   * the caller's commit path. (The persist-event retry: a supply-timing failure
   * parks under the WANTED identity and `#recordPersistedClosureSpaces`
   * re-issues it when a matching supply records — see
   * `#parkedFailedReplications`. Genuine absence — an identity no server-side
   * persist ever records — logs one loud failure per attempt and is never
   * re-issued, because only a matching persist record wakes a park.)
   */
  replicatePatternToSpace(
    pattern: Pattern | Module,
    toSpace: MemorySpace,
    fromSpace: MemorySpace,
    delegated?: WritebackDelegation,
  ): void {
    if (toSpace === fromSpace) return;

    const entryRef = this.getArtifactEntryRef(pattern);
    if (!entryRef) {
      logger.debug("closure-replication-skipped", () => [
        `from=${fromSpace}`,
        `to=${toSpace}`,
        "reason=no-artifact-entry",
      ]);
      return;
    }
    this.#issueReplication({
      entryIdentity: entryRef.identity,
      fromSpace,
      toSpace,
      delegated,
      copyForLoad: false,
    });
  }

  /** Issue one closure replication fire-and-forget: fresh ticket and
   * registration in `#replicationsIntoSpace` BEFORE the async body starts
   * (so a replication issued later in the same synchronous stretch
   * observes this entry when it awaits its origin's suppliers) and in
   * `#compileCacheWrites` (so `flushCompileCacheWrites` and the durability
   * barrier observe it). Shared by `replicatePatternToSpace` and the
   * re-issues of parked failures, so a re-issued replication is a FULL fresh
   * replication — same ticket discipline, same acyclicity (the ticket
   * await stays strictly-older-only; compiles and loads never await
   * replications), same idempotent diff-to-no-op persists.
   *
   * Failures log the loud one-shot line; a SUPPLY-class failure
   * (the wanted identity readable nowhere — never a store-level throw or
   * a persist failure) additionally parks for event-driven re-supply.
   * `reissueOf` marks a park-triggered re-issue: its success logs the
   * heal line, and its failure re-parks WITHOUT the registration-time
   * map check — the failed attempt's read just consulted the map, so an
   * immediate retry could only spin on state it already read; the next
   * matching record wakes it instead.
   *
   * A copy a load issued on its own (`copyForLoad`) that its target refuses
   * for want of a grant logs `closure-copy-refused` instead: the session may
   * only read that space, which is no fault, and no re-run can supply the
   * grant.
   *
   * Each replication logs `closure-replication-issued` and then exactly one
   * of `closure-replication-committed`, once its writes have been accepted,
   * `closure-copy-refused` or `closure-replication-failed`, all at info or
   * above and all naming its ticket, so a space left without a closure shows
   * in the log whether its copy was issued and how it ended. A serving wave
   * that later withdraws a write it accepted logs
   * `compile-cache-writeback-withdrawn` with the entry and the space. */
  #issueReplication(
    replication: ClosureReplication,
    reissueOf?: { wantedIdentity: string },
  ): void {
    const { entryIdentity, fromSpace, toSpace, delegated, copyForLoad } =
      replication;
    const ticket = this.#nextReplicationTicket++;
    const issuedAt = performance.now();
    logger.info("closure-replication-issued", () => [
      `entry=${entryIdentity}`,
      `from=${fromSpace}`,
      `to=${toSpace}`,
      `ticket=${ticket}`,
      ...(reissueOf !== undefined
        ? ["trigger=reissue"]
        : copyForLoad
        ? ["trigger=load-from-memory"]
        : []),
    ]);
    const settled = this.#replicateClosures(
      entryIdentity,
      fromSpace,
      toSpace,
      undefined,
      delegated,
      ticket,
    ).then(() => {
      logger.info("closure-replication-committed", () => [
        `entry=${entryIdentity}`,
        `to=${toSpace}`,
        `ticket=${ticket}`,
        `ms=${Math.round(performance.now() - issuedAt)}`,
      ]);
      if (reissueOf !== undefined) {
        logger.warn("closure-replication-healed", () => [
          `entry=${entryIdentity}`,
          `wanted=${reissueOf.wantedIdentity}`,
          `from=${fromSpace}`,
          `to=${toSpace}`,
        ]);
      }
    }).catch((error) => {
      if (copyForLoad && isGrantRefusal(error)) {
        logger.info("closure-copy-refused", () => [
          `entry=${entryIdentity}`,
          `from=${fromSpace}`,
          `to=${toSpace}`,
          `ticket=${ticket}`,
          String(error),
        ]);
        return;
      }
      logger.error("closure-replication-failed", () => [
        `entry=${entryIdentity}`,
        `from=${fromSpace}`,
        `to=${toSpace}`,
        `ticket=${ticket}`,
        String(error),
      ]);
      if (error instanceof ClosureReplicationSupplyError) {
        this.#registerFailedReplication(
          error.wantedIdentity,
          replication,
          reissueOf === undefined,
        );
      }
    });
    // The set stays in the map while it holds a registration, so it is the
    // map's entry when this registration leaves it.
    const intoTarget = this.#replicationsIntoSpace.get(toSpace) ?? new Set();
    this.#replicationsIntoSpace.set(toSpace, intoTarget);
    const registration = { ticket, settled };
    intoTarget.add(registration);
    settled.finally(() => {
      intoTarget.delete(registration);
      if (intoTarget.size === 0) this.#replicationsIntoSpace.delete(toSpace);
    });
    this.#compileCacheWrites.add(settled);
    settled.finally(() => this.#compileCacheWrites.delete(settled));
  }

  /**
   * Whether `space` is owed a repair of `entryIdentity`'s closure: a
   * write-back there failed, or a preview compiled there and persisted
   * nothing — which an ordinary load repairs and a preview, under `options`,
   * does not. Neither is owed once the space refused the write
   * `MAX_COMPILE_CACHE_WRITE_BACK_FAILURES` times this session.
   */
  #owedRepair(
    space: MemorySpace,
    entryIdentity: string,
    options: { repairCache?: boolean },
  ): boolean {
    const failures = this.#writeBackFailures(space, entryIdentity);
    if (failures >= MAX_COMPILE_CACHE_WRITE_BACK_FAILURES) return false;
    return failures > 0 ||
      (options.repairCache !== false &&
        this.#unpersistedPatternRecoveries.has(
          compileCacheRecoveryKey(space, entryIdentity),
        ));
  }

  /** How many write-backs of `entryIdentity`'s closure into `space` failed. */
  #writeBackFailures(space: MemorySpace, entryIdentity: string): number {
    return this.#failedCompileCacheRecoveries.get(
      compileCacheRecoveryKey(space, entryIdentity),
    ) ?? 0;
  }

  /**
   * Helper for the loads served from memory, which gives `space` the closure
   * behind one. A repair the space is owed (`#owedRepair()`) is paid from the
   * retained compile; otherwise the space is supplied as
   * `#copyClosureForLoadFromMemory()` decides. A preview load
   * (`repairCache: false`) persists nothing, and a space that refused the
   * write `MAX_COMPILE_CACHE_WRITE_BACK_FAILURES` times this session is
   * written into no more: its loads are served from memory alone.
   */
  #supplyClosureForLoadFromMemory(
    entryIdentity: string,
    symbol: string,
    space: MemorySpace,
    options: { repairCache?: boolean },
  ): void {
    if (options.repairCache === false) return;
    if (
      this.#writeBackFailures(space, entryIdentity) >=
        MAX_COMPILE_CACHE_WRITE_BACK_FAILURES
    ) {
      return;
    }
    if (this.#owedRepair(space, entryIdentity, options)) {
      const retained = this.#retainedCompiles.get(entryIdentity);
      if (retained !== undefined) {
        this.#issueCacheRepair(space, entryIdentity, symbol, retained);
      }
      return;
    }
    this.#copyClosureForLoadFromMemory(entryIdentity, symbol, space);
  }

  /**
   * Helper for the cold path and the loads served from memory, which writes
   * `compile` back into `space` fire-and-forget, tracked in
   * `#compileCacheWrites`, unless a write-back for the space and entry is in
   * flight already (`#inProgressCacheRepairs`). A write-back that lands
   * clears the repair the space was owed; one that fails counts once against
   * the session's attempts for the space and keeps the compile retained for
   * the next load's attempt, and one the space refuses for want of a grant
   * spends every attempt at once and is logged at debug
   * (`compile-cache-repair-refused`): the session may only read the space,
   * which is no fault, and the next session that writes as a principal who
   * may write it supplies it. Module-update authority does not cross a space:
   * the compile's delegations are written only into the space whose source
   * closure authenticated them, and any other space keeps the grants already
   * authenticated there, as a replication leaves them.
   */
  #issueCacheRepair(
    space: MemorySpace,
    entryIdentity: string,
    symbol: string,
    compile: RetainedCompile,
  ): void {
    const recoveryKey = compileCacheRecoveryKey(space, entryIdentity);
    if (this.#inProgressCacheRepairs.has(recoveryKey)) return;
    const repair = this.#persistCompileCacheTracked(
      space,
      compile.modules,
      entryIdentity,
      compile.cacheOpts,
      space === compile.delegationsSpace
        ? compile.moduleDelegations
        : undefined,
    ).then(() => {
      this.#failedCompileCacheRecoveries.delete(recoveryKey);
      this.#recordDeferredCacheRepair(space, compile.modules, false);
    }).catch((error) => {
      this.#retainCompile(entryIdentity, compile);
      if (isGrantRefusal(error)) {
        this.#failedCompileCacheRecoveries.set(
          recoveryKey,
          MAX_COMPILE_CACHE_WRITE_BACK_FAILURES,
        );
        logger.debug("compile-cache-repair-refused", () => [
          `entry=${entryIdentity}`,
          `symbol=${symbol}`,
          `space=${space}`,
          String(error),
        ]);
        return;
      }
      this.#failedCompileCacheRecoveries.set(
        recoveryKey,
        (this.#failedCompileCacheRecoveries.get(recoveryKey) ?? 0) + 1,
      );
      logger.warn("load-pattern-by-identity-writeback-failed", () => [
        `entry=${entryIdentity}`,
        `symbol=${symbol}`,
        String(error),
      ]);
    });
    this.#inProgressCacheRepairs.set(recoveryKey, repair);
    this.#compileCacheWrites.add(repair);
    repair.finally(() => {
      this.#compileCacheWrites.delete(repair);
      if (this.#inProgressCacheRepairs.get(recoveryKey) === repair) {
        this.#inProgressCacheRepairs.delete(recoveryKey);
      }
    });
  }

  /**
   * Helper for the repairs, which holds `compile` in `#retainedCompiles`
   * under `entryIdentity`, newest last, evicting the oldest past the cap.
   */
  #retainCompile(entryIdentity: string, compile: RetainedCompile): void {
    this.#retainedCompiles.delete(entryIdentity);
    this.#retainedCompiles.set(entryIdentity, compile);
    for (
      const oldest of evictOldest(this.#retainedCompiles, MAX_RETAINED_COMPILES)
    ) {
      logger.debug("retained-compile-evicted", () => [
        `entry=${oldest}`,
        `cap=${MAX_RETAINED_COMPILES}`,
      ]);
    }
  }

  /**
   * Helper for `#supplyClosureForLoadFromMemory()`, which gives `space` the
   * compiled closure behind a load served from memory. The artifact index is
   * cross-space, so such a load reads nothing from `space`, and a space
   * whose every load of an identity is served that way never receives the
   * closure and pays a cold compile in its next session. When this session
   * has written that closure into another space, or is writing it, the load
   * copies it into `space` from there, and when no space holds it but the
   * compile is retained for a repair elsewhere (`#retainedCompiles`), writes
   * that compile back: either fire-and-forget, tracked in
   * `#compileCacheWrites`, once per space and program for the session. The
   * decision reads the session-local records alone — no load served from
   * memory reads storage to find out — so a session that writes and compiles
   * no closure copies none (a space lacking it since before the session
   * began is supplied by the next session that writes it), and a space the
   * session has written into, or is writing into, is copied into no more. A
   * space the session may only read refuses the copy, and the refusal is
   * logged at info as `closure-copy-refused`, not as a failed replication
   * (a repair from a retained compile logs its own refusal at debug, as
   * `compile-cache-repair-refused`):
   * the next session that writes the closure as a principal who may write
   * that space supplies it.
   */
  #copyClosureForLoadFromMemory(
    entryIdentity: string,
    symbol: string,
    space: MemorySpace,
  ): void {
    const durable = this.#persistedClosureSpaces.get(entryIdentity);
    const inFlight = this.#closurePersistsInFlight.get(entryIdentity);
    if (durable?.has(space) || inFlight?.has(space)) return;
    // A durable origin ahead of one still writing, whose write may yet fail;
    // the retained compile only when neither exists.
    const origin = durable?.keys().next().value ??
      inFlight?.keys().next().value;
    if (origin === undefined) {
      const retained = this.#retainedCompiles.get(entryIdentity);
      if (
        retained === undefined ||
        !this.#markClosureCopyIssued(space, entryIdentity)
      ) {
        return;
      }
      logger.debug("retained-compile-written-back", () => [
        `entry=${entryIdentity}`,
        `to=${space}`,
        "trigger=load-from-memory",
      ]);
      this.#issueCacheRepair(space, entryIdentity, symbol, retained);
      return;
    }
    if (!this.#markClosureCopyIssued(space, entryIdentity)) return;
    this.#issueReplication({
      entryIdentity,
      fromSpace: origin,
      toSpace: space,
      delegated: undefined,
      copyForLoad: true,
    });
  }

  /**
   * Helper for `#copyClosureForLoadFromMemory()`, which marks a copy into
   * `space` issued for `entryIdentity` and returns whether it was the first:
   * the copy carries every module the entry's program evaluated with, so a
   * load of any of them served from memory in `space` needs no copy of its
   * own, and the marks cover them all.
   */
  #markClosureCopyIssued(space: MemorySpace, entryIdentity: string): boolean {
    const key = (identity: string) => stringTupleKey([space, identity]);
    if (this.#closureCopiesIssued.has(key(entryIdentity))) return false;
    for (
      const identity of this.#programModules.get(entryIdentity)?.identities ??
        [entryIdentity]
    ) {
      this.#closureCopiesIssued.add(key(identity));
    }
    return true;
  }

  /**
   * Copy the closures reachable from `entryIdentity` out of `fromSpace` into
   * `toSpace`, rebuilding the emitted-module shape the write functions expect.
   * All-or-nothing: a partial compiled closure can never be served (the loaders
   * require a full, integrity-valid hit), so an incomplete origin set throws
   * instead of persisting an unservable copy. Delegation metadata is deliberately
   * not copied across spaces: it carries writer authority and is valid only in
   * the space whose cache documents attest it. The ordinary save path still
   * preserves any authenticated delegation already present in `toSpace`.
   */
  async #replicateClosures(
    entryIdentity: string,
    fromSpace: MemorySpace,
    toSpace: MemorySpace,
    visited = new Set<string>(),
    // Required (not optional): the older-sibling filter below is only
    // meaningful relative to THIS replication's registration order. The
    // issue path and the dependency recursion thread the entry replication's
    // ticket, and the accessor mints a fresh one; a caller without one has
    // no business in this private method.
    delegated: WritebackDelegation | undefined,
    ticket: number,
  ): Promise<void> {
    const visitKey = `${fromSpace}\0${toSpace}\0${entryIdentity}`;
    if (visited.has(visitKey)) return;
    visited.add(visitKey);

    // The origin-space closure may still have an in-flight cache write. Reading
    // before it commits would make this replication fail even though the source
    // is about to become available. Await write-backs first. Use their own set,
    // not flushCompileCacheWrites: this replication promise is tracked there and
    // would await itself.
    await Promise.allSettled([...this.#pendingCacheWriteBacks]);
    // Then the SIBLING suppliers (see `#replicationsIntoSpace`): the origin
    // may itself be mid-supply by an earlier-registered replication INTO
    // it. Await strictly older tickets only — acyclic by construction —
    // then read; genuine absence still throws loudly below. Event-driven
    // (the siblings' own completion), never a timer.
    const intoOrigin = this.#replicationsIntoSpace.get(fromSpace);
    if (intoOrigin !== undefined) {
      const older = [...intoOrigin]
        .filter((entry) => entry.ticket < ticket)
        .map((entry) => entry.settled);
      if (older.length > 0) await Promise.allSettled(older);
    }
    // The variant this runtime's own compiles cache under. The coverage suffix
    // keeps an instrumented closure from being served under an ordinary key
    // (and vice versa), so a copy keeps the variant it was read under.
    const ownRuntimeVersion = await this.compileCacheRuntimeVersion({
      patternCoverage: this.#patternCoverageFor() !== undefined,
    });

    /**
     * The variant to read `origin`'s compiled closure under: this runtime's
     * own, unless this manager wrote the closure into `origin` under another
     * variant only, in which case that one. A runtime's naming mode is fixed,
     * and a compile's coverage collector is the one thing a call can vary,
     * so the other variant is the coverage one a compile given its own
     * collector writes, and there is at most one of it.
     */
    const runtimeVersionIn = (origin: MemorySpace): string | undefined => {
      const written = this.#persistedClosureSpaces.get(entryIdentity)
        ?.get(origin);
      if (
        ownRuntimeVersion === undefined || written === undefined ||
        written.size === 0 || written.has(ownRuntimeVersion)
      ) {
        return ownRuntimeVersion;
      }
      return written.values().next().value;
    };

    /** One origin's verified closure read, complete or classified.
     * Verification recomputes module identities with the default ("")
     * runtimeFingerprint — the same default every compile path in the
     * tree uses today. If a non-empty fingerprint is ever threaded into
     * compilation, it must be threaded here too or verification will
     * reject every closure (logged as replication failures). */
    const readOrigin = async (origin: MemorySpace): Promise<
      | {
        complete: true;
        runtimeVersion: string | undefined;
        sourceDocs: NonNullable<
          Awaited<ReturnType<typeof loadVerifiedSourceClosure>>
        >;
        compiledDocs:
          | Awaited<ReturnType<typeof loadCompiledClosure>>
          | undefined;
      }
      | { complete: false; reason: string }
    > => {
      const runtimeVersion = runtimeVersionIn(origin);
      const readTx = this.#runtime.edit();
      let sourceDocs;
      let compiledDocs;
      try {
        // The compiled closure first: reading it registers the import lists
        // its documents attest, so verifying the source closure below parses
        // only the modules that carry none.
        if (runtimeVersion === undefined) {
          compiledDocs = undefined;
        } else {
          const cacheOpts = { runtimeVersion };
          compiledDocs = await loadCompiledClosure(
            this.#runtime,
            origin,
            entryIdentity,
            cacheOpts,
            readTx,
          );
        }
        sourceDocs = await loadVerifiedSourceClosure(
          this.#runtime,
          origin,
          entryIdentity,
          readTx,
        );
      } finally {
        readTx.abort?.("closure-replication read complete");
      }
      if (!sourceDocs?.has(entryIdentity)) {
        return {
          complete: false,
          reason: "source closure unavailable in origin space",
        };
      }
      if (
        runtimeVersion !== undefined &&
        isPatternCoverageCacheRuntimeVersion(runtimeVersion) &&
        (compiledDocs === undefined ||
          !cacheEntriesIncludePatternCoverage(compiledDocs.values()))
      ) {
        return {
          complete: false,
          reason: "coverage spans unavailable in origin space",
        };
      }
      if (runtimeVersion !== undefined) {
        for (const identity of sourceDocs.keys()) {
          if (!compiledDocs?.has(identity)) {
            return {
              complete: false,
              reason: `compiled doc missing for ${identity}`,
            };
          }
        }
      }
      return { complete: true, runtimeVersion, sourceDocs, compiledDocs };
    };

    /**
     * One full read attempt: the caller-named origin, then the FALLBACK
     * ORIGINS (see `#persistedClosureSpaces`): the caller-named origin is a
     * provenance heuristic and can be closure-less through no fault of any
     * writer — `loadPatternByIdentity` serves patterns from the in-memory
     * artifact index with no per-space persist. The closure is
     * CONTENT-ADDRESSED: any space this manager durably persisted this
     * entry into holds a complete, integrity-gated closure under a variant
     * it recorded there (the verified read recomputes identities and the
     * CFC integrity gate stays fail-closed), so retry the read against the
     * recorded persist targets, each under its own variant, before
     * failing. Loud
     * on use: the lane log shows when the heuristic origin was dry. An
     * incomplete result carries the PRIMARY origin's reason, which the
     * `closure-replication-failed` line reports.
     */
    const readOriginWithFallbacks = async (): Promise<
      Awaited<ReturnType<typeof readOrigin>>
    > => {
      const primary = await readOrigin(fromSpace);
      if (primary.complete) return primary;
      for (
        const fallback of this.#persistedClosureSpaces.get(entryIdentity)
          ?.keys() ?? []
      ) {
        if (fallback === fromSpace || fallback === toSpace) continue;
        let read: Awaited<ReturnType<typeof readOrigin>>;
        try {
          read = await readOrigin(fallback);
        } catch (error) {
          // A store-level error on ONE candidate must not abort the loop —
          // the remaining recorded targets hold byte-identical copies and
          // deserve their try. Loud, so the store failure is never
          // silently absorbed into a clean miss.
          logger.warn("closure-replication-fallback-read-failed", () => [
            `entry=${entryIdentity}`,
            `fallback=${fallback}`,
            String(error),
          ]);
          continue;
        }
        if (read.complete) {
          logger.warn("closure-replication-fallback-origin", () => [
            `entry=${entryIdentity}`,
            `from=${fromSpace}`,
            `to=${toSpace}`,
            `fallback=${fallback}`,
            `originReason=${primary.reason}`,
          ]);
          return read;
        }
      }
      return primary;
    };

    let origin = await readOriginWithFallbacks();
    if (!origin.complete) {
      // The SUPPLIER COMPILE itself can still be mid-flight at consult time —
      // no persist has completed anywhere yet, so the heuristic origin AND the
      // fallback map are both correctly dry, and a read made once the supplier
      // settles can succeed. Await the in-flight compile registries ONCE — a
      // SNAPSHOT, allSettled (a failing compile must neither hang nor reject
      // this replication; entries registered after the snapshot are the next
      // consult's business), covering BOTH cold compiles AND by-identity loads
      // (a supplier can be a load's recovery compile) but NEVER
      // `#compileCacheWrites`: this replication promise lives there and would
      // await itself. Acyclic: compiles and loads never await replications
      // (their only replication call is fire-and-forget), and a compile promise
      // resolves only after its awaited persist recorded into
      // `#persistedClosureSpaces`.
      //
      // EMPTY SNAPSHOT → NO RETRY, the one-shot throw below. Deliberate,
      // twice over: (a) with nothing in the registries there is no
      // supplier whose completion the await could observe — every
      // `#pendingCacheWriteBacks` member belongs to a compile or load
      // (registry-covered here) or to a sibling replication, which the
      // strictly-older-ticket await above already covers at registration
      // time, so an empty-registry retry adds no coverage; (b) an
      // empty-registry re-read WOULD still re-race the sibling window
      // nondeterministically, quietly double-covering the ticket await,
      // which would mask a defect in that await. The absence of a
      // `closure-replication-await-inflight` line before a
      // `closure-replication-failed` line therefore means "no supplier
      // REGISTERED at snapshot time". That covers a supplier that has not
      // started, a supplier that completed inside the read window, and a
      // load that resolved with its repair persist floating. All three
      // end in the same place: the throw below reaches the catch in
      // `#issueReplication()`, which hands the failure to
      // `#registerFailedReplication()`. A first attempt is re-issued at once
      // when a usable record already exists; every other failure parks.
      const inFlightCompilations = Array.from(
        this.#inProgressCompilations.values(),
        ({ promise }) => promise,
      );
      const inFlightLoads = [...this.#inProgressByIdentityLoads.values()];
      if (inFlightCompilations.length > 0 || inFlightLoads.length > 0) {
        logger.warn("closure-replication-await-inflight", () => [
          `entry=${entryIdentity}`,
          `from=${fromSpace}`,
          `to=${toSpace}`,
          `compilations=${inFlightCompilations.length}`,
          `byIdentityLoads=${inFlightLoads.length}`,
        ]);
        await Promise.allSettled([...inFlightCompilations, ...inFlightLoads]);
        // A settled by-identity load's recovery persist is fire-and-forget:
        // the load resolves after REGISTERING it in
        // `#pendingCacheWriteBacks`, not after completing it. Observe a
        // FRESH snapshot of that set (replications are never in it — no
        // self-await) so the persist has recorded before the re-read
        // consults the map.
        await Promise.allSettled([...this.#pendingCacheWriteBacks]);
        origin = await readOriginWithFallbacks();
      }
    }
    if (!origin.complete) {
      // The still-failing path throws loudly, with the origin read's reason
      // string as the message (the error class keeps name "Error", so
      // `String(error)` in the failure line reads `Error: <reason>`). The
      // class carries the WANTED identity — THIS frame's `entryIdentity`,
      // which for the dependency recursion is the dependency's own
      // identity — so the catch in `#issueReplication` can park the
      // failure for event-driven re-supply under the identity a future
      // persist record will name.
      throw new ClosureReplicationSupplyError(origin.reason, entryIdentity);
    }
    const { runtimeVersion, sourceDocs, compiledDocs } = origin;
    // A module whose compiled document carries neither an attested import
    // list nor a record surface is parsed below, for its fabric edges or by
    // the write that derives the surface.
    if (
      [...sourceDocs.keys()].some((identity) => {
        const compiled = compiledDocs?.get(identity);
        return compiled?.kind !== "data" &&
          (compiled?.sourceImports === undefined ||
            compiled.exportNames === undefined ||
            compiled.starTargetSpecs === undefined ||
            compiled.importSpecs === undefined);
      })
    ) {
      await ensureCompilerStack();
    }
    const modules: CacheableModule[] = [];
    const fabricDependencies = new Set<string>();
    for (const [identity, doc] of sourceDocs) {
      const compiled = compiledDocs?.get(identity);
      const fabricImports = compiled?.kind === "data"
        ? []
        : fabricImportRefsFromSource(doc, compiled?.sourceImports);
      for (const imp of fabricImports) {
        fabricDependencies.add(imp.targetIdentity);
      }
      modules.push({
        identity,
        filename: doc.filename,
        source: doc.code,
        js: compiled?.code ?? "",
        ...(compiled?.kind === "data" ? { isData: true } : {}),
        ...(compiled?.sourceImports !== undefined
          ? { sourceImports: compiled.sourceImports }
          : {}),
        ...(compiled?.exportNames !== undefined
          ? { exportNames: compiled.exportNames }
          : {}),
        ...(compiled?.starTargetSpecs !== undefined
          ? { starTargetSpecs: compiled.starTargetSpecs }
          : {}),
        ...(compiled?.importSpecs !== undefined
          ? { importSpecs: compiled.importSpecs }
          : {}),
        ...(compiled?.sourceMap !== undefined
          ? { sourceMap: compiled.sourceMap }
          : {}),
        ...(compiled?.patternCoverageSpans !== undefined
          ? { patternCoverageSpans: [...compiled.patternCoverageSpans] }
          : {}),
        ...(compiled?.builderSourceSites !== undefined
          ? { builderSourceSites: compiled.builderSourceSites }
          : {}),
        ...(compiled?.policyManifests !== undefined
          ? { policyManifests: compiled.policyManifests }
          : {}),
        // The write functions re-derive cache-retention links. Authored and
        // source-package identity edges remain attached to the module.
        imports: uniqueCacheableImports([
          ...doc.imports
            .filter((imp) => !imp.specifier.startsWith(ROOT_LINK_SPECIFIER))
            .map((imp) => ({
              specifier: imp.specifier,
              targetIdentity: imp.identity,
            })),
          ...fabricImports,
        ]),
      });
    }
    if (runtimeVersion === undefined) {
      await this.#persistSourceCacheTracked(
        toSpace,
        modules,
        entryIdentity,
        undefined,
        delegated,
      );
    } else {
      await this.#persistCompileCacheTracked(
        toSpace,
        modules,
        entryIdentity,
        { runtimeVersion },
        undefined,
        delegated,
      );
    }

    for (const dependencyIdentity of fabricDependencies) {
      await this.#replicateClosures(
        dependencyIdentity,
        fromSpace,
        toSpace,
        visited,
        delegated,
        ticket,
      );
    }
  }

  /**
   * Derive proposed authority from two verified durable source closures,
   * composed with `recordedPrevious`, what the piece's
   * `pieceSourceDelegations` member records for the previous pattern
   * (`getPieceSourceRecord()`), whose edges first take the piece's earlier
   * source updates re-derived under this runtime's succession rules where the
   * record says they were not (`#replayedSuccession()`). The proposal belongs
   * to this update and remains absent from ordinary transactions; the
   * update's own transaction is pinned to it (`sourceUpdateDelegations()`).
   */
  async prepareSourceUpdate(
    space: MemorySpace,
    previousEntryIdentity: string,
    entryIdentity: string,
    recordedPrevious: PieceSourceRecord = emptyPieceSourceRecord(0),
  ): Promise<PreparedSourceUpdate> {
    const tx = this.#runtime.edit();
    try {
      const previous = await loadVerifiedSourceClosure(
        this.#runtime,
        space,
        previousEntryIdentity,
        tx,
      );
      const candidate = await loadVerifiedSourceClosure(
        this.#runtime,
        space,
        entryIdentity,
        tx,
      );
      if (
        !previous?.has(previousEntryIdentity) || !candidate?.has(entryIdentity)
      ) {
        throw new Error(
          "cannot authorize source update without verified source closures",
        );
      }
      // The transition verifies the candidate's source closure inside its
      // commit, reading only what is loaded, and fails when a document is
      // missing rather than loading it. Nothing else keeps what the load above
      // read: the cells that read it go with this call, so a release pass
      // before the commit would drop those documents. The preparation holds
      // them for as long as it lives, taken here, while they are loaded.
      const documentHolds: object[] = [];
      for (const identity of candidate.keys()) {
        const { id, scope } = this.#runtime
          .getCell(space, sourceDocKey(identity))
          .getAsNormalizedFullLink();
        const hold = this.#runtime.storageManager.holdDocument?.({
          space,
          id,
          scope,
        });
        if (hold !== undefined) documentHolds.push(hold);
      }
      const runtimeVersion = await this.compileCacheRuntimeVersion({
        patternCoverage: this.#patternCoverageFor() !== undefined,
      });
      const { edges: replayed, complete: rederived } = await this
        .#replayedSuccession(
          space,
          recordedPrevious,
          tx,
          new Map([
            [previousEntryIdentity, previous],
            [entryIdentity, candidate],
          ]),
        );
      const { delegations, edges } = composeRecordedEdges(
        deriveModulePredecessors(
          previous,
          [...candidate].map(([identity, doc]) => ({
            identity,
            filename: doc.filename,
          })),
          { previous: previousEntryIdentity, next: entryIdentity },
        ),
        { edges: replayed, position: recordedPrevious.position },
        candidate.keys(),
      );
      const prepared = Object.freeze({}) as PreparedSourceUpdate;
      this.#sourceUpdates.set(prepared, {
        space,
        previousEntryIdentity,
        entryIdentity,
        runtimeVersion,
        documentHolds,
        recordedPrevious,
        delegations,
        edges,
        rederived,
      });
      return prepared;
    } finally {
      tx.abort("source update preparation complete");
    }
  }

  /** Verified proposed authority used when pinning the setup transaction. */
  sourceUpdateDelegations(prepared: PreparedSourceUpdate): {
    space: MemorySpace;
    delegations: ModuleDelegationMap;
  } {
    const proposal = this.#sourceUpdates.get(prepared);
    if (proposal === undefined) {
      throw new Error("unrecognized source update preparation");
    }
    return {
      space: proposal.space,
      delegations: new Map(
        [...proposal.delegations].map((
          [identity, predecessors],
        ) => [identity, new Set(predecessors)]),
      ),
    };
  }

  /**
   * The writer-authority delegations an update in `space` from the program
   * `previousEntryIdentity` names to the program `entryIdentity` names would
   * propose, for a review to judge the update by before it is prepared: what
   * `prepareSourceUpdate()` derives, from the same verified source closures
   * where `space` holds the candidate's. Where it does not yet, as for a
   * candidate compiled without being stored, the candidate's modules are the
   * ones this session evaluated it with, which leave out a module the
   * program imports only for its types, so the review can then miss a
   * delegation the update proposes. `undefined` where neither is at hand, or
   * the previous program's source closure does not verify in `space`, which
   * leaves an update nothing to propose. `recordedPrevious` is as for
   * `prepareSourceUpdate()`.
   */
  async proposedSourceUpdateDelegations(
    space: MemorySpace,
    previousEntryIdentity: string,
    entryIdentity: string,
    recordedPrevious: PieceSourceRecord = emptyPieceSourceRecord(0),
  ): Promise<ModuleDelegationMap | undefined> {
    const tx = this.#runtime.edit();
    try {
      const previous = await loadVerifiedSourceClosure(
        this.#runtime,
        space,
        previousEntryIdentity,
        tx,
      );
      if (!previous?.has(previousEntryIdentity)) return undefined;
      const stored = await loadVerifiedSourceClosure(
        this.#runtime,
        space,
        entryIdentity,
        tx,
      );
      const evaluated = this.#programModules.get(entryIdentity);
      const candidate = stored?.has(entryIdentity)
        ? [...stored].map(([identity, doc]) => ({
          identity,
          filename: doc.filename,
        }))
        : evaluated === undefined
        ? undefined
        : [...evaluated.identities].flatMap((identity) => {
          const filename = evaluated.filenames.get(identity);
          return filename === undefined ? [] : [{ identity, filename }];
        });
      if (candidate === undefined) return undefined;
      const { edges: replayed } = await this.#replayedSuccession(
        space,
        recordedPrevious,
        tx,
        new Map([
          [previousEntryIdentity, previous],
          ...(stored === undefined
            ? []
            : [[entryIdentity, stored] as [string, Map<string, SourceDoc>]]),
        ]),
      );
      return composeRecordedEdges(
        deriveModulePredecessors(previous, candidate, {
          previous: previousEntryIdentity,
          next: entryIdentity,
        }),
        { edges: replayed, position: recordedPrevious.position },
        candidate.map(({ identity }) => identity),
      ).delegations;
    } finally {
      tx.abort("source update proposal derived");
    }
  }

  /**
   * Helper for `prepareSourceUpdate()` and
   * `proposedSourceUpdateDelegations()`, which returns `recorded`'s edges
   * with the piece's earlier source updates re-derived under this runtime's
   * succession rules and table of moves (`replaySuccession()`), or
   * `recorded.edges` themselves where the record says they were re-derived
   * under these rules or later ones, with as many moves or more, and whether
   * the edges it returns hold every one of them re-derived so. Each closure is
   * loaded once, in `tx`, `loaded` holding those already at hand; one whose
   * load throws counts as one that is not at hand, so a replay never refuses
   * the update it is for, and leaves the next one to replay again.
   */
  async #replayedSuccession(
    space: MemorySpace,
    recorded: PieceSourceRecord,
    tx: IExtendedStorageTransaction,
    loaded: Map<string, ReadonlyMap<string, SourceDoc> | undefined>,
  ): Promise<{ edges: StampedEdges; complete: boolean }> {
    const transitions = recorded.transitions ?? [];
    if (
      transitions.length === 0 ||
      ((recorded.successionRules ?? 0) >= MODULE_SUCCESSION_RULES &&
        (recorded.successionMoves ?? 0) >= MODULE_SUCCESSION_MOVES)
    ) {
      return { edges: recorded.edges, complete: true };
    }
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/101 A source
    // update re-derives the piece's earlier source updates, at the positions
    // they recorded at, before it composes its own.
    return await replaySuccession(
      recorded.edges,
      transitions,
      async (identity) => {
        if (!loaded.has(identity)) {
          let closure: Map<string, SourceDoc> | undefined;
          try {
            closure = await loadVerifiedSourceClosure(
              this.#runtime,
              space,
              identity,
              tx,
            );
          } catch (error) {
            logger.warn("succession-replay-load", () => [
              "an earlier pattern's source closure failed to load",
              space,
              identity,
              error,
            ]);
          }
          loaded.set(identity, closure);
        }
        return loaded.get(identity);
      },
    );
  }

  /**
   * Whether `prepared` was composed with `recordedPrevious`, what the
   * piece's `pieceSourceDelegations` member records for the previous pattern
   * as read in the transition's transaction. Where it was not, the member
   * moved after the preparation read it, and the transition is refused as
   * one whose source moved.
   */
  sourceUpdateComposedWith(
    prepared: PreparedSourceUpdate,
    recordedPrevious: PieceSourceRecord,
  ): boolean {
    const proposal = this.#sourceUpdates.get(prepared);
    return proposal !== undefined &&
      pieceSourceRecordKey(proposal.recordedPrevious) ===
        pieceSourceRecordKey(recordedPrevious);
  }

  /**
   * Check that `prepared` matches the source transition `tx` makes, and
   * return what the transition records in the piece's member for the
   * successor (`prepareSourceUpdate()`): the closed delegations of its
   * modules, the direct edges of the piece's history, and whether those hold
   * every earlier source update re-derived under this runtime's rules.
   * `recordedPrevious` is what the member records for the previous pattern,
   * read in `tx`; a preparation composed with something else does not match.
   * Once `tx` commits, this registers the delegations and stages them on the
   * successor's cache records (`#stageCommittedDelegations()`).
   */
  stageSourceUpdate(
    prepared: PreparedSourceUpdate,
    space: MemorySpace,
    previousEntryIdentity: string,
    entryIdentity: string,
    tx: IExtendedStorageTransaction,
    recordedPrevious: PieceSourceRecord = emptyPieceSourceRecord(0),
  ): {
    delegations: ModuleDelegationMap;
    edges: StampedEdges;
    rederived: boolean;
  } {
    const proposal = this.#sourceUpdates.get(prepared);
    if (
      proposal === undefined || proposal.space !== space ||
      proposal.previousEntryIdentity !== previousEntryIdentity ||
      proposal.entryIdentity !== entryIdentity ||
      pieceSourceRecordKey(proposal.recordedPrevious) !==
        pieceSourceRecordKey(recordedPrevious)
    ) {
      throw new Error(
        "source update preparation does not match the transition",
      );
    }
    const { delegations, edges, rederived, runtimeVersion } = proposal;
    // The transition writes no cache record: its transaction reads the
    // piece's data, and a record every later setup of the module reads would
    // take that label. The successor's authority is registered once the
    // transition commits, and staged on its records after that, on a cache
    // transaction of its own, which carries the transition's delegated
    // carriage, as a cache write-back carries its triggering run's.
    const delegated = delegatedCarriageOf(waveRunContextOf(tx));
    tx.addVerdictCallback((_tx, result) => {
      if (!result.ok) return;
      this.#runtime.registerModuleDelegations(space, delegations);
      void this.#stageCommittedDelegations({
        space,
        entryIdentity,
        delegations,
        runtimeVersion,
      }, delegated);
    });
    return { delegations, edges, rederived };
  }

  /**
   * Helper for `stageSourceUpdate()`, which
   * stages `target.delegations`, granted by a source update that has
   * committed, on the successor's source and compiled records, on a
   * transaction of its own that reads nothing but those records, and
   * registers the union it staged. `delegated` is the committed
   * transition's delegated carriage, which the staging carries into a space
   * foreign to a serving runtime's home space (`#stampCacheWrite()`).
   *
   * It is tracked as a cache write (`flushCompileCacheWrites()`), but not as
   * a closure persist, and its wave's outcome is not watched: it changes one
   * field of records the space already holds (`stageModuleDelegations()`
   * refuses a record that is absent), so neither its progress nor a
   * withdrawal says anything about whether the space holds the closure. A
   * failed or withdrawn staging is not retried. The piece's own authority
   * does not depend on it, since the piece's member records it, and the
   * piece's next committed update stages the closed entries of the modules
   * it then runs, which carry it on for those modules.
   *
   * TODO: A grant whose staging failed is missing from the records for good
   * where nothing of this piece's carries it to them, and what reads only
   * the records is refused it, where `main`'s staging in the transition
   * would have kept it: a runtime from before the member that makes any
   * transition of the piece after the failed staging, a source update or
   * not, after which the member names another pattern and is ignored, and
   * the unstaged record decides (`setsrc-module-delegation.test.ts`, "loses a grant
   * whose staging failed when a runtime from before the record makes the
   * piece's next update", and "…moves the piece without a source update");
   * a source update of another piece from the ungranted module, which takes
   * in its unstaged record and so carries the loss into that piece's record
   * and on to its successors; and a write that a module of another piece
   * makes, through a link, into a field the granting module protects, since
   * that runtime registers the grant only from the records. Each needs the
   * failed staging first, and each refuses, never grants.
   */
  async #stageCommittedDelegations(
    target: Pick<
      SourceUpdatePreparation,
      "space" | "entryIdentity" | "delegations" | "runtimeVersion"
    >,
    delegated: WritebackDelegation | undefined,
  ): Promise<void> {
    const { space, entryIdentity, delegations, runtimeVersion } = target;
    const identities = [...delegations.keys()];
    const targets = identities.map((identity) => ({ identity }));
    const settlements: Promise<WaveSettlement>[] = [];
    let committed: ModuleDelegationMap = new Map();
    const staging = (async () => {
      await (runtimeVersion === undefined
        ? this.#syncSourceCacheWriteTargets(space, targets)
        : this.#syncCompileCacheWriteTargets(space, targets, {
          runtimeVersion,
        }));
      return await this.#editCacheWrite(settlements, (tx) => {
        // Bookkeeping stamp, the same §3d reason as the write-backs'.
        this.#stampCacheWrite(
          tx,
          space,
          `compile-cache/delegation-staging/${entryIdentity}`,
          delegated,
        );
        committed = stageModuleDelegations(
          this.#runtime,
          space,
          delegations,
          runtimeVersion,
          tx,
        );
      });
    })();
    this.#trackCacheWriteBack(space, entryIdentity, [], staging);
    try {
      const { error } = await staging;
      if (error !== undefined) throw error;
      this.#runtime.registerModuleDelegations(space, committed);
    } catch (error) {
      logger.warn("delegation-staging-failed", () => [
        `staging the delegations of ${entryIdentity} in ${space} failed`,
        error,
      ]);
    } finally {
      this.#untrackCacheWriteBack(space, entryIdentity, [], staging);
    }
  }

  /**
   * Prepare this runtime to verify the source closures of `identities` in
   * `space` synchronously, inside a transaction that cannot await: synchronize
   * each closure, and make sure verifying it can run. Verification parses only
   * a module whose import list no compiler-stamped compiled document attests,
   * so a closure that needs one has its compiled closure for this runtime
   * version read, which registers the lists it carries, and the parser is
   * loaded only when a list is still missing after that. A runtime that
   * evaluates only compiled patterns therefore verifies the closures of the
   * pieces it creates without loading the compiler.
   *
   * Every closure is synchronized, whichever of them needs the parser. A read
   * that fails loads the parser, so the verification it prepares runs as it
   * would have, and reports the failure itself.
   */
  async prepareSourceClosureVerification(
    space: MemorySpace,
    identities: Iterable<string>,
  ): Promise<void> {
    const tx = this.#runtime.edit();
    const stamped: string[] = [];
    try {
      let parserNeeded = false;
      for (const identity of new Set(identities)) {
        if (PatternManager.isKeylessPatternIdentity(identity)) continue;
        const { verifies, closure } = await this.#closureVerifiesWithoutParser(
          space,
          identity,
          tx,
        );
        if (!verifies) parserNeeded = true;
        // The source closure is already loaded here, so asking whether a
        // record of it is stamped syncs only its compiled records.
        if (
          closure !== undefined &&
          await this.#closureHoldsStamp(space, identity, tx, closure)
        ) {
          stamped.push(identity);
        }
      }
      if (parserNeeded) await ensureCompilerStack();
    } finally {
      tx.abort("source closure verification prepared");
    }
    for (const identity of stamped) {
      await this.#repairCompileCacheStamps(space, identity);
    }
  }

  /**
   * Helper for `prepareSourceClosureVerification()`, which returns whether a
   * record of `identity`'s closure in `space` holds a flow stamp, read in
   * `tx` (`compileCacheClosureHoldsStamp()`), and is not one this session's
   * repair gave up on, waiting for a repair of it under way to end.
   */
  async #closureHoldsStamp(
    space: MemorySpace,
    identity: string,
    tx: IExtendedStorageTransaction,
    closure: ReadonlyMap<string, SourceDoc>,
  ): Promise<boolean> {
    const repair = this.#stampRepairs.get(stringTupleKey([space, identity]));
    if (await repair === "refused") return false;
    try {
      return await compileCacheClosureHoldsStamp(
        this.#runtime,
        space,
        identity,
        await this.compileCacheRuntimeVersion({
          patternCoverage: this.#patternCoverageFor() !== undefined,
        }),
        tx,
        closure,
      );
    } catch (error) {
      logger.warn("compile-cache-stamp-check-failed", () => [
        `entry=${identity}`,
        `space=${space}`,
        error,
      ]);
      return false;
    }
  }

  /**
   * Helper for `prepareSourceClosureVerification()`, which repairs the
   * compile-cache records of `identity`'s closure in `space` that a flow stamp
   * labeled (`repairCompileCacheStamps()`), so that the verification and setup
   * that follow read them unlabeled. A repair this session may not commit, as
   * in a read-only session, is logged and leaves the records as they were.
   */
  async #repairCompileCacheStamps(
    space: MemorySpace,
    identity: string,
  ): Promise<void> {
    const key = stringTupleKey([space, identity]);
    const underWay = this.#stampRepairs.get(key);
    if (underWay !== undefined) {
      await underWay;
      return;
    }
    const repair = this.#repairStampsOf(space, identity);
    this.#stampRepairs.set(key, repair);
    if (await repair !== "refused") this.#stampRepairs.delete(key);
  }

  /**
   * Helper for `#repairCompileCacheStamps()`, which runs one repair and
   * returns its outcome, or `undefined` where it threw.
   */
  async #repairStampsOf(
    space: MemorySpace,
    identity: string,
  ): Promise<CompileCacheStampRepair | undefined> {
    try {
      const runtimeVersion = await this.compileCacheRuntimeVersion({
        patternCoverage: this.#patternCoverageFor() !== undefined,
      });
      const outcome = await repairCompileCacheStamps(
        this.#runtime,
        space,
        identity,
        runtimeVersion,
        (tx) =>
          this.#runtime.stampServerRun(tx, {
            actionId: `compile-cache/stamp-repair/${identity}`,
            kind: "bookkeeping",
            directCommit: true,
          }),
      );
      if (outcome !== "clean" && outcome !== "unverified") {
        logger.debug("compile-cache-stamp-repair", () => [
          `entry=${identity}`,
          `space=${space}`,
          outcome,
        ]);
      }
      return outcome;
    } catch (error) {
      logger.warn("compile-cache-stamp-repair-failed", () => [
        `entry=${identity}`,
        `space=${space}`,
        error,
      ]);
      return undefined;
    }
  }

  /**
   * Helper for `prepareSourceClosureVerification()`, which synchronizes the
   * source closure of `identity` in `space` and returns whether verifying it
   * parses nothing, reading the compiled closure for the import lists it
   * attests when the source closure alone does not settle that. An absent
   * source closure verifies, as unavailable, without parsing.
   */
  async #closureVerifiesWithoutParser(
    space: MemorySpace,
    identity: string,
    tx: IExtendedStorageTransaction,
  ): Promise<{ verifies: boolean; closure?: Map<string, SourceDoc> }> {
    let closure: Map<string, SourceDoc> | undefined;
    try {
      closure = await loadSourceClosure(this.#runtime, space, identity, tx);
      if (closure === undefined) return { verifies: true };
      if (!sourceClosureNeedsParser(this.#runtime, space, closure)) {
        return { verifies: true, closure };
      }
      const runtimeVersion = await this.compileCacheRuntimeVersion({
        patternCoverage: this.#patternCoverageFor() !== undefined,
      });
      if (runtimeVersion === undefined) return { verifies: false, closure };
      await loadCompiledClosure(
        this.#runtime,
        space,
        identity,
        { runtimeVersion },
        tx,
      );
      return {
        verifies: !sourceClosureNeedsParser(this.#runtime, space, closure),
        closure,
      };
    } catch (error) {
      logger.warn("source-closure-preparation-read-failed", () => [
        `entry=${identity}`,
        `space=${space}`,
        error,
      ]);
      return { verifies: false, closure };
    }
  }

  /**
   * Read the writer authority `identity` durably inherits in `space`, for a
   * runtime about to run it over state that `predecessorIdentities` wrote. A
   * source update registers its grants only in the runtime that performed
   * it, and a runtime already holding `identity` resolves it from memory
   * without the storage load that would register them, so its writes to
   * fields bound to a predecessor would be refused. A grant registered
   * earlier does not settle this: a later update onto the same successor
   * extends its stored grants with that update's own predecessors.
   *
   * Returns `undefined` when no read is owed: `identity` is keyless and so
   * has no stored closure, or the runtime already grants it every
   * predecessor other than itself. Otherwise returns a promise that settles
   * once the successor's stored closures have been read in a transaction
   * without writes, which registers every delegation they durably carry: the
   * compiled closure for this runtime version first, and the verified source
   * closure only when a predecessor is still ungranted after it. A
   * predecessor the successor inherits nothing from stays ungranted, and a
   * failed read is logged rather than rejected, leaving the runtime's grants
   * as they were.
   *
   * `recorded` is what the piece's `pieceSourceDelegations` member records
   * for `identity` (`getPieceSourceDelegations()`), which the source update
   * wrote in its own transaction and so is there before the staging on the
   * cache records lands, or whether or not it ever does. Each closure read
   * also registers those of its entries whose successor is a module of that
   * closure, and no other. The read writes nothing.
   */
  readInheritedAuthority(
    space: MemorySpace,
    identity: string,
    predecessorIdentities: Iterable<string>,
    recorded?: ModuleDelegationMap,
  ): Promise<void> | undefined {
    if (PatternManager.isKeylessPatternIdentity(identity)) return undefined;
    const predecessors = [...predecessorIdentities];
    if (!this.#owesInheritedAuthority(space, identity, predecessors)) {
      return undefined;
    }
    return this.#readStoredDelegations(space, identity, predecessors, recorded);
  }

  /**
   * Helper for `readInheritedAuthority()`, which returns whether some
   * predecessor in `predecessors` other than `identity` itself is one the
   * runtime does not yet grant `identity` in `space`.
   */
  #owesInheritedAuthority(
    space: MemorySpace,
    identity: string,
    predecessors: readonly string[],
  ): boolean {
    return predecessors.some((predecessor) =>
      predecessor !== identity &&
      !this.#runtime.grantsModuleDelegation(space, identity, predecessor)
    );
  }

  /**
   * Helper for `readInheritedAuthority()`, which loads `identity`'s closures
   * in a transaction without writes, so each load registers the delegations
   * it carries. The compiled closure is read first: its documents carry the
   * compiler's stamp at the root, a source update stages its delegations on
   * them as well as on the source documents, and reading them parses
   * nothing, so a runtime that evaluates only compiled patterns never loads
   * the compiler for this. The source closure, whose verification parses
   * every module, is read only for a grant the compiled closure did not
   * supply, as when this runtime version has compiled nothing for `identity`
   * in `space` yet.
   */
  async #readStoredDelegations(
    space: MemorySpace,
    identity: string,
    predecessors: readonly string[],
    recorded: ModuleDelegationMap | undefined,
  ): Promise<void> {
    const tx = this.#runtime.edit();
    try {
      const compiled = await this.#readCompiledDelegations(space, identity, tx);
      this.#registerRecordedDelegations(space, recorded, compiled);
      if (!this.#owesInheritedAuthority(space, identity, predecessors)) {
        return;
      }
      const source = await loadVerifiedSourceClosure(
        this.#runtime,
        space,
        identity,
        tx,
      );
      this.#registerRecordedDelegations(space, recorded, source);
    } catch (error) {
      logger.warn("inherited-authority-read-failed", () => [
        `reading the delegations of ${identity} in ${space} failed`,
        error,
      ]);
    } finally {
      tx.abort("inherited authority read complete");
    }
  }

  /**
   * Helper for `#readStoredDelegations()`, which registers each entry of
   * `recorded` whose successor is a module of `closure`, a closure of the
   * successor that a read has just verified. Without either it registers
   * nothing. It writes nothing: a start or swap only reads.
   */
  #registerRecordedDelegations(
    space: MemorySpace,
    recorded: ModuleDelegationMap | undefined,
    closure:
      | ReadonlyMap<
        string,
        { readonly delegatedModuleIdentities?: readonly string[] }
      >
      | undefined,
  ): void {
    if (recorded === undefined || closure === undefined) return;
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/101 Authority
    // read from the piece's `pieceSourceDelegations` member rather than from
    // a verified closure's own records. The member is written only through the runtime's meta
    // seam, in the source update's transaction (`applyPieceSourceTransition()`).
    const keyed = new Map(
      [...recorded].filter(([successor]) => closure.has(successor)),
    );
    if (keyed.size > 0) this.#runtime.registerModuleDelegations(space, keyed);
  }

  /**
   * Helper for `#readStoredDelegations()`, which reads `identity`'s compiled
   * closure for this runtime version in `tx`, registering the delegations it
   * carries, and returns it. A failed read is logged, registers nothing, and
   * returns `undefined`: the source closure is read on its own after it, and
   * can still supply every grant.
   */
  async #readCompiledDelegations(
    space: MemorySpace,
    identity: string,
    tx: IExtendedStorageTransaction,
  ): Promise<
    ReadonlyMap<
      string,
      { readonly delegatedModuleIdentities?: readonly string[] }
    > | undefined
  > {
    try {
      const runtimeVersion = await this.compileCacheRuntimeVersion({
        patternCoverage: this.#patternCoverageFor() !== undefined,
      });
      if (runtimeVersion === undefined) return undefined;
      return await loadCompiledClosure(
        this.#runtime,
        space,
        identity,
        { runtimeVersion },
        tx,
      );
    } catch (error) {
      logger.warn("inherited-authority-compiled-read-failed", () => [
        `reading the compiled closure of ${identity} in ${space} failed`,
        error,
      ]);
      return undefined;
    }
  }

  /**
   * Helper for the compiles that consult the shared byte cache, which returns
   * what it holds for `identities`. On a miss, and where this runtime shares
   * turns at a cold compile, it also holds this runtime's turn for those
   * modules, and reads again once the turn comes, since the compile that held
   * it may have put them. `endTurn` ends a turn it holds; the caller calls it
   * once it has compiled and put the modules, or failed to.
   */
  async #byteCacheBodiesOrTurn(
    runtimeVersion: string,
    identities: readonly string[],
  ): Promise<{
    bodies: Map<string, CompiledModuleArtifact> | undefined;
    endTurn?: () => void;
  }> {
    const { moduleByteCache: byteCache, compileTurns } = this.#runtime;
    if (byteCache === undefined) return { bodies: undefined };
    const held = byteCache.getCompleteSet(runtimeVersion, identities);
    if (held !== undefined || compileTurns === undefined) {
      return { bodies: held };
    }
    const endTurn = await compileTurns.take(
      compileTurnKey(runtimeVersion, identities),
    );
    let bodies;
    try {
      bodies = byteCache.getCompleteSet(runtimeVersion, identities);
    } catch (error) {
      // The caller is handed the turn only on a return.
      endTurn();
      throw error;
    }
    if (bodies === undefined) return { bodies, endTurn };
    endTurn();
    return { bodies };
  }

  async compilePattern(
    input: string | RuntimeProgram,
    cacheCtx?: {
      space: MemorySpace;
      tx?: IExtendedStorageTransaction;
      // When the entry module's content identity is already known (e.g. stored
      // in pattern metadata from a prior compile), the ESM cache path loads the
      // compiled closure by identity and skips resolve + compile entirely.
      knownEntryIdentity?: string;
      // Invoked once the entry module's content identity is known for this
      // compile (warm-by-identity or cold). Lets the caller persist it (e.g.
      // into pattern metadata) so subsequent loads can take the fast path.
      onEntryIdentity?: (entryIdentity: string) => void;
      // Preview compilation reuses verified bytes without publishing artifacts.
      persist?: boolean;
    },
  ): Promise<Pattern> {
    let program: RuntimeProgram;
    if (typeof input === "string") {
      program = {
        main: "/main.tsx",
        files: [{ name: "/main.tsx", contents: input }],
      };
    } else {
      program = input;
    }

    // Use the content-addressed cell cache when we have a target space and
    // CFC is enforced (the compiled-set integrity label only persists — and
    // is only trusted on read — under an enforcing mode; see cell-cache).
    if (cacheCtx && this.#runtime.cfcEnforcementMode !== "disabled") {
      return await this.#compileViaCellCache(program, cacheCtx);
    }
    const patternCoverage = this.#patternCoverageFor();
    const { id, graph, mainSpecifier, entryIdentity } = await this.#runtime
      .harness.compileToRecordGraph(
        program,
        {
          ...(cacheCtx ? { fabricImports: { space: cacheCtx.space } } : {}),
          ...(patternCoverage ? { patternCoverage } : {}),
        },
      );
    cacheCtx?.onEntryIdentity?.(entryIdentity);
    const result = await this.#runtime.harness.evaluateRecordGraph(
      id,
      graph,
      mainSpecifier,
      program,
    );
    return this.#patternFromEvaluation(result, program);
  }

  /**
   * The pattern-coverage collector to instrument a compile with: a per-call
   * option wins, else the runtime-level default (`RuntimeOptions.patternCoverage`).
   * Undefined leaves the compile uninstrumented.
   */
  #patternCoverageFor(
    options?: TypeScriptHarnessProcessOptions,
  ): PatternCoverageCollector | undefined {
    return options?.patternCoverage ?? this.#runtime.patternCoverage;
  }

  /**
   * Compile + evaluate a program's modules AND register the evaluated artifacts,
   * returning the full module namespace (`EvaluateResult`).
   *
   * This is the load seam for callers that need the raw evaluated namespace —
   * `main.default`, a named `fetchMocks` export, multi-user descriptors —
   * rather than the single `Pattern` that `compilePattern` returns. A caller
   * that gets that namespace from the lower-level
   * `Engine.compileAndEvaluateModules` skips registration: map/filter/flatMap
   * ops then have no content-addressed entry ref, so a node's inputs doc
   * carries the op's embedded graph instead of a `$patternRef` to the
   * canonical artifact (`#keylessOpRefsByInputsDoc` says what reading that
   * graph back costs).
   *
   * Registration is fused with evaluation here on purpose, so it cannot be
   * forgotten — mirroring what the runtime's own `compilePattern` /
   * `#patternFromEvaluation` load path does. Reach for the bare
   * `Engine.compileAndEvaluateModules` only to inspect serialized/verified output
   * *without running* (engine unit tests), where stamping entry refs is unwanted.
   *
   * With `persistence`, the program's module closure is also written into
   * `persistence.space`, as an ordinary compile into that space writes it,
   * unless CFC enforcement is `disabled`. A pattern the program instantiates
   * in a space of its own, with `inSpace()`, is replicated there from that
   * closure, so a caller that runs the program in `persistence.space` passes
   * it. The write comes after evaluation, and `persistence.when`, given the
   * evaluated result, can decline it. A failed write fails the call, and
   * leaves the program's modules unregistered.
   */
  async compileAndRegisterModules(
    program: RuntimeProgram,
    options?: TypeScriptHarnessProcessOptions,
    persistence?: {
      space: MemorySpace;
      when?: (result: EvaluateResult) => boolean;
    },
  ): Promise<EvaluateResult> {
    const patternCoverage = this.#patternCoverageFor(options);
    const effectiveOptions: TypeScriptHarnessProcessOptions = {
      ...options,
      patternCoverage,
    };
    // The same condition `compileOrGetPattern()` persists under.
    const persistenceSpace = this.#runtime.cfcEnforcementMode === "disabled"
      ? undefined
      : persistence?.space;
    const byteCache = this.#runtime.moduleByteCache;
    const runtimeVersion =
      byteCache === undefined && persistenceSpace === undefined
        ? undefined
        : await this.compileCacheRuntimeVersion({
          patternCoverage: patternCoverage !== undefined,
        });
    if (
      persistenceSpace === undefined &&
      (byteCache === undefined || runtimeVersion === undefined)
    ) {
      const result = await this.#runtime.harness.compileAndEvaluateModules(
        program,
        effectiveOptions,
      );
      this.registerEvaluatedModules(result);
      return result;
    }

    let endCompileTurn: (() => void) | undefined;
    let compiled;
    try {
      compiled = await this.#runtime.harness.compileToRecordGraph(program, {
        ...effectiveOptions,
        ...(byteCache === undefined || runtimeVersion === undefined ? {} : {
          precompiledModulesFor: async ({ identities }) => {
            const { bodies, endTurn } = await this.#byteCacheBodiesOrTurn(
              runtimeVersion,
              identities,
            );
            endCompileTurn = endTurn;
            return bodies;
          },
        }),
      });
      if (byteCache !== undefined && runtimeVersion !== undefined) {
        byteCache.putAll(runtimeVersion, compiled.modules);
      }
    } finally {
      endCompileTurn?.();
    }
    const { id, graph, mainSpecifier, entryIdentity, modules } = compiled;
    const result = await this.#runtime.harness.evaluateRecordGraph(
      id,
      graph,
      mainSpecifier,
      program,
    );
    // Registered only once any write has succeeded: a registered module is
    // served by identity without reading the space, which would hide a
    // closure that never landed there.
    if (
      persistenceSpace !== undefined && persistence?.when?.(result) !== false
    ) {
      if (runtimeVersion === undefined) {
        await this.#persistSourceCacheTracked(
          persistenceSpace,
          modules,
          entryIdentity,
        );
      } else {
        await this.#persistCompileCacheTracked(
          persistenceSpace,
          modules,
          entryIdentity,
          { runtimeVersion },
        );
      }
    }
    this.registerEvaluatedModules(result);
    return result;
  }

  /**
   * ESM compile + evaluate backed by the content-addressed cell cache in
   * `cacheCtx.space`. On a warm full hit the per-module compiled bodies are
   * reused (no TypeScript compile / transformer pipeline / SES re-verify); on a
   * miss the program is compiled. Ordinary compilation persists source and
   * integrity-stamped compiled docs before returning; `persist: false` prepares
   * an in-memory candidate whose artifacts require saving before use in storage.
   */
  async #compileViaCellCache(
    program: RuntimeProgram,
    cacheCtx: {
      space: MemorySpace;
      tx?: IExtendedStorageTransaction;
      knownEntryIdentity?: string;
      onEntryIdentity?: (entryIdentity: string) => void;
      persist?: boolean;
    },
  ): Promise<Pattern> {
    const harness = this.#runtime.harness;
    const { space } = cacheCtx;
    const patternCoverage = this.#patternCoverageFor();
    // The instrumented compile is a distinct cached variant: the coverage suffix
    // keeps its compiled bytes from colliding with an ordinary compile of the
    // same source under one key, and makes a coverage-on runtime miss (and
    // recompile-with-coverage) rather than reuse uninstrumented bytes. Source
    // docs are keyed by content identity, not by this version, so they stay
    // shared — a coverage run reuses the persisted source and only recompiles.
    const runtimeVersion = await this.compileCacheRuntimeVersion({
      patternCoverage: patternCoverage !== undefined,
    });
    if (runtimeVersion === undefined) {
      const { id, graph, mainSpecifier, entryIdentity, modules } = await harness
        .compileToRecordGraph(
          program,
          {
            fabricImports: { space },
            ...(patternCoverage ? { patternCoverage } : {}),
          },
        );
      if (cacheCtx.persist !== false) {
        await this.#persistSourceCacheTracked(space, modules, entryIdentity);
      }
      this.#recordDeferredCacheRepair(
        space,
        modules,
        cacheCtx.persist === false,
      );
      cacheCtx.onEntryIdentity?.(entryIdentity);
      const result = await harness.evaluateRecordGraph(
        id,
        graph,
        mainSpecifier,
        program,
      );
      return this.#patternFromEvaluation(result, program, entryIdentity);
    }
    const cacheOpts = { runtimeVersion };

    // Fast path — warm load BY IDENTITY: if the entry's content identity is
    // already known (stored from a prior compile), load the compiled closure
    // directly and build+evaluate from it, skipping `resolve` and `compile`
    // entirely. Falls through to the compile path on any miss/incompleteness
    // (evaluateCachedModules re-verifies the graph, so an incomplete closure
    // throws and we recompile).
    if (cacheCtx.knownEntryIdentity) {
      const byIdentity = await this.#tryWarmLoadByIdentity(
        cacheCtx.knownEntryIdentity,
        space,
        cacheOpts,
        program,
      );
      if (byIdentity) {
        this.#esmCacheStats.byIdentityHits++;
        cacheCtx.onEntryIdentity?.(cacheCtx.knownEntryIdentity);
        return byIdentity;
      }
    }

    // Read the cache on a dedicated, owned transaction (used read-only — the
    // load path only reads, and it is aborted below, never committed) so
    // cache-cell reads never enter the caller's transaction (whose commit must
    // not gain dependencies on the write-back), and so repeated compiles don't
    // accumulate open transactions.
    const readTx = this.#runtime.edit();

    const byteCache = this.#runtime.moduleByteCache;
    // The per-space storage closure served the full module set (already durable
    // in this space, so no write-back needed).
    let warmHit = false;
    // Cached compiled bodies served the full module set. They can come from the
    // process byte cache or from compiled storage whose source closure needs
    // repair. Either skips the transform-and-emit step but still triggers a
    // write-back.
    let compiledBodiesServed = false;
    let endCompileTurn: (() => void) | undefined;
    let compiled;
    let modules: CacheableModule[];
    try {
      compiled = await harness.compileToRecordGraph(program, {
        fabricImports: { space },
        // A miss below falls through to a fresh compile; instrument it when
        // coverage is on so the recompiled bytes carry the hit calls. A warm hit
        // reuses bytes a prior coverage compile already instrumented (the coverage
        // suffix on `runtimeVersion` keeps the two variants apart).
        ...(patternCoverage ? { patternCoverage } : {}),
        // The bodies returned below come either from the process byte cache or
        // from `loadCompiledClosure`, an integrity-gated (`requiredIntegrity`,
        // fail-closed) read of the compiled set. On a full hit the byte cache's
        // provenance (see the channel below) / the CFC integrity label is the
        // security boundary, so skip the redundant per-module SES re-verification
        // (threat model: docs/specs/module-loading.md). A partial/miss returns
        // undefined below → fresh compile → bodies are SES-verified as usual.
        trustedBodies: true,
        precompiledModulesFor: async ({ entryIdentity, identities }) => {
          // Concurrency-safe timing: explicit start (no shared timer key, which
          // parallel compiles would clobber). Same for the others below.
          const readStart = performance.now();
          const closure = await loadCompiledClosure(
            this.#runtime,
            space,
            entryIdentity,
            cacheOpts,
            readTx,
          );
          logger.time(readStart, "compile-cache", "read");
          // Full hit only: every emitted module must be present (and
          // integrity-valid). A partial set cannot be trusted (transitively
          // sensitive identities), so fall back to a full recompile.
          const storageIsComplete = identities.every((identity) =>
            closure.has(identity)
          );
          let storageBodiesNeedingRepair:
            | Map<string, CompiledModuleArtifact>
            | undefined;
          if (storageIsComplete) {
            const bodies = new Map<string, CompiledModuleArtifact>();
            for (const [identity, doc] of closure) {
              bodies.set(identity, {
                js: doc.code,
                ...(doc.sourceMap === undefined
                  ? {}
                  : { sourceMap: doc.sourceMap }),
                ...(doc.patternCoverageSpans === undefined
                  ? {}
                  : { patternCoverageSpans: [...doc.patternCoverageSpans] }),
                ...(doc.builderSourceSites === undefined
                  ? {}
                  : { builderSourceSites: doc.builderSourceSites }),
                ...(doc.policyManifests === undefined
                  ? {}
                  : { policyManifests: doc.policyManifests }),
                ...(doc.importSpecs === undefined
                  ? {}
                  : { importSpecs: doc.importSpecs }),
                ...(doc.exportNames === undefined ||
                    doc.starTargetSpecs === undefined
                  ? {}
                  : {
                    exportNames: doc.exportNames,
                    starTargetSpecs: doc.starTargetSpecs,
                  }),
              });
            }
            if (
              !patternCoverage ||
              cacheEntriesIncludePatternCoverage(bodies.values())
            ) {
              const sourceClosure = await loadVerifiedSourceClosure(
                this.#runtime,
                space,
                entryIdentity,
                readTx,
              );
              if (sourceClosure?.has(entryIdentity)) {
                warmHit = true;
                return bodies;
              }
              storageBodiesNeedingRepair = bodies;
            }
          }

          // A storage miss makes any remembered success for this slot stale.
          // The process cache can still skip compilation, but the resulting
          // closure must be written back into the space again.
          this.#persistedCompileCacheClosures.delete(
            compileCachePersistenceSlotKey(space, entryIdentity, cacheOpts),
          );
          if (storageBodiesNeedingRepair !== undefined) {
            compiledBodiesServed = true;
            return storageBodiesNeedingRepair;
          }
          // Shared byte cache (cross-runtime, cross-space): a full hit skips
          // the transform-and-emit step (`compileToModules`: TS program build,
          // type-check, CF transform, emit). Trust by provenance: bytes a
          // runtime compiled were SES-verified then, and the cache holds only
          // what this process or another toolshed or `cf` process on the host
          // put, in a directory that belongs to the user they run as; bytes a
          // test seeded from a CI disk file are trusted via the workflow cache
          // key, which fingerprints every compile input.
          const { bodies: processBodies, endTurn } = await this
            .#byteCacheBodiesOrTurn(cacheOpts.runtimeVersion, identities);
          endCompileTurn = endTurn;
          if (
            processBodies &&
            (!patternCoverage ||
              cacheEntriesIncludePatternCoverage(processBodies.values()))
          ) {
            compiledBodiesServed = true;
            return processBodies;
          }
          return undefined;
        },
      });

      // Populate the process byte cache with this program's module bytes
      // (freshly compiled, or reused from storage). Idempotent and
      // content-addressed, so a redundant put is harmless. A later runtime or
      // space then reuses these modules instead of re-transforming them, and
      // a later creation of a root from this program builds it from them
      // (`compilePatternFromModuleByteCache()`). The record surfaces are
      // derived here only for a compile that saves the modules, which would
      // otherwise derive them as it saves.
      modules = byteCache === undefined
        ? compiled.modules
        : modulesForByteCache(compiled.modules, compiled.entryIdentity, {
          deriveRecordSurfaces: cacheCtx.persist !== false && !warmHit,
        });
      byteCache?.putAll(cacheOpts.runtimeVersion, modules);
    } finally {
      endCompileTurn?.();
      // Release the read-only cache transaction (no commit needed) so repeated
      // compiles don't accumulate open transactions.
      readTx.abort?.("compile-cache read complete");
    }
    const { id, graph, mainSpecifier, entryIdentity } = compiled;
    cacheCtx.onEntryIdentity?.(entryIdentity);

    // Timed end to end, with the turns other work takes between modules.
    // `engine/evaluate-module` times what each module holds the thread for.
    const evalStart = performance.now();
    const result = await harness.evaluateRecordGraph(
      id,
      graph,
      mainSpecifier,
      program,
    );
    logger.time(evalStart, "compile-cache", "evaluate");

    if (warmHit) {
      // The per-space storage closure was just READ from this space, i.e. it is
      // already durable here — no write-back.
      this.#esmCacheStats.hits++;
    } else {
      this.#esmCacheStats[compiledBodiesServed ? "hits" : "misses"]++;
    }
    if (cacheCtx.persist !== false && !warmHit) {
      // Persist the module set into this space. AWAITED: refs-only pattern JSON
      // makes artifact persistence part of ordinary compilation. Preview
      // callers explicitly skip persistence and cannot use the returned
      // artifact as a durable source until an ordinary compile saves it. This
      // covers BOTH a cold compile AND a process-byte-cache hit: in the latter
      // the transform-and-emit step was skipped, but this space's persisted
      // cache may be empty (e.g. a fresh space), and the by-identity reload
      // path needs the closure here. A failed write fails the compile:
      // persisted refs-only pattern JSON would otherwise point at a closure
      // that is not durable in `space`. This write holds the thread for seconds
      // under load, so yield ahead of it.
      await harness.yieldBetweenCompileSteps();
      await this.#persistCompileCacheTracked(
        space,
        modules,
        entryIdentity,
        cacheOpts,
      );
    }

    this.#recordDeferredCacheRepair(
      space,
      modules,
      cacheCtx.persist === false && !warmHit,
    );
    return this.#patternFromEvaluation(result, program, entryIdentity);
  }

  /**
   * The pattern `compilePattern(program, { space })` returns for the program
   * `resolver` serves, whose entry module has the identity `entryIdentity`,
   * built from the modules the module byte cache holds for that program
   * rather than by resolving and compiling it, so that it neither loads the
   * compiler stack nor parses a module. As that compile does on a full byte
   * cache hit, it evaluates the modules, saves them into `space`, and returns
   * the pattern carrying the program.
   *
   * The cache's entry for `entryIdentity` lists the modules its compile
   * emitted (`programModules`). Each module whose name starts with `/` is read
   * through `resolver`: the entry through `main()`, a data file through
   * `resolveDataFile()`, and any other through `resolveSource()`. Each other
   * module, such as the helper the compile injects, is read from the
   * runtime's own types, as the compile reads it. Every module's identity is
   * then recomputed from those bytes and the import lists the cache holds,
   * as a source set read from storage is verified, and must equal the
   * identity the cache holds the module under. The program holds the modules
   * read through `resolver`, in the order the compile emitted them.
   *
   * Returns `undefined`, having evaluated and saved nothing, when the cache
   * cannot stand in for the compile: the runtime has no byte cache or no
   * compile-cache version, CFC enforcement is disabled, or pattern coverage
   * is on; the cache lacks a module or a field of one; the program names a
   * fabric import or a source root, lists a module twice, holds a data file
   * under another name than its reader gives it, or holds a module read
   * through `resolver` that the entry does not reach
   * (`describedProgramModules()`); `resolver` does not serve a module; or a
   * module's bytes are not the ones its identity was computed from.
   */
  async compilePatternFromModuleByteCache(
    resolver: ProgramResolver,
    entryIdentity: string,
    space: MemorySpace,
  ): Promise<Pattern | undefined> {
    const byteCache = this.#runtime.moduleByteCache;
    if (
      byteCache === undefined ||
      this.#runtime.cfcEnforcementMode === "disabled" ||
      this.#patternCoverageFor() !== undefined
    ) {
      return undefined;
    }
    const runtimeVersion = await this.compileCacheRuntimeVersion({
      patternCoverage: false,
    });
    if (runtimeVersion === undefined) return undefined;
    const rebuilt = await this.#programFromModuleByteCache(
      byteCache,
      runtimeVersion,
      resolver,
      entryIdentity,
    );
    if (typeof rebuilt === "string") {
      logger.info("module-byte-cache-program-miss", () => [
        `entry=${entryIdentity}`,
        rebuilt,
      ]);
      return undefined;
    }
    const { modules, program } = rebuilt;
    const harness = this.#runtime.harness;
    for (const module of modules) {
      this.#runtime.registerCfcPolicyManifests(
        undefined,
        module.policyManifests ?? [],
      );
    }
    const evalStart = performance.now();
    const result = await harness.evaluateCachedModules(
      modules.map(cachedCompiledModuleOf),
      entryIdentity,
      {
        sourceFiles: program.files,
        ...(program.dataFiles === undefined
          ? {}
          : { dataFiles: program.dataFiles }),
        // The bodies are the byte cache's, which a compile that finds every
        // module there evaluates without verifying again, by the cache's
        // provenance (see `#compileViaCellCache()`).
        trustedBodies: true,
      },
    );
    logger.time(evalStart, "compile-cache", "evaluate");
    this.#esmCacheStats.hits++;
    // As after a compile: the write holds the thread for seconds under load.
    await harness.yieldBetweenCompileSteps();
    await this.#persistCompileCacheTracked(
      space,
      modules,
      entryIdentity,
      { runtimeVersion },
    );
    this.#recordDeferredCacheRepair(space, modules, false);
    return this.#patternFromEvaluation(result, program, entryIdentity);
  }

  /**
   * Helper for `compilePatternFromModuleByteCache()`, which returns the
   * modules a compile of the program `resolver` serves returns, rebuilt from
   * the byte cache and the sources read for them, and that program; or, where
   * the cache cannot stand in for the compile, why not.
   */
  async #programFromModuleByteCache(
    byteCache: NonNullable<Runtime["moduleByteCache"]>,
    runtimeVersion: string,
    resolver: ProgramResolver,
    entryIdentity: string,
  ): Promise<
    { modules: CacheableModule[]; program: RuntimeProgram } | string
  > {
    const order = byteCache.getCompleteSet(runtimeVersion, [entryIdentity])
      ?.get(entryIdentity)?.programModules;
    if (order === undefined) return "the cache lists no program for the entry";
    const artifacts = byteCache.getCompleteSet(runtimeVersion, order);
    if (artifacts === undefined) return "the cache lacks a module";
    const described = describedProgramModules(order, artifacts, entryIdentity);
    if (typeof described === "string") return described;

    let sources: (string | undefined)[];
    try {
      sources = await Promise.all(
        described.map(([identity, artifact]) =>
          this.#servedModuleSource(
            resolver,
            artifact,
            identity === entryIdentity,
          )
        ),
      );
    } catch (error) {
      return `reading a module failed: ${String(error)}`;
    }
    const modules: CacheableModule[] = [];
    for (const [index, [identity, artifact]] of described.entries()) {
      const source = sources[index];
      if (source === undefined) {
        return `module ${artifact.filename} is not served`;
      }
      modules.push(cacheableModuleFromArtifact(identity, artifact, source));
    }
    const attested = new Map(
      modules.flatMap((module) =>
        module.sourceImports === undefined
          ? []
          : [[module.identity, module.sourceImports] as const]
      ),
    );
    const verification = verifySourceDocs(
      entryIdentity,
      buildSourceDocs(modules, entryIdentity),
      "",
      (identity) => attested.get(identity),
    );
    if (!verification.ok) {
      return "a module's bytes are not the ones its identity was computed from";
    }

    const programFiles = modules.filter((module) =>
      module.filename.startsWith("/")
    );
    const dataFiles = modules.filter((module) => module.isData).map((
      module,
    ) => module.filename);
    return {
      modules,
      program: {
        main: modules.find((module) => module.identity === entryIdentity)!
          .filename,
        files: programFiles.map(({ filename, source }) => ({
          name: filename,
          contents: source,
        })),
        ...(dataFiles.length === 0 ? {} : { dataFiles }),
      },
    };
  }

  /**
   * Helper for `#programFromModuleByteCache()`, which returns the source of
   * the module `artifact` describes as a compile of the program `resolver`
   * serves reads it, or `undefined` when there is none to read: through
   * `resolver` for a name starting with `/`, the entry under the name
   * `main()` gives it, and from the runtime's own types for any other name.
   */
  async #servedModuleSource(
    resolver: ProgramResolver,
    artifact: DescribedArtifact,
    isEntry: boolean,
  ): Promise<string | undefined> {
    const name = artifact.filename;
    if (isEntry) {
      const main = await resolver.main();
      return main.name === name ? main.contents : undefined;
    }
    if (!name.startsWith("/")) {
      return await this.#runtime.harness.runtimeTypesModuleSource(name);
    }
    if (artifact.isData) {
      const file = resolver.resolveDataFile
        ? await resolver.resolveDataFile(name)
        : await resolver.resolveSource(name);
      return file?.contents;
    }
    const file = await resolver.resolveSource(name);
    return file?.name === name ? file.contents : undefined;
  }

  /** Track every indexed module whose preview deferred a durable cache repair. */
  #recordDeferredCacheRepair(
    space: MemorySpace,
    modules: readonly Pick<CacheableModule, "identity">[],
    deferred: boolean,
  ): void {
    for (const { identity } of modules) {
      const key = compileCacheRecoveryKey(space, identity);
      if (deferred) this.#unpersistedPatternRecoveries.add(key);
      else this.#unpersistedPatternRecoveries.delete(key);
    }
  }

  /**
   * Resolve-free warm load: fetch the integrity-valid compiled closure for
   * `entryIdentity` and build + evaluate the pattern directly from those cached
   * bodies (no `resolve`, no `compile`). Returns the pattern, or `undefined`
   * if the closure is absent/incomplete/invalid (caller then recompiles).
   */
  async #tryWarmLoadByIdentity(
    entryIdentity: string,
    space: MemorySpace,
    cacheOpts: { runtimeVersion: string },
    program: RuntimeProgram,
  ): Promise<Pattern | undefined> {
    const harness = this.#runtime.harness;
    // `cacheOpts.runtimeVersion` already selects the coverage variant, so the
    // bodies read below carry probes exactly when this is set.
    const patternCoverage = this.#patternCoverageFor();
    const readTx = this.#runtime.edit();
    let closure;
    let sourceClosure;
    try {
      const readStart = performance.now();
      closure = await loadCompiledClosure(
        this.#runtime,
        space,
        entryIdentity,
        cacheOpts,
        readTx,
      );
      if (closure.has(entryIdentity)) {
        sourceClosure = await loadVerifiedSourceClosure(
          this.#runtime,
          space,
          entryIdentity,
          readTx,
        );
      }
      logger.time(readStart, "compile-cache", "read-by-identity");
    } finally {
      readTx.abort?.("compile-cache by-identity read complete");
    }
    if (
      !closure.has(entryIdentity) || !sourceClosure?.has(entryIdentity) ||
      (patternCoverage !== undefined &&
        !cacheEntriesIncludePatternCoverage(closure.values()))
    ) {
      this.#persistedCompileCacheClosures.delete(
        compileCachePersistenceSlotKey(space, entryIdentity, cacheOpts),
      );
      return undefined;
    }

    const cachedModules: CachedCompiledModule[] = [...closure].map(
      ([identity, doc]) => ({
        identity,
        filename: doc.filename,
        code: doc.code,
        // A data entry rides the closure to reach the compartment; the record
        // builder takes it out before anything reads `code` as a body.
        ...(doc.kind === "data" ? { isData: true } : {}),
        ...(doc.sourceMap !== undefined
          ? { sourceMap: doc.sourceMap as never }
          : {}),
        // Fix B: carry the precomputed record surface so the boot record build
        // skips the in-worker parse (absent on legacy docs → parse fallback).
        ...(doc.exportNames !== undefined
          ? { exportNames: doc.exportNames }
          : {}),
        ...(doc.starTargetSpecs !== undefined
          ? { starTargetSpecs: doc.starTargetSpecs }
          : {}),
        ...(doc.importSpecs !== undefined
          ? { importSpecs: doc.importSpecs }
          : {}),
        // The spans naming the lines this body's coverage probes stand for.
        ...(doc.patternCoverageSpans !== undefined
          ? { patternCoverageSpans: doc.patternCoverageSpans }
          : {}),
        ...(doc.builderSourceSites !== undefined
          ? { builderSourceSites: doc.builderSourceSites }
          : {}),
        // Identity and cache-retention edges do not resolve module records.
        imports: doc.imports
          .filter((i) =>
            !i.specifier.startsWith(ROOT_LINK_SPECIFIER) &&
            !i.specifier.startsWith(SOURCE_ROOT_SPECIFIER) &&
            !i.specifier.startsWith(DATA_FILE_SPECIFIER)
          )
          .map((i) => ({ specifier: i.specifier, targetIdentity: i.identity })),
      }),
    );

    try {
      const result = await harness.evaluateCachedModules(
        cachedModules,
        entryIdentity,
        // Bodies came from the integrity-gated compiled-set read
        // (`loadCompiledClosure`, `requiredIntegrity`), so the CFC label is the
        // security boundary — skip redundant SES body re-verification.
        {
          sourceFiles: program.files,
          ...(program.dataFiles === undefined
            ? {}
            : { dataFiles: program.dataFiles }),
          trustedBodies: true,
          ...(patternCoverage ? { patternCoverage } : {}),
        },
      );
      return this.#patternFromEvaluation(result, program, entryIdentity);
    } catch (error) {
      // Incomplete/invalid cached closure — fall back to recompile.
      logger.warn("compile-cache-by-identity-miss", () => [
        `entry=${entryIdentity}`,
        String(error),
      ]);
      return undefined;
    }
  }

  /**
   * Load a pattern referenced purely by content identity — the
   * `{identity, symbol}` result-cell reference — the ONLY pattern pointer. The
   * resolution chain is: in-memory live module → integrity-valid compiled
   * closure → cold recompile from the verified `pattern:<identity>` source-doc
   * closure (`#tryColdLoadByIdentity()`, which survives a
   * runtime-version change). No TypeScript program in hand, no meta cell — the
   * source docs are the single durable source. A load the in-memory index
   * serves, in a space this session has not written the compiled closure
   * into, also copies the closure there from a space it has written into
   * (`#copyClosureForLoadFromMemory()`), fire-and-forget, so the next
   * session's load in that space finds it. A load in a space owed a repair —
   * a write-back there failed, or a preview compiled there and persisted
   * nothing — writes the retained compile back rather than compiling again
   * (`#issueCacheRepair()`); only with none retained does it take the
   * storage path, whose cold arm compiles. A load the index serves and a
   * load the storage path serves each record a
   * `compile-cache/load-by-identity/<outcome>` timing row naming the pattern,
   * the former under `memory`; the returns ahead of both — a keyless
   * identity, enforcement disabled, a memoized compile failure — record
   * none, consulting neither.
   *
   * Returns the pattern, or `undefined` when the by-identity load is
   * unavailable (CFC not enforcing / closure absent or incomplete / invalid /
   * no stored source). A piece carrying only a legacy `pattern` link (no
   * `patternIdentity`) is unrecoverable — the sanctioned data-wipe outcome.
   */
  async loadPatternByIdentity(
    entryIdentity: string,
    symbol: string,
    space: MemorySpace,
    options: { repairCache?: boolean } = {},
  ): Promise<Pattern | undefined> {
    const loadStart = performance.now();
    // A repair the space is owed is paid from memory when the compile is
    // retained: the load is served as a hit and the compile written back.
    // With none retained the load takes the storage path, whose cold arm
    // compiles and writes back.
    const retryFailedRecovery =
      this.#owedRepair(space, entryIdentity, options) &&
      (options.repairCache === false ||
        !this.#retainedCompiles.has(entryIdentity));
    // In-memory artifact index: the pattern may already be live this session —
    // an evaluated ESM artifact, or a hand-built pattern given a synthetic
    // pointer via `associatePatternIdentity`. This path is independent of the
    // compiled cache (and of CFC enforcement), so it serves the same artifact
    // `artifactFromIdentitySync` would return.
    const indexed = this.#addressableByIdentity.get(entryIdentity)?.get(symbol);
    if (
      !retryFailedRecovery && indexed !== undefined && isTrustedPattern(indexed)
    ) {
      this.#esmCacheStats.byIdentityHits++;
      recordLoadFromMemory(entryIdentity, symbol, loadStart);
      this.#supplyClosureForLoadFromMemory(
        entryIdentity,
        symbol,
        space,
        options,
      );
      return indexed;
    }
    // A keyless identity is session-only by construction: no source or
    // compiled closure exists behind it anywhere, so once the in-memory index
    // missed, storage cannot help. Answer definitively without probing (a
    // pointer like this read from durable state is a legacy orphan —
    // tolerated, never loadable).
    if (isKeylessPatternIdentity(entryIdentity)) {
      logger.debug("keyless-identity-load-skipped", () => [
        `session-synthetic identity ${entryIdentity}#${symbol} is not in the`,
        "in-memory index; no durable closure can exist for it",
      ]);
      return undefined;
    }
    if (this.#runtime.cfcEnforcementMode === "disabled") {
      return undefined;
    }
    // In-memory fast path: the module may already be live from a parent
    // bundle's evaluation (e.g. a sub-pattern of the just-loaded space root).
    // Reuse it directly — no storage closure read, no SES re-eval.
    const live = retryFailedRecovery
      ? undefined
      : this.#patternFromEvaluatedModule(entryIdentity, symbol);
    if (live) {
      this.#esmCacheStats.byIdentityHits++;
      recordLoadFromMemory(entryIdentity, symbol, loadStart);
      this.#supplyClosureForLoadFromMemory(
        entryIdentity,
        symbol,
        space,
        options,
      );
      return live;
    }
    // Check before single-flight: follower retries re-enter from the top and
    // should observe a deterministic failure recorded by the leader. Sitting
    // ahead of the compiled-closure read is sound because the runtime version
    // fingerprints all compile-shaping code (`compiler-fingerprint.deno.ts`),
    // so no same-version peer can publish a compiled closure for bytes this
    // session cannot compile itself.
    const key = `${space}\0${entryIdentity}`;
    const runtimeVersion = await this.compileCacheRuntimeVersion({
      patternCoverage: this.#patternCoverageFor() !== undefined,
    });
    if (this.#coldLoadNegativeMemo.suppresses(key, runtimeVersion)) {
      return undefined;
    }
    // Single-flight the expensive tail (see `#inProgressByIdentityLoads`).
    const loadKey = options.repairCache === false ? `${key}\0preview` : key;
    const pending = this.#inProgressByIdentityLoads.get(loadKey);
    if (pending === undefined) {
      const load = this.#loadPatternByIdentityFromStorage(
        entryIdentity,
        symbol,
        space,
        options,
      ).finally(() => this.#inProgressByIdentityLoads.delete(loadKey));
      this.#inProgressByIdentityLoads.set(loadKey, load);
      return await load;
    }
    // Follower: the leader's evaluation indexes every symbol of the closure,
    // so after it settles the in-memory lookups above serve this call. Its
    // failure is the leader caller's to surface; this call retries on its own
    // behalf below.
    await pending.catch(() => {});
    // Back through the front door: hits the now-populated indexes in the
    // common case. If the leader failed or did not surface this symbol, the
    // in-flight entry is gone, so this call becomes the leader of its own
    // attempt — the same load it would have run without dedup. Each pass
    // consumes a settled leader, so the recursion is bounded by the number of
    // concurrent callers.
    return await this.loadPatternByIdentity(
      entryIdentity,
      symbol,
      space,
      options,
    );
  }

  /**
   * The storage-backed tail of {@link loadPatternByIdentity}: closure read,
   * SES evaluation, artifact indexing, and the cold-load recovery fallbacks.
   * Callers must hold the single-flight slot for `(space, entryIdentity)`.
   */
  async #loadPatternByIdentityFromStorage(
    entryIdentity: string,
    symbol: string,
    space: MemorySpace,
    options: { repairCache?: boolean } = {},
  ): Promise<Pattern | undefined> {
    const harness = this.#runtime.harness;
    const patternCoverage = this.#patternCoverageFor();
    const loadStart = performance.now();
    const tally: ClosureLoadTally = { entry: "absent", dropped: 0 };
    // One row per outcome, each naming the pattern and what the closure
    // read found, so a capture says which pattern missed and why.
    const record = (outcome: string) =>
      logger.timeDetailed(
        () => byIdentityLoadDetail(entryIdentity, symbol, tally),
        loadStart,
        "compile-cache",
        "load-by-identity",
        outcome,
      );
    // Select the same cached variant the compile path wrote. A coverage-on
    // runtime resumes from the instrumented closure; reading the ordinary key
    // here would serve uninstrumented bodies for an instrumented run.
    const runtimeVersion = await this.compileCacheRuntimeVersion({
      patternCoverage: patternCoverage !== undefined,
    });
    if (runtimeVersion === undefined) {
      record("no-version");
      return await this.#tryColdLoadByIdentity(
        entryIdentity,
        symbol,
        space,
        undefined,
        options,
      );
    }
    const cacheOpts = { runtimeVersion };

    const readTx = this.#runtime.edit();
    let closure;
    try {
      const readStart = performance.now();
      closure = await loadCompiledClosure(
        this.#runtime,
        space,
        entryIdentity,
        cacheOpts,
        readTx,
        tally,
      );
      logger.time(readStart, "compile-cache", "load-pattern-by-identity");
    } finally {
      readTx.abort?.("load-pattern-by-identity read complete");
    }
    if (
      !closure.has(entryIdentity) ||
      (patternCoverage !== undefined &&
        !cacheEntriesIncludePatternCoverage(closure.values()))
    ) {
      record(
        closure.has(entryIdentity)
          ? "coverage-missing"
          : tally.entry === "refused"
          ? "closure-refused"
          : tally.entry === "unverified"
          ? "entry-unverified"
          : "entry-absent",
      );
      this.#persistedCompileCacheClosures.delete(
        compileCachePersistenceSlotKey(space, entryIdentity, cacheOpts),
      );
      return await this.#tryColdLoadByIdentity(
        entryIdentity,
        symbol,
        space,
        cacheOpts,
        options,
      );
    }

    const cachedModules: CachedCompiledModule[] = [...closure].map(
      ([identity, doc]) => ({
        identity,
        filename: doc.filename,
        code: doc.code,
        // A data entry rides the closure to reach the compartment; the record
        // builder takes it out before anything reads `code` as a body.
        ...(doc.kind === "data" ? { isData: true } : {}),
        ...(doc.sourceMap !== undefined
          ? { sourceMap: doc.sourceMap as never }
          : {}),
        // Fix B: carry the precomputed record surface (parse fallback if absent).
        ...(doc.exportNames !== undefined
          ? { exportNames: doc.exportNames }
          : {}),
        ...(doc.starTargetSpecs !== undefined
          ? { starTargetSpecs: doc.starTargetSpecs }
          : {}),
        ...(doc.importSpecs !== undefined
          ? { importSpecs: doc.importSpecs }
          : {}),
        // The spans naming the lines this body's coverage probes stand for.
        ...(doc.patternCoverageSpans !== undefined
          ? { patternCoverageSpans: doc.patternCoverageSpans }
          : {}),
        ...(doc.builderSourceSites !== undefined
          ? { builderSourceSites: doc.builderSourceSites }
          : {}),
        imports: doc.imports
          .filter((i) =>
            !i.specifier.startsWith(ROOT_LINK_SPECIFIER) &&
            !i.specifier.startsWith(SOURCE_ROOT_SPECIFIER) &&
            !i.specifier.startsWith(DATA_FILE_SPECIFIER)
          )
          .map((i) => ({ specifier: i.specifier, targetIdentity: i.identity })),
      }),
    );

    try {
      // Source-free: no sourceFiles. Sub-patterns fall back to identity.
      // Bodies came from the integrity-gated compiled-set read
      // (`loadCompiledClosure`, `requiredIntegrity`), so trust the CFC label and
      // skip redundant SES body re-verification.
      const result = await harness.evaluateCachedModules(
        cachedModules,
        entryIdentity,
        {
          trustedBodies: true,
          ...(patternCoverage ? { patternCoverage } : {}),
        },
      );
      const pattern = this.#patternFromMain(result, symbol, entryIdentity);
      this.#failedCompileCacheRecoveries.delete(
        compileCacheRecoveryKey(space, entryIdentity),
      );
      this.#unpersistedPatternRecoveries.delete(
        compileCacheRecoveryKey(space, entryIdentity),
      );
      this.#esmCacheStats.byIdentityHits++;
      record("hit");
      return pattern;
    } catch (error) {
      record("eval-failed");
      logger.warn("load-pattern-by-identity-miss", () => [
        `entry=${entryIdentity}`,
        `symbol=${symbol}`,
        String(error),
      ]);
      return await this.#tryColdLoadByIdentity(
        entryIdentity,
        symbol,
        space,
        cacheOpts,
        options,
      );
    }
  }

  /** Record one deterministic compile failure for this session/version. */
  #memoizeColdLoadFailure(
    space: MemorySpace,
    entryIdentity: string,
    runtimeVersion: string | undefined,
    reason: string,
  ): void {
    this.#coldLoadNegativeMemo.add(
      `${space}\0${entryIdentity}`,
      runtimeVersion,
    );
    logger.error("load-pattern-by-identity-negative-memo", () => [
      `entry=${entryIdentity}`,
      `space=${space}`,
      `runtimeVersion=${runtimeVersion}`,
      `reason=${reason}`,
      "further loads are suppressed for this runtime session/version",
    ]);
  }

  /**
   * Runtime-version-bump recovery for a content-addressed pattern reference:
   * recompile from the verified source closure, letting fabric imports refetch
   * their own source closures from the same space.
   */
  async #tryColdLoadByIdentity(
    entryIdentity: string,
    symbol: string,
    space: MemorySpace,
    cacheOpts?: { runtimeVersion: string },
    options: { repairCache?: boolean } = {},
  ): Promise<Pattern | undefined> {
    const coldStart = performance.now();
    const record = (outcome: string) =>
      logger.timeDetailed(
        () => `${entryIdentity}#${symbol}`,
        coldStart,
        "compile-cache",
        "cold-load",
        outcome,
      );
    const readTx = this.#runtime.edit();
    let sourceDocs;
    try {
      sourceDocs = await loadVerifiedSourceClosure(
        this.#runtime,
        space,
        entryIdentity,
        readTx,
      );
    } finally {
      readTx.abort?.("load-pattern-by-identity source read complete");
    }
    // The verified read answers alike for a source closure that is absent
    // and one it refused, so the row says only that none was usable.
    const entry = sourceDocs?.get(entryIdentity);
    if (sourceDocs === undefined || entry === undefined) {
      record("source-unavailable");
      return undefined;
    }
    const moduleDelegations = moduleDelegationsFromDocs(sourceDocs);
    const sourcePackages = [...sourceDocs.values()].map((doc) => ({
      ownerPath: doc.filename,
      rootPaths: sourcePackagePaths(doc, sourceDocs, SOURCE_ROOT_SPECIFIER),
      dataPaths: sourcePackagePaths(doc, sourceDocs, DATA_FILE_SPECIFIER),
    })).filter((sourcePackage) =>
      sourcePackage.rootPaths.length > 0 || sourcePackage.dataPaths.length > 0
    );
    // Two modules reading one file each own an edge to it.
    const dataFiles = [
      ...new Set(
        sourcePackages.flatMap((sourcePackage) => sourcePackage.dataPaths),
      ),
    ];

    const sourceFiles: Source[] = [...sourceDocs.values()].map((doc) => ({
      name: doc.filename,
      contents: doc.code,
    }));

    const patternCoverage = this.#patternCoverageFor();
    // Spaces loading one identity at once share a compile (see
    // `#inProgressColdCompiles`); the write-back below is each space's own.
    const compileKey = `${entryIdentity}\0${cacheOpts?.runtimeVersion ?? ""}`;
    for (;;) {
      const inFlight = this.#inProgressColdCompiles.get(compileKey);
      const compilation = inFlight ?? this.#startColdCompilation(compileKey, {
        entryIdentity,
        entryFilename: entry.filename,
        sourceFiles,
        sourcePackages,
        dataFiles,
        space,
        patternCoverage,
      });
      if (inFlight !== undefined) {
        this.#runtime.telemetry.submit({
          type: "pattern.cold-compile.join",
          space,
          entryIdentity,
        });
      }
      try {
        const { modules, result } = await compilation.promise;
        const pattern = this.#patternFromMain(result, symbol, entryIdentity);
        record(inFlight === undefined ? "compiled" : "shared");
        if (cacheOpts === undefined) {
          this.#recordDeferredCacheRepair(space, modules, false);
        } else if (options.repairCache === false) {
          // A preview persists nothing; the ordinary load that follows in
          // this space writes this compile back.
          this.#recordDeferredCacheRepair(space, modules, true);
          this.#retainCompile(entryIdentity, {
            modules,
            moduleDelegations,
            delegationsSpace: space,
            cacheOpts,
          });
        } else if (
          this.#writeBackFailures(space, entryIdentity) >=
            MAX_COMPILE_CACHE_WRITE_BACK_FAILURES
        ) {
          // A space that refused the write as often as the session tries is
          // written into no more; the compile is held for the spaces that
          // can take it.
          this.#retainCompile(entryIdentity, {
            modules,
            moduleDelegations,
            delegationsSpace: space,
            cacheOpts,
          });
        } else {
          this.#issueCacheRepair(space, entryIdentity, symbol, {
            modules,
            moduleDelegations,
            delegationsSpace: space,
            cacheOpts,
          });
        }
        return pattern;
      } catch (error) {
        // A follower whose leader failed before its compile step finished, and
        // outside the deterministic marker — on a fabric import the leader's
        // space could not resolve, say — compiles on its own behalf; each pass
        // consumes a settled leader, so the loop is bounded by the number of
        // concurrent callers. A deterministic failure is a function of the
        // shared bytes, and evaluation reads no space, so either is this
        // space's failure too.
        if (
          inFlight !== undefined && !compilation.compiled &&
          !isDeterministicCompileFailure(error)
        ) {
          continue;
        }
        record(compilation.compiled ? "eval-failed" : "compile-failed");
        logger.warn("load-pattern-by-identity-source-miss", () => [
          `entry=${entryIdentity}`,
          `symbol=${symbol}`,
          String(error),
        ]);
        // Only engine/local failures explicitly classified after source-closure
        // verification are memoized. Resolution and evaluation errors carry no
        // marker and are retried on the next call.
        // Coverage compilation calls into the runtime-supplied collector while
        // the compiler is running. A collector failure is not a pure function of
        // source bytes, so coverage-enabled attempts deliberately fail open.
        if (
          patternCoverage === undefined &&
          isDeterministicCompileFailure(error)
        ) {
          this.#memoizeColdLoadFailure(
            space,
            entryIdentity,
            cacheOpts?.runtimeVersion,
            String(error),
          );
        }
        return undefined;
      }
    }
  }

  /**
   * Helper for `#tryColdLoadByIdentity()`, which compiles and evaluates one
   * verified source closure, registering the work in `#inProgressColdCompiles`
   * under `key` for as long as that map's contract keeps it there.
   */
  #startColdCompilation(
    key: string,
    input: ColdCompilationInput,
  ): ColdCompilation {
    const { entryIdentity } = input;
    const compilation: ColdCompilation = {
      compiled: false,
      promise: this.#compileAndEvaluateClosure(input, () => {
        compilation.compiled = true;
      }),
    };
    const drop = () => {
      if (this.#inProgressColdCompiles.get(key) === compilation) {
        this.#inProgressColdCompiles.delete(key);
      }
      this.#runtime.telemetry.submit({
        type: "pattern.cold-compile.complete",
        entryIdentity,
      });
    };
    compilation.promise.then(
      // The loads of this identity in flight now may still be reading their
      // own space; the result waits for them, then leaves.
      () => {
        Promise.allSettled(this.#byIdentityLoadsOf(entryIdentity)).then(drop);
      },
      // A failed compile leaves at once, ahead of the followers that awaited
      // it, so one retrying on its own behalf never meets it again.
      drop,
    );
    this.#inProgressColdCompiles.set(key, compilation);
    this.#runtime.telemetry.submit({
      type: "pattern.cold-compile.start",
      space: input.space,
      entryIdentity,
    });
    return compilation;
  }

  /** The by-identity loads of `entryIdentity` in flight now, in every space. */
  #byIdentityLoadsOf(entryIdentity: string): Promise<unknown>[] {
    const loads: Promise<unknown>[] = [];
    for (const [key, load] of this.#inProgressByIdentityLoads) {
      if (key.split("\0")[1] === entryIdentity) loads.push(load);
    }
    return loads;
  }

  /**
   * Helper for `#startColdCompilation()`, which compiles the verified source
   * closure `input` describes, calls `onCompiled` once the compile step has
   * finished, and evaluates the compiled modules. The closure is the same
   * bytes in every space that verifies it; `input.space` only decides where
   * its fabric imports are resolved. Where this runtime shares a byte cache,
   * the compile takes its modules from there when it holds them all, takes
   * its turn for them otherwise, and puts what it compiled once the
   * evaluation has verified it. It reads and puts under the stored-source
   * version (`storedSourceByteCacheVersion()`), which a compile of fresh
   * source never reads.
   */
  async #compileAndEvaluateClosure(
    input: ColdCompilationInput,
    onCompiled: () => void,
  ): Promise<ColdCompilationResult> {
    const harness = this.#runtime.harness;
    const { entryIdentity, sourceFiles, dataFiles, patternCoverage } = input;
    const byteCache = this.#runtime.moduleByteCache;
    const ownVersion = byteCache === undefined
      ? undefined
      : await this.compileCacheRuntimeVersion({
        patternCoverage: patternCoverage !== undefined,
      });
    const runtimeVersion = ownVersion === undefined
      ? undefined
      : storedSourceByteCacheVersion(ownVersion);
    let endCompileTurn: (() => void) | undefined;
    try {
      const compiled = await harness.compileResolvedToRecordGraph(
        sourceFiles,
        input.entryFilename,
        {
          fabricImports: { space: input.space },
          ...(patternCoverage ? { patternCoverage } : {}),
          sourcePackages: input.sourcePackages,
          ...(runtimeVersion === undefined ? {} : {
            precompiledModulesFor: async ({ identities }) => {
              const { bodies, endTurn } = await this.#byteCacheBodiesOrTurn(
                runtimeVersion,
                identities,
              );
              endCompileTurn = endTurn;
              return bodies;
            },
          }),
        },
      );
      if (compiled.entryIdentity !== entryIdentity) {
        throw deterministicCompileError(
          `source closure recompiled to ${compiled.entryIdentity}, expected ${entryIdentity}`,
        );
      }
      onCompiled();
      const cachedModules: CachedCompiledModule[] = compiled.modules.map(
        (module) => ({
          identity: module.identity,
          filename: module.filename,
          code: module.js,
          ...(module.isData ? { isData: true } : {}),
          ...(module.sourceMap !== undefined
            ? { sourceMap: module.sourceMap as never }
            : {}),
          // The spans naming the lines this body's coverage probes stand for.
          ...(module.patternCoverageSpans !== undefined
            ? { patternCoverageSpans: module.patternCoverageSpans }
            : {}),
          ...(module.builderSourceSites !== undefined
            ? { builderSourceSites: module.builderSourceSites }
            : {}),
          imports: module.imports,
        }),
      );
      const result = await harness.evaluateCachedModules(
        cachedModules,
        entryIdentity,
        {
          sourceFiles,
          ...(dataFiles.length === 0 ? {} : { dataFiles }),
          ...(patternCoverage ? { patternCoverage } : {}),
        },
      );
      // Put only now, so that the cache holds no body a verifier has not
      // passed: the evaluation above verified each one before running it. The
      // turn is held until they are put, so a compile that waited for it
      // finds them.
      if (byteCache !== undefined && runtimeVersion !== undefined) {
        byteCache.putAll(runtimeVersion, compiled.modules);
      }
      return { modules: compiled.modules, result };
    } finally {
      endCompileTurn?.();
    }
  }

  /**
   * Build a pattern object from an evaluation result by export `symbol`, with
   * NO program attached (the source-free by-identity path). Mirrors
   * `#patternFromEvaluation` minus `setPatternProgram` — recovery of the program
   * happens by identity via the source closure, not from the pattern object.
   */
  #patternFromMain(
    result: EvaluateResult,
    symbol: string,
    entryIdentity: string,
  ): Pattern {
    this.registerEvaluatedModules(result);
    const { main } = result;
    // Usually an authored export, but a map/filter/flatMap `op` reloads by a
    // transformer HOIST symbol (`__cfReg`, e.g. `__cfPattern_1`) that is not an
    // export — `registerEvaluatedModules` above indexed it, so resolve it there.
    const pattern =
      (symbol in main
        ? main[symbol]
        : this.#addressableByIdentity.get(entryIdentity)?.get(symbol)) as
          | Pattern
          | undefined;
    if (!pattern) {
      throw new Error(
        `No "${symbol}" export or hoist registration found in compiled pattern.`,
      );
    }
    // Trust gate stays pattern-only on purpose: the forward
    // `{ identity, symbol }` ref for a NON-pattern artifact was already set by
    // `registerEvaluatedModules` via `#indexArtifact`, whose gate is the wider
    // `isTrustedBuilderArtifact` — narrowing `#indexArtifact` would drop
    // exported lift/handler forward refs.
    if (isTrustedPattern(pattern)) {
      setArtifactEntryRef(pattern, { identity: entryIdentity, symbol });
    }
    return pattern;
  }

  /**
   * Index every module of a just-evaluated ESM bundle by its content identity.
   * Lets `loadPatternByIdentity` reuse a sub-pattern module already evaluated
   * as part of its parent's bundle — no storage read, no SES re-eval.
   *
   * Public because it is the shared indexing step every path that RUNS a
   * just-evaluated pattern must perform: the runtime's own load path calls it
   * via `#patternFromEvaluation`, and the namespace load seam
   * `compileAndRegisterModules` (used by the CLI test harness and the
   * multi-user worker) calls it too. Skipping it leaves anonymous
   * map/filter/flatMap ops un-indexed, so `getArtifactEntryRef` misses and a
   * node's inputs doc carries the op's embedded graph instead of a
   * `$patternRef` to the canonical artifact (see `#keylessOpRefsByInputsDoc`).
   * It is deliberately NOT folded into
   * `Engine.compileAndEvaluateModules`, since that primitive is also used to
   * inspect serialized/verified output without running (engine unit tests),
   * where the side effect of stamping entry refs is unwanted —
   * `compileAndRegisterModules` is the fused seam callers use to run.
   * Idempotent per identity (re-registering refreshes the LRU), so paths that
   * already registered are unaffected.
   */
  registerEvaluatedModules(result: EvaluateResult): void {
    const byId = result.exportsByIdentity;
    if (byId) {
      assertNoReservedHoistExports(byId);
      const main = [...byId].find(([, exports]) => exports === result.main);
      if (main !== undefined) {
        this.#programModules.set(main[0], {
          identities: new Set(byId.keys()),
          filenames: result.sourcePathByIdentity ?? new Map(),
        });
      }
      for (const [identity, exports] of byId) {
        // `#modulesByIdentity` keeps the whole namespace for MODULE reuse on a
        // by-identity reload (a separate concern from artifact addressing).
        // Refresh insertion order (Map is FIFO-ordered) so eviction is ~LRU.
        this.#modulesByIdentity.delete(identity);
        this.#modulesByIdentity.set(identity, { exports });
        // Index each exported builder artifact for addressing by its export name.
        // (Reload relies on this so a sub-pattern's result cell loads BY IDENTITY
        // instead of cold-recompiling.)
        const sourcePath = result.sourcePathByIdentity?.get(identity);
        for (const exportName of Object.keys(exports)) {
          if (exportName === "__esModule") continue;
          this.#indexArtifact(identity, exportName, exports[exportName]);
          // Stamp where it came from. The by-identity reload path attaches no
          // program on purpose, so this is the only record a nested pattern
          // keeps of its own file — and without it nothing downstream can say
          // which source a live sub-pattern corresponds to.
          if (sourcePath !== undefined) {
            setPatternSourcePath(exports[exportName], sourcePath);
          }
        }
      }
      evictOldest(this.#modulesByIdentity, this.#maxEvaluatedModuleCacheSize);
    }

    // Index the hoisted + non-exported top-level builder artifacts the module
    // registered via `__cfReg`, into the SAME index as the exports above.
    const sink = result.registrationsByIdentity;
    if (sink) {
      for (const [identity, entries] of sink) {
        const sourcePath = result.sourcePathByIdentity?.get(identity);
        for (const [symbol, value] of entries) {
          this.#indexArtifact(identity, symbol, value);
          if (sourcePath !== undefined) setPatternSourcePath(value, sourcePath);
        }
      }
    }

    // No eviction for `#addressableByIdentity` — the artifact index is
    // session-lifetime (see its declaration): sync by-identity resolution
    // must keep working for every module evaluated this session.
  }

  /**
   * The identities of the modules evaluated in the program `identity` is the
   * main module of, or `undefined` when no evaluation this session ran it as
   * one.
   */
  programModuleIdentities(identity: string): ReadonlySet<string> | undefined {
    return this.#programModules.get(identity)?.identities;
  }

  /**
   * Index one content-addressed builder artifact `{ identity, symbol } -> value`,
   * the single path that populates both the reverse `#addressableByIdentity` and
   * forward `valueToEntryRef` maps — whether the value came from a module's
   * `__cfReg` registration (hoists + non-exported top-level) or its exports.
   *
   * SECURITY: only a genuine trusted builder artifact (pattern / lift / handler —
   * `isTrustedBuilderArtifact`) is indexed. A `__cf_data`-forged plain object
   * carries no brand and is dropped, so it can never acquire a content-addressed
   * reference or be handed back as a trusted value. (Cross-module forgery is
   * independently impossible: identity is a content hash, so a module can only
   * register under its own bytes' identity.)
   */
  #indexArtifact(
    identity: string,
    symbol: string,
    value: unknown,
  ): void {
    if (!isTrustedBuilderArtifact(value)) return;
    // Reverse index. Overwrite an existing symbol so a re-evaluation of the
    // same identity resolves to the FRESH artifact instance, not a stale one
    // from a prior eval.
    let bucket = this.#addressableByIdentity.get(identity);
    if (!bucket) {
      bucket = new Map<string, unknown>();
      this.#addressableByIdentity.set(identity, bucket);
    }
    bucket.set(symbol, value);
    // Forward map is FIRST-WRITE-WINS, deliberately, on two grounds:
    //   - One artifact instance legitimately reachable under two refs (e.g. both
    //     a `__cfReg` entry AND an export, or set first by `#patternFromMain`)
    //     keeps a single canonical `{ identity, symbol }` for serialization.
    //   - The reverse index above already overwrote, so by-identity LOOKUP
    //     (`artifactFromIdentitySync`) is always fresh; the forward ref only
    //     needs to be A valid name for the value, not the newest.
    // Caveat: if the SAME instance is later re-registered under a CHANGED
    // identity (a content edit that preserves object identity across re-eval),
    // the forward ref stays pinned to the original — acceptable because the
    // value is, by content identity, the original. `getArtifactEntryRef`
    // consumers tolerate this (it resolves to a real, addressable artifact).
    setArtifactEntryRef(value, { identity, symbol });
    // Note: content-addressed CFC provenance is recorded by the engine at
    // evaluation time (Engine.#recordModuleProvenance) — the single home, so it
    // covers every load path, not only ones routed through this indexing.
  }

  /**
   * Resolve a content-addressed `{ identity, symbol }` reference to its live
   * builder artifact, synchronously, from the single in-memory index — or
   * `undefined` on a miss (the module never evaluated in this session; callers
   * fall back to a stored graph vintage or an async source reload). The index
   * is session-lifetime, so a hit is guaranteed for any module evaluated this
   * session — what the list builtins rely on to resolve a map/filter/flatMap
   * `op` during a synchronous Action without an embedded fallback graph.
   */
  artifactFromIdentitySync(
    identity: string,
    symbol: string,
  ): unknown {
    // Returns the live builder artifact (pattern / lift / handler). Callers know
    // the kind they expect from the symbol's origin and cast accordingly.
    return this.#addressableByIdentity.get(identity)?.get(symbol);
  }

  /**
   * Like `artifactFromIdentitySync()`, except that a hit is a load served
   * from memory in `space`, as `loadPatternByIdentity()`'s in-memory hit is:
   * when `space` is due the closure, it is copied there
   * (`#copyClosureForLoadFromMemory()`), and the hit records the `memory`
   * timing row as that one does. For the paths that start or follow a piece
   * in `space` and resolve its pattern synchronously while the module is
   * live, loading asynchronously only on a miss.
   */
  artifactFromIdentitySyncInSpace(
    identity: string,
    symbol: string,
    space: MemorySpace,
  ): unknown {
    const loadStart = performance.now();
    const artifact = this.artifactFromIdentitySync(identity, symbol);
    if (artifact !== undefined) {
      recordLoadFromMemory(identity, symbol, loadStart);
      this.#supplyClosureForLoadFromMemory(identity, symbol, space, {});
    }
    return artifact;
  }

  /**
   * Best-effort authored program for a live pattern by its content
   * `{ identity, symbol }` — the source-viewing debug surface
   * (`getPatternSources`). Returns the program rather than its files, so a
   * caller can tell which entries carry data. Returns undefined when the
   * pattern is not live in this session or carries no program (e.g. a
   * source-free by-identity reload); callers degrade gracefully (omit the
   * pattern). Source-bearing cross-session recovery is the source-doc
   * closure's job, not this.
   */
  getPatternProgramBySync(
    identity: string,
    symbol: string,
  ): RuntimeProgram | undefined {
    const pattern = this.artifactFromIdentitySync(identity, symbol) as
      | Pattern
      | undefined;
    if (!pattern) return undefined;
    return getPatternProgram(pattern);
  }

  /**
   * Reuse a module already evaluated in-memory (as part of any bundle) for a
   * by-identity load, skipping the storage closure read + SES re-evaluation.
   * Returns undefined on a miss so the caller falls back to the cache path.
   */
  #patternFromEvaluatedModule(
    entryIdentity: string,
    symbol: string,
  ): Pattern | undefined {
    const cached = this.#modulesByIdentity.get(entryIdentity);
    if (!cached) return undefined;
    // The symbol is usually an authored export, but a map/filter/flatMap `op`
    // result cell references a transformer HOIST (`__cfReg`, e.g. `__cfPattern_1`)
    // which is NOT a module export — it lives in the artifact index. Resolving it
    // there (instead of falling through to a cold source recompile) is what keeps
    // a reloaded op compile-free.
    const pattern =
      (symbol in cached.exports
        ? cached.exports[symbol]
        : this.#addressableByIdentity.get(entryIdentity)?.get(symbol)) as
          | Pattern
          | undefined;
    if (!pattern || !isTrustedPattern(pattern)) return undefined;
    // Refresh recency.
    this.#modulesByIdentity.delete(entryIdentity);
    this.#modulesByIdentity.set(entryIdentity, cached);
    setArtifactEntryRef(pattern, { identity: entryIdentity, symbol });
    return pattern;
  }

  /**
   * Writes the module set into `space` and AWAITS it, tracking the in-flight
   * promise in `#compileCacheWrites` + `#pendingCacheWriteBacks` (so graceful
   * shutdown and closure replication can observe it). A failure PROPAGATES and
   * fails the compile: refs-only pattern JSON makes a durable closure in
   * `space` part of the compilation contract.
   */
  async #persistCompileCacheTracked(
    space: MemorySpace,
    modules: CacheableModule[],
    entryIdentity: string,
    opts: { runtimeVersion: string },
    moduleDelegations: ModuleDelegationMap = new Map(),
    delegated?: WritebackDelegation,
  ): Promise<void> {
    const persistenceSlotKey = compileCachePersistenceSlotKey(
      space,
      entryIdentity,
      opts,
    );
    const closureSignature = compileCacheClosureSignature(
      modules.map((module) => module.identity),
      moduleDelegations,
    );
    const identities = [
      entryIdentity,
      ...modules.map((module) => module.identity),
    ];
    const predecessor = this.#inProgressCompileCacheWrites.get(
      persistenceSlotKey,
    );
    if (predecessor?.closureSignature === closureSignature) {
      await predecessor.persistence;
      return;
    }

    // Install the successor as the slot's tail before waiting for its
    // predecessor. Replication snapshots `#pendingCacheWriteBacks`, so every
    // write already requested when that snapshot is taken must be represented.
    const persistence = (async () => {
      await predecessor?.persistence.catch(() => {});

      if (
        predecessor === undefined &&
        this.#persistedCompileCacheClosures.get(persistenceSlotKey) ===
          closureSignature
      ) {
        const stored = await this.#hasStoredCompileCacheClosure(
          space,
          modules,
          entryIdentity,
          opts,
          moduleDelegations,
        ).catch(() => false);
        if (stored) {
          this.#failedCompileCacheRecoveries.delete(
            compileCacheRecoveryKey(space, entryIdentity),
          );
          this.#recordPersistedClosureSpaces(
            identities,
            space,
            opts.runtimeVersion,
          );
          return;
        }
        this.#persistedCompileCacheClosures.delete(persistenceSlotKey);
      }

      // A writer a test supplied stands in for the write-back.
      const settlements: Promise<WaveSettlement>[] = [];
      const write: CompileCacheWriter = this.#compileCacheWriter ??
        ((...args) => this.#writeBackCompileCache(settlements, ...args));
      await write(
        space,
        modules,
        entryIdentity,
        opts,
        moduleDelegations,
        delegated,
      );
      this.#persistedCompileCacheClosures.set(
        persistenceSlotKey,
        closureSignature,
      );
      this.#failedCompileCacheRecoveries.delete(
        compileCacheRecoveryKey(space, entryIdentity),
      );
      this.#recordPersistedClosureSpaces(
        identities,
        space,
        opts.runtimeVersion,
      );
      // A repair writes as the runtime itself, so only a write made that way
      // is owed one.
      this.#watchCacheWriteDurability(
        space,
        entryIdentity,
        identities,
        settlements,
        delegated === undefined
          ? {
            modules,
            moduleDelegations,
            delegationsSpace: space,
            cacheOpts: opts,
          }
          : undefined,
      );
    })();
    this.#inProgressCompileCacheWrites.set(persistenceSlotKey, {
      closureSignature,
      persistence,
    });
    this.#trackCacheWriteBack(space, entryIdentity, identities, persistence);
    try {
      await persistence;
    } finally {
      const current = this.#inProgressCompileCacheWrites.get(
        persistenceSlotKey,
      );
      if (current?.persistence === persistence) {
        this.#inProgressCompileCacheWrites.delete(persistenceSlotKey);
      }
      this.#untrackCacheWriteBack(
        space,
        entryIdentity,
        identities,
        persistence,
      );
    }
  }

  /**
   * Helper for the write-back steps, which enters `write` into both in-flight
   * sets, counts it as a persist in flight into `space` under each of
   * `identities`, and emits the `pattern.cache-write-back.start` marker for
   * it.
   */
  #trackCacheWriteBack(
    space: MemorySpace,
    entryIdentity: string,
    identities: readonly string[],
    write: Promise<unknown>,
  ): void {
    this.#compileCacheWrites.add(write);
    this.#pendingCacheWriteBacks.add(write);
    for (const identity of identities) {
      let spaces = this.#closurePersistsInFlight.get(identity);
      if (spaces === undefined) {
        spaces = new Map();
        this.#closurePersistsInFlight.set(identity, spaces);
      }
      spaces.set(space, (spaces.get(space) ?? 0) + 1);
    }
    this.#runtime.telemetry.submit({
      type: "pattern.cache-write-back.start",
      space,
      entryIdentity,
    });
  }

  /**
   * Helper for the write-back steps, which removes `write` from both
   * in-flight sets once it has settled, uncounts it from the persists in
   * flight into `space` under each of `identities`, and emits the
   * `pattern.cache-write-back.complete` marker for it.
   */
  #untrackCacheWriteBack(
    space: MemorySpace,
    entryIdentity: string,
    identities: readonly string[],
    write: Promise<unknown>,
  ): void {
    this.#compileCacheWrites.delete(write);
    this.#pendingCacheWriteBacks.delete(write);
    for (const identity of identities) {
      const spaces = this.#closurePersistsInFlight.get(identity) ?? new Map();
      const count = (spaces.get(space) ?? 1) - 1;
      if (count > 0) spaces.set(space, count);
      else spaces.delete(space);
      if (spaces.size === 0) this.#closurePersistsInFlight.delete(identity);
    }
    this.#runtime.telemetry.submit({
      type: "pattern.cache-write-back.complete",
      space,
      entryIdentity,
    });
  }

  async #hasStoredCompileCacheClosure(
    space: MemorySpace,
    modules: readonly CacheableModule[],
    entryIdentity: string,
    opts: { runtimeVersion: string },
    moduleDelegations: ModuleDelegationMap = new Map(),
  ): Promise<boolean> {
    const readTx = this.#runtime.edit();
    try {
      const source = await loadVerifiedSourceClosure(
        this.#runtime,
        space,
        entryIdentity,
        readTx,
      );
      if (source === undefined) return false;
      for (
        const identity of expectedSourceClosureIdentities(
          modules,
          entryIdentity,
        )
      ) {
        if (!source.has(identity)) return false;
      }
      if (!closureIncludesModuleDelegations(source, moduleDelegations)) {
        return false;
      }

      const compiled = await loadCompiledClosure(
        this.#runtime,
        space,
        entryIdentity,
        opts,
        readTx,
      );
      if (
        isPatternCoverageCacheRuntimeVersion(opts.runtimeVersion) &&
        !cacheEntriesIncludePatternCoverage(compiled.values())
      ) {
        return false;
      }
      if (!closureIncludesModuleDelegations(compiled, moduleDelegations)) {
        return false;
      }
      return modules.every((module) => compiled.has(module.identity));
    } finally {
      readTx.abort?.("compile-cache persistence check complete");
    }
  }

  async #persistSourceCacheTracked(
    space: MemorySpace,
    modules: CacheableModule[],
    entryIdentity: string,
    moduleDelegations: ModuleDelegationMap = new Map(),
    delegated?: WritebackDelegation,
  ): Promise<void> {
    const identities = [
      entryIdentity,
      ...modules.map((module) => module.identity),
    ];
    const settlements: Promise<WaveSettlement>[] = [];
    const writeBack = this.#writeBackSourceCache(
      settlements,
      space,
      modules,
      entryIdentity,
      moduleDelegations,
      delegated,
    );
    this.#trackCacheWriteBack(space, entryIdentity, identities, writeBack);
    try {
      await writeBack;
      this.#recordPersistedClosureSpaces(identities, space, undefined);
      // No compile to retain: a source closure is written back by the cold
      // load that compiles it.
      this.#watchCacheWriteDurability(
        space,
        entryIdentity,
        identities,
        settlements,
        undefined,
      );
    } finally {
      this.#untrackCacheWriteBack(space, entryIdentity, identities, writeBack);
    }
  }

  /**
   * Helper for the write-backs, which runs `fn` through `editWithRetry()` and,
   * once a transaction commits, adds its wave settlement to `settlements`: a
   * serving runtime's commit resolves when its wave accepts the transaction,
   * which the wave can still withdraw (`#watchCacheWriteDurability()`). A
   * transaction committed outside a wave adds nothing.
   */
  async #editCacheWrite(
    settlements: Promise<WaveSettlement>[],
    fn: (tx: IExtendedStorageTransaction) => void,
    maxRetries?: number,
  ): Promise<{ error?: CommitError }> {
    let attempt: IExtendedStorageTransaction | undefined;
    const result = await this.#runtime.editWithRetry((tx) => {
      attempt = tx;
      fn(tx);
    }, maxRetries);
    const settlement = result.error === undefined && attempt !== undefined
      ? waveSettlementOf(attempt)
      : undefined;
    if (settlement !== undefined) settlements.push(settlement);
    return result;
  }

  /**
   * Helper for the cache writes, which stamps `tx`, a write to `space`'s
   * compile cache, as the bookkeeping run `actionId`. A write to a space
   * foreign to a serving runtime's home space also carries `delegated`, the
   * triggering run's delegated carriage (`protocol.md` §2b), without which
   * the wave's accept gate refuses the crossing.
   */
  #stampCacheWrite(
    tx: IExtendedStorageTransaction,
    space: MemorySpace,
    actionId: string,
    delegated: WritebackDelegation | undefined,
  ): void {
    this.#runtime.stampServerRun(tx, {
      actionId,
      kind: "bookkeeping",
      ...this.#runtime.delegationForWriteTo(space, delegated),
    });
  }

  async #writeBackSourceCache(
    settlements: Promise<WaveSettlement>[],
    space: MemorySpace,
    modules: CacheableModule[],
    entryIdentity: string,
    moduleDelegations: ModuleDelegationMap = new Map(),
    delegated?: WritebackDelegation,
  ): Promise<void> {
    const writebackStart = performance.now();
    await this.#syncSourceCacheWriteTargets(space, modules);
    let committedModuleDelegations = moduleDelegations;
    const { error } = await this.#editCacheWrite(settlements, (tx) => {
      // Compile-cache writeback is runtime-internal bookkeeping
      // (serving-loop.md §3d): it runs from async compile flows with no
      // scheduler run around it, and a SERVING runtime's wave refuses unstamped
      // seals — unstamped, the cache never heals server-side and every cold
      // load recompiles. No-op on the OFF arm and for plain clients. A
      // FOREIGN-space writeback additionally carries the triggering run's
      // delegated carriage (protocol.md §2b) — without it the wave's accept
      // gate refuses the crossing.
      this.#stampCacheWrite(
        tx,
        space,
        `compile-cache/source-writeback/${entryIdentity}`,
        delegated,
      );
      committedModuleDelegations = writeSourceDocs(
        this.#runtime,
        space,
        modules,
        entryIdentity,
        tx,
        moduleDelegations,
      );
    });
    logger.time(writebackStart, "compile-cache", "source-writeback");
    if (error) {
      // As in `#writeBackCompileCache()`.
      if (isPermanentAuthorizationRefusal(error)) {
        logger.debug("source-cache-writeback-refused", () => [
          `entry=${entryIdentity}`,
          error.message,
        ]);
      } else {
        logger.error("source-cache-writeback-failed", () => [
          `entry=${entryIdentity}`,
          error.message,
        ]);
      }
      throw throwableStorageError(error);
    }
    this.#runtime.registerModuleDelegations(space, committedModuleDelegations);
  }

  /**
   * Write the source + compiled document sets for an emitted module set into
   * `space`, on its own transaction, independent of the caller's. Uses
   * `editWithRetry` so a commit conflict (e.g. the cache write racing the
   * pattern's own space writes) retries rather than silently dropping the
   * entry. A final failure throws because persisted refs-only pattern JSON
   * requires a durable closure behind every `$patternRef`, and is logged at
   * error level unless the space refused it for want of a grant.
   */
  async #writeBackCompileCache(
    settlements: Promise<WaveSettlement>[],
    space: MemorySpace,
    modules: CacheableModule[],
    entryIdentity: string,
    opts: { runtimeVersion: string },
    moduleDelegations: ModuleDelegationMap = new Map(),
    delegated?: WritebackDelegation,
  ): Promise<void> {
    const writebackStart = performance.now();
    await this.#syncCompileCacheWriteTargets(space, modules, opts);
    // The closure is committed in CHUNKS of bounded module count rather than
    // one all-or-nothing transaction. A stale-refs recovery (compiler output
    // change over a pre-existing space) re-writes the entire closure; as a
    // single commit, a session killed mid-write persisted NOTHING and every
    // retrying session redid the whole write — under aggressive client
    // timeouts no session ever landed it (the estuary first-open outage).
    // Each committed chunk survives interruption: docs are content-addressed,
    // dependencies commit first and the ENTRY doc last, so an interrupted
    // write-back never persists the entry of a namespace that lacked one —
    // and an absent entry is exactly the load paths' miss test, so every
    // producible partial prefix reads as a plain cache miss. (That is the
    // precise guarantee; the loaders do NOT fail closed on missing
    // descendants — see planCompileCacheWriteChunks for why the
    // entry-present/descendant-missing state, not producible by this
    // ordering, still degrades to a clean recompile.) The next session's
    // re-write diffs already-durable docs to nothing. The `persistence`
    // promise callers await resolves only after the store has taken ALL
    // chunks. On a serving runtime that is each chunk's acceptance into a
    // wave, which can still withdraw it at the wave commit; the chunks'
    // settlements (`settlements`) say whether it did, and
    // `#watchCacheWriteDurability()` acts on a withdrawal.
    const { chunks, extraRoots } = planCompileCacheWriteChunks(
      modules,
      entryIdentity,
    );
    // Union of the per-chunk effective delegation maps. Chunks partition the
    // module set and the effective map is keyed per module, so the union over
    // all chunks equals the single-transaction effective map exactly.
    const committedModuleDelegations = new Map<string, ReadonlySet<string>>();
    for (const chunk of chunks) {
      // The pre-write sync above loads every record the write reads and
      // writes — the source and compiled records, each written whole and
      // touching no other document — so a write-back against a quiet store
      // commits on its first attempt. The retries are the backstop for
      // another writer advancing one of those records between the sync and
      // the commit: the engine reports every stale instance in one
      // rejection and editWithRetry pulls the named set before re-running.
      // The edge-proportional budget is headroom for such concurrent
      // writes. Applying the floor per chunk would multiply the minimum
      // budget by the chunk count, so only a single-chunk write-back
      // receives the full floor.
      const importEdges = chunk.reduce((n, m) => n + m.imports.length, 0);
      const writebackMaxRetries = chunks.length === 1
        ? Math.max(16, 2 * importEdges + 8)
        : 2 * importEdges + 8;
      let chunkDelegations: ModuleDelegationMap = new Map();
      const { error } = await this.#editCacheWrite(settlements, (tx) => {
        // Bookkeeping stamp, same §3d reason as writeBackSourceCache
        // above (the triage-confirmed second offender: this writeback
        // refused unstamped on the serving runtime).
        this.#stampCacheWrite(
          tx,
          space,
          `compile-cache/writeback/${entryIdentity}`,
          delegated,
        );
        chunkDelegations = writeSourceAndCompiledDocs(
          this.#runtime,
          space,
          chunk,
          entryIdentity,
          { ...opts, moduleDelegations, extraRoots },
          tx,
        );
      }, writebackMaxRetries);
      if (error) {
        logger.time(writebackStart, "compile-cache", "writeback");
        // A space that refuses the write for want of a grant is logged at
        // debug: only the caller knows whether the session was meant to
        // write there, and each caller reports the error thrown here on its
        // own terms.
        if (isPermanentAuthorizationRefusal(error)) {
          logger.debug("compile-cache-writeback-refused", () => [
            `entry=${entryIdentity}`,
            error.message,
          ]);
        } else {
          logger.error("compile-cache-writeback-failed", () => [
            `entry=${entryIdentity}`,
            `chunkModules=${chunk.length}/${modules.length}`,
            error.message,
          ]);
        }
        throw throwableStorageError(error);
      }
      for (const [identity, predecessors] of chunkDelegations) {
        committedModuleDelegations.set(identity, predecessors);
      }
    }
    logger.time(writebackStart, "compile-cache", "writeback");
    this.#runtime.registerModuleDelegations(space, committedModuleDelegations);
  }

  /**
   * Loads every record a source-cache write-back writes, so the write reads
   * each with its true version rather than claiming it absent — a claim the
   * store refuses when the record exists. A record is written whole and
   * links to nothing the write touches, so the record itself is all the
   * sync needs: a schema-less sync delivers the record and follows no link.
   * Same-microtask syncs batch into a single server round trip; the retry
   * budget in `#writeBackCompileCache()` remains as a backstop.
   */
  async #syncSourceCacheWriteTargets(
    space: MemorySpace,
    modules: readonly Pick<CacheableModule, "identity">[],
  ): Promise<void> {
    await Promise.all(
      modules.map((module) =>
        this.#runtime.getCell(space, sourceDocKey(module.identity)).sync()
      ),
    );
  }

  /** As {@link #syncSourceCacheWriteTargets}, for source and compiled records. */
  async #syncCompileCacheWriteTargets(
    space: MemorySpace,
    modules: readonly Pick<CacheableModule, "identity">[],
    opts: { runtimeVersion: string },
  ): Promise<void> {
    await Promise.all(
      modules.flatMap((module) => [
        this.#runtime.getCell(space, sourceDocKey(module.identity)).sync(),
        this.#runtime.getCell(
          space,
          compiledDocKey(opts.runtimeVersion, module.identity),
        ).sync(),
      ]),
    );
  }

  /** Resolves a `Pattern` from an evaluate result. */
  #patternFromEvaluation(
    result: EvaluateResult,
    program: RuntimeProgram,
    entryIdentity?: string,
  ): Pattern {
    this.registerEvaluatedModules(result);
    const { main } = result;
    const exportName = program.mainExport ?? "default";
    if (!(exportName in main)) {
      throw new Error(
        `No "${exportName}" export found in compiled pattern.`,
      );
    }
    const pattern = main[exportName] as Pattern;
    // Only a trusted (builder-produced) entry pattern receives rehydration
    // metadata; a forged pattern-shaped export gets none and so cannot
    // masquerade as a verified-loaded pattern in the side-tables.
    if (isTrustedPattern(pattern)) {
      setPatternProgram(pattern, program);
      if (entryIdentity) {
        setArtifactEntryRef(pattern, {
          identity: entryIdentity,
          symbol: exportName,
        });
      }
    }
    return pattern;
  }

  /**
   * The content-addressed `{ identity, symbol }` reference for a builder artifact
   * (pattern / lift / handler), if known (learned when the module loads). Lets
   * callers persist a result cell's reference so the artifact reloads straight
   * from the compiled cache. Returns undefined for an artifact with no recorded
   * module provenance (host-trusted or dynamically created).
   */
  getArtifactEntryRef(
    value: object,
  ): { identity: string; symbol: string } | undefined {
    // Exact object first, then the derivation root — handled by the
    // module-level store (refs are indexed post-evaluation, after build-time
    // copies were made, so the lookup walks the derivation link lazily).
    return getArtifactEntryRef(value);
  }

  /**
   * The reference `getArtifactEntryRef()` gives a builder artifact, with the
   * least of the symbols the artifact is registered under for that identity:
   * one that is the same however the artifact's module was loaded, for a
   * description of it to hold across loads.
   */
  getLeastArtifactEntryRef(
    value: object,
  ): { identity: string; symbol: string } | undefined {
    return getLeastArtifactEntryRef(value);
  }

  /**
   * Returns the process-cached pattern without compiling or replicating source.
   * The caller must first complete `compileOrGetPattern` for this program and
   * space so target-space persistence work is registered with the barrier.
   */
  getCompiledPatternForProgramSync(
    input: RuntimeProgram,
    space: MemorySpace,
  ): Pattern | undefined {
    const key = programCompilationKey(snapshotQueryResult(input), space);
    return this.#compiledByContent.get(key)?.pattern;
  }

  /**
   * Compiles a pattern from source, or returns a cached/in-flight result.
   * Snapshots the program at entry and deduplicates by its content and
   * compilation context, including when the input is a query-result view.
   *
   * @param input - Source code string or RuntimeProgram to compile
   * @param space - Resolves fabric imports within this space. With CFC
   *   enforcement, routes the ESM compile through its content-addressed cell
   *   cache: cold compiles write their module set back, and subsequent loads of
   *   the same source skip the TS compile. Without a space or enforcement,
   *   compilation evaluates without writing a durable compiled closure.
   * @returns The compiled pattern (from cache, in-flight compilation, or new)
   */
  compileOrGetPattern(
    input: string | RuntimeProgram,
    space?: MemorySpace,
  ): Promise<Pattern> {
    let program: RuntimeProgram;
    if (typeof input === "string") {
      program = {
        main: "/main.tsx",
        files: [{ name: "/main.tsx", contents: input }],
      };
    } else {
      program = input;
    }

    // Query views name cells to `createRef()`. Detach their contents so the key
    // and the asynchronous compiler consume the same program snapshot.
    program = snapshotQueryResult(program);

    // Identical programs in the same compilation context share one evaluation.
    const dedupeKey = programCompilationKey(program, space);
    const persistenceSpace = this.#runtime.cfcEnforcementMode === "disabled"
      ? undefined
      : space;

    const cached = this.#compiledByContent.get(dedupeKey);
    if (cached) {
      // Refresh recency (FIFO ~LRU).
      this.#compiledByContent.delete(dedupeKey);
      this.#compiledByContent.set(dedupeKey, cached);
      // A persistent cross-space hit needs the closure in its requested space
      // to reload by { identity, symbol } in a fresh runtime. Replication reuses
      // the compiled modules and tracks writes in `#compileCacheWrites`.
      if (
        persistenceSpace && cached.space && persistenceSpace !== cached.space
      ) {
        this.replicatePatternToSpace(
          cached.pattern,
          persistenceSpace,
          cached.space,
        );
      }
      return Promise.resolve(cached.pattern);
    }

    const inProgress = this.#inProgressCompilations.get(dedupeKey);
    if (inProgress) {
      if (persistenceSpace) inProgress.spaces.add(persistenceSpace);
      return inProgress.promise;
    }

    const spaces = new Set(persistenceSpace ? [persistenceSpace] : []);
    // Pass the cell-cache context when a space is available so nested/dynamic
    // compiles benefit from the cache too.
    const compilationPromise = this.compilePattern(
      program,
      space ? { space } : undefined,
    )
      .then((pattern) => {
        this.#compiledByContent.set(dedupeKey, {
          pattern,
          space: persistenceSpace,
        });
        // Register follower persistence before the shared promise resolves.
        // Replications remain independently tracked: their supplier waits must
        // be able to await this compile without forming a cycle.
        if (persistenceSpace) {
          for (const targetSpace of spaces) {
            this.replicatePatternToSpace(
              pattern,
              targetSpace,
              persistenceSpace,
            );
          }
        }
        evictOldest(this.#compiledByContent, MAX_EVALUATED_MODULE_CACHE_SIZE);
        return pattern;
      })
      .finally(() => {
        this.#inProgressCompilations.delete(dedupeKey);
      });

    this.#inProgressCompilations.set(dedupeKey, {
      promise: compilationPromise,
      spaces,
    });
    return compilationPromise;
  }

  /**
   * Best-effort authored source program for a stored pattern by its content
   * `entryIdentity` — recovered from the verified `pattern:<identity>` source-doc
   * closure in `space`. The single-source replacement for the deleted meta
   * cell's `program`: the source docs are written (awaited) by every cold
   * compile, so this returns the same bytes that produced the identity. `main`
   * is the executable entry document's authored filename. `sourceRoots` names
   * retained source entry points such as attached tests, and `dataFiles` names
   * attached data files. Returns `undefined` when no verified source closure
   * exists in the space.
   */
  async getPatternSourceProgramByIdentity(
    entryIdentity: string,
    space: MemorySpace,
    destinationSpace?: MemorySpace,
  ): Promise<
    {
      main: string;
      files: { name: string; contents: string }[];
      sourceRoots?: string[];
      dataFiles?: string[];
    } | undefined
  > {
    const readTx = this.#runtime.edit();
    let sourceDocs;
    try {
      sourceDocs = await loadVerifiedSourceClosure(
        this.#runtime,
        space,
        entryIdentity,
        readTx,
      );
      if (
        sourceDocs !== undefined && destinationSpace !== undefined &&
        destinationSpace !== space
      ) {
        for (const identity of sourceDocs.keys()) {
          const sourceId = this.#runtime.getCell(
            space,
            sourceDocKey(identity),
            undefined,
            readTx,
          ).getAsNormalizedFullLink().id;
          // A `StoredCfcMetadataError` propagates, deliberately: a
          // stored-source envelope this build cannot produce labels from
          // must not read as unprotected source.
          const metadata = readStoredCfcMetadata(readTx, {
            space,
            id: sourceId,
          });
          const prohibited = sourceCfcMetadataProhibitsCrossSpaceCopy(
            metadata,
          );
          if (prohibited) {
            throw new Error(
              `pattern source ${entryIdentity} carries CFC provenance that ` +
                `cannot be copied from ${space} to ${destinationSpace}`,
            );
          }
        }
      }
    } finally {
      readTx.abort?.("get-pattern-source-files read complete");
    }
    const entry = sourceDocs?.get(entryIdentity);
    if (sourceDocs === undefined || entry === undefined) return undefined;
    const sourceRoots = sourcePackagePaths(
      entry,
      sourceDocs,
      SOURCE_ROOT_SPECIFIER,
    ).filter((filename) => filename.startsWith("/"));
    // A data file's edge leaves from the module that reads it, which need not
    // be the entry, so every document in the closure may hold one.
    const dataFiles = [
      ...new Set(
        [...sourceDocs.values()].flatMap((doc) =>
          sourcePackagePaths(doc, sourceDocs, DATA_FILE_SPECIFIER)
        ),
      ),
    ].filter((filename) => filename.startsWith("/")).sort();
    // Return only the AUTHORED files — the faithful replacement for the old
    // meta-cell `program`. The verified source closure also contains
    // runtime-INJECTED helper modules (e.g. `cfc.ts`), which the compiler
    // resolves WITHOUT the `/<id>/` prefix (see Engine), so authored files are
    // exactly the grounded (`/`-prefixed) ones. The full closure is used for
    // recompilation via `loadVerifiedSourceClosure` directly, not here.
    return {
      main: entry.filename,
      files: [...sourceDocs.values()]
        .filter((doc) => doc.filename.startsWith("/"))
        .map((doc) => ({
          name: doc.filename,
          contents: doc.code,
        })),
      ...(sourceRoots.length === 0 ? {} : { sourceRoots }),
      ...(dataFiles.length === 0 ? {} : { dataFiles }),
    };
  }

  /**
   * Attach an optional, NON-NORMATIVE annotation link to a pattern's entry
   * source doc (`pattern:<identity>` in `space`). Annotations are product
   * metadata (a name doc, a spec doc, lineage); the runtime NEVER reads them for
   * execution, and `verifySourceDocs` excludes them from the content hash — an
   * annotated and an unannotated doc verify identically. First-write semantics
   * are last-write-wins per `key` (the merge below). Fire-and-forget at the
   * caller's discretion.
   */
  async annotatePattern(
    entryIdentity: string,
    space: MemorySpace,
    key: string,
    link: unknown,
  ): Promise<void> {
    await this.#runtime.editWithRetry((tx) => {
      // Bookkeeping stamp, same §3d reason as the cache writebacks
      // above: fire-and-forget async write, no scheduler run around it.
      this.#runtime.stampServerRun(tx, {
        actionId: `pattern-annotate/${entryIdentity}`,
        kind: "bookkeeping",
      });
      writeSourceAnnotation(this.#runtime, space, entryIdentity, key, link, tx);
    });
  }

  //
  // Static members
  //

  /**
   * Whether `identity` is a session-synthetic keyless pointer (minted by
   * {@link ensureKeylessPatternIdentity}) rather than a durable
   * content-addressed artifact identity. A fresh runtime can never load a
   * keyless pointer, so such refs must never be written into durable state.
   */
  static isKeylessPatternIdentity(identity: string): boolean {
    return isKeylessPatternIdentity(identity);
  }
}
