import type { FabricValue, JSONSchema } from "@commonfabric/api";
import { LRUCache } from "@commonfabric/collections/cache";
import { getLogger } from "@commonfabric/logger";
import { StagedMap } from "@commonfabric/collections/staged-map";
import {
  hashSchema,
  internPathSelector,
  internSchemaAsTaggedHashString,
  REJECTING_SELECTOR,
} from "@commonfabric/data-model-schema";
import {
  verifySchemaDocument,
  walkSchemaDocumentClosure,
} from "@commonfabric/data-model-schema/schema-closure";
import {
  classifySchemaMeta,
  collectExternalSchemaRefHashes,
  schemaMetaRefHashes,
} from "@commonfabric/data-model-schema/schema-refs";
import {
  coveringSelector,
  createGraphQueryWalkStats,
  createSchemaMemo,
  GraphQueryWalk,
  type GraphQueryWalkStats,
  type IAttestation,
  MapSetStringToPathSelectors,
  type ObjectStorageManager,
  parseCrossingDocKey,
  type SchemaMemo,
  type SchemaPathSelector,
  schemaTrackerCoversSelector,
  schemaTrackerKey,
  trackedRecordKey,
  type TraversalPause,
} from "@commonfabric/runner/graph-query";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  lookupSchemaDocument,
  registerSchemaDocument,
} from "../../runner/src/schema-registry.ts";
import type { MemorySpace, MIME, URI } from "../interface.ts";
import { mapLinkSchemas } from "./schema-table-links.ts";
import {
  canResolveScopeKey,
  type CellScope,
  type CommitClass,
  type EntitySnapshot,
  getServerExecutionConfig,
  type GraphQuery,
  type GraphQueryRoot,
  identityOfScopeKey,
  isScopeKey,
  resolveScopeKey,
  type ScopeKey,
  type ScopeKeyIdentity,
  scopeOfScopeKey,
  type SyncCrossing,
  toDocumentSelector,
} from "../v2.ts";
import * as Engine from "./engine.ts";

const DEFAULT_SCOPE: CellScope = "space";

/**
 * Query/watch doc keys are per scope INSTANCE (scopes.md §7 M2, stage E):
 * the middle segment is the shared scope_key vocabulary, resolved against
 * the identity a graph's roots are walked under — the same identity the
 * manager resolves scoped reads with, so a key names exactly the instance
 * the tracked read saw. Per tracked-graph state the identity is fixed, so
 * this re-keying
 * partitions state exactly as the scope-NAME form did (key-vocabulary.md
 * §2).
 */
export type QueryDocKey = `${string}/${ScopeKey}/${string}`;

export type TrackedGraphState = {
  branch: string;
  tracker: MapSetStringToPathSelectors;

  /** Value-link dead-ends the query's walks read as ABSENT (see
   * GraphQueryWalkOptions.onMissedDoc): keyed like the tracker, never
   * delivered — a miss keeps the graph reactive to the document's later
   * creation (the wake pass and the dirty refresh consult it) without
   * putting an absence marker on the wire. */
  missed: MapSetStringToPathSelectors;

  /** missKey → the REFERRER keys whose links dead-ended on it. A miss
   * lives while any referrer attributes it: a referrer that is
   * re-walked clears its attributions first, so a link edited away
   * retires the miss instead of leaving a stale wake (an
   * attribution-less miss — defensive, no known producer — retires
   * only on its own arrival). */
  missedBy: Map<string, Set<string>>;

  /** referrerKey → the miss keys it attributed (the reverse index the
   * re-walk clears by). */
  missesOf: Map<string, Set<string>>;

  /** Value links the query's walks followed into ANOTHER space (see
   * GraphQueryWalkOptions.onCrossing): keyed by `crossingDocKey`, each
   * with the target-rooted selectors the reads needed there. Never
   * loaded here — the walk reads one space — and never a miss: the
   * session's frames carry them so the client loads each from its own
   * space. */
  crossings: MapSetStringToPathSelectors;

  /** crossingKey → the REFERRER keys whose links crossed to it, as
   * `missedBy` for misses: a crossing lives while a referrer attributes
   * it, and a referrer re-walked without the link retires it. */
  crossedBy: Map<string, Set<string>>;

  /** referrerKey → the crossing keys it attributed, as `missesOf`. */
  crossingsOf: Map<string, Set<string>>;

  /**
   * The tracker's records by the referrers whose walks needed them, keyed
   * by `trackedRecordKey`: a document reached through a link attributes to
   * the record of the document holding the link whose walk followed it, a
   * schema document a walk needed to the record whose selector or envelope
   * names it, a schema document a delivered document's content refers to
   * that document's closure key (`closureReferrerKey`), and a watch root to
   * its root key (`rootReferrerKey`). A record whose last walked referrer
   * lets go retires; a document with no record left is retired with it and
   * leaves `entities`, so what nothing reaches any more stops being
   * delivered. Attribution runs one way along a link, so two records
   * reached only through each other keep each other; a search back from
   * each record a retirement left a referrer short retires those
   * (`sweepSuspects`).
   */
  trackedBy: Map<string, Set<string>>;

  /**
   * record → the referrers whose own selector the record covers, so they
   * were not walked: a root naming a selector a permissive record already
   * covers, or a document whose link target the tracker already covered.
   * When the record retires, each is walked again under its own selector.
   */
  coveredBy: Map<string, Set<string>>;

  /** referrer → the records it attributes, walked or covered: the reverse
   * index a re-walk and a release clear by. */
  tracksOf: Map<string, Set<string>>;

  /** The watch roots this graph was walked from, by root key, for walking
   * a root again on its own when the record covering it retires. */
  roots: Map<string, TrackedRoot>;

  /** The documents this graph delivered, at the version delivered. A
   * document joins only after the assembly delivering it verified its
   * whole schema-document closure, which is what lets a later assembly
   * stop at a schema document held here without reading it (see
   * `assembleSchemaDocClosures`). */
  entities: Map<QueryDocKey, EntitySnapshot>;

  manager: EngineObjectManager;

  /** Per-version scans of this state's delivered documents for embedded
   * schema refs (`docKey -> { seq, refs }`), so only changed versions are
   * scanned. One entry per delivered version, the schema documents the
   * closure itself delivered included; reused by document key and sequence;
   * every scope, since the state is one identity's; the state's lifetime.
   * The scans shared by decoded document only seed it. A `cid:`
   * document whose entry names its own hash, at the version `entities`
   * holds, is a schema document this state established, closure and all
   * (see `assembleSchemaDocClosures`). */
  schemaRefs: SchemaRefScans;
};

/** A watch root as a graph records it (see `TrackedGraphState.roots`). */
export type TrackedRoot = {
  docKey: QueryDocKey;
  address: { id: string; scope?: CellScope; scopeKey?: ScopeKey };
  selector: SchemaPathSelector;
};

/** See TrackedGraphState.schemaRefs. */
export type SchemaRefScans = Map<
  QueryDocKey,
  { seq: number; refs: ReadonlySet<string> }
>;

/**
 * The costliest single root of one query evaluation.
 *
 * A query's roots are the union of every watch's roots on a branch, so a
 * slow `watch.add` reports its duration against a watch COUNT and says
 * nothing about which declaration spent it. This names the root that did.
 *
 * It names the root that PAID, which is not always the root to blame.
 * Roots share coverage within an evaluation: the first to reach a document
 * is charged for it, and a later root that would have reached the same
 * document is skipped instead. So where several roots declare overlapping
 * closures, the whole cost lands on whichever ran first, and bounding that
 * one root moves the charge to the next rather than removing it. Read a
 * large `slowestRoot` as "the cost is reachable from here", and confirm a
 * suspected cause by checking that narrowing it lowers the request's own
 * elapsed time — not merely that it lowers this root's.
 */
export type SlowestQueryRoot = {
  id: string;
  scope: CellScope;

  /** The explicit scope INSTANCE the root named, on the lease-holder reads
   * that may name one. Roots alike in every other field but this one are
   * different reads of different instances, so without it the record
   * cannot say which instance cost the time. */
  entityScopeKey?: ScopeKey;

  /** The selector's path, slash-joined; empty for a whole-document root. */
  path: string;

  /** The selector schema's interned tagged hash, absent when the root
   * declares none. The hash rather than the schema itself: a board root's
   * schema runs to kilobytes, and the hash is how the registry names it. */
  schema?: string;

  elapsedMs: number;

  /** Engine documents read while visiting this root. */
  reads: number;

  /** The walk this root ran, as counters: how many documents it crossed
   * (`dagTraversals`), what kind of structure it crossed them through, how
   * much the schema memo saved, and how many positions it ran from the
   * traversal's own stack (`nativeDepthHandoffs`). A walk in one piece runs
   * a position from there only where the data is deep enough, so the count
   * says the root was deep; a walk in slices (`trackGraphInSlices()`) runs
   * every position from there, so the count rises with the root's size and
   * says nothing of its depth. `elapsedMs` says a root was expensive; this
   * says what it did to get that way — a wide root crossing thousands of
   * documents and one deep root re-walking a schema are the same duration
   * and different bugs. */
  walk: GraphQueryWalkStats;
};

/** One root's share of the walk counters its evaluation accumulated. */
const walkStatsDelta = (
  after: GraphQueryWalkStats,
  before: GraphQueryWalkStats,
): GraphQueryWalkStats => ({
  coveredSelectorSkips: after.coveredSelectorSkips -
    before.coveredSelectorSkips,
  schemaTraversals: after.schemaTraversals - before.schemaTraversals,
  pointerTraversals: after.pointerTraversals - before.pointerTraversals,
  arrayTraversals: after.arrayTraversals - before.arrayTraversals,
  objectTraversals: after.objectTraversals - before.objectTraversals,
  dagTraversals: after.dagTraversals - before.dagTraversals,
  getDocAtPathCalls: after.getDocAtPathCalls - before.getDocAtPathCalls,
  schemaMemoHits: after.schemaMemoHits - before.schemaMemoHits,
  nativeDepthHandoffs: after.nativeDepthHandoffs - before.nativeDepthHandoffs,
  unresolvedLinkScopes: after.unresolvedLinkScopes -
    before.unresolvedLinkScopes,
});

/**
 * What one query cost: the walk's own counters, plus how many documents the
 * query read out of the engine, plus which of its roots was the expensive
 * one.
 */
export type QueryTraversalStats = GraphQueryWalkStats & {
  managerReads: number;

  /** Documents whose value this evaluation scanned for embedded schema
   * refs while assembling the delivered set's schema-document closure. A
   * version scanned before — by this state, or by any session that
   * delivered the same space-scoped version — costs no scan, so on a
   * refresh this counts the documents that actually changed. */
  schemaRefScans: number;

  /** Records the cycle sweep visited (`sweepSuspects`). Each search starts
   * at a record that lost an attribution and kept a walker, and reads back
   * through what attributes it until it reaches a root, or until it has
   * read every record that could reach it, which then retire. */
  sweepVisits: number;

  /** Roots this evaluation visited. A cache hit visits none. */
  rootsVisited: number;

  /** Summed elapsed time of those visits. Roots are visited in sequence,
   * so this is directly comparable with the caller's own elapsed
   * measurement, and what it leaves over is everything outside the root
   * loop — entity assembly and schema-closure staging. Read the two
   * together: they say whether a slow evaluation was slow at a root at
   * all. */
  rootsElapsedMs: number;

  /** The costliest one, absent when no root was visited. */
  slowestRoot?: SlowestQueryRoot;
};

const createQueryTraversalStats = (): QueryTraversalStats => ({
  managerReads: 0,
  schemaRefScans: 0,
  sweepVisits: 0,
  rootsVisited: 0,
  rootsElapsedMs: 0,
  ...createGraphQueryWalkStats(),
});

/**
 * Run one root's evaluation, charging what it cost to `stats` and keeping
 * the costliest root seen so far.
 *
 * Two clock reads and one counter read per root, paid unconditionally,
 * because which evaluation turns out to be the slow one is not knowable
 * before it runs. The overhead is bounded by the same factor that makes a
 * query large: a root cheap enough for two `performance.now()` calls to
 * register against it did no document reads.
 */
const chargeRootVisit = (
  root: GraphQueryRoot,
  manager: EngineObjectManager,
  stats: QueryTraversalStats,
  visit: () => void,
): void => {
  const startedAt = performance.now();
  const readsBefore = manager.readCount;
  const walkBefore = { ...stats };
  try {
    visit();
  } finally {
    // Charged from `finally`, so a root that throws is attributed too: a
    // slow failing root is at least as interesting as a slow passing one.
    chargeRoot(
      root,
      manager,
      stats,
      performance.now() - startedAt,
      readsBefore,
      walkBefore,
    );
  }
};

/**
 * Like `chargeRootVisit()`, except that the evaluation is the walk `visit()`
 * returns, run in slices: it yields wherever the walk does, and charges the
 * root the time the walk ran, without the time it waited to be resumed. A
 * root for which `visit()` returns `undefined` has nothing to walk.
 */
function* chargeRootVisitInSlices(
  root: GraphQueryRoot,
  manager: EngineObjectManager,
  stats: QueryTraversalStats,
  visit: () => Generator<void, void, void> | undefined,
): Generator<void, void, void> {
  const startedAt = performance.now();
  const readsBefore = manager.readCount;
  const walkBefore = { ...stats };
  let waited = 0;
  try {
    const slices = visit();
    while (slices !== undefined && !slices.next().done) {
      const yieldedAt = performance.now();
      yield;
      waited += performance.now() - yieldedAt;
    }
  } finally {
    chargeRoot(
      root,
      manager,
      stats,
      performance.now() - startedAt - waited,
      readsBefore,
      walkBefore,
    );
  }
}

/**
 * Helper for `chargeRootVisit()` and `chargeRootVisitInSlices()`, which
 * charges `stats` the `elapsedMs` one root's evaluation took, and keeps the
 * root if it is the costliest so far. `readsBefore` and `walkBefore` are the
 * manager's read count and the stats as the evaluation began.
 */
const chargeRoot = (
  root: GraphQueryRoot,
  manager: EngineObjectManager,
  stats: QueryTraversalStats,
  elapsedMs: number,
  readsBefore: number,
  walkBefore: QueryTraversalStats,
): void => {
  stats.rootsVisited++;
  stats.rootsElapsedMs += elapsedMs;
  if (
    stats.slowestRoot === undefined ||
    elapsedMs > stats.slowestRoot.elapsedMs
  ) {
    stats.slowestRoot = {
      id: root.id,
      scope: root.scope ?? DEFAULT_SCOPE,
      ...(root.entityScopeKey === undefined
        ? {}
        : { entityScopeKey: root.entityScopeKey }),
      path: root.selector.path.join("/"),
      ...(root.selector.schema === undefined ? {} : {
        schema: internSchemaAsTaggedHashString(root.selector.schema),
      }),
      elapsedMs,
      reads: manager.readCount - readsBefore,
      walk: walkStatsDelta(stats, walkBefore),
    };
  }
};

/**
 * The identity a manager's tracked-graph keys resolve against: the one its
 * graph's roots are walked under (the same identity the manager threads into
 * every scoped engine read).
 */
const identityOf = (manager: EngineObjectManager): ScopeKeyIdentity => ({
  principal: manager.principal,
  sessionId: manager.sessionId,
});

