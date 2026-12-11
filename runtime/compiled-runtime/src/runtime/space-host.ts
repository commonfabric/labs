/**
 * Pattern-agnostic multi-space runtime coordinator (`SpaceHost`) and
 * declarative `UiNode` surface evaluator: manages a shared `WasmCoreEngine`,
 * dynamic cross-space `wishBindings` resolution, a principal confidentiality
 * clearance table, and `EvaluatedSurfaceSnapshot` assembly.
 */

import { utf8Compare } from "@commonfabric/text/utf8";

import type { SkipAuditRecord } from "../ivm/mod.ts";
import {
  type ContentDigest,
  createWorkCounters,
  type DemandState,
  type PlanBundle,
  type RowMode,
  type ScalarValue,
  type SeqNo,
  type UiActionSpec,
  type UiCondExpr,
  type UiNode,
  type UiSurfaceManifest,
  type UiValueExpr,
  type UserSeqNo,
  type WorkCounters,
} from "../types.ts";
import { WasmCoreEngine } from "../vm/mod.ts";
import {
  type DispatchHandlerInput,
  type DispatchHandlerResult,
  PlanBundleRuntime,
  type QueryViewInput,
  type QueryViewResult,
} from "./plan-bundle-runtime.ts";

/** Options accepted by `SpaceHost.create()`. */
export interface SpaceHostOptions {
  /** Optional pre-instantiated safe-Rust WASM core engine shared across spaces. */
  readonly wasmEngine?: WasmCoreEngine;

  /** Optional default wall-clock timestamp in milliseconds. */
  readonly nowMs?: number;
}

/** Specification accepted by `SpaceHost.mountSpace()`. */
export interface MountSpaceSpec {
  /** Unique logical space identifier within the host. */
  readonly spaceId: string;

  /** Optional space DID (`"did:key:space:" + spaceId` by default). */
  readonly spaceDid?: string;

  /** Optional human-readable space title (`bundle.patternName` by default). */
  readonly title?: string;

  /** Verified ahead-of-time compiled `PlanBundle` artifact to host. */
  readonly bundle: PlanBundle;

  /** Optional on-disk SQLite path or `":memory:"` (`":memory:"` by default). */
  readonly dbPath?: string;

  /**
   * Optional explicit mapping from a `wishBindings` `alias` or `query` string
   * to a target mounted `spaceId`.
   */
  readonly wishMap?: Readonly<Record<string, string>>;

  /** Optional initial wall-clock timestamp in milliseconds. */
  readonly nowMs?: number;
}

/** Summary metadata describing one mounted space inside `SpaceHost`. */
export interface SpaceDescriptor {
  /** Logical space identifier within `SpaceHost`. */
  readonly spaceId: string;

  /** DID of the hosted space. */
  readonly spaceDid: string;

  /** Human-readable space title. */
  readonly title: string;

  /** Pattern module identifier from `PlanBundle.patternName`. */
  readonly patternName: string;

  /** Content-addressed BLAKE3 digest of the mounted `PlanBundle`. */
  readonly planHash: ContentDigest;

  /** Shared-partition head sequence number. */
  readonly headSeq: SeqNo;

  /** Surface identifiers declared in `PlanBundle.surfaces`. */
  readonly surfaceIds: readonly string[];

  /** View names declared in `PlanBundle.views`. */
  readonly viewNames: readonly string[];

  /** Handler names declared in `PlanBundle.handlers`. */
  readonly handlerNames: readonly string[];

  /** Count of relations and statements in `PlanBundle.relations`. */
  readonly relationCount: number;

  /** Count of `GraphOperator`s in `PlanBundle.operators`. */
  readonly operatorCount: number;

  /** Count of `TypedSsaFunction`s in `PlanBundle.functions`. */
  readonly functionCount: number;
}

/** Options accepted by `SpaceHost.evaluateSurface()`. */
export interface EvaluateSurfaceOptions {
  /**
   * Target surface identifier (defaults to the first surface declaring
   * `uiTree`, or `bundle.surfaces[0]`).
   */
  readonly surfaceId?: string;

  /** Optional acting viewer principal DID. */
  readonly viewerDid?: string;

  /** Optional additional confidentiality clearance atoms held by the viewer. */
  readonly viewerClearanceAtoms?: readonly string[];

  /** Optional IANA timezone identifier for `tzOffsetMin` view bindings. */
  readonly timeZone?: string;

  /** Optional §8.17 reader evaluation mode (`"fail"` or `"cleared"`). */
  readonly rowMode?: RowMode;

  /** Ephemeral client UI state overrides merged over `surface.initialUiState`. */
  readonly uiState?: Readonly<Record<string, string>>;

  /** Explicit per-view parameter overrides keyed by `viewName`. */
  readonly viewParams?: Readonly<
    Record<string, Readonly<Record<string, ScalarValue>>>
  >;

  /** Optional evaluation timestamp in milliseconds. */
  readonly nowMs?: number;
}

/** Evaluated view payload embedded inside an `EvaluatedSurfaceSnapshot`. */
export interface EvaluatedViewSnapshot {
  /** Evaluation status (`"ok"` or `"refused"`). */
  readonly status: "ok" | "refused";

