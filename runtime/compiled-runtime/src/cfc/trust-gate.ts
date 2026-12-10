/**
 * CFC §8.12.8 four-component row-label header helpers, `DeclaredPolicyRatchet`
 * monotonicity gate, and Two-Stage `TrustGate` exchange & boundary memoizer
 * (`SplitCfcEngine`).
 *
 * Stage 1 (`observeSlot`) evaluates value-intrinsic rules and emits viewer-
 * portable `TrustGate(I, C, homePolicyId)` CNF alternatives at source slot read
 * before multi-input joins drop value-bound evidence. Stage 2 (`checkBoundary`)
 * resolves `TrustGate` alternatives, boundary/grant rules, §8.9.1.2 verifier
 * trust fallbacks, and §8.10.2.1 attempted-write validation against
 * `@commonfabric/runner/cfc`.
 */

import { CFC_ATOM_TYPE, type CfcAtom, cfcAtom } from "@commonfabric/api/cfc";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import {
  isObjectNotArray,
  isObjectOrArray,
} from "@commonfabric/js-values/types";
import type { MemorySpace } from "@commonfabric/memory/interface";
import {
  admitsRulesOfKind,
  type AtomPattern,
  type AtomPatternBindings,
  type CfcConfClause,
  type CfcGrantResolver,
  type CfcGrantResolverQuery,
  type CfcOrClause,
  type CfcTrustConfig,
  clauseAlternatives,
  collectDeclaredMonotonicityViolations,
  createTrustResolver,
  evaluateExchangeRules,
  type ExchangeEvalContext,
  instantiateAtomPattern,
  isOrClause,
  matchAtomPattern,
  matchAtomPatternAgainstAtoms,
  normalizeClause,
  type PolicyRecord,
  type PolicySnapshot,
  type TrustResolver,
} from "@commonfabric/runner/cfc";
import { defaultDisplayCeiling } from "@commonfabric/runner/cfc/default-display-ceiling";
import {
  atomsOutsideCeiling,
  clauseBearsReadFailedMarker,
} from "@commonfabric/runner/cfc/observation";
import { utf8Compare } from "@commonfabric/text/utf8";

import type {
  ConfClassId,
  IntegRecordId,
  RelationId,
  RelationSchema,
  RowLabelHeader,
  SeqNo,
  SlotId,
  TupleSlotMeta,
  WorkCounters,
} from "../types.ts";
import {
  ConfClassInterner,
  type InternedConfClause,
  isTrustGateAlternative,
  PUBLIC_CONF_ID,
  type TrustGateAlternative,
} from "./conf-interner.ts";
import {
  EMPTY_INTEG_ID,
  IntegRecordTable,
  type LiveWitnessContext,
  ValueWitnessRegistry,
} from "./integ-record.ts";

/** Boundary sink classes governed by Stage 2 (§18.4 and write/egress gates). */
export type BoundarySinkClass =
  | "display"
  | "remote_load"
  | "text_integrity"
  | "write"
  | "network"
  | "agent"
  | "storage";

/** Field role distinguishing routing metadata from payload content (§8.10.5). */
export type FieldRole = "routing" | "content";

/** Boundary profile evaluated by Stage 2 (`checkBoundary`). */
export interface BoundaryProfile {
  /** Stable identifier for Stage 2 memoization across evaluations. */
  readonly boundaryProfileId: string;

  /** Sink class minted as `BoundaryContext("sinkClass", sinkClass)`. */
  readonly sinkClass: BoundarySinkClass;

  /** Optional concrete sink name minted as `BoundaryContext("sink", sinkName)`. */
  readonly sinkName?: string;

  /** Optional §8.10.5 field role (`"routing"` vs. `"content"`). */
  readonly fieldRole?: FieldRole;

  /**
   * Maximum confidentiality ceiling permitted at this boundary (`undefined` for
   * ungated boundaries; `PUBLIC_CONF_ID` for public-only).
   */
  readonly ceilingConfId: ConfClassId | undefined;

  /** Optional required writer/input integrity floor atoms. */
  readonly requiredIntegAtoms?: readonly CfcAtom[];
}

/** Single-use or standing grant record managed by {@link SingleUseGrantLedger}. */
export interface SingleUseGrantEntry {
  readonly grantId: string;
  readonly kind: string;
  readonly owner: string;
  readonly resource: CfcAtom;
  readonly audience: readonly CfcAtom[];
  readonly space?: string;
  readonly grantedAt?: number;
  readonly expiresAtSec?: number;
  readonly sourceIntentId?: string;
  readonly singleUse?: boolean;
  revoked?: boolean;
  consumed?: boolean;
}

/** Value-scoped integrity discharge bound to a `valueRef` (never cached). */
export interface ValueRefDischarge {
  readonly valueRef: string;
  readonly atom: CfcAtom;
  readonly valueDigest?: string;
  readonly singleUse?: boolean;
  consumed?: boolean;
}

/** Viewer/actor security context passed to Stage 2 boundary checks. */
export interface ActorContext {
  /** Acting principal DID (`undefined` for anonymous/unauthenticated reads). */
  readonly viewerPrincipal: string | undefined;

  /** Optional role identifiers held by the acting viewer. */
  readonly roles?: readonly string[];

  /** Pre-built trust resolver (`createTrustResolver`); takes precedence over `trustConfig`. */
  readonly trustResolver?: TrustResolver;

  /** Frozen deployment trust config used when `trustResolver` is omitted. */
  readonly trustConfig?: CfcTrustConfig;

  /**
   * Whether the caller trusts fine-grained `TypedSSA` flow precision (§8.9.1.2).
   * When `false`, falls back conservatively to joining transaction-consumed reads.
   */
  readonly trustsFlowPrecisionVerifier: boolean;

  /** Viewer identity/membership cache epoch. */
  readonly viewerEpoch: number;

  /** Policy snapshot cache epoch. */
  readonly policyEpoch: number;

  /** Grant/revocation cache epoch. */
  readonly grantEpoch: number;

  /** Coarse evaluation timestamp in epoch seconds (`>= 1 s` grid). */
  readonly nowSec: number;

  /** Joined confidentiality of all transaction-consumed reads (for §8.9.1.2 fallback). */
  readonly txConsumedConfId?: ConfClassId;

  /** Per-read confidentiality IDs joined on §8.9.1.2 fallback when `trustsFlowPrecisionVerifier === false`. */
  readonly txConsumedReadConfIds?: readonly ConfClassId[];

  /** Optional external grant resolver for `policyState` exchange guards. */
  readonly grantResolver?: CfcGrantResolver;

  /** Whether this site may consume single-use grants (`"consuming"` vs. `"observing"`). */
  readonly grantConsumption?: "consuming" | "observing";

  /** Optional in-memory single-use grant ledger for boundary evaluation. */
  readonly singleUseGrants?: SingleUseGrantLedger;

  /** Optional `valueRef`-scoped discharges (never cached in Stage 2). */
  readonly valueRefDischarges?: readonly ValueRefDischarge[];
}

/** Stage 1 input describing one slot read against a §8.12.8 row header. */
export interface ObserveSlotInput {
  readonly header: RowLabelHeader;
  readonly slot: TupleSlotMeta;
  readonly containerIterateConfId?: ConfClassId;
  readonly entityKey?: string;
}

/** Result returned by Stage 1 (`observeSlot`). */
export interface ObserveSlotResult {
  readonly rawConfId: ConfClassId;
  readonly exchangedConfId: ConfClassId;
  readonly derivedIntegId: IntegRecordId;
  readonly validUntilSec: number;
  readonly cacheHit: boolean;
}

/** Stage 2 input evaluating `(exchangedConfId, derivedIntegId)` at a boundary. */
export interface BoundaryCheckInput {
  readonly exchangedConfId: ConfClassId;
  readonly derivedIntegId: IntegRecordId;
  readonly boundary: BoundaryProfile;
  readonly actorContext: ActorContext;
  readonly liveContext?: LiveWitnessContext;
  readonly valueRef?: string;
}