export class EngineObjectManager implements ObjectStorageManager {
  #attestations = new Map<string, IAttestation>();
  #details = new Map<string, {
    seq: number;
    document: NonNullable<Engine.EntityState["document"]>;
  }>();
  #missing = new Map<string, true>();
  #readCount = 0;
  #onLoad?: (
    address: ReturnType<EngineObjectManager["loadedAddresses"]>[number],
  ) => void;

  readonly #engine: Engine.Engine;
  readonly #branch: string;
  readonly #readSeq?: number;
  readonly #held?: EngineObjectManager;

  /**
   * Constructs an instance which reads `branch` of `engine` as `principal`
   * and `sessionId`, at `readSeq` when given. With `held`, a document `held`
   * has read and found present is taken from it in place of a read of the
   * engine, so the caller vouches that `held` holds no present document that
   * has changed since `held` read it. A document `held` found absent is read
   * from the engine again.
   */
  constructor(
    engine: Engine.Engine,
    branch: string,
    readonly principal?: string,
    readonly sessionId?: string,
    readSeq?: number,
    held?: EngineObjectManager,
  ) {
    this.#engine = engine;
    this.#branch = branch;
    this.#readSeq = readSeq;
    this.#held = held;
  }

  /** The scope INSTANCE an address resolves to for this manager: the
   * explicit key where the caller named one (protocol.md §2's read row),
   * else the manager's own bound identity. Cache keys use it, so an
   * explicit foreign instance never collides with the manager's own
   * (partition-equal to the scope-name form at cardinality 1 —
   * key-vocabulary.md §2). */
  #scopeKeyFor(scope: CellScope, explicit?: ScopeKey): ScopeKey {
    return explicit ??
      resolveScopeKey(scope, {
        principal: this.principal,
        sessionId: this.sessionId,
      });
  }

  readState(
    id: string,
    scope: CellScope = DEFAULT_SCOPE,
    scopeKey?: ScopeKey,
  ): Engine.EntityState | null {
    return Engine.readState(this.#engine, {
      id,
      scope,
      ...(scopeKey === undefined ? {} : { scopeKey }),
      principal: this.principal,
      sessionId: this.sessionId,
      branch: this.#branch,
      ...(this.#readSeq === undefined ? {} : { seq: this.#readSeq }),
    });
  }

  /** The class of the commit at `seq` (the covering commit of a snapshot
   * whose seq that is — one seq names exactly one commit), or undefined
   * for seq 0 / an unknown seq. Memoized per engine; see
   * {@link Engine.commitClassOfSeq}. */
  coverClassOf(seq: number): CommitClass | undefined {
    return Engine.commitClassOfSeq(this.#engine, seq);
  }

  load(
    address: {
      id: string;
      type?: string;
      scope?: CellScope;
      scopeKey?: ScopeKey;
    },
  ): IAttestation | null {
    const type = address.type ?? "application/json";
    const scope = address.scope ?? DEFAULT_SCOPE;
    const scopeKey = this.#scopeKeyFor(scope, address.scopeKey);
    const key = `${scopeKey}/${address.id}/${type}`;
    if (this.#attestations.has(key)) {
      return this.#attestations.get(key)!;
    }
    if (this.#missing.has(key)) {
      return null;
    }
    if (type !== "application/json") {
      this.#missing.set(key, true);
      return null;
    }
    const held = this.#held === undefined
      ? undefined
      : this.#held.#attestations.get(key);
    if (held !== undefined) return held;

    const state = this.readState(address.id, scope, scopeKey);
    this.#readCount++;
    if (state === null || state.document === null) {
      this.#missing.set(key, true);
      return null;
    }

    const attestation: IAttestation = {
      address: {
        id: address.id as URI,
        scope,
        type: type as MIME,
        path: [],
      },
      value: state.document,
    };
    this.#attestations.set(key, attestation);
    this.#details.set(key, {
      seq: state.seq,
      document: state.document,
    });
    this.#onLoad?.({ id: address.id, type, scope, scopeKey });
    return attestation;
  }

  detail(
    address: {
      id: string;
      type?: string;
      scope?: CellScope;
      scopeKey?: ScopeKey;
    },
  ) {
    const scope = address.scope ?? DEFAULT_SCOPE;
    const key = `${this.#scopeKeyFor(scope, address.scopeKey)}/${address.id}/${
      address.type ?? "application/json"
    }`;
    return this.#details.get(key) ??
      (this.#held === undefined ? undefined : this.#held.#details.get(key));
  }

  get readCount(): number {
    return this.#readCount;
  }

  loadedAddresses(): Array<
    { id: string; type: string; scope: CellScope; scopeKey: ScopeKey }
  > {
    // The cache key is `scopeKey/id/type`, and only the scopeKey prefix
    // is delimiter-safe (canonical scope keys percent-encode `/`; ids
    // and MIME types carry raw slashes routinely). Take id and type from
    // the attestation's own address and parse ONLY the prefix — a
    // key.split("/") here corrupted slash-bearing ids, so extension
    // bookkeeping missed the actual tracked document.
    return [...this.#attestations.entries()].map(([key, attestation]) => {
      const separator = key.indexOf("/");
      const scopeKey = key.slice(0, separator) as ScopeKey;
      return {
        id: attestation.address.id,
        type: attestation.address.type ?? "application/json",
        scope: attestation.address.scope ?? scopeOfScopeKey(scopeKey),
        scopeKey,
      };
    });
  }

  /** Drops what is cached for the instance `scopeKey` names of `id`, so
   * that the next read of it loads the stored document. */
  forgetInstance(scopeKey: ScopeKey, id: string): void {
    const key = `${scopeKey}/${id}/application/json`;
    this.#attestations.delete(key);
    this.#details.delete(key);
    this.#missing.delete(key);
  }

  mergeFrom(other: EngineObjectManager): void {
    for (const key of other.#missing.keys()) {
      this.#attestations.delete(key);
      this.#details.delete(key);
      this.#missing.set(key, true);
    }
    for (const [key, value] of other.#attestations) {
      this.#attestations.set(key, value);
      const detail = other.#details.get(key);
      if (detail !== undefined) {
        this.#details.set(key, detail);
      }
      this.#missing.delete(key);
    }
  }

  /** Captures newly loaded addresses during synchronous `evaluate`. */
  captureLoads(
    evaluate: () => void,
  ): ReturnType<EngineObjectManager["loadedAddresses"]> {
    const addresses: ReturnType<EngineObjectManager["loadedAddresses"]> = [];
    const previous = this.#onLoad;
    this.#onLoad = (address) => {
      addresses.push(address);
      previous?.(address);
    };
    try {
      evaluate();
      return addresses;
    } finally {
      this.#onLoad = previous;
    }
  }

  /**
   * Like `captureLoads()`, except that it captures the addresses loaded from
   * now until `end()`, which returns them, for an evaluation that does not
   * run in one piece.
   */
  beginLoadCapture(): {
    end(): ReturnType<EngineObjectManager["loadedAddresses"]>;
  } {
    const addresses: ReturnType<EngineObjectManager["loadedAddresses"]> = [];
    const previous = this.#onLoad;
    this.#onLoad = (address) => {
      addresses.push(address);
      previous?.(address);
    };
    return {
      end: () => {
        this.#onLoad = previous;
        return addresses;
      },
    };
  }

  /** Stages cache changes under exclusive access; discard the stage on failure. */
  stage(engine: Engine.Engine): {
    value: EngineObjectManager;
    commit: () => void;
  } {
    const value = new EngineObjectManager(
      engine,
      this.#branch,
      this.principal,
      this.sessionId,
      this.#readSeq,
    );
    const attestations = new StagedMap(this.#attestations);
    const details = new StagedMap(this.#details);
    const missing = new StagedMap(this.#missing);
    value.#attestations = attestations;
    value.#details = details;
    value.#missing = missing;
    return {
      value,
      commit: () => {
        attestations.commit();
        details.commit();
        missing.commit();
      },
    };
  }
}

export type QueryGraphReuseContext = {
  managers?: Map<string, EngineObjectManager>;
};

/** Source of fresh ids for {@link canonicalSelectorId}. */
let nextCanonicalSelectorId = 0;

/** Ids already issued, keyed by canonical (interned) selector instance. */
const canonicalSelectorIds = new WeakMap<SchemaPathSelector, number>();

/**
 * Returns the canonical selector identity for evaluation-cache keys.
 * Interning gives structurally equal selectors one canonical instance
 * (`internPathSelector`), so reference identity is structural equality and
 * the id is exact. Canonical instances are weakly held, so an id can lapse
 * with its selector and a re-interned equal reappears under a fresh id —
 * that costs a cache miss, never a wrong hit.
 */
const canonicalSelectorId = (selector: SchemaPathSelector): number => {
  const interned = internPathSelector(selector);
  let id = canonicalSelectorIds.get(interned);
  if (id === undefined) {
    id = nextCanonicalSelectorId++;
    canonicalSelectorIds.set(interned, id);
  }
  return id;
};

const evaluationQueryKey = (query: GraphQuery): string =>
  JSON.stringify([
    query.branch ?? "",
    query.roots
      .map((root) => [
        root.id,
        root.scope ?? DEFAULT_SCOPE,
        root.entityScopeKey ?? "",
        canonicalSelectorId(toDocumentSelector(root.selector)),
      ])
      .map((parts) => JSON.stringify(parts))
      .toSorted(),
  ]);

/**
 * Bounds an evaluation cache's entry COUNT — the cardinality backstop for
 * adversarial query-shape churn, not the memory bound. Memory is bounded
 * by the server's cross-space retained-entity budget, which evicts by
 * weight (see Server's evaluation-cache budget).
 */
const EVALUATION_CACHE_MAX_ENTRIES = 16;

export type QueryEvaluationCacheDiagnostics = {
  seq: number;
  entries: number;
  weight: number;

  /** Total serves: the sum of the two per-class hit counters. */
  hits: number;

  misses: number;
  rotations: number;

  /** Serves of a scope-pure entry (identical for every identity). */
  hitsPure: number;

  /** Serves of an absent-residue entry — the recording identity's own
   * re-ask included (its keys need no rewrite, but the entry is the
   * same class). */
  hitsAbsentResidue: number;

  /** Absent-residue shares refused because a residue doc is PRESENT
   * for the requester. The call then evaluates in full, which counts a
   * miss. */
  residueRefusals: number;

  /** Live scope-pure entries. This count and the one below it are the live
   * entries by share class. */
  entriesPure: number;

  /** Live absent-residue entries. */
  entriesAbsentResidue: number;
};

/**
 * Caches whole tracked-graph evaluations per (query shape, engine seq).
 *
 * The WHOLE evaluation is the smallest soundly shareable unit: within one
 * walk, an already-covered (doc, selector) skips its subtree — including
 * the tracker registrations that subtree would record — so any per-document
 * slice of a walk's effects depends on what its siblings covered first, and
 * replaying one standalone under-registers coverage. A complete evaluation
 * carries no such context.
 *
 * Entries are valid only at the engine seq they were evaluated at; a seq
 * advance rotates the whole cache. Staleness is therefore structural — no
 * write hooks, no dependency tracking — and the sharing this buys is
 * exactly where the cost multiplies: many sessions establishing the same
 * watch corpus between two commits (a reconnect stampede after a process
 * death is this, at its worst).
 *
 * Only whole, current-state evaluations consult the cache: an eligible
 * `graph.query` (without `atSeq` or keyed snapshots), a whole watch-set
 * establishment, and a `session.watch.add` or view replacement whose roots
 * fall to a graph the session does not hold yet. A `session.watch.add` whose
 * roots fall to a graph it holds extends that graph through
 * `extendTrackedGraph()`, and a view replacement moves it, releasing the
 * roots the replacement drops and extending it by the roots it adds. Either
 * depends on the graph's existing coverage, so it neither serves nor records
 * a cache entry. Nor does the graph of a named instance
 * (`partitionGraphQuery()`): its root is scoped, so its evaluation could be
 * served to no other identity.
 *
 * Scope purity decides which evaluations the cache keeps. An evaluation
 * whose whole reach — tracked, missed, and loaded — resolved under the
 * `space` scope is identical for every identity and is shared across them.
 * One whose only scoped reach is links to documents that are absent is
 * shared too, with those links rewritten to the requester's instances
 * (`classifyStateScope()`). One that touched a session- or user-scoped
 * instance that is present serves its own identity alone, and is not kept,
 * and nor is one that left a link unfollowed because its identity resolves
 * no instance of the link's scope: every entry is one any identity may be
 * served (key-vocabulary.md §5's identity-bound invariant — the same
 * value-bleed rule `assertSchemaMemoIdentity` enforces for the inner schema
 * memos). An entry that could be served to its own identity alone would
 * take one of the cache's few places (`EVALUATION_CACHE_MAX_ENTRIES`) from
 * an entry every session can use.
 * ACL changes are themselves commits, so a grant or revocation rotates the
 * cache before any post-change evaluation could be served from it.
 *
 * Cross-identity sharing rests on evaluation being recipient-blind: the
 * walk consults the requesting identity only to resolve scope instances,
 * never to shape what a document contributes, so the scope instances an
 * evaluation reached, and whether it left a link unfollowed for want of an
 * identity, decide whether every identity may be served it. CFC
 * enforcement lives outside
 * this path (the runtime's flow-label and sink-ceiling dials; the
 * server's sqlite read labeling annotates results rather than filtering
 * them). A per-recipient filter inside evaluation would invalidate
 * shared entries invisibly — clearance differs between identities at
 * one seq, so rotation cannot fence it and scope keys cannot classify
 * it — and must therefore key this cache by its filtering context or
 * bypass it (key-vocabulary.md §5, the identity-bound inventory).
 */
export type QueryEvaluationCache = {
  /** Largest entity count admitted before cloning an evaluation. */
  readonly maxEntryWeight: number;

  /** The engine the entries were evaluated against. A sequence number
   * identifies state only within its engine, so a different engine object
   * for the same space rotates the cache exactly as a seq advance does —
   * both entry points accept a caller-supplied engine. */
  engine: Engine.Engine | null;

  seq: number;
  entries: Map<
    string,
    { state: TrackedGraphState; share: SharedScopeClass; weight: number }
  >;

  /** Sum of entry weights (retained entity count — the proxy for the
   * parsed documents an entry keeps alive). The server enforces its
   * cross-space budget against this. */
  weight: number;

  /** Serves of a scope-pure entry. This counter and the one below it are the
   * per-class serve counters, which diagnostics report summed as `hits`;
   * {@link QueryEvaluationCacheDiagnostics} defines each class. */
  hitsPure: number;

  /** Serves of an absent-residue entry. */
  hitsAbsentResidue: number;

  /** Absent-residue shares refused because a residue doc is present. */
  residueRefusals: number;

  /** Evaluations that found no usable entry. */
  misses: number;

  /** Times the cache was rotated out — a newer engine seq, or a different
   * engine object for the same space. */
  rotations: number;
};

export const createQueryEvaluationCache = (
  maxEntryWeight = Infinity,
): QueryEvaluationCache => ({
  maxEntryWeight,
  engine: null,
  seq: -1,
  entries: new Map(),
  weight: 0,
  hitsPure: 0,
  hitsAbsentResidue: 0,
  residueRefusals: 0,
  misses: 0,
  rotations: 0,
});

export const queryEvaluationCacheDiagnostics = (
  cache: QueryEvaluationCache,
): QueryEvaluationCacheDiagnostics => {
  const entriesByClass = { "pure": 0, "absent-residue": 0 };
  for (const { share } of cache.entries.values()) {
    entriesByClass[share.kind]++;
  }
  return {
    seq: cache.seq,
    entries: cache.entries.size,
    weight: cache.weight,
    hits: cache.hitsPure + cache.hitsAbsentResidue,
    misses: cache.misses,
    rotations: cache.rotations,
    hitsPure: cache.hitsPure,
    hitsAbsentResidue: cache.hitsAbsentResidue,
    residueRefusals: cache.residueRefusals,
    entriesPure: entriesByClass["pure"],
    entriesAbsentResidue: entriesByClass["absent-residue"],
  };
};

/**
 * How an evaluation's reach constrains who may share its cache entry.
 *
 * `pure`: every key resolved under the space scope — the result is
 * identical for every identity. `absent-residue`: identity-dependent ONLY
 * through scoped value-link dead-ends (`missed` keys — docs that were
 * ABSENT), which is the shape a live corpus actually produces: per-session
 * draft cells linked from shared documents that no fresh session has ever
 * written. Such an entry serves another identity by REWRITING those keys
 * to the requester's own instances — sound because the keys are the only
 * identity-dependent part of the state (nothing was delivered from them,
 * nothing was traversed under them) — after verifying each is absent for
 * the requester too. `tainted`: scoped PRESENT data reached the tracker,
 * or a key did not classify; the evaluation serves its own identity alone,
 * and the cache does not keep it.
 */
type StateScopeClass =
  | { kind: "pure" }
  | {
    kind: "absent-residue";
    residue: { key: QueryDocKey; id: string; scope: CellScope }[];
  }
  | { kind: "tainted" };

/** The classes of evaluation a cache keeps. */
type SharedScopeClass = Exclude<StateScopeClass, { kind: "tainted" }>;

/** Exported for testing (the malformed-key guard is unreachable through
 * a real walk while the scope-key vocabulary holds). */
export const classifyStateScope = (
  state: TrackedGraphState,
): StateScopeClass => {
  for (const [key] of state.tracker) {
    if (fromDocKey(key as QueryDocKey).scopeKey !== "space") {
      return { kind: "tainted" };
    }
  }
  for (const address of state.manager.loadedAddresses()) {
    // Both halves checked deliberately: an explicit entity_scope_key can
    // pair a non-space scope NAME with an aliased key, and such a load
    // must never classify as shared. (Explicit foreign keys are
    // lease-holder-only, and that whole session class bypasses the cache
    // — this guards the invariant locally as well.)
    if (address.scopeKey !== "space" || address.scope !== "space") {
      return { kind: "tainted" };
    }
  }
  const residue: { key: QueryDocKey; id: string; scope: CellScope }[] = [];
  for (const [key] of state.missed) {
    // The scope-key vocabulary is closed (isScopeKey), so a key that is
    // not the space instance necessarily recovers a session or user
    // scope; fromDocKey throws on anything outside the vocabulary.
    const { id, scope, scopeKey } = fromDocKey(key as QueryDocKey);
    if (scopeKey === "space") continue;
    residue.push({ key: key as QueryDocKey, id, scope });
  }
  return residue.length === 0
    ? { kind: "pure" }
    : { kind: "absent-residue", residue };
};

/**
 * Serve an `absent-residue` entry to `options`' identity: verify each
 * residue doc is ABSENT for the requester too, then clone with the
 * residue's miss keys rewritten to the requester's instances — so the
 * clone's wake and dirty-refresh reactivity points at the docs the OWNING
 * session would create, not the recording session's.
 *
 * The absence probes are load-bearing and cannot be skipped for a
 * different identity: the requester's instance may have existed since
 * before the entry was recorded (the recording walk never looked at it).
 * They are also sufficient — entries live only within one engine seq, and
 * absence cannot change without a commit. A present instance returns
 * null: the caller evaluates normally, and that evaluation reaches the
 * scoped doc, so it is not kept. So does a residue scope the requester's
 * identity resolves no instance of: the requester's own walk leaves that
 * link unfollowed or fails at it, where the recording walk followed it to
 * nothing.
 */
const cloneWithRewrittenResidue = (
  engine: Engine.Engine,
  space: string,
  state: TrackedGraphState,
  residue: { key: QueryDocKey; id: string; scope: CellScope }[],
  options: TrackGraphOptions,
): { state: TrackedGraphState | null; probeReads: number } => {
  const identity: ScopeKeyIdentity = {
    principal: options.principal,
    sessionId: options.sessionId,
  };
  const mapping = new Map<string, string>();
  let probeReads = 0;
  for (const { key, id, scope } of residue) {
    if (!canResolveScopeKey(scope, identity)) {
      return { state: null, probeReads };
    }
    const requesterScopeKey = resolveScopeKey(scope, identity);
    const requesterKey = `${space}/${requesterScopeKey}/${id}`;
    if (requesterKey !== key) {
      probeReads++;
      const probe = Engine.readState(engine, {
        id,
        scope,
        scopeKey: requesterScopeKey,
        principal: options.principal,
        sessionId: options.sessionId,
        branch: state.branch,
      });
      if (probe !== null && probe.document !== null) {
        // Refused — but the probes already performed are reads this call
        // made, and the caller's statistics must carry them.
        return { state: null, probeReads };
      }
      mapping.set(key, requesterKey);
    }
  }
  const clone = cloneTrackedGraphStateForIdentity(engine, state, options);
  if (mapping.size === 0) {
    return { state: clone, probeReads };
  }
  const missed = new MapSetStringToPathSelectors(true);
  for (const [key, selectors] of clone.missed) {
    const mapped = mapping.get(key) ?? key;
    for (const selector of selectors) {
      missed.add(mapped, selector);
    }
  }
  const missedBy = new Map<string, Set<string>>();
  for (const [key, referrers] of clone.missedBy) {
    missedBy.set(mapping.get(key) ?? key, referrers);
  }
  const missesOf = new Map<string, Set<string>>();
  for (const [referrer, misses] of clone.missesOf) {
    missesOf.set(
      referrer,
      new Set([...misses].map((miss) => mapping.get(miss) ?? miss)),
    );
  }
  return { state: { ...clone, missed, missedBy, missesOf }, probeReads };
};

/**
 * Clone for a cache hit: `cloneTrackedGraphState` rebound to the
 * requesting identity. Only scope-pure entries are ever cloned across
 * identities, so every key, entity, and manager cache line in the source
 * resolved identically to what this identity's own evaluation would have
 * produced; the rebind exists so the clone's LATER operations — refreshes,
 * extensions — resolve scoped reach against the session that owns it. Each
 * of those walks with a schema memo of its own, so no memo crosses from the
 * source to the clone.
 */
const cloneTrackedGraphStateForIdentity = (
  engine: Engine.Engine,
  state: TrackedGraphState,
  options: TrackGraphOptions,
): TrackedGraphState => {
  const clone = cloneTrackedGraphState(engine, state);
  if (
    clone.manager.principal === options.principal &&
    clone.manager.sessionId === options.sessionId
  ) {
    return clone;
  }
  const manager = new EngineObjectManager(
    engine,
    state.branch,
    options.principal,
    options.sessionId,
  );
  manager.mergeFrom(state.manager);
  return { ...clone, manager };
};

export type TrackGraphOptions = {
  readSeq?: number;
  principal?: string;
  sessionId?: string;

  /** Serve/record whole evaluations through this cache (current-seq reads
   * only; a `readSeq` read bypasses it). See {@link QueryEvaluationCache}
   * for the sharing and rotation rules. */
  evaluationCache?: QueryEvaluationCache;

  /**
   * `queryGraph` only (server-execution v2 stage A, OW17's wire leg):
   * annotate every returned snapshot with its scope INSTANCE
   * (`EntitySnapshot.scopeKey`). Set for a session whose lease-holder
   * read exemption is live — the one session class whose result may
   * legitimately hold two instances of one (branch, id, scope) — and
   * never otherwise, so the OFF-arm result shape is unchanged.
   */
  keyedSnapshots?: boolean;
};

export const cloneTrackedGraphState = (
  engine: Engine.Engine,
  state: TrackedGraphState,
): TrackedGraphState => {
  const tracker = state.tracker.clone();
  const missed = state.missed.clone();
  const missedBy = new Map(
    [...state.missedBy].map(([key, refs]) => [key, new Set(refs)] as const),
  );
  const missesOf = new Map(
    [...state.missesOf].map(([key, misses]) => [key, new Set(misses)] as const),
  );
  const crossings = state.crossings.clone();
  const crossedBy = new Map(
    [...state.crossedBy].map(([key, refs]) => [key, new Set(refs)] as const),
  );
  const crossingsOf = new Map(
    [...state.crossingsOf].map(([key, keys]) => [key, new Set(keys)] as const),
  );
  const trackedBy = new Map(
    [...state.trackedBy].map(([key, refs]) => [key, new Set(refs)] as const),
  );
  const coveredBy = new Map(
    [...state.coveredBy].map(([key, refs]) => [key, new Set(refs)] as const),
  );
  const tracksOf = new Map(
    [...state.tracksOf].map(([key, keys]) => [key, new Set(keys)] as const),
  );

  const manager = new EngineObjectManager(
    engine,
    state.branch,
    state.manager.principal,
    state.manager.sessionId,
  );
  manager.mergeFrom(state.manager);

  return {
    branch: state.branch,
    tracker,
    missed,
    missedBy,
    missesOf,
    crossings,
    crossedBy,
    crossingsOf,
    trackedBy,
    coveredBy,
    tracksOf,
    roots: new Map(state.roots),
    entities: new Map(state.entities),
    manager,
    schemaRefs: new Map(state.schemaRefs),
  };
};

/**
 * Stages one graph's mutations without copying untouched entries. The caller
 * holds exclusive synchronous access through evaluation and publication, then
 * discards the stage. Shared evaluation-cache entries use independent clones.
 */
export const stageTrackedGraphState = (
  engine: Engine.Engine,
  state: TrackedGraphState,
): {
  value: TrackedGraphState;
  commit: () => void;
  changedMisses: () => Iterable<string>;
} => {
  const tracker = state.tracker.stage();
  const missed = state.missed.stage();
  const missedBy = new StagedMap(state.missedBy, (values) => new Set(values));
  const missesOf = new StagedMap(state.missesOf, (values) => new Set(values));
  const crossings = state.crossings.stage();
  const crossedBy = new StagedMap(state.crossedBy, (values) => new Set(values));
  const crossingsOf = new StagedMap(
    state.crossingsOf,
    (values) => new Set(values),
  );
  const trackedBy = new StagedMap(state.trackedBy, (refs) => new Set(refs));
  const coveredBy = new StagedMap(state.coveredBy, (refs) => new Set(refs));
  const tracksOf = new StagedMap(state.tracksOf, (keys) => new Set(keys));
  const roots = new StagedMap(state.roots);
  const entities = new StagedMap(state.entities);
  const manager = state.manager.stage(engine);
  const schemaRefs = new StagedMap(state.schemaRefs);
  return {
    value: {
      branch: state.branch,
      tracker: tracker.value,
      missed: missed.value,
      missedBy,
      missesOf,
      crossings: crossings.value,
      crossedBy,
      crossingsOf,
      trackedBy,
      coveredBy,
      tracksOf,
      roots,
      entities,
      manager: manager.value,
      schemaRefs,
    },
    commit: () => {
      tracker.commit();
      missed.commit();
      missedBy.commit();
      missesOf.commit();
      crossings.commit();
      crossedBy.commit();
      crossingsOf.commit();
      trackedBy.commit();
      coveredBy.commit();
      tracksOf.commit();
      roots.commit();
      entities.commit();
      manager.commit();
      schemaRefs.commit();
    },
    changedMisses: missed.changedKeys,
  };
};

const snapshotForDocKey = (
  space: string,
  manager: EngineObjectManager,
  branch: string,
  key: QueryDocKey,
): EntitySnapshot | null => {
  if (!key.startsWith(`${space}/`)) {
    return null;
  }
  const { id, scope, scopeKey } = fromDocKey(key);
  const type = "application/json";
  const detail = manager.detail({ id, type, scope, scopeKey });
  const state = detail === undefined
    ? manager.readState(id, scope, scopeKey)
    : null;
  const seq = detail?.seq ?? state?.seq ?? 0;
  // The covering commit's class (speculation.md §4's arrival-witness
  // predicate, RULED 2026-08-22), ON arm only: the OFF-arm snapshot —
  // and therefore every OFF-arm frame — stays byte-identical.
  const coverClass = getServerExecutionConfig()
    ? manager.coverClassOf(seq)
    : undefined;
  return {
    branch,
    id,
    ...(scope !== DEFAULT_SCOPE ? { scope } : {}),
    seq,
    document: detail?.document === undefined
      ? state?.document === null || state?.document === undefined
        ? null
        : state.document
      : detail.document,
    ...(coverClass === undefined ? {} : { coverClass }),
  } satisfies EntitySnapshot;
};

/** The tracked doc key for a query root: the explicit instance where the
 * root names one (protocol.md §2's read row), else the walking identity's
 * own — one construction for track/extend/coverage so the three never
 * disagree on which instance a root means. */
const rootDocKey = (
  space: string,
  root: GraphQuery["roots"][number],
  identity: ScopeKeyIdentity,
): QueryDocKey =>
  root.entityScopeKey !== undefined
    ? `${space}/${root.entityScopeKey}/${root.id}`
    : toDocKey(space, root.id, root.scope ?? DEFAULT_SCOPE, identity);

const entitiesFromTracker = (
  space: string,
  tracker: MapSetStringToPathSelectors,
  manager: EngineObjectManager,
  branch: string,
): Map<QueryDocKey, EntitySnapshot> => {
  const entities = new Map<QueryDocKey, EntitySnapshot>();
  for (const [key] of tracker) {
    const snapshot = snapshotForDocKey(
      space,
      manager,
      branch,
      key as QueryDocKey,
    );
    if (snapshot !== null) {
      entities.set(key as QueryDocKey, snapshot);
    }
  }
  return entities;
};

// Scans for embedded schema refs, by the decoded document scanned, so that a
// version another session or query already delivered is not scanned again.
// What a scan finds depends on the document and, for a `cid:` id alone, on the
// id (the schema-document test), so a scan under any other id is kept once
// per document and a `cid:` scan per id. The readers of one revision share
// one decoded copy (`Engine.heldDocuments`), and documents with equal stored
// values share one copy across ids (`Engine.shared`), so a scan is shared
// exactly as widely as the document and goes when the document does. A
// refresh does not depend on it: an unchanged version is answered from the
// graph state's own record (`TrackedGraphState.schemaRefs`), which this only
// seeds.
const schemaRefScansByDocument = new WeakMap<
  object,
  {
    nonCid?: ReadonlySet<string>;
    byCid?: Map<string, ReadonlySet<string>>;
  }
>();

/** The scan of `snapshot` that another reader of the same decoded document
 * recorded, if one did. */
const sharedSchemaRefScan = (
  key: QueryDocKey,
  snapshot: EntitySnapshot,
): ReadonlySet<string> | undefined => {
  if (snapshot.document === null) return undefined;
  const shared = schemaRefScansByDocument.get(snapshot.document);
  if (shared === undefined) return undefined;
  const { id } = fromDocKey(key);
  return id.startsWith("cid:") ? shared.byCid?.get(id) : shared.nonCid;
};

// Per-version record of schema documents that verified in this engine's
// store (`docKey -> seq`), so a document another evaluation already
// verified costs a read but no re-hash. A version change drops the entry's
// usefulness by construction (the seq comparison fails). Bounded; on
// overflow the record clears and repopulates from later verifications.
const VERIFIED_SCHEMA_DOC_CACHE_MAX_ENTRIES = 4096;
const verifiedSchemaDocCaches = new WeakMap<
  Engine.Engine,
  Map<QueryDocKey, number>
>();

const EMPTY_SCHEMA_REFS: ReadonlySet<string> = new Set();

/**
 * The external schema-ref hashes a delivered document carries. For a
 * delivered schema document — decided by content-addressed identity,
 * since `cid:` also holds blobs: a document is a schema document exactly
 * when its id is the schema interning of its value — the document's own
 * hash is the single ref, and the closure walk verifies it and follows
 * its refs; its value is not link-scanned, because schema keywords such
 * as `default` may carry link-shaped DATA that is not a link position.
 * Every other document is scanned for link schemas anywhere in its value.
 * Every document, `cid:` or not, also contributes its reserved `schema`
 * metadata member, a schema position in the same spelling: content
 * addressing hashes `.value` alone, and a blob whose value is
 * schema-shaped is indistinguishable from a schema document, so the
 * member is read the same way on all of them. A malformed member — a
 * `cid:` reference outside a single root `$ref` — is state the commit
 * boundary refuses, so one found here predates that enforcement or was
 * written out of band; assembly fails the query on it
 * ({@link SchemaClosureError}) rather than deliver a document whose
 * schema no reader can resolve.
 */
const scanSnapshotSchemaRefs = (
  key: QueryDocKey,
  snapshot: EntitySnapshot,
  scans: SchemaRefScans,
  stats: QueryTraversalStats,
): ReadonlySet<string> => {
  // The state's own record first: it covers every scope, and on a refresh
  // it answers every delivered document whose version did not change.
  const own = scans.get(key);
  if (own !== undefined && own.seq === snapshot.seq) {
    return own.refs;
  }
  const shared = sharedSchemaRefScan(key, snapshot);
  if (shared !== undefined) {
    recordSchemaRefScan(key, snapshot, shared, scans);
    return shared;
  }
  stats.schemaRefScans += 1;
  const refs = new Set<string>();
  const doc = snapshot.document;
  if (isObjectNotArray(doc)) {
    const { id } = fromDocKey(key);
    let isSchemaDocument = false;
    if (id.startsWith("cid:")) {
      const hash = id.slice("cid:".length);
      const inner = (doc as { value?: unknown }).value;
      if (verifySchemaDocument(hash, inner) !== undefined) {
        isSchemaDocument = true;
        refs.add(hash);
      }
    }
    if (!isSchemaDocument) {
      // Link positions only: an `$alias`-shaped record in a document is
      // plain data to this layer, so its `schema` member is never a
      // delivery obligation — data that merely looks like a binding must
      // not fail a query over an unresolvable ref inside it.
      mapLinkSchemas(doc as FabricValue, (schema) => {
        for (
          const hash of collectExternalSchemaRefHashes(schema as JSONSchema)
        ) {
          refs.add(hash);
        }
        return schema;
      });
    }
    const metaForm = classifySchemaMeta(doc);
    if (metaForm.kind === "malformed") {
      throw new SchemaClosureError(
        `Query result delivers document ${id} with malformed schema ` +
          `metadata (${metaForm.reason}). The commit boundary refuses this ` +
          `form, so the stored document predates that enforcement or was ` +
          `written out of band (docs/specs/content-addressed-schemas.md).`,
      );
    }
    for (const hash of schemaMetaRefHashes(metaForm)) refs.add(hash);
  }
  const result = refs.size === 0 ? EMPTY_SCHEMA_REFS : refs;
  recordSchemaRefScan(key, snapshot, result, scans);
  return result;
};

/**
 * Records what a scan of `snapshot` finds, in the state's own record and by
 * the decoded document, so another reader of the same copy is spared the
 * scan.
 */
const recordSchemaRefScan = (
  key: QueryDocKey,
  snapshot: EntitySnapshot,
  refs: ReadonlySet<string>,
  scans: SchemaRefScans,
): void => {
  scans.set(key, { seq: snapshot.seq, refs });
  if (snapshot.document === null) return;
  let shared = schemaRefScansByDocument.get(snapshot.document);
  if (shared === undefined) {
    shared = {};
    schemaRefScansByDocument.set(snapshot.document, shared);
  }
  const { id } = fromDocKey(key);
  if (id.startsWith("cid:")) (shared.byCid ??= new Map()).set(id, refs);
  else shared.nonCid = refs;
};

/**
 * Scans the documents `keys` name for schema refs in slices, yielding
 * wherever `pause()` returns `true` between two documents, so that the
 * assembly that follows (`assembleSchemaDocClosures()`) finds each scan
 * made: a scan is kept by the decoded document it read
 * (`sharedSchemaRefScan()`). A document `established` holds a scan of at
 * its current version is passed over, as the assembly passes over it.
 */
function* scanSchemaRefsInSlices(
  space: string,
  manager: EngineObjectManager,
  branch: string,
  keys: Iterable<string>,
  established: SchemaRefScans | undefined,
  stats: QueryTraversalStats,
  pause: TraversalPause,
): Generator<void, void, void> {
  const scans: SchemaRefScans = new Map();
  for (const key of keys) {
    const snapshot = snapshotForDocKey(
      space,
      manager,
      branch,
      key as QueryDocKey,
    );
    if (
      snapshot !== null &&
      established?.get(key as QueryDocKey)?.seq !== snapshot.seq
    ) {
      scanSnapshotSchemaRefs(key as QueryDocKey, snapshot, scans, stats);
    }
    if (pause()) yield;
  }
}

/**
 * Thrown when a query result's schema-document closure cannot be
 * assembled from the delivering space's own store: a referenced document
 * is missing, or its stored content does not hash to its id. The commit
 * boundary preserves installed documents, so this is a violated writer
 * or storage invariant, never a transient condition. A request-shaped
 * evaluation answers its caller with the diagnostic (a QueryError); the
 * fan-out refresh logs it and skips the affected session's frame.
 */
export class SchemaClosureError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "SchemaClosureError";
  }
}