  /** Refusal diagnostic reason when `status === "refused"`. */
  readonly reason?: string;

  /** Projected named-column records produced by the view. */
  readonly records: readonly Readonly<Record<string, ScalarValue>>[];

  /** Server demand state that served the view pull. */
  readonly demandState: DemandState;

  /** Whether a `"Maintained"` or `"Parked"` frontier cache hit occurred. */
  readonly frontierHit: boolean;

  /** Resolved parameter bindings passed to `queryView()`, when non-empty. */
  readonly params?: Readonly<Record<string, ScalarValue>>;
}

/** Complete server-evaluated snapshot for a declarative `UiSurfaceManifest`. */
export interface EvaluatedSurfaceSnapshot {
  /** Logical space identifier within `SpaceHost`. */
  readonly spaceId: string;

  /** DID of the hosted space. */
  readonly spaceDid: string;

  /** Human-readable space title. */
  readonly title: string;

  /** Pattern module identifier from `PlanBundle.patternName`. */
  readonly patternName: string;

  /** Content-addressed BLAKE3 digest of the mounted `PlanBundle`. */
  readonly planHash: ContentDigest;

  /** Shared-partition head sequence number at snapshot evaluation. */
  readonly headSeq: SeqNo;

  /** Viewer's isolated `.uhot` partition head sequence (`0` when anonymous). */
  readonly userHeadSeq: UserSeqNo;

  /** Current `BLAKE3-LtHash` state accumulator digest (`hex`). */
  readonly ltHashHex: string;

  /** Current append-only WAL MMR root digest (`hex`). */
  readonly mmrRootHex: string;

  /** Selected surface identifier, or `null` when the bundle declares none. */
  readonly surfaceId: string | null;

  /** Declarative `UiNode` template root, or `null` when absent. */
  readonly uiTree: UiNode | null;

  /** Default UI state declared on the surface manifest. */
  readonly initialUiState: Readonly<Record<string, string>>;

  /** Merged UI state (`initialUiState` overlaid with `options.uiState`). */
  readonly effectiveUiState: Readonly<Record<string, string>>;

  /** Evaluated view snapshots keyed by `viewName`. */
  readonly views: Readonly<Record<string, EvaluatedViewSnapshot>>;

  /** CFC §8.17.2 skip audit records accumulated across evaluated views. */
  readonly skipAuditRecords: readonly SkipAuditRecord[];

  /** Total deterministic work counters accumulated across evaluated views. */
  readonly counters: WorkCounters;

  /** Wall-clock evaluation duration in milliseconds. */
  readonly evalMs: number;
}

/** Evaluation environment accepted by `evaluateUiValueExpr()` and `evaluateUiCondExpr()`. */
export interface UiEvalContext {
  /** Effective UI state key-value bindings. */
  readonly uiState: Readonly<Record<string, string>>;

  /** Optional evaluated view snapshots keyed by `viewName`. */
  readonly views?: Readonly<Record<string, EvaluatedViewSnapshot>>;

  /** Optional explicit view row counts overriding `views[name].records.length`. */
  readonly viewCounts?: Readonly<Record<string, number>>;

  /** Optional scoped `repeat` item records keyed by `itemVar`. */
  readonly items?: Readonly<
    Record<string, Readonly<Record<string, ScalarValue>>>
  >;

  /** Optional innermost `repeat` item used when `field.itemVar` is omitted. */
  readonly defaultItem?: Readonly<Record<string, ScalarValue>>;
}

interface MountedSpaceEntry {
  readonly spaceId: string;
  readonly runtime: PlanBundleRuntime;
  readonly title: string;
  readonly wishMap: Readonly<Record<string, string>>;
  readonly companionRecord: Record<string, PlanBundleRuntime>;
  readonly leasedViews: Set<string>;
  wishAliases: Readonly<Record<string, string>>;
}

/** Parses a finite numeric value from `val`, or `undefined` if non-numeric. */
function toFiniteNumber(val: ScalarValue): number | undefined {
  if (typeof val === "number") {
    return Number.isFinite(val) ? val : undefined;
  }
  if (typeof val === "bigint") {
    return Number(val);
  }
  if (typeof val === "string") {
    const trimmed = val.trim();
    if (trimmed.length === 0 || !/^-?\d+(\.\d+)?$/.test(trimmed)) {
      return undefined;
    }
    const parsed = Number(trimmed);
    return Number.isFinite(parsed) ? parsed : undefined;
  }
  return undefined;
}

/** Formats a scalar into text for `concat` expressions (`null` becomes `""`). */
function formatUiScalarText(val: ScalarValue): string {
  if (val === null) return "";
  if (typeof val === "string") return val;
  if (
    typeof val === "number" ||
    typeof val === "bigint" ||
    typeof val === "boolean"
  ) {
    return String(val);
  }
  return JSON.stringify(val);
}