/** Result returned by Stage 2 (`checkBoundary`). */
export interface BoundaryCheckResult {
  readonly permitted: boolean;
  readonly validUntilSec: number;
  readonly effectiveConfId: ConfClassId;
  readonly cacheHit: boolean;
  readonly consumedSingleUseGrant: boolean;
  readonly usedValueRefDischarge: boolean;
  readonly reason?: string;
}

/** Single attempted write validated by `verifyCommitAttempt` (CFC §8.10.2.1). */
export interface AttemptedWriteSpec {
  readonly relation: RelationSchema;
  readonly slotId?: SlotId;
  readonly writtenConfId: ConfClassId;
  readonly writtenIntegId: IntegRecordId;
  readonly targetMaxConfId?: ConfClassId;
  readonly requiredIntegFloor?: readonly string[];
  readonly isNoOp?: boolean;
  readonly entityKey?: string;
  readonly currentSlotWriteSeq?: SeqNo;
  readonly boundaryProfileId?: string;
  readonly fieldRole?: FieldRole;
}

/** Batch of attempted writes validated atomically under §8.10.2.1. */
export interface CommitAttemptInput {
  readonly actorContext: ActorContext;
  readonly pcConfId?: ConfClassId;
  readonly pcIntegId?: IntegRecordId;
  readonly writes: readonly AttemptedWriteSpec[];
}

/** Per-write verdict produced by `verifyCommitAttempt`. */
export interface CommitAttemptWriteVerdict {
  readonly relationId: RelationId;
  readonly slotId?: SlotId;
  readonly permitted: boolean;
  readonly effectiveConfId: ConfClassId;
  readonly effectiveIntegId: IntegRecordId;
  readonly isNoOp: boolean;
  readonly reason?: string;
}

/** Aggregate commit verification result returned by `verifyCommitAttempt`. */
export interface CommitAttemptResult {
  readonly permitted: boolean;
  readonly verdicts: readonly CommitAttemptWriteVerdict[];
  readonly refusedReasons: readonly string[];
}

/** Inputs checked by `DeclaredPolicyRatchet.checkUpdate()`. */
export interface DeclaredMonotonicityCheckInput {
  readonly space?: MemorySpace;
  readonly docId?: string;
  readonly storedDeclaredConfId: ConfClassId;
  readonly proposedDeclaredConfId: ConfClassId;
  readonly storedDeclaredIntegId: IntegRecordId;
  readonly proposedDeclaredIntegId: IntegRecordId;
  readonly exemption?: {
    readonly space: MemorySpace;
    readonly id: string;
    readonly path: readonly string[];
    readonly clauseDigest: string;
  };
}

/** Monotonicity verification result returned by `DeclaredPolicyRatchet`. */
export interface DeclaredMonotonicityResult {
  readonly allowed: boolean;
  readonly violations: readonly string[];
}

/** Configuration options for {@link SplitCfcEngine}. */
export interface SplitCfcEngineOptions {
  readonly confInterner?: ConfClassInterner;
  readonly integTable?: IntegRecordTable;
  readonly witnessRegistry?: ValueWitnessRegistry;
  readonly policySnapshot?: PolicySnapshot;
  readonly modulePolicyResolver?: ExchangeEvalContext["modulePolicyResolver"];
}

interface Stage2FastEntry {
  readonly viewerPrincipal: string;
  readonly rolesKey: string;
  readonly viewerEpoch: number;
  readonly policyEpoch: number;
  readonly grantEpoch: number;
  readonly grantLedgerId: number;
  readonly grantLedgerRevision: number;
  readonly grantResolverId: number;
  readonly trustSourceId: number;
  readonly derivedIntegId: IntegRecordId;
  readonly ceilingKey: string;
  readonly permitted: boolean;
  readonly validUntilSec: number;
}

/** Formats `roles` into a canonical sorted cache key (`""` when empty). */
function canonicalRolesKey(roles: readonly string[] | undefined): string {
  if (roles === undefined || roles.length === 0) return "";
  if (roles.length === 1) return roles[0];
  const sorted = [...roles].sort(utf8Compare);
  let out = sorted[0];
  for (let i = 1; i < sorted.length; i++) {
    if (sorted[i] !== sorted[i - 1]) {
      out += `\x1f${sorted[i]}`;
    }
  }
  return out;
}

const DEFAULT_RATCHET_SPACE: MemorySpace = "did:key:compiled-runtime";
const DEFAULT_RATCHET_DOC = "of:compiled-row";

/**
 * Recognizes the canonical `{ type: Concept, uri }` integrity guard (CFC
 * §4.4.5), returning `{ uri: undefined }` fail-closed for malformed Concept
 * patterns and `undefined` for non-Concept patterns.
 */
function parseConceptGuard(
  pattern: unknown,
): { readonly uri: string | undefined } | undefined {
  if (
    !isObjectNotArray(pattern) ||
    (pattern as { type?: unknown }).type !== CFC_ATOM_TYPE.Concept
  ) {
    return undefined;
  }
  const uri = (pattern as { uri?: unknown }).uri;
  if (
    Object.keys(pattern).length !== 2 ||
    typeof uri !== "string" ||
    uri.length === 0
  ) {
    return { uri: undefined };
  }
  return { uri };
}

/**
 * Constructs a §8.12.8 four-component `RowLabelHeader`, defaulting absent
 * components to `0` (`PUBLIC_CONF_ID` / `EMPTY_INTEG_ID`).
 */
export function createRowLabelHeader(
  partial: Partial<RowLabelHeader> = {},
): RowLabelHeader {
  return {
    declaredConfId: partial.declaredConfId ?? PUBLIC_CONF_ID,
    declaredIntegId: partial.declaredIntegId ?? EMPTY_INTEG_ID,
    derivedConfId: partial.derivedConfId ?? PUBLIC_CONF_ID,
    derivedIntegId: partial.derivedIntegId ?? EMPTY_INTEG_ID,
    shapeConfId: partial.shapeConfId ?? PUBLIC_CONF_ID,
    linkCarriedConfId: partial.linkCarriedConfId ?? PUBLIC_CONF_ID,
  };
}

/**
 * Computes effective read confidentiality for a slot under §8.12.8:
 * `declaredConfId ⊔ slotConfId ⊔ shapeConfId ⊔ containerIterateConfId ⊔ linkCarriedConfId`.
 */
export function effectiveReadConf(
  interner: ConfClassInterner,
  header: RowLabelHeader,
  slotConfId: ConfClassId = PUBLIC_CONF_ID,
  containerIterateConfId: ConfClassId = PUBLIC_CONF_ID,
  counters?: WorkCounters,
): ConfClassId {
  let acc = interner.joinConf(header.declaredConfId, slotConfId, counters);
  acc = interner.joinConf(acc, header.shapeConfId, counters);
  acc = interner.joinConf(acc, containerIterateConfId, counters);
  return interner.joinConf(acc, header.linkCarriedConfId, counters);
}

/**
 * Computes effective derived integrity under §8.12.8, returning only
 * `slotIntegId` (or `header.derivedIntegId` when omitted) and **never**
 * unioning `header.declaredIntegId` into `derivedIntegId`.
 */
export function effectiveDerivedInteg(
  header: RowLabelHeader,
  slotIntegId?: IntegRecordId,
): IntegRecordId {
  return slotIntegId ?? header.derivedIntegId;
}

/**
 * Validates monotonic updates to the `declared` label component (CFC §8.12.1 /
 * §8.12.8) via `@commonfabric/runner/cfc`.
 */
export class DeclaredPolicyRatchet {
  readonly #confInterner: ConfClassInterner;
  readonly #integTable: IntegRecordTable;

  /** Constructs an instance backed by `confInterner` and `integTable`. */
  constructor(
    confInterner: ConfClassInterner,
    integTable: IntegRecordTable,
  ) {
    this.#confInterner = confInterner;
    this.#integTable = integTable;
  }

  //
  // Instance members
  //