/**
 * The read-side delivery guarantee, enforced at the result-assembly
 * boundary: every schema reference embedded in the documents being
 * delivered — a link schema anywhere in a document's value, the document's
 * `schema` metadata member, or a delivered schema document's own refs —
 * must resolve to a verified schema document
 * in this space, and the whole closure joins the delivered set and the
 * watch set. A missing or forged closure document fails the query loudly
 * ({@link SchemaClosureError}): the write-side guarantee installs closures
 * with their referrers, so a hole is a consistency bug to surface, never
 * to repair around.
 *
 * Two-phase: the walk verifies everything into staging and returns the
 * tracker keys and snapshots to add — the caller commits them only after
 * the whole closure verified. Scan records update during assembly;
 * additive callers stage them with the graph. A refresh whose traversal
 * already advanced its tracker before a failure is healed by the session's
 * forced full re-evaluation instead (the server marks it on the skipped
 * frame).
 *
 * The walk starts from the documents in `delivered` and stops at every
 * schema document the state has already established: not being delivered
 * again, held in `established` (the state's `entities`) at the version
 * `scans` records, and recorded there as the schema document its hash
 * names. `entities` takes a document only once the assembly delivering it
 * verified the whole closure, so a pass that failed — whose traversal and
 * scans may already have run over a new schema document — establishes
 * nothing, even for a later extension of the same state. The commit
 * boundary never replaces or removes a stored `cid:` document, so an
 * established closure costs no read. What the walk does not see is the
 * store altered out of band beneath an unchanged referrer; an evaluation
 * that builds its graph afresh, rather than taking it from the evaluation
 * cache, reads it again. A delivered document's previous version
 * contributes its refs too, which is what re-checks a `cid:` document
 * delivered at a new version against the hash it verified as. Every
 * schema document the walk verifies that `established` does not hold at
 * the version read joins the additions, whether or not the tracker
 * already holds it.
 *
 * Verification is against THIS space's stored content — a verified copy in
 * the realm registry never stands in for the space's own (the
 * space-boundary rule in `docs/specs/content-addressed-schemas.md`).
 */