/** Evaluates a declarative `UiValueExpr` against `context`. */
export function evaluateUiValueExpr(
  expr: UiValueExpr,
  context: UiEvalContext,
): ScalarValue {
  switch (expr.kind) {
    case "literal":
      return expr.value;
    case "field": {
      const target = expr.itemVar !== undefined
        ? context.items?.[expr.itemVar]
        : context.defaultItem;
      if (target === undefined || !Object.hasOwn(target, expr.field)) {
        return null;
      }
      return target[expr.field];
    }
    case "uiState":
      return Object.hasOwn(context.uiState, expr.key)
        ? context.uiState[expr.key]
        : (expr.fallback ?? "");
    case "viewCount": {
      if (
        context.viewCounts !== undefined &&
        Object.hasOwn(context.viewCounts, expr.viewName)
      ) {
        return context.viewCounts[expr.viewName];
      }
      return context.views?.[expr.viewName]?.records.length ?? 0;
    }
    case "length": {
      const val = evaluateUiValueExpr(expr.target, context);
      return val === null ? 0 : formatUiScalarText(val).length;
    }
    case "concat":
      return expr.parts
        .map((p) => formatUiScalarText(evaluateUiValueExpr(p, context)))
        .join("");
    case "coalesce": {
      let last: ScalarValue = null;
      for (const candidate of expr.candidates) {
        const val = evaluateUiValueExpr(candidate, context);
        last = val;
        if (val !== null && val !== "") {
          return val;
        }
      }
      return last;
    }
    case "ternary":
      return evaluateUiCondExpr(expr.cond, context)
        ? evaluateUiValueExpr(expr.whenTrue, context)
        : evaluateUiValueExpr(expr.whenFalse, context);
  }
}

/** Evaluates a declarative `UiCondExpr` boolean predicate against `context`. */
export function evaluateUiCondExpr(
  cond: UiCondExpr,
  context: UiEvalContext,
): boolean {
  switch (cond.kind) {
    case "truthy": {
      const val = evaluateUiValueExpr(cond.value, context);
      return Boolean(val) && val !== 0n;
    }
    case "not":
      return !evaluateUiCondExpr(cond.inner, context);
    case "logic":
      return cond.op === "and"
        ? cond.items.every((item) => evaluateUiCondExpr(item, context))
        : cond.items.some((item) => evaluateUiCondExpr(item, context));
    case "cmp": {
      const lhs = evaluateUiValueExpr(cond.lhs, context);
      const rhs = evaluateUiValueExpr(cond.rhs, context);

      if (cond.op === "eq" || cond.op === "neq") {
        let equal = Object.is(lhs, rhs);
        if (!equal && lhs !== null && rhs !== null) {
          if (typeof lhs === "bigint" && typeof rhs === "bigint") {
            equal = lhs === rhs;
          } else {
            const ln = toFiniteNumber(lhs);
            const rn = toFiniteNumber(rhs);
            if (
              ln !== undefined &&
              rn !== undefined &&
              (typeof lhs === "number" ||
                typeof lhs === "bigint" ||
                typeof rhs === "number" ||
                typeof rhs === "bigint")
            ) {
              equal = ln === rn;
            }
          }
        }
        return cond.op === "eq" ? equal : !equal;
      }

      if (typeof lhs === "bigint" && typeof rhs === "bigint") {
        if (cond.op === "gt") return lhs > rhs;
        if (cond.op === "gte") return lhs >= rhs;
        if (cond.op === "lt") return lhs < rhs;
        return lhs <= rhs;
      }

      const ln = toFiniteNumber(lhs);
      const rn = toFiniteNumber(rhs);
      const cmp = ln !== undefined && rn !== undefined
        ? (ln < rn ? -1 : ln > rn ? 1 : 0)
        : utf8Compare(formatUiScalarText(lhs), formatUiScalarText(rhs));

      if (cond.op === "gt") return cmp > 0;
      if (cond.op === "gte") return cmp >= 0;
      if (cond.op === "lt") return cmp < 0;
      return cmp <= 0;
    }
  }
}

/** Collects `viewCount` view references inside a `UiValueExpr`. */
function collectViewsInValueExpr(
  expr: UiValueExpr,
  referencedViews: Set<string>,
): void {
  switch (expr.kind) {
    case "literal":
    case "field":
    case "uiState":
      break;
    case "viewCount":
      referencedViews.add(expr.viewName);
      break;
    case "length":
      collectViewsInValueExpr(expr.target, referencedViews);
      break;
    case "concat":
      for (const part of expr.parts) {
        collectViewsInValueExpr(part, referencedViews);
      }
      break;
    case "coalesce":
      for (const candidate of expr.candidates) {
        collectViewsInValueExpr(candidate, referencedViews);
      }
      break;
    case "ternary":
      collectViewsInCondExpr(expr.cond, referencedViews);
      collectViewsInValueExpr(expr.whenTrue, referencedViews);
      collectViewsInValueExpr(expr.whenFalse, referencedViews);
      break;
  }
}

/** Collects `viewCount` view references inside a `UiCondExpr`. */
function collectViewsInCondExpr(
  cond: UiCondExpr,
  referencedViews: Set<string>,
): void {
  switch (cond.kind) {
    case "truthy":
      collectViewsInValueExpr(cond.value, referencedViews);
      break;
    case "not":
      collectViewsInCondExpr(cond.inner, referencedViews);
      break;
    case "cmp":
      collectViewsInValueExpr(cond.lhs, referencedViews);
      collectViewsInValueExpr(cond.rhs, referencedViews);
      break;
    case "logic":
      for (const item of cond.items) {
        collectViewsInCondExpr(item, referencedViews);
      }
      break;
  }
}