  /**
   * Checks whether updating stored `(declaredConfId, declaredIntegId)` to
   * proposed `(declaredConfId, declaredIntegId)` satisfies §8.12.1 monotonicity:
   * confidentiality may only strengthen (`clauseSubsumes`) unless covered by a
   * §8.12.7 route 2b exemption, and integrity claims may only shrink.
   */
  checkUpdate(
    input: DeclaredMonotonicityCheckInput,
  ): DeclaredMonotonicityResult {
    const storedConf = this.#confInterner.clausesOf(
      input.storedDeclaredConfId,
    ) as CfcConfClause[];
    const proposedConf = this.#confInterner.clausesOf(
      input.proposedDeclaredConfId,
    ) as CfcConfClause[];
    const storedInteg = [
      ...this.#integTable.atomsOf(input.storedDeclaredIntegId),
    ];
    const proposedInteg = [
      ...this.#integTable.atomsOf(input.proposedDeclaredIntegId),
    ];
    const space = input.space ?? DEFAULT_RATCHET_SPACE;
    const docId = input.docId ?? DEFAULT_RATCHET_DOC;
    const violations = collectDeclaredMonotonicityViolations({
      space,
      docId,
      storedEntries: [{
        path: [],
        origin: "declared",
        label: {
          confidentiality: storedConf,
          integrity: storedInteg,
        },
      }],
      proposedEntries: [{
        path: [],
        origin: "declared",
        label: {
          confidentiality: proposedConf,
          integrity: proposedInteg,
        },
      }],
      ...(input.exemption !== undefined ? { exemption: input.exemption } : {}),
    });
    return { allowed: violations.length === 0, violations };
  }
}

/**
 * In-memory grant ledger implementing `CfcGrantResolver` with atomic single-use
 * consumption semantics (design §2.2 / CFC §6.5.1-.2).
 */
export class SingleUseGrantLedger {
  static #nextLedgerId = 1;

  readonly #ledgerId = SingleUseGrantLedger.#nextLedgerId++;
  readonly #grants: SingleUseGrantEntry[] = [];
  #revision = 0;

  //
  // Instance members
  //

  /** Unique numeric identifier distinguishing this ledger in Stage 2 caches. */
  get ledgerId(): number {
    return this.#ledgerId;
  }

  /** Monotonic mutation revision incremented on `add`, `revoke`, and consumption. */
  get revision(): number {
    return this.#revision;
  }

  /** Registers a grant record in this ledger. */
  add(entry: SingleUseGrantEntry): void {
    this.#grants.push(entry);
    this.#revision += 1;
  }

  /** Marks `grantId` revoked so subsequent queries fail closed. */
  revoke(grantId: string): boolean {
    const grant = this.#grants.find((item) => item.grantId === grantId);
    if (grant === undefined) return false;
    if (grant.revoked !== true) {
      grant.revoked = true;
      this.#revision += 1;
    }
    return true;
  }

  /** Marks a staged single-use grant consumed and bumps the ledger revision. */
  markConsumed(grant: SingleUseGrantEntry): void {
    if (grant.consumed !== true) {
      grant.consumed = true;
      this.#revision += 1;
    }
  }

  /** Returns `true` if `grantId` has been consumed. */
  isConsumed(grantId: string): boolean {
    const grant = this.#grants.find((item) => item.grantId === grantId);
    return grant?.consumed === true;
  }

  /**
   * Builds a `CfcGrantResolver` bound to `nowSec` and `consumption`, calling
   * `onSingleUseConsumed` when a single-use grant resolves in `"consuming"`
   * context (or staging matched single-use grants in `options.stagedGrants`
   * until the enclosing boundary decision commits).
   */
  createResolver(
    nowSec: number,
    consumption: "consuming" | "observing",
    onSingleUseConsumed?: (grant: SingleUseGrantEntry) => void,
    options?: {
      readonly stagedGrants?: Set<SingleUseGrantEntry>;
    },
  ): CfcGrantResolver {
    return (query: CfcGrantResolverQuery): readonly CfcAtom[] => {
      const owner = query.fields.owner;
      const resource = query.fields.resource;
      if (typeof owner !== "string" || owner.length === 0) {
        return [];
      }
      if (resource === undefined) {
        return [];
      }
      const space = query.fields.space ?? owner;
      if (typeof space !== "string" || space !== owner) {
        return [];
      }
      const effectiveConsumption = query.consumption ?? consumption;
      const facts: CfcAtom[] = [];
      for (const grant of this.#grants) {
        if (grant.kind !== query.kind) continue;
        if (grant.owner !== owner) continue;
        const grantSpace = grant.space ?? grant.owner;
        if (grantSpace !== space) continue;
        if (!deepEqual(grant.resource, resource)) {
          continue;
        }
        if (grant.revoked === true) continue;
        if (
          grant.expiresAtSec !== undefined && nowSec >= grant.expiresAtSec
        ) {
          continue;
        }
        if (grant.singleUse === true) {
          if (effectiveConsumption !== "consuming") {
            continue;
          }
          if (
            grant.consumed === true ||
            options?.stagedGrants?.has(grant) === true
          ) {
            continue;
          }
          if (options?.stagedGrants !== undefined) {
            options.stagedGrants.add(grant);
          } else {
            this.markConsumed(grant);
            onSingleUseConsumed?.(grant);
          }
        }
        for (const audienceEntry of grant.audience) {
          facts.push({
            kind: grant.kind,
            space: grantSpace,
            owner: grant.owner,
            resource: grant.resource,
            audience: audienceEntry,
            grantedAt: grant.grantedAt ?? nowSec,
            ...(grant.expiresAtSec !== undefined
              ? { expiresAt: grant.expiresAtSec }
              : {}),
            ...(grant.sourceIntentId !== undefined
              ? { sourceIntentId: grant.sourceIntentId }
              : {}),
            ...(grant.singleUse === true ? { singleUse: true } : {}),
          });
        }
      }
      return facts;
    };
  }
}

/**
 * Helper computing policy-ref home clauses for referenced records in Stage 1,
 * matching `exchange-eval.ts` `policyRefHomeClauses`.
 */
function policyRefHomeClauses(
  record: PolicyRecord,
  confidentiality: readonly InternedConfClause[],
): ReadonlySet<number> {
  const homes = new Set<number>();
  if (record.digest.length === 0) return homes;
  for (let index = 0; index < confidentiality.length; index++) {
    for (
      const alt of clauseAlternatives(confidentiality[index] as CfcConfClause)
    ) {
      if (!isObjectNotArray(alt)) continue;
      if (
        (alt.type === CFC_ATOM_TYPE.Policy ||
          alt.type === CFC_ATOM_TYPE.Context) &&
        alt.name === record.id &&
        alt.hash === record.digest &&
        ((typeof alt.subject === "string" && alt.subject.length > 0) ||
          (isObjectNotArray(alt.subject) &&
            typeof alt.subject.digestOf === "string"))
      ) {
        homes.add(index);
        break;
      }
    }
  }
  return homes;
}

/** Helper matching `rule.preCondition?.confidentiality` side conditions in Stage 1. */
function extendConfidentialityConditions(
  initial: AtomPatternBindings,
  patterns: readonly AtomPattern[],
  pool: readonly CfcAtom[],
): AtomPatternBindings[] {
  let envs: AtomPatternBindings[] = [initial];
  for (const pattern of patterns) {
    const next: AtomPatternBindings[] = [];
    for (const env of envs) {
      for (
        const extended of matchAtomPatternAgainstAtoms(pattern, pool, env)
      ) {
        if (!next.some((existing) => deepEqual(existing, extended))) {
          next.push(extended);
        }
      }
    }
    if (next.length === 0) return [];
    envs = next;
  }
  return envs;
}

/** Extracts earliest `Expires` timestamp across clauses (`Infinity` if none). */
function earliestExpiresInClauses(clauses: readonly CfcConfClause[]): number {
  let minSec = Infinity;
  for (const clause of clauses) {
    for (const alt of clauseAlternatives(clause)) {
      if (
        isObjectNotArray(alt) &&
        Object.keys(alt).length === 2 &&
        alt.type === CFC_ATOM_TYPE.Expires &&
        typeof alt.timestamp === "number" &&
        Number.isFinite(alt.timestamp) &&
        alt.timestamp < minSec
      ) {
        minSec = alt.timestamp;
      }
    }
  }
  return minSec;
}