const assembleSchemaDocClosures = (
  space: string,
  engine: Engine.Engine,
  manager: EngineObjectManager,
  branch: string,
  tracker: MapSetStringToPathSelectors,
  delivered: ReadonlyMap<QueryDocKey, EntitySnapshot>,
  established: ReadonlyMap<QueryDocKey, EntitySnapshot>,
  scans: SchemaRefScans,
  stats: QueryTraversalStats,
): {
  trackerAdds: QueryDocKey[];

  /** For each delivered document whose refs reach a schema document, every
   * schema document they reach, the established ones and the ones reached
   * through another included: the records the document keeps. A schema
   * document stays delivered for as long as the closure of any delivered
   * document holds it. */
  closureOf: Map<QueryDocKey, ReadonlySet<QueryDocKey>>;

  /** A schema document a delivered document's new version no longer
   * reaches, with that document: the attribution to release. */
  closureDrops: { referrer: QueryDocKey; key: QueryDocKey }[];

  additions: Map<QueryDocKey, EntitySnapshot>;
} => {
  const identity = identityOf(manager);
  const schemaDocKey = (hash: string): QueryDocKey =>
    toDocKey(space, `cid:${hash}`, DEFAULT_SCOPE, identity);
  const roots = new Set<string>();
  // Each delivered document's refs, with the refs of the version delivered
  // before it where that version differs: the walk reaches both, so that
  // the closure the old version kept is read off the registry below.
  const referrers = new Map<
    QueryDocKey,
    { refs: ReadonlySet<string>; previousRefs?: ReadonlySet<string> }
  >();
  for (const [key, snapshot] of delivered) {
    const previous = scans.get(key);
    const refs = scanSnapshotSchemaRefs(key, snapshot, scans, stats);
    const previousRefs = previous !== undefined && previous.seq !== snapshot.seq
      ? previous.refs
      : undefined;
    for (const hash of previousRefs ?? []) roots.add(hash);
    for (const hash of refs) roots.add(hash);
    if (refs.size > 0 || previousRefs !== undefined) {
      referrers.set(key, { refs, previousRefs });
    }
  }
  // A schema document this state delivered, at the version it holds, and
  // whose own closure is therefore delivered too; the registry still has
  // it, so the closures below can be read through it.
  const isEstablished = (hash: string, key: QueryDocKey): boolean => {
    if (delivered.has(key)) return false;
    const scan = scans.get(key);
    return scan !== undefined && scan.refs.has(hash) &&
      established.get(key)?.seq === scan.seq &&
      lookupSchemaDocument(hash) !== undefined;
  };
  let verified = verifiedSchemaDocCaches.get(engine);
  if (verified === undefined) {
    verified = new Map();
    verifiedSchemaDocCaches.set(engine, verified);
  }
  const trackerAdds: QueryDocKey[] = [];
  const additions = new Map<QueryDocKey, EntitySnapshot>();
  // What the loader read for each hash, for the verified callback: the key
  // and snapshot, and whether this exact version had verified here before.
  const loaded = new Map<
    string,
    { key: QueryDocKey; snapshot: EntitySnapshot; cached: boolean }
  >();
  walkSchemaDocumentClosure({
    roots,
    load: (hash) => {
      const key = schemaDocKey(hash);
      if (isEstablished(hash, key)) return { kind: "settled" };
      const id = `cid:${hash}`;
      manager.load({ id, scope: DEFAULT_SCOPE, type: "application/json" });
      const snapshot = snapshotForDocKey(space, manager, branch, key);
      const doc = snapshot?.document;
      const inner = isObjectNotArray(doc)
        ? (doc as { value?: unknown }).value
        : undefined;
      if (snapshot === null || inner === undefined) return undefined;
      // This exact version verified here before: skip re-hashing, but keep
      // the registry entry warm (a registry clear may have dropped it).
      const registered = verified.get(key) === snapshot.seq
        ? lookupSchemaDocument(hash)
        : undefined;
      loaded.set(hash, { key, snapshot, cached: registered !== undefined });
      return registered === undefined
        ? { kind: "stored", value: inner }
        : { kind: "verified", schema: registered };
    },
    onMissing: (hash, miss) => {
      const id = `cid:${hash}`;
      if (miss === "absent") {
        throw new SchemaClosureError(
          `Query result requires schema document ${id}, which is not stored ` +
            `in this space. Every embedded schema ref must resolve within ` +
            `the delivered set (docs/specs/content-addressed-schemas.md).`,
        );
      }
      throw new SchemaClosureError(
        `Schema document ${id} did not verify in this space: its stored ` +
          `content does not hash to its id.`,
      );
    },
    onVerified: (hash, schema) => {
      const { key, snapshot, cached } = loaded.get(hash)!;
      if (!cached) {
        registerSchemaDocument(hash, schema);
        if (verified.size >= VERIFIED_SCHEMA_DOC_CACHE_MAX_ENTRIES) {
          verified.clear();
        }
        verified.set(key, snapshot.seq);
      }
      // The document just verified is the schema document its id names,
      // which is all a scan of it finds: its own hash. Recording that here
      // keeps the state's record at one entry per delivered version, so a
      // later refresh answers the closure's documents without scanning
      // them.
      recordSchemaRefScan(
        key,
        snapshot,
        new Set([hash]),
        scans,
      );
      if (!tracker.has(key)) trackerAdds.push(key);
      // What the graph delivered is its entities, not its tracker: the
      // traversal of a pass that failed may have tracked this document
      // without its closure ever being delivered.
      if (!delivered.has(key) && established.get(key)?.seq !== snapshot.seq) {
        additions.set(key, snapshot);
      }
    },
  });
  // Every schema document the walk reached is in the registry now, the
  // established ones by the test above, so each referrer's closure is read
  // through it: the documents its refs name, and theirs, and so on down.
  const closures = new Map<string, Set<QueryDocKey>>();
  const closureOfHash = (hash: string): ReadonlySet<QueryDocKey> => {
    let closure = closures.get(hash);
    if (closure === undefined) {
      closure = new Set([schemaDocKey(hash)]);
      closures.set(hash, closure);
      const schema = lookupSchemaDocument(hash);
      for (const ref of collectExternalSchemaRefHashes(schema ?? {})) {
        for (const key of closureOfHash(ref)) closure.add(key);
      }
    }
    return closure;
  };
  const closureOf = new Map<QueryDocKey, ReadonlySet<QueryDocKey>>();
  const closureDrops: { referrer: QueryDocKey; key: QueryDocKey }[] = [];
  for (const [referrer, { refs, previousRefs }] of referrers) {
    const closure = new Set<QueryDocKey>();
    for (const hash of refs) {
      for (const key of closureOfHash(hash)) closure.add(key);
    }
    // A schema document's scan names its own hash, and a document cannot
    // keep itself.
    closure.delete(referrer);
    if (closure.size > 0) closureOf.set(referrer, closure);
    const dropped = new Set<QueryDocKey>();
    for (const hash of previousRefs ?? []) {
      for (const key of closureOfHash(hash)) {
        if (!closure.has(key)) dropped.add(key);
      }
    }
    for (const key of dropped) closureDrops.push({ referrer, key });
  }
  return { trackerAdds, closureOf, closureDrops, additions };
};

/**
 * Validates the schema references a query's root selectors carry, loudly:
 * every referenced document, transitively through its closure, must be
 * stored in this space with content that verifies against its id. A
 * compliant client emits a selector reference only after verifying the
 * closure persisted here, so an unresolvable reference is a protocol
 * violation answered with the diagnostic — never the lenient
 * selects-nothing wait that link schemas inside delivered documents get.
 * Validation registers each document as it verifies, so the traversal
 * behind the selector resolves without re-reading. It reads through the
 * caller's manager, so a historical query (`atSeq`) bounds resolution the
 * same way it bounds every other read: the referenced document must exist
 * and verify at that sequence.
 */
const validateSelectorSchemaRefs = (
  space: string,
  manager: EngineObjectManager,
  branch: string,
  roots: GraphQuery["roots"],
): void => {
  const hashes = new Set<string>();
  for (const root of roots) {
    const schema = root.selector?.schema;
    if (schema === undefined || typeof schema === "boolean") continue;
    for (const hash of collectExternalSchemaRefHashes(schema as JSONSchema)) {
      hashes.add(hash);
    }
  }
  if (hashes.size === 0) return;
  walkSchemaDocumentClosure({
    roots: hashes,
    load: (hash) => {
      const id = `cid:${hash}`;
      const key = toDocKey(space, id, DEFAULT_SCOPE, identityOf(manager));
      manager.load({ id, scope: DEFAULT_SCOPE, type: "application/json" });
      const snapshot = snapshotForDocKey(space, manager, branch, key);
      const doc = snapshot?.document;
      const inner = isObjectNotArray(doc)
        ? (doc as { value?: unknown }).value
        : undefined;
      if (snapshot === null || inner === undefined) return undefined;
      return { kind: "stored", value: inner };
    },
    onVerified: (hash, schema) => {
      registerSchemaDocument(hash, schema);
    },
    onMissing: (hash, miss) => {
      const id = `cid:${hash}`;
      if (miss === "absent") {
        throw new SchemaClosureError(
          `Selector references schema document ${id}, which is not stored ` +
            `in this space. A selector reference must name a persisted ` +
            `closure (docs/specs/content-addressed-schemas.md).`,
        );
      }
      throw new SchemaClosureError(
        `Selector references schema document ${id} that did not verify ` +
          `in this space: its stored content does not hash to its id.`,
      );
    },
  });
};

/**
 * Selectors recorded by key with the referrers that attributed each: the
 * shape a graph state keeps its misses in (`missed`, `missedBy`,
 * `missesOf`) and its crossings in (`crossings`, `crossedBy`,
 * `crossingsOf`), so one recorder and one retirement serve both.
 */
type AttributedSelectors = {
  keys: MapSetStringToPathSelectors;
  by: Map<string, Set<string>>;
  of: Map<string, Set<string>>;
};

/** A graph state's misses as {@link AttributedSelectors}. */
const missesView = (
  state: Pick<TrackedGraphState, "missed" | "missedBy" | "missesOf">,
): AttributedSelectors => ({
  keys: state.missed,
  by: state.missedBy,
  of: state.missesOf,
});

/** A graph state's crossings as {@link AttributedSelectors}. */
const crossingsView = (
  state: Pick<TrackedGraphState, "crossings" | "crossedBy" | "crossingsOf">,
): AttributedSelectors => ({
  keys: state.crossings,
  by: state.crossedBy,
  of: state.crossingsOf,
});

/** Adds `value` to the set `index` holds under `key`. */
const addAttribution = (
  index: Map<string, Set<string>>,
  key: string,
  value: string,
): void => {
  let values = index.get(key);
  if (values === undefined) {
    values = new Set();
    index.set(key, values);
  }
  values.add(value);
};

/** Removes `value` from the set `index` holds under `key`, and the set with
 * it once it is empty. Returns whether the set went. */
const removeAttribution = (
  index: Map<string, Set<string>>,
  key: string,
  value: string,
): boolean => {
  const values = index.get(key);
  values?.delete(value);
  if (values === undefined || values.size > 0) return false;
  index.delete(key);
  return true;
};

/** The walk-side recorder over attributed selectors — a graph state's
 * misses or its crossings: records the key's selector and its referrer
 * attribution (see GraphQueryWalkOptions.onMissedDoc and onCrossing for
 * the contracts). */
const attributedRecorderFor = (
  attributed: AttributedSelectors,
  changed?: Set<string>,
): (
  key: string,
  selector: SchemaPathSelector,
  referrerKey: string | undefined,
) => void =>
(key, selector, referrerKey) => {
  if (!attributed.keys.has(key)) changed?.add(key);
  attributed.keys.add(key, selector);
  if (referrerKey === undefined) return;
  addAttribution(attributed.by, key, referrerKey);
  addAttribution(attributed.of, referrerKey, key);
};

/** Retire one key outright — a miss whose target arrived, or one every
 * referrer let go — dropping its selectors and both attribution
 * directions. */
const retireAttributed = (
  attributed: AttributedSelectors,
  key: string,
  changed?: Set<string>,
): void => {
  if (attributed.keys.has(key)) changed?.add(key);
  attributed.keys.delete(key);
  for (const referrerKey of attributed.by.get(key) ?? []) {
    removeAttribution(attributed.of, referrerKey, key);
  }
  attributed.by.delete(key);
};

/** A referrer is about to be re-walked: its previous attributions no
 * longer stand (the walk re-records the ones that still dead-end or
 * cross). A key whose last attribution goes retires with it. */
const releaseReferrer = (
  attributed: AttributedSelectors,
  referrerKey: string,
  changed?: Set<string>,
): void => {
  const keys = attributed.of.get(referrerKey);
  if (keys === undefined) return;
  attributed.of.delete(referrerKey);
  for (const key of keys) {
    if (removeAttribution(attributed.by, key, referrerKey)) {
      changed?.add(key);
      attributed.keys.delete(key);
    }
  }
};

/** The document a record key (`trackedRecordKey`) names. */
const entryDocKey = (entry: string): QueryDocKey =>
  entry.slice(0, entry.indexOf("\0")) as QueryDocKey;

const ROOT_REFERRER_PREFIX = "root\0";