/** Collects `viewCount` view references inside a `UiActionSpec`. */
function collectViewsInAction(
  action: UiActionSpec | undefined,
  referencedViews: Set<string>,
): void {
  if (action === undefined) return;
  if (action.kind === "dispatchHandler") {
    for (const expr of Object.values(action.args)) {
      collectViewsInValueExpr(expr, referencedViews);
    }
    if (action.setUiStateAfter !== undefined) {
      for (const expr of Object.values(action.setUiStateAfter)) {
        collectViewsInValueExpr(expr, referencedViews);
      }
    }
  } else {
    for (const expr of Object.values(action.updates)) {
      collectViewsInValueExpr(expr, referencedViews);
    }
  }
}

/** Returns whether `expr` references a per-row `repeat` item `field`. */
function valueExprReferencesItemField(expr: UiValueExpr): boolean {
  switch (expr.kind) {
    case "field":
      return true;
    case "literal":
    case "uiState":
    case "viewCount":
      return false;
    case "length":
      return valueExprReferencesItemField(expr.target);
    case "concat":
      return expr.parts.some(valueExprReferencesItemField);
    case "coalesce":
      return expr.candidates.some(valueExprReferencesItemField);
    case "ternary":
      return (
        condExprReferencesItemField(expr.cond) ||
        valueExprReferencesItemField(expr.whenTrue) ||
        valueExprReferencesItemField(expr.whenFalse)
      );
  }
}

/** Returns whether `cond` references a per-row `repeat` item `field`. */
function condExprReferencesItemField(cond: UiCondExpr): boolean {
  switch (cond.kind) {
    case "truthy":
      return valueExprReferencesItemField(cond.value);
    case "not":
      return condExprReferencesItemField(cond.inner);
    case "cmp":
      return (
        valueExprReferencesItemField(cond.lhs) ||
        valueExprReferencesItemField(cond.rhs)
      );
    case "logic":
      return cond.items.some(condExprReferencesItemField);
  }
}

/**
 * Walks active branches of a declarative `UiNode` tree to collect referenced
 * `viewName`s and `repeat.viewParams` bindings, evaluating Stage-0 `viewCount`
 * condition dependencies on demand.
 */
function collectActiveSurfaceViewBindings(
  node: UiNode | undefined,
  referencedViews: Set<string>,
  repeatParamsByView: Map<string, Record<string, UiValueExpr>>,
  evalCtx: UiEvalContext,
  ensureCondViewEvaluated: (viewName: string) => void,
  insideRepeat = false,
): void {
  if (node === undefined) return;
  switch (node.kind) {
    case "element": {
      if (node.attrs !== undefined) {
        for (const expr of Object.values(node.attrs)) {
          collectViewsInValueExpr(expr, referencedViews);
        }
      }
      collectViewsInAction(node.onClick, referencedViews);
      collectViewsInAction(node.onSubmit, referencedViews);
      for (const child of node.children) {
        collectActiveSurfaceViewBindings(
          child,
          referencedViews,
          repeatParamsByView,
          evalCtx,
          ensureCondViewEvaluated,
          insideRepeat,
        );
      }
      break;
    }
    case "text":
      collectViewsInValueExpr(node.value, referencedViews);
      break;
    case "repeat": {
      referencedViews.add(node.viewName);
      if (node.viewParams !== undefined) {
        let acc = repeatParamsByView.get(node.viewName);
        if (acc === undefined) {
          acc = {};
          repeatParamsByView.set(node.viewName, acc);
        }
        for (const [k, expr] of Object.entries(node.viewParams)) {
          collectViewsInValueExpr(expr, referencedViews);
          acc[k] = expr;
        }
      }
      for (const child of node.children) {
        collectActiveSurfaceViewBindings(
          child,
          referencedViews,
          repeatParamsByView,
          evalCtx,
          ensureCondViewEvaluated,
          true,
        );
      }
      if (node.emptyChildren !== undefined) {
        for (const child of node.emptyChildren) {
          collectActiveSurfaceViewBindings(
            child,
            referencedViews,
            repeatParamsByView,
            evalCtx,
            ensureCondViewEvaluated,
            insideRepeat,
          );
        }
      }
      break;
    }
    case "cond": {
      const condViews = new Set<string>();
      collectViewsInCondExpr(node.cond, condViews);
      for (const v of condViews) {
        referencedViews.add(v);
      }
      if (insideRepeat && condExprReferencesItemField(node.cond)) {
        for (const child of node.thenChildren) {
          collectActiveSurfaceViewBindings(
            child,
            referencedViews,
            repeatParamsByView,
            evalCtx,
            ensureCondViewEvaluated,
            insideRepeat,
          );
        }
        if (node.elseChildren !== undefined) {
          for (const child of node.elseChildren) {
            collectActiveSurfaceViewBindings(
              child,
              referencedViews,
              repeatParamsByView,
              evalCtx,
              ensureCondViewEvaluated,
              insideRepeat,
            );
          }
        }
      } else {
        for (const v of condViews) {
          ensureCondViewEvaluated(v);
        }
        const branchTaken = evaluateUiCondExpr(node.cond, evalCtx);
        const activeChildren = branchTaken
          ? node.thenChildren
          : (node.elseChildren ?? []);
        for (const child of activeChildren) {
          collectActiveSurfaceViewBindings(
            child,
            referencedViews,
            repeatParamsByView,
            evalCtx,
            ensureCondViewEvaluated,
            insideRepeat,
          );
        }
      }
      break;
    }
  }
}