/** Checks whether any all-`Expires` clause in `clauses` is already expired at `nowSec`. */
function hasExpiredClauseAt(
  clauses: readonly CfcConfClause[],
  nowSec: number,
): boolean {
  for (const clause of clauses) {
    const alts = clauseAlternatives(clause);
    if (alts.length === 0) return true;
    let allExpires = true;
    let maxTs = -Infinity;
    for (const alt of alts) {
      if (
        isObjectNotArray(alt) &&
        Object.keys(alt).length === 2 &&
        alt.type === CFC_ATOM_TYPE.Expires &&
        typeof alt.timestamp === "number" &&
        Number.isFinite(alt.timestamp)
      ) {
        if (alt.timestamp > maxTs) maxTs = alt.timestamp;
      } else {
        allExpires = false;
        break;
      }
    }
    if (allExpires && nowSec > maxTs) {
      return true;
    }
  }
  return false;
}

/**
 * Two-stage split CFC engine backing `@commonfabric/compiled-runtime`.
 *
 * - Stage 1 (`observeSlot`) evaluates location-scoped value-intrinsic exchange
 *   rules and emits `TrustGate(I, C, homePolicyId)` CNF alternatives before
 *   multi-input joins lose slot-local integrity.
 * - Stage 2 (`checkBoundary`) resolves `TrustGate`s, non-value-intrinsic
 *   exchange rules, §8.9.1.2 verifier-trust fallbacks, and §8.10.2.1 attempted
 *   writes with `O(1)` boundary memoization (excluding single-use grants and
 *   `valueRef` discharges).
 */
export class SplitCfcEngine {
  readonly #confInterner: ConfClassInterner;
  readonly #integTable: IntegRecordTable;
  readonly #witnessRegistry: ValueWitnessRegistry;
  readonly #ratchet: DeclaredPolicyRatchet;
  readonly #modulePolicyResolver?: ExchangeEvalContext["modulePolicyResolver"];
  #policySnapshot: PolicySnapshot | undefined;
  readonly #trustResolverCache = new WeakMap<CfcTrustConfig, TrustResolver>();
  readonly #objectCacheIds = new WeakMap<object, number>();
  #nextObjectCacheId = 1;
  readonly #stage1Cache = new Map<string, ConfClassId>();
  readonly #boundaryNumericIds = new Map<string, number>();
  readonly #stage2FastCache = new Map<
    ConfClassId,
    Map<number, Stage2FastEntry>
  >();
  readonly #stage2MultiCache = new Map<string, Stage2FastEntry>();

  /** Constructs a split CFC engine backed by `@commonfabric/runner/cfc`. */
  constructor(options: SplitCfcEngineOptions = {}) {
    this.#witnessRegistry = options.witnessRegistry ??
      new ValueWitnessRegistry();
    this.#confInterner = options.confInterner ?? new ConfClassInterner();
    this.#integTable = options.integTable ??
      new IntegRecordTable(this.#witnessRegistry);
    this.#ratchet = new DeclaredPolicyRatchet(
      this.#confInterner,
      this.#integTable,
    );
    this.#policySnapshot = options.policySnapshot;
    this.#modulePolicyResolver = options.modulePolicyResolver;
  }

  //
  // Instance members
  //

  /** Confidentiality CNF interner owned by this engine. */
  get confInterner(): ConfClassInterner {
    return this.#confInterner;
  }

  /** Integrity record table owned by this engine. */
  get integTable(): IntegRecordTable {
    return this.#integTable;
  }

  /** Value-witness sequence registry owned by this engine. */
  get witnessRegistry(): ValueWitnessRegistry {
    return this.#witnessRegistry;
  }

  /** §8.12.1 declared-policy monotonicity ratchet. */
  get ratchet(): DeclaredPolicyRatchet {
    return this.#ratchet;
  }

  /** Active policy snapshot used by Stage 1 and Stage 2 exchange evaluation. */
  get policySnapshot(): PolicySnapshot | undefined {
    return this.#policySnapshot;
  }

  /** Replaces the active policy snapshot and invalidates Stage 1/2 caches. */
  setPolicySnapshot(snapshot: PolicySnapshot | undefined): void {
    this.#policySnapshot = snapshot;
    this.clearCaches();
  }

  /** Clears Stage 1 and Stage 2 memoization tables. */
  clearCaches(): void {
    this.#stage1Cache.clear();
    this.#stage2FastCache.clear();
    this.#stage2MultiCache.clear();
  }