const CLOSURE_REFERRER_PREFIX = "closure\0";

/**
 * The referrer key under which a delivered document keeps the schema
 * documents its content refers to. It is distinct from the document's own
 * key, under which its walk keeps what its selector needs, so that a ref
 * dropped from the content releases nothing the walk still attributes.
 */
const closureReferrerKey = (docKey: QueryDocKey): string =>
  `${CLOSURE_REFERRER_PREFIX}${docKey}`;

/** The document a referrer key that is not a root's names. */
const referrerDocKey = (referrer: string): QueryDocKey => {
  const key = referrer.startsWith(CLOSURE_REFERRER_PREFIX)
    ? referrer.slice(CLOSURE_REFERRER_PREFIX.length)
    : referrer;
  const record = key.indexOf("\0");
  return (record < 0 ? key : key.slice(0, record)) as QueryDocKey;
};

/** The referrer key of a watch root: its document key and its selector. */
export const rootReferrerKey = (
  docKey: string,
  selector: SchemaPathSelector,
): string => `${ROOT_REFERRER_PREFIX}${trackedRecordKey(docKey, selector)}`;

/** The root keys of `roots`, as a graph walked from them records them. */
export const rootReferrersOf = (
  space: string,
  roots: GraphQuery["roots"],
  identity: ScopeKeyIdentity,
): string[] =>
  roots.map((root) =>
    rootReferrerKey(
      rootDocKey(space, root, identity),
      toDocumentSelector(root.selector),
    )
  );

/** The tracker attribution of a graph state. */
type TrackedAttribution = Pick<
  TrackedGraphState,
  "trackedBy" | "coveredBy" | "tracksOf"
>;

/** The walk-side recorder over tracker attribution (see
 * `GraphQueryWalkOptions.onTrackedDoc`). */
type TrackedRecorder = (
  key: string,
  selector: SchemaPathSelector,
  referrer: string | undefined,
  kind: "walked" | "covered",
) => void;

/**
 * The recorder over `state`'s tracker attribution, which also records each
 * attribution it makes into `fresh`, by referrer, when given one. A record
 * attributed to itself is left unattributed: a record cannot keep itself.
 */
const trackedRecorderFor = (
  state: TrackedAttribution,
  fresh?: Map<string, Set<string>>,
): TrackedRecorder =>
(key, selector, referrer, kind) => {
  const entry = trackedRecordKey(key, selector);
  if (referrer === undefined || referrer === entry) return;
  addAttribution(
    kind === "walked" ? state.trackedBy : state.coveredBy,
    entry,
    referrer,
  );
  addAttribution(state.tracksOf, referrer, entry);
  if (fresh !== undefined) addAttribution(fresh, referrer, entry);
};

/**
 * The recorders one incremental evaluation of `state` records with. `fresh`
 * is what this evaluation's walks attributed, by referrer: a re-walk's
 * diff reads it rather than the re-walk's own records, because a document
 * another walk of the same evaluation already traversed is answered from
 * the shared memo and records nothing itself, while that earlier walk
 * recorded the document's attributions here as it went.
 */
type GraphRecorders = {
  miss: ReturnType<typeof attributedRecorderFor>;
  crossing: ReturnType<typeof attributedRecorderFor>;
  tracked: TrackedRecorder;
  fresh: Map<string, Set<string>>;
};

const recordersFor = (
  state: TrackedGraphState,
  changedMisses: Set<string>,
): GraphRecorders => {
  const fresh = new Map<string, Set<string>>();
  return {
    miss: attributedRecorderFor(missesView(state), changedMisses),
    crossing: attributedRecorderFor(crossingsView(state)),
    tracked: trackedRecorderFor(state, fresh),
    fresh,
  };
};

/**
 * What a release leaves to settle: the records that may have lost their
 * last walked referrer; the roots and documents whose covered record
 * retired, which are walked again at once so that what they reach keeps
 * its record; the documents left with no record, which retire unless a
 * re-walk gives them one; and the documents retired.
 */
type Retirement = {
  candidates: Set<string>;
  rewalkDocs: Set<QueryDocKey>;
  rewalkRoots: Set<string>;
  emptied: Set<QueryDocKey>;
  retired: Set<QueryDocKey>;

  /** The documents that lost an attribution and kept a record: the only
   * ones a cycle of documents reached only through each other can be
   * holding on, checked by `sweepSuspects`. */
  suspects: Set<string>;
};

const createRetirement = (): Retirement => ({
  candidates: new Set(),
  rewalkDocs: new Set(),
  rewalkRoots: new Set(),
  emptied: new Set(),
  retired: new Set(),
  suspects: new Set(),
});

/** Drops `referrer` from `entry`'s attribution, walked and covered alike,
 * and queues the record for retirement once no walked referrer is left. */
const dropAttribution = (
  state: TrackedAttribution,
  entry: string,
  referrer: string,
  retirement: Retirement,
): void => {
  removeAttribution(state.trackedBy, entry, referrer);
  removeAttribution(state.coveredBy, entry, referrer);
  if (!state.trackedBy.has(entry)) retirement.candidates.add(entry);
  else retirement.suspects.add(entry);
};

/** Releases every attribution `referrer` made. */
const releaseTrackedReferrer = (
  state: TrackedAttribution,
  referrer: string,
  retirement: Retirement,
): void => {
  const entries = state.tracksOf.get(referrer);
  if (entries === undefined) return;
  state.tracksOf.delete(referrer);
  for (const entry of entries) {
    dropAttribution(state, entry, referrer, retirement);
  }
};

/**
 * Releases what the walk of the record `entry` names recorded: the records
 * it attributed, and the misses and crossings it waits on. A record's walk
 * attributes under the record's own key (`trackedRecordKey`), so this is
 * everything that walk reached and nothing another record of the same
 * document did.
 */
const releaseRecord = (
  state: TrackedGraphState,
  entry: string,
  retirement: Retirement,
  changedMisses: Set<string>,
): void => {
  releaseTrackedReferrer(state, entry, retirement);
  releaseReferrer(missesView(state), entry, changedMisses);
  releaseReferrer(crossingsView(state), entry);
};

/** The selector among `docKey`'s tracked ones whose record `entry` names. */
const selectorOfEntry = (
  tracker: MapSetStringToPathSelectors,
  docKey: string,
  entry: string,
): SchemaPathSelector | undefined => {
  for (const selector of tracker.values(docKey)) {
    if (trackedRecordKey(docKey, selector) === entry) return selector;
  }
  return undefined;
};

/**
 * Retires every candidate record left with no walked referrer: the record
 * leaves the tracker, what its walk reached is released (`releaseRecord`),
 * and the referrers it covered are queued to be walked again, which is what
 * walks a covered root on its own. A document that keeps other records
 * keeps what their walks reached. A document left with no record is noted
 * as emptied; `retireEmptied()` retires it once the re-walks have had their
 * chance to give it a record again.
 */
const retireOrphans = (
  state: TrackedGraphState,
  retirement: Retirement,
  changedMisses: Set<string>,
): void => {
  const { candidates } = retirement;
  while (candidates.size > 0) {
    const entry = candidates.values().next().value!;
    candidates.delete(entry);
    if (state.trackedBy.has(entry)) continue;
    const docKey = entryDocKey(entry);
    const selector = selectorOfEntry(state.tracker, docKey, entry);
    if (selector !== undefined) state.tracker.deleteValue(docKey, selector);
    const covered = state.coveredBy.get(entry);
    state.coveredBy.delete(entry);
    for (const referrer of covered ?? []) {
      state.tracksOf.get(referrer)?.delete(entry);
      if (referrer.startsWith(ROOT_REFERRER_PREFIX)) {
        retirement.rewalkRoots.add(referrer);
      } else {
        retirement.rewalkDocs.add(referrerDocKey(referrer));
      }
    }
    releaseRecord(state, entry, retirement, changedMisses);
    if (!state.tracker.has(docKey)) retirement.emptied.add(docKey);
  }
};

/**
 * Retires each emptied document the tracker still has no record of: it
 * leaves `entities`, and what its own walks attributed is released, which
 * may orphan more records. One a re-walk gave a record again stays, and
 * stays delivered as it was.
 */
const retireEmptied = (
  state: TrackedGraphState,
  retirement: Retirement,
  changedMisses: Set<string>,
): void => {
  const emptied = [...retirement.emptied];
  retirement.emptied.clear();
  for (const docKey of emptied) {
    if (state.tracker.has(docKey)) {
      for (const record of recordsOf(state, docKey).keys()) {
        retirement.suspects.add(record);
      }
      continue;
    }
    state.entities.delete(docKey);
    state.schemaRefs.delete(docKey);
    retirement.retired.add(docKey);
    retirement.rewalkDocs.delete(docKey);
    releaseReferrer(missesView(state), docKey, changedMisses);
    releaseReferrer(crossingsView(state), docKey);
    releaseTrackedReferrer(state, docKey, retirement);
    releaseTrackedReferrer(state, closureReferrerKey(docKey), retirement);
  }
};

/**
 * Drops what `manager` holds for the documents `retirement` retired, and
 * for the misses that retired with nothing tracking the document in their
 * place. A cached document stands for a walk whose records are gone: a
 * root added again would be served the document as it was when that walk
 * read it, or told it is absent as it was then, which no later arrival
 * corrects once the miss's interest is gone. A refresh calls this again
 * once it has merged its own walk's manager into the graph's, since that
 * walk may have read a document the pass went on to retire.
 */
const forgetRetiredFromManager = (
  manager: EngineObjectManager,
  state: TrackedGraphState,
  retirement: Retirement,
  changedMisses: ReadonlySet<string>,
): void => {
  for (const docKey of retirement.retired) {
    if (state.tracker.has(docKey)) continue;
    const { id, scopeKey } = fromDocKey(docKey);
    manager.forgetInstance(scopeKey, id);
  }
  for (const key of changedMisses) {
    if (state.missed.has(key) || state.tracker.has(key)) continue;
    const { id, scopeKey } = fromDocKey(key as QueryDocKey);
    manager.forgetInstance(scopeKey, id);
  }
};

/** What a retired document or miss left cached in `state`, forgotten. */
const forgetRetired = (
  state: TrackedGraphState,
  retirement: Retirement,
  changedMisses: ReadonlySet<string>,
): void => {
  forgetRetiredFromManager(state.manager, state, retirement, changedMisses);
};

/**
 * Walks `docKey` again under every selector the tracker holds for it, as
 * the refresh does a dirty document, and releases the attributions this
 * evaluation's walks did not make again (`GraphRecorders.fresh`). A
 * schema document's record is attributed by the closure assembly rather
 * than by a walk, so it is released by the assembly's own account of a
 * version's dropped refs, never here. Returns how many selectors it walked
 * the document under, each one root evaluation.
 */
const rewalkDocument = (
  space: string,
  manager: EngineObjectManager,
  state: TrackedGraphState,
  docKey: QueryDocKey,
  recorders: GraphRecorders,
  sharedMemo: SchemaMemo,
  stats: QueryTraversalStats,
  retirement: Retirement,
  changedMisses: Set<string>,
): number => {
  const selectors = [...state.tracker.values(docKey)];
  // The document's walks attribute under each of its records, and under
  // the document's own key what a walk reached outside any record of it.
  const referrers = [
    docKey,
    ...selectors.map((selector) => trackedRecordKey(docKey, selector)),
  ];
  const previous = new Map(
    referrers.map((referrer) => [
      referrer,
      new Set(state.tracksOf.get(referrer)),
    ]),
  );
  state.tracker.delete(docKey);
  // The re-walk below re-records the still-live misses and crossings;
  // those from the previous walks no longer stand, so a link edited away
  // retires its miss, or its crossing, instead of leaving a stale wake.
  for (const referrer of referrers) {
    releaseReferrer(missesView(state), referrer, changedMisses);
    releaseReferrer(crossingsView(state), referrer);
  }
  const { id, scope, scopeKey } = fromDocKey(docKey);
  for (const selector of selectors) {
    evaluateTrackedDocument(
      space,
      manager,
      { id, scope, scopeKey },
      selector,
      state.tracker,
      recorders.miss,
      recorders.crossing,
      sharedMemo,
      stats,
      undefined,
      recorders.tracked,
    );
  }
  // A selector the re-walk found covered by another record of the
  // document, as one walked after a wider selector the walk re-added is,
  // was not recorded again. What kept its record is kept covered by the
  // covering record instead, as a covered root or link is, so that it is
  // walked on its own when that record goes.
  for (const selector of selectors) {
    const covering = state.tracker.hasValue(docKey, selector)
      ? undefined
      : coveringSelector(state.tracker, docKey, selector);
    if (covering === undefined) continue;
    const entry = trackedRecordKey(docKey, selector);
    for (const index of [state.trackedBy, state.coveredBy]) {
      for (const referrer of [...index.get(entry) ?? []]) {
        recorders.tracked(docKey, covering, referrer, "covered");
        state.tracksOf.get(referrer)?.delete(entry);
        dropAttribution(state, entry, referrer, retirement);
      }
    }
  }
  for (const [referrer, entries] of previous) {
    const restored = recorders.fresh.get(referrer);
    for (const entry of entries) {
      if (restored?.has(entry)) continue;
      state.tracksOf.get(referrer)?.delete(entry);
      dropAttribution(state, entry, referrer, retirement);
    }
  }
  return selectors.length;
};

/**
 * The documents `retirement` retired that `space` delivers and that the
 * pass did not admit again. A link into another space records its target
 * under that space's key, which this space never delivers
 * (`snapshotForDocKey`), and that key names the same document as a key of
 * this space would, so a retired foreign key is not a retraction of
 * anything delivered. A document retired and then reached again in the
 * same pass, as a schema document is when the document that kept it goes
 * and one that still refers to it is delivered after, is tracked at the
 * end and delivered, not retracted: what the pass reports is the graph as
 * it stands when the pass is done.
 */
const retiredInSpace = (
  space: string,
  state: TrackedGraphState,
  retirement: Retirement,
): ReadonlySet<QueryDocKey> => {
  const removed = new Set<QueryDocKey>();
  for (const key of retirement.retired) {
    if (key.startsWith(`${space}/`) && !state.tracker.has(key)) {
      removed.add(key);
    }
  }
  return removed;
};

/** The selector of every record the tracker holds of `docKey`, by key. */
const recordsOf = (
  state: TrackedGraphState,
  docKey: QueryDocKey,
): Map<string, SchemaPathSelector> =>
  new Map(
    [...state.tracker.values(docKey)].map((selector) => [
      trackedRecordKey(docKey, selector),
      selector,
    ]),
  );

/**
 * The records whose walks `referrer`, a key that is not a root's, stands
 * for, by key: the record it names, or every record of the document a
 * closure key or a document's own key names. A record the tracker no
 * longer holds walks nothing, so it stands for nothing.
 */
const recordsOfReferrer = (
  state: TrackedGraphState,
  referrer: string,
): Map<string, SchemaPathSelector> => {
  const records = recordsOf(state, referrerDocKey(referrer));
  return !referrer.startsWith(CLOSURE_REFERRER_PREFIX) &&
      referrer.includes("\0")
    ? new Map([...records].filter(([record]) => record === referrer))
    : records;
};

/**
 * One record on `searchBackForRoot()`'s path, and how far the search has
 * read what attributes it: the referrers not yet read, and the records the
 * referrer it is reading stands for.
 */
type SearchFrame = {
  entry: string;
  referrers: Iterator<string>;
  records: readonly (readonly [string, SchemaPathSelector])[];
  next: number;
};

/** The referrers that attribute `entry`, walked and covered alike. */
function* referrersOfEntry(
  state: TrackedAttribution,
  entry: string,
): Generator<string, void, undefined> {
  yield* state.trackedBy.get(entry) ?? [];
  yield* state.coveredBy.get(entry) ?? [];
}

/**
 * Helper for `sweepSuspects()`, which searches back from `suspect` through
 * what attributes it, referrer by referrer, for a root or a record in
 * `reachable`. Returns `undefined` once it reaches one, having added to
 * `reachable` the records on its way back to `suspect`, and otherwise every
 * record it visited, with its selector: a closed set of records nothing
 * reaches. `selector` is the suspect's own. The search
 * is depth first, so a record with many referrers costs the one it follows
 * back to a root rather than all of them.
 */