/**
 * Pattern-agnostic multi-space runtime coordinator managing a shared
 * `WasmCoreEngine`, dynamic `wishBindings` companion wiring, principal
 * confidentiality clearances, handler dispatch, view queries, and declarative
 * `UiNode` surface snapshots.
 */
export class SpaceHost {
  readonly #wasmEngine: WasmCoreEngine;
  readonly #defaultNowMs: number | undefined;
  readonly #spaces = new Map<string, MountedSpaceEntry>();
  readonly #principalClearances = new Map<string, Set<string>>();
  #closed = false;

  /**
   * Constructs an instance backed by `init.wasmEngine`. Prefer
   * `SpaceHost.create()` to initialize the shared `.wasm` engine.
   */
  constructor(init: {
    readonly wasmEngine: WasmCoreEngine;
    readonly nowMs?: number;
  }) {
    this.#wasmEngine = init.wasmEngine;
    this.#defaultNowMs = init.nowMs;
  }

  //
  // Instance members
  //

  /** Shared safe-Rust WASM core engine driving all mounted spaces. */
  get wasmEngine(): WasmCoreEngine {
    return this.#wasmEngine;
  }

  /**
   * Verifies and mounts a `PlanBundle` under `spec.spaceId`, dynamically
   * binding cross-space `wishBindings` in any mount order.
   */
  async mountSpace(spec: MountSpaceSpec): Promise<PlanBundleRuntime> {
    this.#assertOpen();
    if (this.#spaces.has(spec.spaceId)) {
      throw new Error(`Space ${spec.spaceId} is already mounted in SpaceHost`);
    }

    const companionRecord: Record<string, PlanBundleRuntime> = {};
    const runtime = await PlanBundleRuntime.create({
      bundle: spec.bundle,
      spaceDid: spec.spaceDid ?? `did:key:space:${spec.spaceId}`,
      ...(spec.dbPath !== undefined ? { dbPath: spec.dbPath } : {}),
      wasmEngine: this.#wasmEngine,
      companionSpaces: companionRecord,
      ...(spec.nowMs !== undefined
        ? { nowMs: spec.nowMs }
        : this.#defaultNowMs !== undefined
        ? { nowMs: this.#defaultNowMs }
        : {}),
    });

    const leasedViews = new Set<string>();
    for (const viewManifest of spec.bundle.views ?? []) {
      runtime.acquireViewLease(viewManifest.name);
      leasedViews.add(viewManifest.name);
    }

    const entry: MountedSpaceEntry = {
      spaceId: spec.spaceId,
      runtime,
      title: spec.title ?? spec.bundle.patternName,
      wishMap: spec.wishMap ?? {},
      companionRecord,
      leasedViews,
      wishAliases: {},
    };
    this.#spaces.set(spec.spaceId, entry);
    this.#rebindAllCompanions();
    return runtime;
  }

  /** Returns `true` when `spaceId` is currently mounted. */
  hasSpace(spaceId: string): boolean {
    return this.#spaces.has(spaceId);
  }

  /** Returns the `PlanBundleRuntime` mounted at `spaceId`, or throws. */
  getSpace(spaceId: string): PlanBundleRuntime {
    return this.#requireEntry(spaceId).runtime;
  }

  /** Lists descriptors for all mounted spaces in registration order. */
  listSpaces(): readonly SpaceDescriptor[] {
    const out: SpaceDescriptor[] = [];
    for (const entry of this.#spaces.values()) {
      const { bundle } = entry.runtime;
      out.push({
        spaceId: entry.spaceId,
        spaceDid: entry.runtime.spaceDid,
        title: entry.title,
        patternName: bundle.patternName,
        planHash: bundle.planHash,
        headSeq: entry.runtime.tupleStore.headSeq(),
        surfaceIds: bundle.surfaces.map((s) => s.surfaceId),
        viewNames: (bundle.views ?? []).map((v) => v.name),
        handlerNames: (bundle.handlers ?? []).map((h) => h.name),
        relationCount: bundle.relations.length,
        operatorCount: bundle.operators.length,
        functionCount: bundle.functions.length,
      });
    }
    return out;
  }

  /**
   * Registers confidentiality clearance atoms for `principalDid`, replacing any
   * prior set for that principal.
   */
  setPrincipalClearance(principalDid: string, atoms: Iterable<string>): void {
    const next = new Set<string>();
    for (const atom of atoms) {
      if (atom.length > 0) {
        next.add(atom);
      }
    }
    if (next.size === 0) {
      this.#principalClearances.delete(principalDid);
    } else {
      this.#principalClearances.set(principalDid, next);
    }
  }

  /** Returns the registered confidentiality clearance atoms for `principalDid`. */
  getPrincipalClearance(principalDid: string): readonly string[] {
    const set = this.#principalClearances.get(principalDid);
    return set !== undefined ? [...set] : [];
  }

  /**
   * Dispatches `handlerName` on `spaceId`, automatically merging registered
   * principal clearance atoms for `input.callerDid`.
   */
  dispatchHandler(
    spaceId: string,
    handlerName: string,
    input: DispatchHandlerInput,
  ): DispatchHandlerResult {
    this.#assertOpen();
    const runtime = this.#requireEntry(spaceId).runtime;
    const mergedClearance = this.#mergeClearanceAtoms(
      input.callerDid,
      input.callerClearanceAtoms,
    );
    return runtime.dispatchHandler(handlerName, {
      ...input,
      ...(mergedClearance !== undefined
        ? { callerClearanceAtoms: mergedClearance }
        : {}),
    });
  }