  /**
   * Builds a §18.4 display boundary profile for `viewerPrincipal` using
   * `defaultDisplayCeiling()` from `@commonfabric/runner/cfc/default-display-ceiling`
   * (or `PUBLIC_CONF_ID` when anonymous or when `fieldRole === "routing"`).
   */
  createDisplayBoundaryProfile(
    viewerPrincipal: string | undefined,
    sinkClass: "display" | "remote_load" | "text_integrity" = "display",
    fieldRole: FieldRole = "content",
  ): BoundaryProfile {
    let ceilingConfId: ConfClassId = PUBLIC_CONF_ID;
    if (viewerPrincipal !== undefined && fieldRole !== "routing") {
      const defaults = defaultDisplayCeiling(viewerPrincipal);
      ceilingConfId = this.#confInterner.intern(defaults.atoms, undefined, {
        boundaryCeilingOnly: true,
      });
    }
    return {
      boundaryProfileId: `display:${sinkClass}:${fieldRole}:${
        viewerPrincipal ?? "anon"
      }:${ceilingConfId}`,
      sinkClass,
      sinkName: "render",
      fieldRole,
      ceilingConfId,
    };
  }

  /**
   * Stage 1 (`observeSlot`): reads a slot's §8.12.8 effective confidentiality and
   * *only* its `derived` integrity (never `declaredIntegId`), evaluates
   * location-scoped value-intrinsic rules, and emits `TrustGate(I, C, homePolicyId)`
   * alternatives for viewer-relative concept guards before Tier-1 IVM joins.
   */
  observeSlot(
    input: ObserveSlotInput,
    counters?: WorkCounters,
  ): ObserveSlotResult {
    const rawConfId = effectiveReadConf(
      this.#confInterner,
      input.header,
      input.slot.confId,
      input.containerIterateConfId ?? PUBLIC_CONF_ID,
      counters,
    );
    const derivedIntegId = effectiveDerivedInteg(
      input.header,
      input.slot.integId,
    );
    const liveContext: LiveWitnessContext | undefined =
      input.entityKey !== undefined
        ? {
          entityKey: input.entityKey,
          slotId: input.slot.slotId,
          currentSlotWriteSeq: input.slot.lastSlotWriteSeq,
          witnessRegistry: this.#witnessRegistry,
        }
        : undefined;
    const liveIntegAtoms = this.#integTable.atomsOf(
      derivedIntegId,
      liveContext,
    );
    const liveIntegId = liveContext === undefined ||
        this.#integTable.recordOf(derivedIntegId).valueBound.length === 0
      ? derivedIntegId
      : this.#integTable.internAtoms(liveIntegAtoms);
    if (rawConfId === PUBLIC_CONF_ID) {
      return {
        rawConfId,
        exchangedConfId: PUBLIC_CONF_ID,
        derivedIntegId: liveIntegId,
        validUntilSec: this.#slotValidUntil(
          PUBLIC_CONF_ID,
          input.slot.expiryEpochSec,
        ),
        cacheHit: true,
      };
    }
    const cacheKey = `${rawConfId}:${liveIntegId}`;
    const cached = this.#stage1Cache.get(cacheKey);
    if (cached !== undefined) {
      return {
        rawConfId,
        exchangedConfId: cached,
        derivedIntegId: liveIntegId,
        validUntilSec: this.#slotValidUntil(cached, input.slot.expiryEpochSec),
        cacheHit: true,
      };
    }
    if (counters !== undefined) {
      counters.cfcChecks += 1;
    }
    const rawClauses = this.#confInterner.clausesOf(rawConfId);
    let currentClauses: readonly InternedConfClause[] = rawClauses;
    if (this.#policySnapshot !== undefined) {
      const intrinsicResult = evaluateExchangeRules(
        {
          confidentiality: [...(rawClauses as readonly CfcConfClause[])],
          integrity: [...liveIntegAtoms],
        },
        this.#policySnapshot,
        {
          admitsRule: admitsRulesOfKind("value-intrinsic"),
          modulePolicyResolver: this.#modulePolicyResolver,
        },
      );
      if (
        !intrinsicResult.exhausted &&
        intrinsicResult.resolutionFailures.length === 0
      ) {
        currentClauses = (intrinsicResult.label.confidentiality ??
          []) as readonly InternedConfClause[];
      }
      currentClauses = this.#emitTrustGateAlternatives(
        currentClauses,
        liveIntegAtoms,
        this.#policySnapshot,
      );
    }
    const exchangedConfId = this.#confInterner.intern(currentClauses);
    this.#stage1Cache.set(cacheKey, exchangedConfId);
    return {
      rawConfId,
      exchangedConfId,
      derivedIntegId: liveIntegId,
      validUntilSec: this.#slotValidUntil(
        exchangedConfId,
        input.slot.expiryEpochSec,
      ),
      cacheHit: false,
    };
  }

  /**
   * Stage 2 (`checkBoundary`): checks `(exchangedConfId, derivedIntegId)` at
   * a display, write, or sink boundary with `O(1)` memoization (never caching
   * single-use grants, `valueRef` discharges, or untrusted-verifier fallbacks).
   */
  checkBoundary(
    input: BoundaryCheckInput,
    counters?: WorkCounters,
  ): BoundaryCheckResult {
    const { boundary, actorContext } = input;
    let effectiveConfId = input.exchangedConfId;

    // CFC §8.9.1.2: when the fine-grained SSA flow verifier is untrusted, fall
    // back conservatively by joining all transaction-consumed read labels.
    if (!actorContext.trustsFlowPrecisionVerifier) {
      const hasFallbackInput = actorContext.txConsumedConfId !== undefined ||
        actorContext.txConsumedReadConfIds !== undefined;
      if (!hasFallbackInput) {
        if (counters !== undefined) {
          counters.cfcChecks += 1;
        }
        return {
          permitted: false,
          validUntilSec: -1,
          effectiveConfId,
          cacheHit: false,
          consumedSingleUseGrant: false,
          usedValueRefDischarge: false,
          reason:
            "untrusted flow-precision verifier (§8.9.1.2) with no transaction read set",
        };
      }
      if (actorContext.txConsumedConfId !== undefined) {
        effectiveConfId = this.#confInterner.joinConf(
          effectiveConfId,
          actorContext.txConsumedConfId,
          counters,
        );
      }
      for (const readConfId of actorContext.txConsumedReadConfIds ?? []) {
        effectiveConfId = this.#confInterner.joinConf(
          effectiveConfId,
          readConfId,
          counters,
        );
      }
    }

    const canUseMemo = actorContext.trustsFlowPrecisionVerifier &&
      (actorContext.valueRefDischarges?.length ?? 0) === 0 &&
      actorContext.grantConsumption !== "consuming" &&
      input.liveContext === undefined;

    const boundaryNumId = this.#boundaryNumericId(boundary.boundaryProfileId);
    const viewerPrincipalKey = actorContext.viewerPrincipal ?? "";
    const rolesKey = canonicalRolesKey(actorContext.roles);
    const grantLedgerId = actorContext.singleUseGrants?.ledgerId ?? 0;
    const grantLedgerRevision = actorContext.singleUseGrants?.revision ?? 0;
    const grantResolverId = actorContext.grantResolver !== undefined
      ? this.#objectCacheId(actorContext.grantResolver)
      : 0;
    const trustSource = actorContext.trustResolver ?? actorContext.trustConfig;
    const trustSourceId = trustSource !== undefined
      ? this.#objectCacheId(trustSource)
      : 0;
    const ceilingKey = boundary.ceilingConfId === undefined
      ? "ungated"
      : String(boundary.ceilingConfId);

    if (canUseMemo) {
      const fastHit = this.#lookupStage2Cache(
        effectiveConfId,
        boundaryNumId,
        viewerPrincipalKey,
        rolesKey,
        actorContext.viewerEpoch,
        actorContext.policyEpoch,
        actorContext.grantEpoch,
        grantLedgerId,
        grantLedgerRevision,
        grantResolverId,
        trustSourceId,
        input.derivedIntegId,
        ceilingKey,
      );
      if (
        fastHit !== undefined && actorContext.nowSec <= fastHit.validUntilSec
      ) {
        return {
          permitted: fastHit.permitted,
          validUntilSec: fastHit.validUntilSec,
          effectiveConfId,
          cacheHit: true,
          consumedSingleUseGrant: false,
          usedValueRefDischarge: false,
        };
      }
    }

    if (counters !== undefined) {
      counters.cfcChecks += 1;
    }

    const trustResolver = this.#resolveTrustResolver(actorContext);
    const liveContext: LiveWitnessContext | undefined =
      input.liveContext !== undefined
        ? {
          ...input.liveContext,
          witnessRegistry: input.liveContext.witnessRegistry ??
            this.#witnessRegistry,
          trustResolver,
          actingPrincipal: actorContext.viewerPrincipal,
        }
        : undefined;

    // 1. Verify required integrity floor against hereditary ∪ live(valueBound).
    if (
      boundary.requiredIntegAtoms !== undefined &&
      boundary.requiredIntegAtoms.length > 0
    ) {
      const floorCtx: LiveWitnessContext = liveContext ?? {
        entityKey: "",
        slotId: 0,
        currentSlotWriteSeq: 0,
        trustResolver,
        actingPrincipal: actorContext.viewerPrincipal,
      };
      const floorOk = this.#integTable.satisfiesRequiredFloor(
        input.derivedIntegId,
        boundary.requiredIntegAtoms,
        floorCtx,
      );
      if (!floorOk) {
        const result: BoundaryCheckResult = {
          permitted: false,
          validUntilSec: Infinity,
          effectiveConfId,
          cacheHit: false,
          consumedSingleUseGrant: false,
          usedValueRefDischarge: false,
          reason: "required integrity floor not satisfied",
        };
        if (canUseMemo) {
          this.#storeStage2Cache(
            effectiveConfId,
            boundaryNumId,
            {
              viewerPrincipal: viewerPrincipalKey,
              rolesKey,
              viewerEpoch: actorContext.viewerEpoch,
              policyEpoch: actorContext.policyEpoch,
              grantEpoch: actorContext.grantEpoch,
              grantLedgerId,
              grantLedgerRevision,
              grantResolverId,
              trustSourceId,
              derivedIntegId: input.derivedIntegId,
              ceilingKey,
              permitted: false,
              validUntilSec: Infinity,
            },
          );
        }
        return result;
      }
    }

    // 2. Collect boundary context atoms (§8.10.5 routing vs. content roles).
    const boundaryAtoms: CfcAtom[] = [
      cfcAtom.boundaryContext("sinkClass", boundary.sinkClass),
    ];
    if (boundary.sinkName !== undefined) {
      boundaryAtoms.push(cfcAtom.boundaryContext("sink", boundary.sinkName));
    }
    if (boundary.fieldRole !== undefined) {
      boundaryAtoms.push(
        cfcAtom.boundaryContext("fieldRole", boundary.fieldRole),
      );
    }

    // 3. Resolve TrustGate alternatives against the viewer's TrustResolver.
    const rawClauses = this.#confInterner.clausesOf(effectiveConfId);
    const {
      resolvedClauses,
      unsatisfiableClause,
    } = this.#resolveTrustGates(
      rawClauses,
      trustResolver,
      actorContext.viewerPrincipal,
    );
    if (unsatisfiableClause) {
      return {
        permitted: false,
        validUntilSec: -1,
        effectiveConfId,
        cacheHit: false,
        consumedSingleUseGrant: false,
        usedValueRefDischarge: false,
        reason: "unsatisfiable confidentiality clause",
      };
    }

    // 4. Resolve valueRef discharges and single-use grants (never cached).
    let usedValueRefDischarge = false;
    const dischargeIntegAtoms: CfcAtom[] = [];
    const stagedSingleUseDischarges: ValueRefDischarge[] = [];
    for (const discharge of actorContext.valueRefDischarges ?? []) {
      if (discharge.singleUse === true && discharge.consumed === true) {
        continue;
      }
      const matchesValueRef = discharge.valueRef === "*" ||
        (input.valueRef !== undefined &&
          discharge.valueRef === input.valueRef);
      if (!matchesValueRef) {
        continue;
      }
      usedValueRefDischarge = true;
      if (discharge.singleUse === true) {
        stagedSingleUseDischarges.push(discharge);
      }
      dischargeIntegAtoms.push(discharge.atom);
    }

    let consumedSingleUseGrant = false;
    let externalSingleUseMatched = false;
    let grantValidUntilSec = Infinity;
    const stagedGrants = new Set<SingleUseGrantEntry>();
    const consumption = actorContext.grantConsumption ?? "observing";
    let grantResolver: CfcGrantResolver | undefined =
      actorContext.grantResolver;
    if (actorContext.singleUseGrants !== undefined) {
      const ledgerResolver = actorContext.singleUseGrants.createResolver(
        actorContext.nowSec,
        consumption,
        undefined,
        { stagedGrants },
      );
      if (grantResolver === undefined) {
        grantResolver = ledgerResolver;
      } else {
        const externalResolver = grantResolver;
        grantResolver = (query) => {
          const fromLedger = ledgerResolver(query);
          const fromExternal = externalResolver(query);
          if (fromLedger.length === 0) return fromExternal;
          if (fromExternal.length === 0) return fromLedger;
          const combined: CfcAtom[] = [];
          for (const f of fromLedger) combined.push(f);
          for (const f of fromExternal) combined.push(f);
          return combined;
        };
      }
    }
    if (grantResolver !== undefined) {
      const innerResolver = grantResolver;
      grantResolver = (query) => {
        const facts = innerResolver(query);
        for (const fact of facts) {
          if (
            isObjectNotArray(fact) &&
            (fact as { singleUse?: unknown }).singleUse === true
          ) {
            externalSingleUseMatched = true;
          }
        }
        return facts;
      };
    }

    // 5. Evaluate non-value-intrinsic exchange rules via @commonfabric/runner/cfc.
    const slotIntegAtoms = this.#integTable.atomsOf(
      input.derivedIntegId,
      liveContext,
    );
    const allIntegAtoms: CfcAtom[] = [];
    for (const atom of slotIntegAtoms) allIntegAtoms.push(atom);
    for (const atom of dischargeIntegAtoms) allIntegAtoms.push(atom);

    let postClauses: readonly CfcConfClause[] = resolvedClauses;
    if (postClauses.length > 0 && this.#policySnapshot !== undefined) {
      const exchangeResult = evaluateExchangeRules(
        {
          confidentiality: [...resolvedClauses],
          integrity: allIntegAtoms,
        },
        this.#policySnapshot,
        {
          boundary: boundaryAtoms,
          trustResolver,
          actingPrincipal: actorContext.viewerPrincipal,
          grantResolver,
          grantConsumption: consumption,
          modulePolicyResolver: this.#modulePolicyResolver,
          ...(dischargeIntegAtoms.length === 0
            ? { admitsRule: admitsRulesOfKind("not-value-intrinsic") }
            : {}),
        },
      );
      if (
        exchangeResult.exhausted ||
        exchangeResult.resolutionFailures.length > 0
      ) {
        return {
          permitted: false,
          validUntilSec: -1,
          effectiveConfId,
          cacheHit: false,
          consumedSingleUseGrant: false,
          usedValueRefDischarge,
          reason: exchangeResult.exhausted
            ? "exchange rule fuel exhausted"
            : "module policy resolution failed",
        };
      }
      postClauses = (exchangeResult.label.confidentiality ??
        []) as readonly CfcConfClause[];
    }

    // 6. Fit against boundary ceiling & check expiry / read-failed marker.
    let permitted = true;
    let reason: string | undefined;
    if (postClauses.some(clauseBearsReadFailedMarker)) {
      permitted = false;
      reason = "ungrantable label-read-failed marker present";
    } else if (hasExpiredClauseAt(postClauses, actorContext.nowSec)) {
      permitted = false;
      reason = "confidentiality expiry deadline elapsed";
    } else if (boundary.ceilingConfId !== undefined) {
      const ceilingClauses = this.#confInterner.clausesOf(
        boundary.ceilingConfId,
      ) as readonly CfcConfClause[];
      const outside = atomsOutsideCeiling(postClauses, ceilingClauses);
      if (outside.length > 0) {
        permitted = false;
        reason = "confidentiality exceeds boundary ceiling";
      }
    }

    if (permitted) {
      for (const stagedGrant of stagedGrants) {
        if (actorContext.singleUseGrants !== undefined) {
          actorContext.singleUseGrants.markConsumed(stagedGrant);
        } else {
          stagedGrant.consumed = true;
        }
        consumedSingleUseGrant = true;
        if (
          stagedGrant.expiresAtSec !== undefined &&
          stagedGrant.expiresAtSec < grantValidUntilSec
        ) {
          grantValidUntilSec = stagedGrant.expiresAtSec;
        }
      }
      if (externalSingleUseMatched && stagedGrants.size === 0) {
        consumedSingleUseGrant = true;
      }
      for (const stagedDischarge of stagedSingleUseDischarges) {
        stagedDischarge.consumed = true;
      }
    }

    const expiryInClauses = earliestExpiresInClauses(postClauses);
    const validUntilSec = expiryInClauses < grantValidUntilSec
      ? expiryInClauses
      : grantValidUntilSec;

    if (
      canUseMemo && !consumedSingleUseGrant && !usedValueRefDischarge
    ) {
      this.#storeStage2Cache(
        effectiveConfId,
        boundaryNumId,
        {
          viewerPrincipal: viewerPrincipalKey,
          rolesKey,
          viewerEpoch: actorContext.viewerEpoch,
          policyEpoch: actorContext.policyEpoch,
          grantEpoch: actorContext.grantEpoch,
          grantLedgerId,
          grantLedgerRevision,
          grantResolverId,
          trustSourceId,
          derivedIntegId: input.derivedIntegId,
          ceilingKey,
          permitted,
          validUntilSec,
        },
      );
    }

    return {
      permitted,
      validUntilSec,
      effectiveConfId,
      cacheHit: false,
      consumedSingleUseGrant,
      usedValueRefDischarge,
      ...(reason !== undefined ? { reason } : {}),
    };
  }

  /**
   * Validates every attempted write in a commit wave (CFC §8.10.2.1),
   * including no-op writes whose value equals the prior stored value and
   * zero-delta effects, against target ceilings, required integrity floors,
   * and `writeAuthorizedPrincipals`.
   */
  verifyCommitAttempt(
    input: CommitAttemptInput,
    counters?: WorkCounters,
  ): CommitAttemptResult {
    const { actorContext } = input;
    const pcConfId = input.pcConfId ?? PUBLIC_CONF_ID;
    const pcIntegId = input.pcIntegId ?? EMPTY_INTEG_ID;
    const verdicts: CommitAttemptWriteVerdict[] = [];
    const refusedReasons: string[] = [];
    let allPermitted = true;

    for (const write of input.writes) {
      const isNoOp = write.isNoOp === true;
      const effectiveConfId = this.#confInterner.joinConf(
        pcConfId,
        write.writtenConfId,
        counters,
      );
      const effectiveIntegId = pcIntegId === EMPTY_INTEG_ID
        ? write.writtenIntegId
        : this.#integTable.meetBranchPc(write.writtenIntegId, pcIntegId);

      // 1. Check `writeAuthorizedPrincipals` (fail closed for owned relations).
      const authPrincipals = write.relation.writeAuthorizedPrincipals;
      const principalAuthorized = authPrincipals.includes("*") ||
        (authPrincipals.length > 0
          ? actorContext.viewerPrincipal !== undefined &&
            authPrincipals.includes(actorContext.viewerPrincipal)
          : write.relation.tableKind === "statement" &&
            actorContext.viewerPrincipal !== undefined);

      if (!principalAuthorized) {
        if (counters !== undefined) {
          counters.cfcChecks += 1;
        }
        const reason = `principal ${
          actorContext.viewerPrincipal ?? "anonymous"
        } not authorized to write relation ${write.relation.relationId}`;
        allPermitted = false;
        refusedReasons.push(reason);
        verdicts.push({
          relationId: write.relation.relationId,
          slotId: write.slotId,
          permitted: false,
          effectiveConfId,
          effectiveIntegId,
          isNoOp,
          reason,
        });
        continue;
      }

      // 2. Resolve slot-level ceiling and integrity floor from RelationSchema.
      const column = write.slotId !== undefined
        ? write.relation.columns.find((col) => col.slotId === write.slotId)
        : undefined;
      const targetMaxConfId = write.targetMaxConfId ??
        column?.declaredConfId ??
        write.relation.sharedPartitionMaxExistenceConfId;
      const requiredIntegFloor = write.requiredIntegFloor ??
        column?.requiredIntegFloor;

      const boundaryProfileId = write.boundaryProfileId ??
        `write:${write.relation.relationId}:${write.slotId ?? "row"}:${
          write.fieldRole ?? "content"
        }:${targetMaxConfId}:${requiredIntegFloor?.join(",") ?? ""}`;

      const liveContext: LiveWitnessContext | undefined =
        write.entityKey !== undefined && write.slotId !== undefined &&
          write.currentSlotWriteSeq !== undefined
          ? {
            entityKey: write.entityKey,
            slotId: write.slotId,
            currentSlotWriteSeq: write.currentSlotWriteSeq,
            witnessRegistry: this.#witnessRegistry,
          }
          : undefined;

      const boundaryCheck = this.checkBoundary(
        {
          exchangedConfId: effectiveConfId,
          derivedIntegId: effectiveIntegId,
          boundary: {
            boundaryProfileId,
            sinkClass: "write",
            fieldRole: write.fieldRole,
            ceilingConfId: targetMaxConfId,
            requiredIntegAtoms: requiredIntegFloor,
          },
          actorContext,
          liveContext,
        },
        counters,
      );

      if (!boundaryCheck.permitted) {
        allPermitted = false;
        const reason = boundaryCheck.reason ??
          `write refused on relation ${write.relation.relationId}`;
        refusedReasons.push(reason);
        verdicts.push({
          relationId: write.relation.relationId,
          slotId: write.slotId,
          permitted: false,
          effectiveConfId: boundaryCheck.effectiveConfId,
          effectiveIntegId,
          isNoOp,
          reason,
        });
      } else {
        verdicts.push({
          relationId: write.relation.relationId,
          slotId: write.slotId,
          permitted: true,
          effectiveConfId: boundaryCheck.effectiveConfId,
          effectiveIntegId,
          isNoOp,
        });
      }
    }

    return {
      permitted: allPermitted,
      verdicts,
      refusedReasons,
    };
  }

  /**
   * Helper for `observeSlot()`, which emits synthetic `TrustGate` disjunctive
   * alternatives when concept-guarded exchange rules match slot-local concrete
   * integrity evidence.
   */
  #emitTrustGateAlternatives(
    clauses: readonly InternedConfClause[],
    liveIntegAtoms: readonly CfcAtom[],
    snapshot: PolicySnapshot,
  ): readonly InternedConfClause[] {
    if (clauses.length === 0 || liveIntegAtoms.length === 0) {
      return clauses;
    }
    const concreteAtoms = liveIntegAtoms.filter((atom) =>
      !(isObjectOrArray(atom) &&
        (atom as { type?: unknown }).type === CFC_ATOM_TYPE.Concept)
    );
    if (concreteAtoms.length === 0) {
      return clauses;
    }
    const sortedRecords = [...snapshot.records].sort((a, b) =>
      utf8Compare(a.id, b.id)
    );
    const additionsByClause = new Map<number, TrustGateAlternative[]>();
    for (const record of sortedRecords) {
      const homeClauses = record.selection === "ambient"
        ? undefined
        : policyRefHomeClauses(record, clauses);
      if (homeClauses !== undefined && homeClauses.size === 0) {
        continue;
      }
      const sortedRules = [...record.rules].sort((a, b) =>
        utf8Compare(a.id, b.id)
      );
      for (const rule of sortedRules) {
        if ((rule.preCondition?.boundary?.length ?? 0) > 0) continue;
        if (rule.preCondition?.policyState !== undefined) continue;
        const integGuards = rule.preCondition?.integrity ?? [];
        if (integGuards.length === 0) continue;
        const conceptUris: string[] = [];
        const concretePatterns: AtomPattern[] = [];
        let malformedConcept = false;
        for (const guard of integGuards) {
          const cg = parseConceptGuard(guard);
          if (cg !== undefined) {
            if (cg.uri === undefined) {
              malformedConcept = true;
              break;
            }
            conceptUris.push(cg.uri);
          } else {
            concretePatterns.push(guard);
          }
        }
        if (malformedConcept || conceptUris.length !== 1) continue;
        const targetConcept = conceptUris[0];

        // Evaluate concrete integrity patterns first so combined guards hold.
        let matchingConcreteAtoms = concreteAtoms;
        let concreteEnvs: AtomPatternBindings[] = [{}];
        if (concretePatterns.length > 0) {
          for (const pat of concretePatterns) {
            const nextEnvs: AtomPatternBindings[] = [];
            for (const env of concreteEnvs) {
              for (
                const ext of matchAtomPatternAgainstAtoms(
                  pat,
                  concreteAtoms,
                  env,
                )
              ) {
                if (!nextEnvs.some((e) => deepEqual(e, ext))) {
                  nextEnvs.push(ext);
                }
              }
            }
            concreteEnvs = nextEnvs;
            if (concreteEnvs.length === 0) break;
          }
          if (concreteEnvs.length === 0) continue;
          matchingConcreteAtoms = concreteAtoms.filter((atom) =>
            concretePatterns.some((pat) => matchAtomPattern(pat, atom) !== null)
          );
          if (matchingConcreteAtoms.length === 0) continue;
        }

        const anywhereAlts: CfcAtom[] = rule.preConfScope === "anywhere"
          ? clauses.flatMap((c) =>
            clauseAlternatives(c as CfcConfClause)
          ) as CfcAtom[]
          : [];

        for (let ci = 0; ci < clauses.length; ci++) {
          if (homeClauses !== undefined && !homeClauses.has(ci)) continue;
          const clauseAlts = clauseAlternatives(clauses[ci] as CfcConfClause);
          for (const alt of clauseAlts) {
            const targetMatch = matchAtomPattern(rule.appliesTo, alt);
            if (targetMatch === null) continue;
            const confPool = rule.preConfScope === "anywhere"
              ? anywhereAlts
              : (clauseAlts as CfcAtom[]);
            const envs = extendConfidentialityConditions(
              targetMatch,
              rule.preCondition?.confidentiality ?? [],
              confPool,
            );
            if (envs.length === 0) continue;
            for (const env of envs) {
              for (const integEnv of concreteEnvs) {
                const mergedEnv = this.#mergeBindings(env, integEnv);
                if (mergedEnv === null) continue;
                let addAlternatives: readonly CfcConfClause[] | undefined;
                if (rule.post.dropClause !== true) {
                  const instantiated: CfcConfClause[] = [];
                  let valid = true;
                  for (const postPat of rule.post.addAlternatives ?? []) {
                    const out = instantiateAtomPattern(postPat, mergedEnv);
                    if (out === null || isOrClause(out.value)) {
                      valid = false;
                      break;
                    }
                    instantiated.push(out.value as CfcConfClause);
                  }
                  if (!valid || instantiated.length === 0) continue;
                  addAlternatives = instantiated;
                }
                let clauseList = additionsByClause.get(ci);
                if (clauseList === undefined) {
                  clauseList = [];
                  additionsByClause.set(ci, clauseList);
                }
                for (const witnessAtom of matchingConcreteAtoms) {
                  const candidate: TrustGateAlternative = {
                    kind: "TrustGate",
                    atom: witnessAtom,
                    concept: targetConcept,
                    homePolicyId: record.id,
                    ...(addAlternatives !== undefined
                      ? { addAlternatives }
                      : {}),
                  };
                  if (
                    !clauseList.some((existing) =>
                      deepEqual(existing, candidate)
                    )
                  ) {
                    clauseList.push(candidate);
                  }
                }
              }
            }
          }
        }
      }
    }
    if (additionsByClause.size === 0) {
      return clauses;
    }
    const nextClauses: InternedConfClause[] = [];
    for (let ci = 0; ci < clauses.length; ci++) {
      const additions = additionsByClause.get(ci);
      if (additions === undefined || additions.length === 0) {
        nextClauses.push(clauses[ci]);
        continue;
      }
      const existingAlts = clauseAlternatives(clauses[ci] as CfcConfClause);
      const mergedAlts: (CfcAtom | TrustGateAlternative)[] = [];
      for (const existing of existingAlts) {
        mergedAlts.push(existing);
      }
      for (const added of additions) {
        if (!mergedAlts.some((item) => deepEqual(item, added))) {
          mergedAlts.push(added);
        }
      }
      nextClauses.push({ anyOf: mergedAlts });
    }
    return nextClauses;
  }

  /**
   * Helper for `checkBoundary()`, which resolves `TrustGate` alternatives
   * against `trustResolver` and `viewerPrincipal`.
   */
  #resolveTrustGates(
    clauses: readonly InternedConfClause[],
    trustResolver: TrustResolver | undefined,
    viewerPrincipal: string | undefined,
  ): {
    readonly resolvedClauses: readonly CfcConfClause[];
    readonly unsatisfiableClause: boolean;
  } {
    if (clauses.length === 0) {
      return { resolvedClauses: [], unsatisfiableClause: false };
    }
    const resolvedClauses: CfcConfClause[] = [];
    for (const clause of clauses) {
      const alts = clauseAlternatives(clause as CfcConfClause);
      let hasTrustGate = false;
      for (const alt of alts) {
        if (isTrustGateAlternative(alt)) {
          hasTrustGate = true;
          break;
        }
      }
      if (!hasTrustGate) {
        resolvedClauses.push(clause as CfcConfClause);
        continue;
      }
      let clauseDischarged = false;
      const surviving: CfcAtom[] = [];
      for (const alt of alts) {
        if (!isTrustGateAlternative(alt)) {
          surviving.push(alt);
          continue;
        }
        const policyExists = this.#policySnapshot !== undefined &&
          this.#policySnapshot.records.some((r) => r.id === alt.homePolicyId);
        const trusted = policyExists &&
          trustResolver !== undefined &&
          trustResolver.conceptSatisfied(
            alt.concept,
            [alt.atom],
            viewerPrincipal,
          );
        if (!trusted) {
          continue;
        }
        if (alt.addAlternatives === undefined) {
          clauseDischarged = true;
          break;
        }
        for (const added of alt.addAlternatives) {
          for (const addedAlt of clauseAlternatives(added)) {
            surviving.push(addedAlt);
          }
        }
      }
      if (clauseDischarged) {
        continue;
      }
      if (surviving.length === 0) {
        return { resolvedClauses: [], unsatisfiableClause: true };
      }
      resolvedClauses.push(
        normalizeClause({ anyOf: surviving } as CfcOrClause),
      );
    }
    return { resolvedClauses, unsatisfiableClause: false };
  }

  /** Unifies two pattern-binding environments; returns `null` on conflict. */
  #mergeBindings(
    left: AtomPatternBindings,
    right: AtomPatternBindings,
  ): AtomPatternBindings | null {
    const out: Record<string, CfcAtom> = { ...left };
    for (const [k, v] of Object.entries(right)) {
      if (Object.hasOwn(out, k)) {
        if (!deepEqual(out[k], v)) return null;
      } else {
        out[k] = v;
      }
    }
    return out;
  }

  /** Computes the effective validity deadline combining `confId` and slot expiry. */
  #slotValidUntil(confId: ConfClassId, slotExpirySec?: number): number {
    const confBucket = this.#confInterner.coarseExpiryBucketSec(confId);
    if (slotExpirySec === undefined) return confBucket;
    return slotExpirySec < confBucket ? slotExpirySec : confBucket;
  }

  /** Resolves and caches `TrustResolver` per frozen `CfcTrustConfig`. */
  #resolveTrustResolver(
    actorContext: ActorContext,
  ): TrustResolver | undefined {
    if (actorContext.trustResolver !== undefined) {
      return actorContext.trustResolver;
    }
    if (actorContext.trustConfig === undefined) {
      return undefined;
    }
    let cached = this.#trustResolverCache.get(actorContext.trustConfig);
    if (cached === undefined) {
      cached = createTrustResolver(actorContext.trustConfig);
      this.#trustResolverCache.set(actorContext.trustConfig, cached);
    }
    return cached;
  }

  /** Assigns a stable numeric identifier per object/function reference. */
  #objectCacheId(target: object): number {
    let id = this.#objectCacheIds.get(target);
    if (id === undefined) {
      id = this.#nextObjectCacheId++;
      this.#objectCacheIds.set(target, id);
    }
    return id;
  }

  /** Assigns a compact numeric identifier for `boundaryProfileId`. */
  #boundaryNumericId(boundaryProfileId: string): number {
    let id = this.#boundaryNumericIds.get(boundaryProfileId);
    if (id === undefined) {
      id = this.#boundaryNumericIds.size;
      this.#boundaryNumericIds.set(boundaryProfileId, id);
    }
    return id;
  }

  /** Looks up a cached Stage 2 decision in `O(1)`. */
  #lookupStage2Cache(
    confId: ConfClassId,
    boundaryNumId: number,
    viewerPrincipal: string,
    rolesKey: string,
    viewerEpoch: number,
    policyEpoch: number,
    grantEpoch: number,
    grantLedgerId: number,
    grantLedgerRevision: number,
    grantResolverId: number,
    trustSourceId: number,
    derivedIntegId: IntegRecordId,
    ceilingKey: string,
  ): Stage2FastEntry | undefined {
    const byBoundary = this.#stage2FastCache.get(confId);
    if (byBoundary !== undefined) {
      const fast = byBoundary.get(boundaryNumId);
      if (
        fast !== undefined &&
        fast.viewerPrincipal === viewerPrincipal &&
        fast.rolesKey === rolesKey &&
        fast.viewerEpoch === viewerEpoch &&
        fast.policyEpoch === policyEpoch &&
        fast.grantEpoch === grantEpoch &&
        fast.grantLedgerId === grantLedgerId &&
        fast.grantLedgerRevision === grantLedgerRevision &&
        fast.grantResolverId === grantResolverId &&
        fast.trustSourceId === trustSourceId &&
        fast.derivedIntegId === derivedIntegId &&
        fast.ceilingKey === ceilingKey
      ) {
        return fast;
      }
    }
    const multiKey =
      `${confId}\0${boundaryNumId}\0${viewerPrincipal}\0${rolesKey}\0${viewerEpoch}\0${policyEpoch}\0${grantEpoch}\0${grantLedgerId}\0${grantLedgerRevision}\0${grantResolverId}\0${trustSourceId}\0${derivedIntegId}\0${ceilingKey}`;
    return this.#stage2MultiCache.get(multiKey);
  }

  /** Stores a Stage 2 decision into the `O(1)` fast slot and multi-epoch map. */
  #storeStage2Cache(
    confId: ConfClassId,
    boundaryNumId: number,
    entry: Stage2FastEntry,
  ): void {
    let byBoundary = this.#stage2FastCache.get(confId);
    if (byBoundary === undefined) {
      byBoundary = new Map();
      this.#stage2FastCache.set(confId, byBoundary);
    }
    byBoundary.set(boundaryNumId, entry);
    const multiKey =
      `${confId}\0${boundaryNumId}\0${entry.viewerPrincipal}\0${entry.rolesKey}\0${entry.viewerEpoch}\0${entry.policyEpoch}\0${entry.grantEpoch}\0${entry.grantLedgerId}\0${entry.grantLedgerRevision}\0${entry.grantResolverId}\0${entry.trustSourceId}\0${entry.derivedIntegId}\0${entry.ceilingKey}`;
    this.#stage2MultiCache.set(multiKey, entry);
  }
}