const searchBackForRoot = (
  state: TrackedGraphState,
  suspect: string,
  selector: SchemaPathSelector,
  reachable: Set<string>,
  stats: QueryTraversalStats,
): Map<string, SchemaPathSelector> | undefined => {
  const seen = new Map<string, SchemaPathSelector>();
  // The records from `suspect` to the one being read, each attributed by a
  // referrer standing for the record after it, so a root reached from the
  // last one proves every one of them reachable.
  const path: SearchFrame[] = [];
  // Puts `entry` on the path, and returns whether it is a root itself: a
  // record nothing attributes counts as one.
  const enter = (entry: string, entrySelector: SchemaPathSelector): boolean => {
    seen.set(entry, entrySelector);
    stats.sweepVisits++;
    path.push({
      entry,
      referrers: referrersOfEntry(state, entry),
      records: [],
      next: 0,
    });
    return !state.trackedBy.has(entry) && !state.coveredBy.has(entry);
  };
  let rooted = enter(suspect, selector);
  while (!rooted && path.length > 0) {
    const frame = path[path.length - 1];
    if (frame.next < frame.records.length) {
      const [record, recordSelector] = frame.records[frame.next++];
      if (reachable.has(record)) rooted = true;
      else if (!seen.has(record)) rooted = enter(record, recordSelector);
      continue;
    }
    const referrer = frame.referrers.next();
    if (referrer.done) {
      path.pop();
    } else if (referrer.value.startsWith(ROOT_REFERRER_PREFIX)) {
      rooted = true;
    } else {
      frame.records = [...recordsOfReferrer(state, referrer.value)];
      frame.next = 0;
    }
  }
  if (!rooted) return seen;
  for (const { entry } of path) reachable.add(entry);
  return undefined;
};

/**
 * Retires the suspect records no root reaches through the attribution,
 * with every record reachable only through them. Attribution alone retires
 * a record when its last referrer lets go, which two records reached only
 * through each other never do, so each record that lost an attribution and
 * kept a walker is searched for backwards (`searchBackForRoot()`): a
 * search that finds no root has found a closed set of records nothing
 * reaches, which retires together, and a document left with no record is
 * emptied.
 */
const sweepSuspects = (
  state: TrackedGraphState,
  retirement: Retirement,
  changedMisses: Set<string>,
  stats: QueryTraversalStats,
): void => {
  const reachable = new Set<string>();
  const suspects = [...retirement.suspects];
  retirement.suspects.clear();
  for (const suspect of suspects) {
    const selector = selectorOfEntry(
      state.tracker,
      entryDocKey(suspect),
      suspect,
    );
    if (reachable.has(suspect) || selector === undefined) continue;
    const seen = searchBackForRoot(state, suspect, selector, reachable, stats);
    if (seen === undefined) continue;
    for (const [entry, entrySelector] of seen) {
      const docKey = entryDocKey(entry);
      state.tracker.deleteValue(docKey, entrySelector);
      releaseRecord(state, entry, retirement, changedMisses);
      for (const index of [state.trackedBy, state.coveredBy]) {
        for (const referrer of index.get(entry) ?? []) {
          state.tracksOf.get(referrer)?.delete(entry);
        }
        index.delete(entry);
      }
      if (!state.tracker.has(docKey)) retirement.emptied.add(docKey);
    }
  }
};

/**
 * Settles `retirement`: retires the orphaned records, releasing what each
 * one's walk reached, walks again the referrers a retired record left
 * uncovered, retires the documents those walks gave no record back, and
 * last checks the suspects for a cycle nothing reaches. Returns the
 * documents walked again, whose snapshots the caller delivers.
 */
const settleRetirement = (
  space: string,
  manager: EngineObjectManager,
  state: TrackedGraphState,
  retirement: Retirement,
  recorders: GraphRecorders,
  sharedMemo: SchemaMemo,
  stats: QueryTraversalStats,
  changedMisses: Set<string>,
): Set<QueryDocKey> => {
  const touched = new Set<QueryDocKey>();
  for (;;) {
    retireOrphans(state, retirement, changedMisses);
    if (
      retirement.rewalkDocs.size === 0 && retirement.rewalkRoots.size === 0
    ) {
      retireEmptied(state, retirement, changedMisses);
      if (retirement.candidates.size > 0) continue;
      if (retirement.suspects.size === 0) break;
      sweepSuspects(state, retirement, changedMisses, stats);
      // A record the sweep retires can orphan what its walk reached, with
      // or without emptying a document.
      if (
        retirement.emptied.size === 0 && retirement.candidates.size === 0
      ) {
        break;
      }
      continue;
    }
    const docs = [...retirement.rewalkDocs];
    retirement.rewalkDocs.clear();
    const roots = [...retirement.rewalkRoots];
    retirement.rewalkRoots.clear();
    for (const docKey of docs) {
      if (!state.tracker.has(docKey)) continue;
      rewalkDocument(
        space,
        manager,
        state,
        docKey,
        recorders,
        sharedMemo,
        stats,
        retirement,
        changedMisses,
      );
      touched.add(docKey);
    }
    for (const referrer of roots) {
      const root = state.roots.get(referrer);
      if (root === undefined) continue;
      evaluateTrackedDocument(
        space,
        manager,
        root.address,
        root.selector,
        state.tracker,
        recorders.miss,
        recorders.crossing,
        sharedMemo,
        stats,
        undefined,
        recorders.tracked,
        referrer,
      );
      touched.add(root.docKey);
    }
  }
  forgetRetired(state, retirement, changedMisses);
  return touched;
};

/**
 * Helper for the incremental evaluations, which snapshots the tracked
 * documents among `touched`, assembles the schema closures the snapshots
 * need, attributes and releases the closure's records as the assembly
 * reports, settles what the releases retire, and merges the snapshots
 * into `state.entities`. A document in `dirty` is delivered whatever its
 * version, as the caller was told it changed; any other document touched
 * at the version already delivered, as one walked again for its
 * attribution alone is, is not an update. Returns the snapshots, and the
 * documents a dropped ref retired.
 */
const deliverTouched = (
  space: string,
  engine: Engine.Engine,
  manager: EngineObjectManager,
  state: TrackedGraphState,
  touched: Iterable<QueryDocKey>,
  dirty: ReadonlySet<QueryDocKey>,
  recorders: GraphRecorders,
  sharedMemo: SchemaMemo,
  stats: QueryTraversalStats,
  changedMisses: Set<string>,
): { updates: Map<QueryDocKey, EntitySnapshot>; retired: Set<QueryDocKey> } => {
  const updates = new Map<QueryDocKey, EntitySnapshot>();
  const consider = (key: QueryDocKey): void => {
    if (updates.has(key) || !state.tracker.has(key)) return;
    const snapshot = snapshotForDocKey(space, manager, state.branch, key);
    if (snapshot === null) return;
    const delivered = state.entities.get(key);
    if (
      !dirty.has(key) && delivered !== undefined &&
      delivered.seq === snapshot.seq &&
      (delivered.document === null) === (snapshot.document === null)
    ) {
      return;
    }
    updates.set(key, snapshot);
  };
  for (const key of touched) consider(key);
  const staged = assembleSchemaDocClosures(
    space,
    engine,
    manager,
    state.branch,
    state.tracker,
    updates,
    state.entities,
    state.schemaRefs,
    stats,
  );
  for (const key of staged.trackerAdds) {
    state.tracker.add(key, REJECTING_SELECTOR);
  }
  for (const [referrer, keys] of staged.closureOf) {
    const closureReferrer = closureReferrerKey(referrer);
    for (const key of keys) {
      recorders.tracked(key, REJECTING_SELECTOR, closureReferrer, "walked");
    }
  }
  const retirement = createRetirement();
  for (const { referrer, key } of staged.closureDrops) {
    const entry = trackedRecordKey(key, REJECTING_SELECTOR);
    const closureReferrer = closureReferrerKey(referrer);
    state.tracksOf.get(closureReferrer)?.delete(entry);
    dropAttribution(state, entry, closureReferrer, retirement);
  }
  // A dropped ref retires like anything else: a schema document retired
  // releases the closure it kept, and a root the record covered is walked
  // on its own.
  for (
    const key of settleRetirement(
      space,
      manager,
      state,
      retirement,
      recorders,
      sharedMemo,
      stats,
      changedMisses,
    )
  ) {
    consider(key);
  }
  for (const [key, snapshot] of staged.additions) {
    updates.set(key, snapshot);
  }
  // A snapshot taken before the settle is of a document the settle may
  // have retired: one delivered at the version just read and then left
  // with no record is a retraction, not an update.
  for (const [key, snapshot] of updates) {
    if (state.tracker.has(key)) {
      state.entities.set(key, snapshot);
    } else {
      updates.delete(key);
    }
  }
  return { updates, retired: retirement.retired };
};

/**
 * Releases the watch roots `referrers` name from `state`: what no other
 * root or link keeps retires, and a root a retired record had covered is
 * walked again on its own. Returns the snapshots of the documents walked
 * again and the documents retired.
 */
export const releaseTrackedRoots = (
  space: string,
  engine: Engine.Engine,
  state: TrackedGraphState,
  referrers: Iterable<string>,
): {
  serverSeq: number;
  updates: Map<QueryDocKey, EntitySnapshot>;
  removed: ReadonlySet<QueryDocKey>;
  changedMisses: ReadonlySet<string>;
  stats: QueryTraversalStats;
} => {
  const manager = state.manager;
  const stats = createQueryTraversalStats();
  const readCountBefore = manager.readCount;
  const changedMisses = new Set<string>();
  const recorders = recordersFor(state, changedMisses);
  const retirement = createRetirement();
  for (const referrer of referrers) {
    state.roots.delete(referrer);
    releaseTrackedReferrer(state, referrer, retirement);
  }
  // Walks within this release share a memo that ends with the evaluation.
  const sharedMemo = createSchemaMemo();
  const touched = settleRetirement(
    space,
    manager,
    state,
    retirement,
    recorders,
    sharedMemo,
    stats,
    changedMisses,
  );
  const delivered = deliverTouched(
    space,
    engine,
    manager,
    state,
    touched,
    new Set(),
    recorders,
    sharedMemo,
    stats,
    changedMisses,
  );
  for (const key of delivered.retired) retirement.retired.add(key);
  stats.managerReads = manager.readCount - readCountBefore;
  return {
    serverSeq: Engine.serverSeq(engine),
    updates: delivered.updates,
    removed: retiredInSpace(space, state, retirement),
    changedMisses,
    stats,
  };
};

/**
 * The crossings `state`'s walks recorded, in the wire form a session frame
 * carries, each keyed by target and selector so a session delivers each
 * once (`SessionState.deliveredCrossings`).
 */
export const syncCrossingsOf = (
  state: Pick<TrackedGraphState, "crossings">,
): Map<string, SyncCrossing> => {
  const crossings = new Map<string, SyncCrossing>();
  for (const [key, selectors] of state.crossings) {
    const { space, scope, id } = parseCrossingDocKey(key);
    for (const selector of selectors) {
      // The selector is target-rooted at the document's value; the wire
      // carries the path within it.
      const path = selector.path.slice(1);
      const schema = selector.schema === false || selector.schema === undefined
        ? undefined
        : selector.schema;
      const wireKey = `${key}\0${JSON.stringify(path)}\0${
        schema === undefined ? "" : internSchemaAsTaggedHashString(schema)
      }`;
      crossings.set(wireKey, {
        space,
        id,
        ...(scope === DEFAULT_SCOPE ? {} : { scope }),
        path,
        ...(schema === undefined ? {} : { schema }),
      });
    }
  }
  return crossings;
};

/**
 * The share of a query's roots that one tracked graph walks, and the
 * identity it walks them under.
 */
export type GraphQueryPartition = {
  /**
   * Scope instance whose identity walks the roots, or `undefined` for the
   * querying session's own.
   */
  instance: ScopeKey | undefined;

  /** Identity the roots, and every link followed from them, resolve under. */
  identity: ScopeKeyIdentity;

  /** The query's roots that fall to this partition, in the query's order. */
  query: GraphQuery;
};

/**
 * Helper for `partitionGraphQuery()`, which returns the scope instance whose
 * identity walks `root`: the one the root names (`entityScopeKey`), unless
 * that is `identity`'s own or names no identity, as the `space` instance
 * does.
 */
const actingInstanceOf = (
  root: GraphQueryRoot,
  identity: ScopeKeyIdentity,
): ScopeKey | undefined => {
  const named = root.entityScopeKey;
  if (named === undefined || identityOfScopeKey(named) === undefined) {
    return undefined;
  }
  const scope = scopeOfScopeKey(named);
  return canResolveScopeKey(scope, identity) &&
      resolveScopeKey(scope, identity) === named
    ? undefined
    : named;
};

/**
 * Throws where `roots` holds one that names a scope instance of an identity
 * other than `identity`, the one a graph walks its roots under, or an
 * instance of a scope other than the one the root declares. Walked under
 * `identity`, either is recorded under another instance of the document as
 * well, which then counts as walked when it was not. `partitionGraphQuery()`
 * gives a root of the first kind a graph of its own.
 */
const assertRootsWalkedUnder = (
  roots: readonly GraphQueryRoot[],
  identity: ScopeKeyIdentity,
): void => {
  for (const root of roots) {
    const named = root.entityScopeKey;
    if (named === undefined) continue;
    const declared = root.scope ?? DEFAULT_SCOPE;
    if (scopeOfScopeKey(named) !== declared) {
      throw new Error(
        `root \`${root.id}\` declares the \`${declared}\` scope and names ` +
          `an instance of the \`${scopeOfScopeKey(named)}\` scope`,
      );
    }
    if (actingInstanceOf(root, identity) !== undefined) {
      throw new Error(
        `root \`${root.id}\` names a scope instance of another identity; ` +
          "split the query with `partitionGraphQuery()` and walk each part " +
          "under its identity",
      );
    }
  }
};

/**
 * Splits `query` by the identity each of its roots is walked under, into at
 * least one partition. A root naming a scope instance (`entityScopeKey`,
 * protocol.md §2's read row) that is not `identity`'s own is walked under
 * the identity that instance belongs to, so a link followed from it resolves
 * to that identity's instances, as it does in a walk that identity's own
 * session runs. Every other root is walked under `identity`.
 *
 * A `user` instance names a principal and no session, so the walk of a root
 * naming one follows no session-scoped link.
 */
export const partitionGraphQuery = (
  query: GraphQuery,
  identity: ScopeKeyIdentity,
): GraphQueryPartition[] => {
  const partitions = new Map<ScopeKey | undefined, GraphQueryPartition>();
  for (const root of query.roots) {
    const instance = actingInstanceOf(root, identity);
    let partition = partitions.get(instance);
    if (partition === undefined) {
      partition = {
        instance,
        identity: instance === undefined
          ? identity
          : identityOfScopeKey(instance)!,
        query: { ...query, roots: [] },
      };
      partitions.set(instance, partition);
    }
    partition.query.roots.push(root);
  }
  return partitions.size === 0
    ? [{ instance: undefined, identity, query }]
    : [...partitions.values()];
};

/** What `trackGraph()` returns. */
type TrackedGraph = {
  serverSeq: number;
  state: TrackedGraphState;
  stats: QueryTraversalStats;
};

/**
 * An evaluation of a graph that `beginTrackGraph()` began: what the walks of
 * its roots record into, and what `finishTrackGraph()` assembles the graph
 * from.
 */
type TrackGraphEvaluation = ReturnType<typeof beginTrackGraph> & {
  served?: undefined;
};

/**
 * Helper for `trackGraph()` and `trackGraphInSlices()`, which begins the
 * evaluation of `query`: it returns the graph as `served` where the
 * evaluation cache holds it, and otherwise what the walks of the roots
 * record into.
 */