  /**
   * Evaluates `viewName` on `spaceId`, automatically merging registered
   * principal clearance atoms for `options?.viewerDid`.
   */
  queryView(
    spaceId: string,
    viewName: string,
    options: QueryViewInput = {},
  ): QueryViewResult {
    this.#assertOpen();
    const runtime = this.#requireEntry(spaceId).runtime;
    const viewerDid = options.actorContext?.viewerPrincipal ??
      options.viewerDid;
    const mergedClearance = this.#mergeClearanceAtoms(
      viewerDid,
      options.viewerClearanceAtoms,
    );
    return runtime.queryView(viewName, {
      ...options,
      ...(mergedClearance !== undefined
        ? { viewerClearanceAtoms: mergedClearance }
        : {}),
    });
  }

  /**
   * Evaluates a declarative `UiSurfaceManifest` on `spaceId`, resolving
   * `effectiveUiState`, parameterized `repeat.viewParams`, `viewCount`
   * dependencies, top-level parameterless views, `WorkCounters`, and CFC
   * §8.17.2 `SkipAuditRecord`s.
   */
  evaluateSurface(
    spaceId: string,
    options: EvaluateSurfaceOptions = {},
  ): EvaluatedSurfaceSnapshot {
    this.#assertOpen();
    const t0 = performance.now();
    const entry = this.#requireEntry(spaceId);
    const { runtime } = entry;
    const { bundle } = runtime;

    const surface = this.#selectSurface(bundle, options.surfaceId);
    const initialUiState: Readonly<Record<string, string>> =
      surface?.initialUiState ?? {};
    const effectiveUiState: Readonly<Record<string, string>> = {
      ...initialUiState,
      ...(options.uiState ?? {}),
    };

    const counters = createWorkCounters();
    const skipAuditRecords: SkipAuditRecord[] = [];
    const views: Record<string, EvaluatedViewSnapshot> = {};
    const viewCounts: Record<string, number> = {};
    const evalCtx: UiEvalContext = {
      uiState: effectiveUiState,
      views,
      viewCounts,
    };
    const viewsByName = new Map(
      (bundle.views ?? []).map((v) => [v.name, v] as const),
    );

    const executeViewQuery = (
      viewName: string,
      boundParams: Readonly<Record<string, ScalarValue>> | undefined,
    ): void => {
      if (Object.hasOwn(views, viewName)) return;
      const hasParams = boundParams !== undefined &&
        Object.keys(boundParams).length > 0;
      const res = this.queryView(spaceId, viewName, {
        ...(options.viewerDid !== undefined
          ? { viewerDid: options.viewerDid }
          : {}),
        ...(options.viewerClearanceAtoms !== undefined
          ? { viewerClearanceAtoms: options.viewerClearanceAtoms }
          : {}),
        ...(options.timeZone !== undefined
          ? { timeZone: options.timeZone }
          : {}),
        ...(options.rowMode !== undefined ? { rowMode: options.rowMode } : {}),
        ...(hasParams ? { params: boundParams } : {}),
        ...(options.nowMs !== undefined ? { nowMs: options.nowMs } : {}),
        counters,
      });
      if (res.skipAuditRecord !== undefined) {
        skipAuditRecords.push(res.skipAuditRecord);
      }
      views[viewName] = {
        status: res.status,
        ...(res.reason !== undefined ? { reason: res.reason } : {}),
        records: res.records,
        demandState: res.demandState,
        frontierHit: res.frontierHit,
        ...(hasParams ? { params: boundParams } : {}),
      };
      viewCounts[viewName] = res.records.length;
    };

    const referencedViews = new Set<string>();
    const repeatParamsByView = new Map<string, Record<string, UiValueExpr>>();
    const ensureCondViewEvaluated = (viewName: string): void => {
      if (Object.hasOwn(views, viewName)) return;
      const paramExprs = repeatParamsByView.get(viewName);
      if (paramExprs !== undefined) {
        const resolvedParams: Record<string, ScalarValue> = {};
        for (const [paramName, expr] of Object.entries(paramExprs)) {
          resolvedParams[paramName] = evaluateUiValueExpr(expr, evalCtx);
        }
        const explicitOverrides = options.viewParams?.[viewName];
        if (explicitOverrides !== undefined) {
          for (const [k, v] of Object.entries(explicitOverrides)) {
            resolvedParams[k] = v;
          }
        }
        executeViewQuery(viewName, resolvedParams);
        return;
      }
      const manifest = viewsByName.get(viewName);
      if (manifest === undefined) return;
      const hasRequiredUserParam = (manifest.params ?? []).some(
        (p) => p.systemBinding === undefined && !p.optional,
      );
      if (
        !hasRequiredUserParam || options.viewParams?.[viewName] !== undefined
      ) {
        executeViewQuery(viewName, options.viewParams?.[viewName]);
      }
    };

    collectActiveSurfaceViewBindings(
      surface?.uiTree,
      referencedViews,
      repeatParamsByView,
      evalCtx,
      ensureCondViewEvaluated,
    );

    const viewsToQuery = new Set<string>(referencedViews);
    for (const view of bundle.views ?? []) {
      const hasRequiredUserParam = (view.params ?? []).some(
        (p) => p.systemBinding === undefined && !p.optional,
      );
      if (
        (!hasRequiredUserParam && view.keyLookupSlot === undefined) ||
        options.viewParams?.[view.name] !== undefined
      ) {
        viewsToQuery.add(view.name);
      }
    }

    // Stage 1: Evaluate views without `UiValueExpr` repeat parameters so their
    // counts are available to `viewCount` expressions in Stage 2.
    for (const viewName of viewsToQuery) {
      if (repeatParamsByView.has(viewName)) continue;
      executeViewQuery(viewName, options.viewParams?.[viewName]);
    }

    // Stage 2: Evaluate views with `repeat.viewParams` expressions.
    for (const viewName of viewsToQuery) {
      const paramExprs = repeatParamsByView.get(viewName);
      if (paramExprs === undefined) continue;
      const resolvedParams: Record<string, ScalarValue> = {};
      for (const [paramName, expr] of Object.entries(paramExprs)) {
        resolvedParams[paramName] = evaluateUiValueExpr(expr, evalCtx);
      }
      const explicitOverrides = options.viewParams?.[viewName];
      if (explicitOverrides !== undefined) {
        for (const [k, v] of Object.entries(explicitOverrides)) {
          resolvedParams[k] = v;
        }
      }
      executeViewQuery(viewName, resolvedParams);
    }

    const store = runtime.tupleStore;
    const headSeq = store.headSeq();
    const userHeadSeq = options.viewerDid !== undefined
      ? store.userHeadSeq(options.viewerDid)
      : 0;
    const evalMs = performance.now() - t0;

    return {
      spaceId: entry.spaceId,
      spaceDid: runtime.spaceDid,
      title: entry.title,
      patternName: bundle.patternName,
      planHash: bundle.planHash,
      headSeq,
      userHeadSeq,
      ltHashHex: store.currentLtHashHex(),
      mmrRootHex: store.currentMmrRootHex(),
      surfaceId: surface?.surfaceId ?? null,
      uiTree: surface?.uiTree ?? null,
      initialUiState,
      effectiveUiState,
      views,
      skipAuditRecords,
      counters,
      evalMs,
    };
  }

  /** Parks all mounted spaces into `COLD` zero-FD disk state. */
  parkAllCold(): void {
    this.#assertOpen();
    for (const entry of this.#spaces.values()) {
      entry.runtime.parkCold();
    }
  }

  /** Wakes all mounted spaces from `COLD` disk state and restores standing view leases. */
  wakeAll(): void {
    this.#assertOpen();
    for (const entry of this.#spaces.values()) {
      entry.runtime.wakeFromCold();
      for (const viewManifest of entry.runtime.bundle.views ?? []) {
        if (!entry.leasedViews.has(viewManifest.name)) {
          entry.runtime.acquireViewLease(viewManifest.name);
          entry.leasedViews.add(viewManifest.name);
        }
      }
    }
  }

  /** Permanently closes all mounted spaces and releases their SQLite handles. */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    for (const entry of this.#spaces.values()) {
      for (const viewName of entry.leasedViews) {
        entry.runtime.releaseViewLease(viewName);
      }
      entry.leasedViews.clear();
      entry.runtime.close();
    }
    this.#spaces.clear();
  }

  /** Helper throwing when an operation is invoked after `close()`. */
  #assertOpen(): void {
    if (this.#closed) {
      throw new Error("SpaceHost has already been closed");
    }
  }

  /** Helper returning the `MountedSpaceEntry` for `spaceId` or throwing. */
  #requireEntry(spaceId: string): MountedSpaceEntry {
    const entry = this.#spaces.get(spaceId);
    if (entry === undefined) {
      throw new Error(`Unknown spaceId ${spaceId} in SpaceHost`);
    }
    return entry;
  }

  /**
   * Helper for `dispatchHandler()`, `queryView()`, and `evaluateSurface()`,
   * which merges registered principal clearance atoms with call-site atoms.
   */
  #mergeClearanceAtoms(
    principalDid: string | undefined,
    explicitAtoms: readonly string[] | undefined,
  ): readonly string[] | undefined {
    const registered = principalDid !== undefined
      ? this.#principalClearances.get(principalDid)
      : undefined;
    const hasRegistered = registered !== undefined && registered.size > 0;
    const hasExplicit = explicitAtoms !== undefined && explicitAtoms.length > 0;
    if (!hasRegistered && !hasExplicit) {
      return undefined;
    }
    const merged = new Set<string>();
    if (registered !== undefined) {
      for (const atom of registered) {
        merged.add(atom);
      }
    }
    if (explicitAtoms !== undefined) {
      for (const atom of explicitAtoms) {
        if (atom.length > 0) {
          merged.add(atom);
        }
      }
    }
    return [...merged];
  }

  /**
   * Helper for `mountSpace()`, which re-evaluates `wishBindings` and `wishMap`
   * across every mounted space so late-mounted companions connect dynamically.
   */
  #rebindAllCompanions(): void {
    for (const entry of this.#spaces.values()) {
      for (const key of Object.keys(entry.companionRecord)) {
        delete entry.companionRecord[key];
      }
      const resolvedAliases: Record<string, string> = {};

      for (const [key, targetId] of Object.entries(entry.wishMap)) {
        const target = this.#findSpaceByIdOrDid(targetId);
        if (target !== undefined) {
          entry.companionRecord[key] = target.runtime;
          resolvedAliases[key] = target.spaceId;
        }
      }

      for (const binding of entry.runtime.bundle.wishBindings ?? []) {
        const explicitTargetId = entry.wishMap[binding.alias] ??
          entry.wishMap[binding.query];
        const target = explicitTargetId !== undefined
          ? this.#findSpaceByIdOrDid(explicitTargetId)
          : this.#autoMatchWishTarget(
            entry.spaceId,
            binding.alias,
            binding.query,
          );
        if (target !== undefined) {
          entry.companionRecord[binding.alias] = target.runtime;
          resolvedAliases[binding.alias] = target.spaceId;
        }
      }

      entry.wishAliases = resolvedAliases;
    }
  }

  /** Helper locating a mounted space by `spaceId` or `spaceDid`. */
  #findSpaceByIdOrDid(idOrDid: string): MountedSpaceEntry | undefined {
    const direct = this.#spaces.get(idOrDid);
    if (direct !== undefined) {
      return direct;
    }
    for (const candidate of this.#spaces.values()) {
      if (candidate.runtime.spaceDid === idOrDid) {
        return candidate;
      }
    }
    return undefined;
  }

  /**
   * Helper matching an unmapped `{ alias, query }` `wishBindings` entry against
   * mounted sibling spaces by `spaceId`, `patternName`, or `title`.
   */
  #autoMatchWishTarget(
    requesterSpaceId: string,
    alias: string,
    query: string,
  ): MountedSpaceEntry | undefined {
    const cleanTag = (query.startsWith("#") ? query.slice(1) : query)
      .trim()
      .toLowerCase();
    const aliasLower = alias.trim().toLowerCase();

    for (const candidate of this.#spaces.values()) {
      if (candidate.spaceId === requesterSpaceId) continue;
      const idLower = candidate.spaceId.toLowerCase();
      if (
        idLower === aliasLower ||
        (cleanTag.length > 0 && idLower === cleanTag) ||
        candidate.spaceId === query
      ) {
        return candidate;
      }
    }

    if (cleanTag.length > 0) {
      for (const candidate of this.#spaces.values()) {
        if (candidate.spaceId === requesterSpaceId) continue;
        if (
          candidate.runtime.bundle.patternName.toLowerCase().includes(
            cleanTag,
          ) ||
          candidate.title.toLowerCase().includes(cleanTag)
        ) {
          return candidate;
        }
      }
    }

    return undefined;
  }

  /**
   * Helper for `evaluateSurface()`, which selects the requested surface by ID,
   * defaulting to the first surface carrying `uiTree` or `surfaces[0]`.
   */
  #selectSurface(
    bundle: PlanBundle,
    requestedSurfaceId: string | undefined,
  ): UiSurfaceManifest | undefined {
    if (requestedSurfaceId !== undefined) {
      const found = bundle.surfaces.find(
        (s) => s.surfaceId === requestedSurfaceId,
      );
      if (found === undefined) {
        throw new Error(
          `Unknown surfaceId ${requestedSurfaceId} in PlanBundle ${bundle.patternName}`,
        );
      }
      return found;
    }
    return bundle.surfaces.find((s) => s.uiTree !== undefined) ??
      bundle.surfaces[0];
  }

  //
  // Static members
  //

  /** Instantiates a `SpaceHost` with a shared safe-Rust `WasmCoreEngine`. */
  static async create(options: SpaceHostOptions = {}): Promise<SpaceHost> {
    const wasmEngine = options.wasmEngine ?? await WasmCoreEngine.create();
    return new SpaceHost({
      wasmEngine,
      ...(options.nowMs !== undefined ? { nowMs: options.nowMs } : {}),
    });
  }
}