const beginTrackGraph = (
  space: string,
  engine: Engine.Engine,
  query: GraphQuery,
  reuse: QueryGraphReuseContext | undefined,
  options: TrackGraphOptions,
) => {
  assertRootsWalkedUnder(query.roots, {
    principal: options.principal,
    sessionId: options.sessionId,
  });
  const branch = query.branch ?? "";
  // Historical reads bypass the cache (entries are current-seq only), and
  // so does the lease-holder exemption class: an exempt evaluation judges
  // the CURRENT live lease, which is host state that can move without a
  // commit — seq rotation cannot fence it, so those evaluations are never
  // cached or served.
  const cache = options.readSeq === undefined && options.keyedSnapshots !== true
    ? options.evaluationCache
    : undefined;
  let cacheKey: string | undefined;
  let refusalProbeReads = 0;
  const currentSeq = Engine.serverSeq(engine);
  if (cache !== undefined) {
    if (cache.engine !== engine || cache.seq !== currentSeq) {
      cache.engine = engine;
      cache.seq = currentSeq;
      cache.entries.clear();
      cache.weight = 0;
      cache.rotations++;
    }
    cacheKey = `P${evaluationQueryKey(query)}`;
    const entry = cache.entries.get(cacheKey);
    let served: TrackedGraphState | null = null;
    let probeReads = 0;
    if (entry !== undefined) {
      if (entry.share.kind === "absent-residue") {
        // A residue document that is PRESENT for this identity refuses the
        // share, and the evaluation below then runs in full.
        const rewritten = cloneWithRewrittenResidue(
          engine,
          space,
          entry.state,
          entry.share.residue,
          options,
        );
        served = rewritten.state;
        probeReads = rewritten.probeReads;
        if (served === null) {
          cache.residueRefusals++;
        } else {
          cache.hitsAbsentResidue++;
        }
      } else {
        served = cloneTrackedGraphStateForIdentity(
          engine,
          entry.state,
          options,
        );
        cache.hitsPure++;
      }
    }
    if (served !== null) {
      // A hit ran no traversal, and its stats say so — but the residue
      // absence probes ARE engine reads, and they report as such.
      return {
        served: {
          serverSeq: currentSeq,
          state: served,
          stats: { ...createQueryTraversalStats(), managerReads: probeReads },
        },
      };
    }
    // A refused share's probes were still reads this call performed; the
    // full evaluation below reports them alongside its own.
    refusalProbeReads = probeReads;
    cache.misses++;
  }
  const managerKey = options.readSeq === undefined
    ? `${branch}\0${options.principal ?? ""}\0${options.sessionId ?? ""}`
    : `${branch}\0${options.readSeq}\0${options.principal ?? ""}\0${
      options.sessionId ?? ""
    }`;
  let manager = reuse?.managers?.get(managerKey);
  if (manager === undefined) {
    manager = new EngineObjectManager(
      engine,
      branch,
      options.principal,
      options.sessionId,
      options.readSeq,
    );
    reuse?.managers?.set(managerKey, manager);
  }
  const schemaTracker = new MapSetStringToPathSelectors(true);
  const missState = {
    missed: new MapSetStringToPathSelectors(true),
    missedBy: new Map<string, Set<string>>(),
    missesOf: new Map<string, Set<string>>(),
    crossings: new MapSetStringToPathSelectors(true),
    crossedBy: new Map<string, Set<string>>(),
    crossingsOf: new Map<string, Set<string>>(),
    trackedBy: new Map<string, Set<string>>(),
    coveredBy: new Map<string, Set<string>>(),
    tracksOf: new Map<string, Set<string>>(),
    roots: new Map<string, TrackedRoot>(),
  };
  const sharedMemo = createSchemaMemo();
  const stats = createQueryTraversalStats();
  const readCountBefore = manager.readCount;
  const tracked = trackedRecorderFor(missState);
  const walk = new GraphQueryWalk({
    manager,
    space: space as MemorySpace,
    schemaTracker,
    onMissedDoc: attributedRecorderFor(missesView(missState)),
    onCrossing: attributedRecorderFor(crossingsView(missState)),
    onTrackedDoc: tracked,
    identity: identityOf(manager),
    memo: sharedMemo,
    stats,
  });

  validateSelectorSchemaRefs(space, manager, branch, query.roots);

  return {
    branch,
    seq: currentSeq,
    cache,
    cacheKey,
    refusalProbeReads,
    readCountBefore,
    manager,
    schemaTracker,
    missState,
    stats,
    tracked,
    walk,
  };
};

/**
 * Helper for `trackGraph()` and `trackGraphInSlices()`, which records `root`
 * as a root of `evaluation`'s graph, and returns what a walk of it visits. A
 * root whose document is absent is recorded as tracked, and has nothing to
 * visit.
 */
const enterTrackedRoot = (
  space: string,
  { manager, missState, schemaTracker, tracked }: TrackGraphEvaluation,
  root: GraphQueryRoot,
) => {
  const selector = toDocumentSelector(root.selector);
  const rootScope = root.scope ?? DEFAULT_SCOPE;
  // A root naming an explicit instance (protocol.md §2's read row —
  // lease-holder only, admission enforced at the server layer) reads
  // and tracks THAT instance. A link the walk follows from it resolves
  // under the manager's identity.
  const loaded = manager.load({
    id: root.id,
    scope: rootScope,
    ...(root.entityScopeKey === undefined
      ? {}
      : { scopeKey: root.entityScopeKey }),
    type: "application/json",
  });
  const rootKey = rootDocKey(space, root, identityOf(manager));
  const referrer = rootReferrerKey(rootKey, selector);
  missState.roots.set(referrer, {
    docKey: rootKey,
    address: {
      id: root.id,
      scope: rootScope,
      ...(root.entityScopeKey === undefined
        ? {}
        : { scopeKey: root.entityScopeKey }),
    },
    selector,
  });
  if (loaded === null) {
    schemaTracker.add(rootKey, selector);
    tracked(rootKey, selector, referrer, "walked");
    return undefined;
  }
  return { loaded, selector, rootKey, referrer };
};

/**
 * Helper for `trackGraph()` and `trackGraphInSlices()`, which assembles the
 * graph of `evaluation` once every root is walked, and keeps it in the
 * evaluation cache where it may be shared.
 */
const finishTrackGraph = (
  space: string,
  engine: Engine.Engine,
  {
    branch,
    seq,
    cache,
    cacheKey,
    refusalProbeReads,
    readCountBefore,
    manager,
    schemaTracker,
    missState,
    stats,
    tracked,
  }: TrackGraphEvaluation,
): TrackedGraph => {
  const entities = entitiesFromTracker(space, schemaTracker, manager, branch);
  const schemaRefs: SchemaRefScans = new Map();
  const staged = assembleSchemaDocClosures(
    space,
    engine,
    manager,
    branch,
    schemaTracker,
    entities,
    // A graph's first assembly has nothing established to stop at.
    new Map(),
    schemaRefs,
    stats,
  );
  for (const key of staged.trackerAdds) {
    schemaTracker.add(key, REJECTING_SELECTOR);
  }
  for (const [referrer, keys] of staged.closureOf) {
    const closureReferrer = closureReferrerKey(referrer);
    for (const key of keys) {
      tracked(key, REJECTING_SELECTOR, closureReferrer, "walked");
    }
  }
  for (const [key, snapshot] of staged.additions) {
    entities.set(key, snapshot);
  }

  stats.managerReads = manager.readCount - readCountBefore +
    refusalProbeReads;

  const state: TrackedGraphState = {
    branch,
    tracker: schemaTracker,
    ...missState,
    entities,
    manager,
    schemaRefs,
  };
  if (
    cache !== undefined && cacheKey !== undefined &&
    // An entry is of the sequence its walk began at. A walk run in slices
    // can end after a commit, and has then read documents on both sides of
    // it.
    cache.engine === engine && cache.seq === seq &&
    Engine.serverSeq(engine) === seq &&
    cache.entries.size < EVALUATION_CACHE_MAX_ENTRIES &&
    state.entities.size <= cache.maxEntryWeight
  ) {
    // A walk that left a link unfollowed for want of a session reached
    // less than a walk under another identity would, whatever its keys say.
    const share: StateScopeClass = stats.unresolvedLinkScopes > 0
      ? { kind: "tainted" }
      : classifyStateScope(state);
    if (share.kind !== "tainted") {
      // The cache keeps its own clone: the state returned below belongs to
      // the caller's session, whose refreshes and extensions mutate it.
      const weight = state.entities.size;
      const previous = cache.entries.get(cacheKey);
      cache.entries.set(cacheKey, {
        state: cloneTrackedGraphState(engine, state),
        share,
        weight,
      });
      cache.weight += weight - (previous?.weight ?? 0);
    }
  }
  return {
    serverSeq: Engine.serverSeq(engine),
    state,
    stats,
  };
};

/**
 * Walks `query`'s roots under the identity `options` names, and returns the
 * graph tracking what they reach. Every link a walk follows resolves under
 * that identity, so a caller holding roots that name another identity's
 * scope instance splits the query first (`partitionGraphQuery()`); a root
 * naming one is refused.
 */
export const trackGraph = (
  space: string,
  engine: Engine.Engine,
  query: GraphQuery,
  reuse?: QueryGraphReuseContext,
  options: TrackGraphOptions = {},
): TrackedGraph => {
  const evaluation = beginTrackGraph(space, engine, query, reuse, options);
  if (evaluation.served !== undefined) return evaluation.served;
  const { manager, stats, walk } = evaluation;
  for (const root of query.roots) {
    chargeRootVisit(root, manager, stats, () => {
      const visit = enterTrackedRoot(space, evaluation, root);
      if (visit !== undefined) {
        walk.visit(visit.loaded, visit.selector, visit.rootKey, visit.referrer);
      }
    });
  }
  return finishTrackGraph(space, engine, evaluation);
};

/**
 * Like `trackGraph()`, except that it runs the walks of the roots in slices:
 * it yields wherever `pause()` returns `true` as a walk hands a position
 * over (`GraphQueryWalk.visitInSlices()`), and continues from there when
 * resumed.
 *
 * The walk reads each document as it stands when the walk reaches it. A
 * commit that lands while the walk waits to be resumed therefore leaves the
 * graph holding documents read on both sides of it: `serverSeq` is then
 * later than the engine's sequence was when the walk began, and the caller
 * brings the graph up to date with `refreshTrackedGraph()` over what the
 * commit wrote. Such a graph is not kept in the evaluation cache.
 *
 * The scan of each walked document for the schema documents it names, which
 * the assembly of the graph needs, runs in slices as well; the assembly
 * itself, which reads the schema documents, runs in one piece.
 *
 * A caller that gives the evaluation up part way discards it; nothing of it
 * has reached `reuse` but the documents its manager read.
 */
export function* trackGraphInSlices(
  space: string,
  engine: Engine.Engine,
  query: GraphQuery,
  pause: TraversalPause,
  reuse?: QueryGraphReuseContext,
  options: TrackGraphOptions = {},
): Generator<void, TrackedGraph, void> {
  const evaluation = beginTrackGraph(space, engine, query, reuse, options);
  if (evaluation.served !== undefined) return evaluation.served;
  const { manager, stats, walk } = evaluation;
  for (const root of query.roots) {
    yield* chargeRootVisitInSlices(root, manager, stats, () => {
      const visit = enterTrackedRoot(space, evaluation, root);
      return visit === undefined ? undefined : walk.visitInSlices(
        visit.loaded,
        visit.selector,
        pause,
        visit.rootKey,
        visit.referrer,
      );
    });
  }
  yield* scanSchemaRefsInSlices(
    space,
    manager,
    evaluation.branch,
    evaluation.schemaTracker.keys(),
    undefined,
    stats,
    pause,
  );
  return finishTrackGraph(space, engine, evaluation);
}

export const extendTrackedGraph = (
  space: string,
  engine: Engine.Engine,
  state: TrackedGraphState,
  query: GraphQuery,
): {
  serverSeq: number;
  updates: Map<QueryDocKey, EntitySnapshot>;
  stats: QueryTraversalStats;
} => {
  const manager = state.manager;
  assertRootsWalkedUnder(query.roots, identityOf(manager));
  const stats = createQueryTraversalStats();
  const readCountBefore = manager.readCount;
  const touched = new Set<QueryDocKey>();
  const changedMisses = new Set<string>();
  const recorders = recordersFor(state, changedMisses);
  // Walks within this extension share one memo for the evaluation. The
  // graph keeps none between walks: an entry holds the walked value of its
  // subtree, so a memo kept for the session's life would grow with everything
  // the session ever watched, while the tracker's coverage already skips what
  // an earlier walk recorded.
  const sharedMemo = createSchemaMemo();

  const loaded = manager.captureLoads(() => {
    validateSelectorSchemaRefs(space, manager, state.branch, query.roots);
    for (const root of query.roots) {
      chargeRootVisit(root, manager, stats, () => {
        const selector = toDocumentSelector(root.selector);
        const rootScope = root.scope ?? DEFAULT_SCOPE;
        const rootKey = rootDocKey(space, root, identityOf(manager));
        const referrer = rootReferrerKey(rootKey, selector);
        const address = {
          id: root.id,
          scope: rootScope,
          ...(root.entityScopeKey === undefined
            ? {}
            : { scopeKey: root.entityScopeKey }),
        };
        state.roots.set(referrer, { docKey: rootKey, address, selector });
        touched.add(rootKey);
        evaluateTrackedDocument(
          space,
          manager,
          address,
          selector,
          state.tracker,
          recorders.miss,
          recorders.crossing,
          sharedMemo,
          stats,
          undefined,
          recorders.tracked,
          referrer,
        );
      });
    }
  });
  for (const address of loaded) {
    touched.add(`${space}/${address.scopeKey}/${address.id}`);
  }

  // Assembly validates before anything commits to `state.entities`; the
  // caller stages the whole graph state (`stageTrackedGraphState`), which
  // covers the tracker mutations the traversal above already made.
  const { updates } = deliverTouched(
    space,
    engine,
    manager,
    state,
    touched,
    touched,
    recorders,
    sharedMemo,
    stats,
    changedMisses,
  );

  stats.managerReads = manager.readCount - readCountBefore;

  return {
    serverSeq: Engine.serverSeq(engine),
    updates,
    stats,
  };
};

/**
 * Like `extendTrackedGraph()`, except that it runs the walks of the added
 * roots, and the scan of what they touched for schema refs, in slices: it
 * yields wherever `pause()` returns `true`, and continues from there when
 * resumed. As with `trackGraphInSlices()`, a commit that lands while it
 * waits leaves `state` holding documents read on both sides of it, for the
 * caller to bring up to date with `refreshTrackedGraph()`.
 *
 * `state` is the caller's own until the extension ends, a clone or a staged
 * state of the graph a session holds, since the walks record into it as
 * they go and one given up part way leaves it half extended.
 */
export function* extendTrackedGraphInSlices(
  space: string,
  engine: Engine.Engine,
  state: TrackedGraphState,
  query: GraphQuery,
  pause: TraversalPause,
): Generator<void, ReturnType<typeof extendTrackedGraph>, void> {
  const manager = state.manager;
  assertRootsWalkedUnder(query.roots, identityOf(manager));
  const stats = createQueryTraversalStats();
  const readCountBefore = manager.readCount;
  const touched = new Set<QueryDocKey>();
  const changedMisses = new Set<string>();
  const recorders = recordersFor(state, changedMisses);
  const sharedMemo = createSchemaMemo();

  const capture = manager.beginLoadCapture();
  let loaded: ReturnType<typeof capture.end>;
  try {
    validateSelectorSchemaRefs(space, manager, state.branch, query.roots);
    for (const root of query.roots) {
      yield* chargeRootVisitInSlices(root, manager, stats, () => {
        const selector = toDocumentSelector(root.selector);
        const rootScope = root.scope ?? DEFAULT_SCOPE;
        const rootKey = rootDocKey(space, root, identityOf(manager));
        const referrer = rootReferrerKey(rootKey, selector);
        const address = {
          id: root.id,
          scope: rootScope,
          ...(root.entityScopeKey === undefined
            ? {}
            : { scopeKey: root.entityScopeKey }),
        };
        state.roots.set(referrer, { docKey: rootKey, address, selector });
        touched.add(rootKey);
        return visitTrackedRootInSlices(
          space,
          manager,
          address,
          selector,
          state.tracker,
          recorders,
          sharedMemo,
          stats,
          referrer,
          pause,
        );
      });
    }
  } finally {
    loaded = capture.end();
  }
  for (const address of loaded) {
    touched.add(`${space}/${address.scopeKey}/${address.id}`);
  }
  yield* scanSchemaRefsInSlices(
    space,
    manager,
    state.branch,
    touched,
    state.schemaRefs,
    stats,
    pause,
  );

  const { updates } = deliverTouched(
    space,
    engine,
    manager,
    state,
    touched,
    touched,
    recorders,
    sharedMemo,
    stats,
    changedMisses,
  );

  stats.managerReads = manager.readCount - readCountBefore;

  return {
    serverSeq: Engine.serverSeq(engine),
    updates,
    stats,
  };
}

/**
 * Helper for `extendTrackedGraphInSlices()`, which records the root at
 * `address` as `evaluateTrackedDocument()` records one, and returns the walk
 * of its document in slices, or `undefined` where the document is absent
 * and there is nothing to walk.
 */
const visitTrackedRootInSlices = (
  space: string,
  manager: EngineObjectManager,
  address: { id: string; scope?: CellScope; scopeKey?: ScopeKey },
  selector: SchemaPathSelector,
  schemaTracker: MapSetStringToPathSelectors,
  recorders: GraphRecorders,
  sharedMemo: SchemaMemo,
  stats: QueryTraversalStats,
  referrer: string,
  pause: TraversalPause,
): Generator<void, void, void> | undefined => {
  const docKey: QueryDocKey = address.scopeKey !== undefined
    ? `${space}/${address.scopeKey}/${address.id}`
    : toDocKey(
      space,
      address.id,
      address.scope ?? DEFAULT_SCOPE,
      identityOf(manager),
    );
  const loaded = manager.load(address);
  if (loaded === null || loaded.value === undefined) {
    const interned = internPathSelector(selector);
    schemaTracker.add(docKey, interned);
    recorders.tracked(docKey, interned, referrer, "walked");
    return undefined;
  }
  return new GraphQueryWalk({
    manager,
    space: space as MemorySpace,
    schemaTracker,
    onMissedDoc: recorders.miss,
    onCrossing: recorders.crossing,
    onTrackedDoc: recorders.tracked,
    identity: identityOf(manager),
    memo: sharedMemo,
    stats,
  }).visitInSlices(loaded, selector, pause, docKey, referrer);
};

export const isGraphQueryCoveredByState = (
  space: string,
  state: TrackedGraphState,
  query: GraphQuery,
): boolean =>
  query.roots.every((root) => {
    const selector = toDocumentSelector(root.selector);
    const rootKey = rootDocKey(space, root, identityOf(state.manager));
    return schemaTrackerCoversSelector(state.tracker, rootKey, selector);
  });

export const queryGraph = (
  space: string,
  engine: Engine.Engine,
  query: GraphQuery,
  reuse?: QueryGraphReuseContext,
  options: TrackGraphOptions = {},
): {
  serverSeq: number;
  entities: EntitySnapshot[];

  /** What the evaluation cost. Carried out so the server can attribute a
   * slow `graph.query` to a root; it is not part of the wire result, and
   * the caller drops it before responding. */
  stats: QueryTraversalStats;
} => {
  const tracked = trackGraph(space, engine, query, reuse, {
    ...options,
    readSeq: query.atSeq,
  });
  const entities = options.keyedSnapshots === true
    ? [...tracked.state.entities.entries()].map(([key, snapshot]) => ({
      ...snapshot,
      scopeKey: fromDocKey(key as QueryDocKey).scopeKey,
    }))
    : [...tracked.state.entities.values()];
  return {
    serverSeq: tracked.serverSeq,
    stats: tracked.stats,
    entities: entities
      .toSorted((left, right) => left.id.localeCompare(right.id)),
  };
};

// The refresh's own phase rows (`memory/refresh/walk/<phase>` on the
// health route's timing stats, beside the server's `memory/refresh/phase/*`
// rows): one row per phase of one graph's incremental re-evaluation, so a
// slow pass can be read as "the closure scan" or "the re-walk" rather than
// as one number. Recorded whether or not the logger prints.
const refreshTiming = getLogger("memory", { enabled: false });

/**
 * The phase clock of one graph's incremental re-evaluation. `enter(name)`
 * closes the phase in progress, if any, and opens `name`; `close()` closes
 * the phase in progress and records the whole as `total`. The
 * evaluation closes the clock in a `finally`, so one that throws still
 * records the phase it was in and its total — an expensive failure is the
 * one most worth attributing, and it is skipped and requeued by its caller
 * rather than surfaced anywhere else.
 */
const walkPhaseClock = (detail: () => string): {
  enter(name: string): void;
  close(): void;
} => {
  const startedAt = performance.now();
  let phaseAt = startedAt;
  let current: string | undefined;
  const record = (name: string, now: number) =>
    refreshTiming.time(phaseAt, now, "memory", "refresh", "walk", name);
  return {
    enter(name) {
      const now = performance.now();
      if (current !== undefined) record(current, now);
      current = name;
      phaseAt = now;
    },
    close() {
      const now = performance.now();
      if (current !== undefined) record(current, now);
      refreshTiming.timeDetailed(
        detail,
        startedAt,
        now,
        "memory",
        "refresh",
        "walk",
        "total",
      );
    },
  };
};

export const refreshTrackedGraph = (
  space: string,
  engine: Engine.Engine,
  state: TrackedGraphState,
  dirtyIds: ReadonlySet<string>,
): {
  serverSeq: number;
  updates: Map<QueryDocKey, EntitySnapshot>;

  /** The documents that left the graph: a re-walk no longer reached them
   * and nothing else did. Already gone from `state.entities`. */
  removed: ReadonlySet<QueryDocKey>;

  changedMisses: ReadonlySet<string>;
  stats: QueryTraversalStats;
} | null => {
  const affectedDocs = new Map<QueryDocKey, Set<SchemaPathSelector>>();
  // Dirty docs the query had MISSED, kept apart from the tracked ones:
  // their re-evaluation routes a still-absent outcome back into the miss
  // set (never the tracker, whose entries reach the wire).
  const affectedMisses = new Map<QueryDocKey, Set<SchemaPathSelector>>();
  const identity = identityOf(state.manager);
  let outcome = "failed";
  let rootEvaluations = 0;
  let updateCount = 0;
  let reads = 0;
  let walked: EngineObjectManager | undefined;
  let readCountBefore = 0;
  const phases = walkPhaseClock(() =>
    JSON.stringify({
      space,
      identity,
      dirty: dirtyIds.size,
      affected: [...affectedDocs.keys()],
      missed: [...affectedMisses.keys()],
      rootEvaluations,
      updates: updateCount,
      reads,
      outcome,
    })
  );
  try {
    phases.enter("select");
    for (const dirtyId of dirtyIds) {
      // Dirtiness arrives keyed by scope INSTANCE (M4, stage F): the dirty
      // key's scope_key segment IS the tracked doc key's middle segment, so
      // the affected-tracker lookup is a direct join — no session-identity
      // re-resolution, and another principal's instance simply never
      // matches this state's tracker.
      const { id, scopeKey } = fromDirtyKey(dirtyId);
      // The graph's own cache lets go of every dirty document, tracked or
      // not: one that changed while nothing reached it is read at its stored
      // version when a root added later does, and the walks below take every
      // present document the cache still holds from it. A dirty key names
      // one instance, and the cache holds an instance under that same key,
      // whether the graph's identity resolves to it or a root named it.
      state.manager.forgetInstance(scopeKey, id);
      const key: QueryDocKey = `${space}/${scopeKey}/${id}`;
      const selectors = state.tracker.get(key);
      if (selectors !== undefined && selectors.size > 0) {
        affectedDocs.set(key, new Set(selectors));
      }
      // A dirty doc the query's walks MISSED (read as absent) re-fires the
      // query exactly like a tracked one: this is the arrival half of the
      // dead-end read contract — the write that creates the document is the
      // event that heals every read that dead-ended on it. Without this, a
      // first-hydration miss on a quiet space starves for the session's
      // life (OW45 arm B).
      const missedSelectors = state.missed.get(key);
      if (missedSelectors !== undefined && missedSelectors.size > 0) {
        affectedMisses.set(key, new Set(missedSelectors));
      }
    }
    if (affectedDocs.size === 0 && affectedMisses.size === 0) {
      outcome = "untouched";
      return null;
    }
    phases.enter("rewalk");

    // The walks take from the graph's cache the present documents it still
    // holds, none of which is dirty, so of everything a changed document
    // links to they read from the engine what changed with it, what no walk
    // reached before, and what was absent. The cache takes what they read
    // once the refresh has succeeded.
    const manager = walked = new EngineObjectManager(
      engine,
      state.branch,
      state.manager.principal,
      state.manager.sessionId,
      undefined,
      state.manager,
    );
    const sharedMemo = createSchemaMemo();
    const stats = createQueryTraversalStats();
    readCountBefore = manager.readCount;

    const changedMisses = new Set<string>();
    const recorders = recordersFor(state, changedMisses);
    const retirement = createRetirement();
    for (const key of affectedDocs.keys()) {
      rootEvaluations += rewalkDocument(
        space,
        manager,
        state,
        key,
        recorders,
        sharedMemo,
        stats,
        retirement,
        changedMisses,
      );
    }
    phases.enter("misses");
    // Re-evaluate the dirtied misses. A BORN target is visited — it enters
    // the tracker (and the update assembly below delivers it) — and its
    // miss retires; a still-absent one keeps its miss and attributions
    // untouched (the throwaway sink swallows the absent re-registration:
    // a miss never migrates into the tracker, whose entries reach the
    // wire).
    const stillAbsent = new MapSetStringToPathSelectors(true);
    for (const [key, selectors] of affectedMisses) {
      const { id, scope, scopeKey } = fromDocKey(key);
      for (const selector of selectors) {
        rootEvaluations++;
        evaluateTrackedDocument(
          space,
          manager,
          { id, scope, scopeKey },
          selector,
          state.tracker,
          recorders.miss,
          recorders.crossing,
          sharedMemo,
          stats,
          stillAbsent,
          recorders.tracked,
        );
      }
      // Retirement is decided by THIS evaluation's own outcome — the
      // throwaway sink received the key iff the doc was still absent. The
      // tracker is no witness here: the same key can be an absent watch
      // ROOT whose re-evaluation just re-added its seq-0 marker, and
      // retiring the miss on that would lose the link-derived selector's
      // closure when the doc is finally born.
      if (!stillAbsent.has(key)) {
        // Born: the referrers whose links dead-ended on it are what keep
        // its record now, as they would had the walk found it.
        for (const referrer of state.missedBy.get(key) ?? []) {
          for (const selector of selectors) {
            recorders.tracked(key, selector, referrer, "walked");
          }
        }
        retireAttributed(missesView(state), key, changedMisses);
      }
    }

    phases.enter("retire");
    const touched = new Set<QueryDocKey>(affectedDocs.keys());
    for (const key of affectedMisses.keys()) touched.add(key);
    for (
      const key of settleRetirement(
        space,
        manager,
        state,
        retirement,
        recorders,
        sharedMemo,
        stats,
        changedMisses,
      )
    ) {
      touched.add(key);
    }

    // What the walks read from the engine is delivered unless the graph
    // holds that version of it already. A document they took from the cache
    // is one an earlier pass read, and delivered then.
    phases.enter("loaded");
    for (const address of manager.loadedAddresses()) {
      const key: QueryDocKey = `${space}/${address.scopeKey}/${address.id}`;
      const previous = state.entities.get(key);
      const detail = manager.detail({
        id: address.id,
        scope: address.scope,
        scopeKey: address.scopeKey,
      });
      if (previous !== undefined && detail?.seq === previous.seq) {
        continue;
      }
      touched.add(key);
    }
    // Only the closures the updated documents reach are walked, and the
    // walk stops at schema documents this state already established, so a
    // refresh reads no closure document an earlier pass delivered. A throw
    // here can leave this graph's tracker partially advanced; the caller
    // marks the session for a full re-evaluation, which re-diffs everything
    // on the next successful pass rather than trusting increments computed
    // over the failure.
    phases.enter("closure");
    const dirty = new Set<QueryDocKey>(affectedDocs.keys());
    for (const key of affectedMisses.keys()) dirty.add(key);
    const delivered = deliverTouched(
      space,
      engine,
      manager,
      state,
      touched,
      dirty,
      recorders,
      sharedMemo,
      stats,
      changedMisses,
    );
    phases.enter("merge");
    for (const key of delivered.retired) retirement.retired.add(key);
    state.manager.mergeFrom(manager);
    forgetRetiredFromManager(state.manager, state, retirement, changedMisses);

    stats.managerReads = manager.readCount - readCountBefore;
    updateCount = delivered.updates.size;
    outcome = "refreshed";

    return {
      serverSeq: Engine.serverSeq(engine),
      updates: delivered.updates,
      removed: retiredInSpace(space, state, retirement),
      changedMisses,
      stats,
    };
  } finally {
    reads = (walked?.readCount ?? readCountBefore) - readCountBefore;
    phases.close();
  }
};

const evaluateTrackedDocument = (
  space: string,
  manager: EngineObjectManager,
  address: { id: string; scope?: CellScope; scopeKey?: ScopeKey },
  selector: SchemaPathSelector,
  schemaTracker: MapSetStringToPathSelectors,
  onMissedDoc: (
    missKey: string,
    selector: SchemaPathSelector,
    referrerKey: string | undefined,
  ) => void,
  onCrossing: (
    crossingKey: string,
    selector: SchemaPathSelector,
    referrerKey: string | undefined,
  ) => void,
  sharedMemo: SchemaMemo,
  stats: QueryTraversalStats,
  // Where an ABSENT document's selector lands. A watch ROOT records in
  // the tracker — absence is delivered as the seq-0 marker entity — while
  // a re-evaluated MISS must NOT migrate into the delivered set: a
  // dirtied-but-still-absent target (a creation and deletion coalesced
  // into one batch, say) keeps waiting for a real arrival, so its
  // caller passes a sink the wire never sees.
  absentSink: MapSetStringToPathSelectors = schemaTracker,
  // The tracker attribution recorder, and the referrer the document's own
  // record attributes to: a root's root key, or nothing for a document
  // walked again whose record is already attributed.
  onTrackedDoc?: TrackedRecorder,
  referrer?: string,
): void => {
  const docKey: QueryDocKey = address.scopeKey !== undefined
    ? `${space}/${address.scopeKey}/${address.id}`
    : toDocKey(
      space,
      address.id,
      address.scope ?? DEFAULT_SCOPE,
      identityOf(manager),
    );
  const startedAt = performance.now();
  const readsBefore = manager.readCount;
  let outcome = "failed";
  try {
    const loaded = manager.load(address);
    if (loaded === null || loaded.value === undefined) {
      const interned = internPathSelector(selector);
      absentSink.add(docKey, interned);
      if (absentSink === schemaTracker) {
        onTrackedDoc?.(docKey, interned, referrer, "walked");
      }
      outcome = "absent";
      return;
    }
    // A fresh walk per document, so each starts with an empty pointer-cycle
    // tracker while sharing the query's reach and its memoized schema results.
    const walk = new GraphQueryWalk({
      manager,
      space: space as MemorySpace,
      schemaTracker,
      onMissedDoc,
      onCrossing,
      onTrackedDoc,
      identity: identityOf(manager),
      memo: sharedMemo,
      stats,
    });
    walk.visit(loaded, selector, docKey, referrer);
    outcome = "present";
  } finally {
    refreshTiming.timeDetailed(
      () =>
        JSON.stringify({
          doc: docKey,
          path: selector.path,
          schema: hashSchema(selector.schema),
          reads: manager.readCount - readsBefore,
          outcome,
        }),
      startedAt,
      "memory",
      "query",
      "root",
    );
  }
};

export const toDocKey = (
  space: string,
  id: string,
  scope: CellScope = DEFAULT_SCOPE,
  identity: ScopeKeyIdentity,
): QueryDocKey => schemaTrackerKey(space, id, scope, identity);

/** The parts of a query doc key, by the key, up to the newest 100,000 keys. */
const parsedDocKeys = new LRUCache<QueryDocKey, {
  space: string;
  id: string;
  scope: CellScope;
  scopeKey: ScopeKey;
}>({ capacity: 100_000 });

export const fromDocKey = (key: QueryDocKey): {
  space: string;
  id: string;
  scope: CellScope;
  scopeKey: ScopeKey;
} => {
  // A session's refresh parses every key its graphs hold, and the keys are
  // the same from one refresh to the next, so the parse is kept by key.
  const parsed = parsedDocKeys.get(key);
  if (parsed !== undefined) return parsed;
  const result = parseDocKey(key);
  parsedDocKeys.put(key, result);
  return result;
};

const parseDocKey = (key: QueryDocKey): {
  space: string;
  id: string;
  scope: CellScope;
  scopeKey: ScopeKey;
} => {
  // The SPACE (a did) and the scope-key segment (its parts are
  // encodeURIComponent-encoded) never contain "/", so the first two
  // separators are exact and everything after them is the ID — which CAN
  // contain "/" (module-derived handler ids, `data:` ids). The scope
  // NAME is recovered from the instance key because readers resolve rows
  // by (scope, session identity) as before. The instance key itself is
  // returned too: the M4/M1 paths (stage F) address rows by exact
  // instance rather than re-resolving from the session.
  const [space, scopeKey, ...rest] = key.split("/");
  if (rest.length > 0 && isScopeKey(scopeKey)) {
    return {
      space,
      scope: scopeOfScopeKey(scopeKey),
      scopeKey,
      id: rest.join("/"),
    };
  }
  throw new Error(`invalid memory v2 query doc key: ${key}`);
};

/**
 * Wake/sync dirty keys are per scope INSTANCE (scopes.md §7 M4, stage F):
 * `${scope_key}\0${id}`, the same shared vocabulary storage rows and
 * query doc keys use. Dirtiness and delivery both key by scope_key, so a
 * commit to one principal's instance touches only the sessions tracking
 * THAT instance (protocol.md §3) — the scope-NAME form collapsed every
 * principal's instances onto one key, quadratic waste once one server
 * hosts every instance. At cardinality 1 per session the re-keyed form
 * partitions exactly as the name form did (key-vocabulary.md §2).
 */
// Relocated to the shared browser-safe vocabulary surface (v2.ts, beside
// resolveScopeKey) so client-bundled modules can key with it; re-exported
// here for this module's existing importers.
export { toDirtyKey } from "../v2.ts";

export const fromDirtyKey = (
  key: string,
): { id: string; scopeKey: ScopeKey; scope: CellScope } => {
  const separator = key.indexOf("\0");
  if (separator > 0) {
    const scopeKey = key.slice(0, separator);
    if (isScopeKey(scopeKey)) {
      return {
        scopeKey,
        scope: scopeOfScopeKey(scopeKey),
        id: key.slice(separator + 1),
      };
    }
  }
  throw new Error(`invalid memory v2 dirty key: ${key}`);
};
