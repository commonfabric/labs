/**
 * Compile-time-only TypeScript/JSX authoring surface for untrusted Common
 * Fabric patterns targeting `compilePatternSource()` and `PlanBundleRuntime`.
 *
 * Every function in this module provides static TypeScript type checking for
 * `.tsx` pattern sources and throws unconditionally if invoked directly in host
 * JavaScript, ensuring 100% of untrusted pattern code executes exclusively as
 * verified `PlanBundle` bytecode inside the Safe-Rust `.wasm` `SsaVm` and
 * `DemandIvmEngine`.
 */

import type {
  AcceptScope,
  ColumnKind,
  RowMode,
  SkipPolicy,
  SsaValueType,
} from "../types.ts";

function forbidDirectHostExecution(constructName: string): never {
  throw new Error(
    `Untrusted pattern construct "${constructName}" cannot execute directly in host JS; compile with compilePatternSource() and execute in WASM PlanBundleRuntime.`,
  );
}

/** Opaque capability handle inside compiled `.tsx` pattern code. */
export interface CapHandle<
  Right extends "compare" | "read" | "write" | "stream" =
    | "compare"
    | "read"
    | "write"
    | "stream",
> {
  readonly __capBrand: Right;
  readonly handleId: string;
  readonly targetSpaceDid: string;
}

/** Rich column specification in `defineRelation` or `defineStatement`. */
export interface DslColumnObjectSpec<K extends ColumnKind = ColumnKind> {
  readonly kind: K;
  readonly nullable?: boolean;
  readonly fieldUid?: number;
  readonly declaredConfId?: number;
  readonly requiredIntegFloor?: readonly string[];
  readonly defaultValue?: string | number | boolean;
}

/** Shorthand or object column specification in a relation schema. */
export type DslColumnSpec =
  | ColumnKind
  | "cap_compare"
  | "cap_read"
  | "cap_write"
  | "cap_stream"
  | DslColumnObjectSpec;

type ScalarTsTypeForKind<K extends string> = K extends "bool" ? boolean
  : K extends "i64" ? number
  : K extends "f64" ? number
  : K extends "utf8" | "crdtText" ? string
  : K extends "cap_compare" ? CapHandle<"compare">
  : K extends "cap_read" ? CapHandle<"read" | "write">
  : K extends "cap_write" ? CapHandle<"write">
  : K extends "cap_stream" ? CapHandle<"stream">
  : K extends "cap" ? CapHandle
  : string;

type ColumnTsType<C extends DslColumnSpec> = C extends string
  ? ScalarTsTypeForKind<C>
  : C extends { readonly kind: infer K extends string; readonly nullable: true }
    ? ScalarTsTypeForKind<K> | null
  : C extends { readonly kind: infer K extends string } ? ScalarTsTypeForKind<K>
  : never;

/** Inferred row record type for a `defineRelation` / `defineStatement` map. */
export type RowOfColumns<Cols extends Record<string, DslColumnSpec>> = {
  readonly [K in keyof Cols]: ColumnTsType<Cols[K]>;
};

/** Partial-nullable write payload accepted by `Rel.set` and `makeTuple`. */
export type WriteRowOfColumns<Cols extends Record<string, DslColumnSpec>> = {
  readonly [K in keyof Cols]?: ColumnTsType<Cols[K]> | null;
};

/** Typed relation or statement handle available inside compiled handlers/views. */
export interface DslRelationHandle<
  Cols extends Record<string, DslColumnSpec> = Record<string, DslColumnSpec>,
> {
  readonly __relationCols?: Cols;
  has(primaryKey: string): boolean;
  get(primaryKey: string): RowOfColumns<Cols>;
  set(
    primaryKey: string,
    values: WriteRowOfColumns<Cols>,
    targetMaxConfId?: number,
  ): void;
  delete(primaryKey: string, targetMaxConfId?: number): void;
}

/** Declarative schema options for `defineRelation`. */
export interface DefineRelationSpec<
  Cols extends Record<string, DslColumnSpec>,
> {
  readonly relationId?: number;
  readonly descriptorId?: number;
  readonly primaryKey: (keyof Cols & string) | readonly (keyof Cols & string)[];
  readonly columns: Cols;
  readonly confidentiality?: "public" | "team-eng" | "owner-private";
  readonly sharedPartitionMaxExistenceConfId?: number;
  readonly writeAuthorizedPrincipals?: readonly string[];
  readonly ownerPrincipalSlot?: number;
  readonly ownerColumn?: keyof Cols & string;
  readonly recipientPrincipalSlot?: number;
  readonly recipientColumn?: keyof Cols & string;
  readonly stampAuthoredByCaller?: boolean;
  readonly stampRepresentsCaller?: boolean;
}

/** Declarative schema options for `defineStatement`. */
export interface DefineStatementSpec<
  Cols extends Record<string, DslColumnSpec>,
> {
  readonly relationId?: number;
  readonly descriptorId?: number;
  readonly primaryKey: (keyof Cols & string) | readonly (keyof Cols & string)[];
  readonly columns: Cols;
  readonly skipPolicy?: SkipPolicy;
  readonly confidentiality?: "public" | "team-eng" | "owner-private";
  readonly sharedPartitionMaxExistenceConfId?: number;
  readonly announcedAcrossSpaces?: boolean;
  readonly writeAuthorizedPrincipals?: readonly string[];
  readonly recipientColumn?: keyof Cols & string;
  readonly stampAuthoredByCaller?: boolean;
  readonly statementKeyColumns?: {
    readonly subject: keyof Cols & string;
    readonly target: keyof Cols & string;
    readonly issuer: keyof Cols & string;
    readonly id: keyof Cols & string;
    readonly payload: keyof Cols & string;
  };
}

/** Declares an owned typed relation in an untrusted pattern module. */
export function defineRelation<Cols extends Record<string, DslColumnSpec>>(
  _name: string,
  _spec: DefineRelationSpec<Cols>,
): DslRelationHandle<Cols> {
  return forbidDirectHostExecution("defineRelation");
}

/** Declares a stand-off multi-issuer statement table in an untrusted pattern. */
export function defineStatement<Cols extends Record<string, DslColumnSpec>>(
  _name: string,
  _spec: DefineStatementSpec<Cols>,
): DslRelationHandle<Cols> {
  return forbidDirectHostExecution("defineStatement");
}

/** Parameter spec for `defineHandler`. */
export interface DslHandlerParamSpec {
  readonly name: string;
  readonly kind: SsaValueType;
  readonly optional?: boolean;
  readonly systemBinding?:
    | "callerDid"
    | "callerCap"
    | "spaceDid"
    | "nowMs"
    | "nowNsec"
    | "nowIso"
    | "eventId";
}

/** Declarative security and parameter manifest for `defineHandler`. */
export interface DefineHandlerSpec<
  Params extends readonly DslHandlerParamSpec[],
> {
  readonly params: Params;
  readonly returnType?: SsaValueType;
  readonly maxFuel?: number;
  readonly trustedSurface?: {
    readonly surfaceId: string;
    readonly actionId: string;
  };
  readonly requiredIntegFloor?: readonly string[];
  readonly adminMetaCheck?: {
    readonly relation: DslRelationHandle | number;
    readonly metaKey: string;
    readonly slot: string | number;
  };
  readonly spaceAccessCheck?: {
    readonly memberRelation: DslRelationHandle | number;
    readonly roomIdParam: string;
    readonly accessSlot: string | number;
    readonly minLevel: "READ" | "WRITE" | "OWNER";
  };
  readonly authoredByTupleChecks?: readonly {
    readonly relation: DslRelationHandle | number;
    readonly keyParam: string;
  }[];
  readonly ownerKeyParam?: string;
  readonly representsCallerCheck?: {
    readonly companionProfileSpace: string;
  };
}

type ParamTsType<P extends DslHandlerParamSpec> = P extends
  { readonly optional: true; readonly kind: infer K extends SsaValueType }
  ? ScalarTsTypeForKind<K> | null
  : P extends { readonly kind: infer K extends SsaValueType }
    ? ScalarTsTypeForKind<K>
  : never;

type HandlerArgsObject<Params extends readonly DslHandlerParamSpec[]> = {
  readonly [P in Params[number] as P["name"]]: ParamTsType<P>;
};

/** Compiled handler token referenced in JSX or pattern exports. */
export interface CompiledHandlerRef<
  Args = Record<string, unknown>,
  Ret = unknown,
> {
  readonly __handlerArgs?: Args;
  readonly __handlerRet?: Ret;
  (bindings?: Partial<Args>): unknown;
}

/** Declares a deterministic handler lowered to verified `.wasm` `TypedSSA`. */
export function defineHandler<
  const Params extends readonly DslHandlerParamSpec[],
  Ret,
>(
  _name: string,
  _spec: DefineHandlerSpec<Params>,
  _body: (args: HandlerArgsObject<Params>) => Ret,
): CompiledHandlerRef<HandlerArgsObject<Params>, Ret> {
  return forbidDirectHostExecution("defineHandler");
}

/** Fluent relational query builder lowered to `GraphIr` + `.wasm` kernels. */
export interface DslQueryChain<Row> {
  filter(predicate: (row: Row) => boolean): DslQueryChain<Row>;
  map<OutCols extends Record<string, DslColumnSpec>>(
    project: (row: Row) => RowOfColumns<OutCols>,
  ): DslQueryChain<RowOfColumns<OutCols>>;
  withAspect<StmtCols extends Record<string, DslColumnSpec>>(
    statement: DslRelationHandle<StmtCols>,
    options?: {
      readonly leftCapColumn?: keyof Row & string;
      readonly cardinality?: "one" | "many";
      readonly acceptScope?: AcceptScope;
      readonly rowMode?: RowMode;
    },
  ): DslQueryChain<Row>;
  join<RightRow>(
    right: DslQueryChain<RightRow> | DslRelationHandle,
    leftColumn: keyof Row & string,
    rightColumn: string,
  ): DslQueryChain<Row & RightRow>;
  aggregate(options: {
    readonly groupBy: readonly (keyof Row & string)[];
    readonly kind: "count" | "sum_i64" | "sum_decimal128";
    readonly valueColumn?: keyof Row & string;
    readonly rowMode?: RowMode;
  }): DslQueryChain<Record<string, string | number>>;
  distinct(columns: readonly (keyof Row & string)[]): DslQueryChain<Row>;
  topK(
    orderByColumn: keyof Row & string,
    direction: "asc" | "desc",
    limit: number,
  ): DslQueryChain<Row>;
}

/** Starts a relational `GraphIr` pipeline over `relation`. */
export function scan<Cols extends Record<string, DslColumnSpec>>(
  _relation: DslRelationHandle<Cols>,
): DslQueryChain<RowOfColumns<Cols>> {
  return forbidDirectHostExecution("scan");
}

/** Options for `defineView`. */
export interface DefineViewOptions {
  readonly keyLookupColumn?: string;
  readonly companionProfileSlots?: readonly {
    readonly didOrCapSlot: number;
    readonly targetPrefix: string;
  }[];
}

/** Compiled view reference token. */
export interface CompiledViewRef<Row = unknown> {
  readonly __viewRow?: Row;
}

/** Declares a compiled incremental `GraphIr` view with `.wasm` scalar kernels. */
export function defineView<Row>(
  _name: string,
  _query: DslQueryChain<Row>,
  _options?: DefineViewOptions,
): CompiledViewRef<Row> {
  return forbidDirectHostExecution("defineView");
}

/** Constructs an immutable projected tuple inside a pure `.wasm` `map` kernel. */
export function makeTuple<Cols extends Record<string, DslColumnSpec>>(
  _relation: DslRelationHandle<Cols>,
  _primaryKey: string,
  _values: WriteRowOfColumns<Cols>,
): RowOfColumns<Cols> {
  return forbidDirectHostExecution("makeTuple");
}

/** Mints a deterministic `of:fid1:...` capability inside a `.wasm` handler. */
export function mintCap<
  R extends "compare" | "read" | "write" | "stream" = "read",
>(
  _spaceDid: string,
  _domainTag: string,
  _right?: R,
): CapHandle<R> {
  return forbidDirectHostExecution("mintCap");
}

/** Extracts the public `handleId` string from a verified capability register. */
export function capHandleId(_cap: CapHandle): string {
  return forbidDirectHostExecution("capHandleId");
}

/** Extracts `targetSpaceDid` from a verified capability register. */
export function capTargetSpace(_cap: CapHandle): string {
  return forbidDirectHostExecution("capTargetSpace");
}

/** Constant-time capability identity equality (`cap_eq` in `.wasm`). */
export function capEq(_lhs: CapHandle, _rhs: CapHandle): boolean {
  return forbidDirectHostExecution("capEq");
}

/** Monotonically narrows a capability right (`cap_narrow` in `.wasm`). */
export function capNarrow<T extends "compare" | "read">(
  _cap: CapHandle,
  _targetRight: T,
): CapHandle<T> {
  return forbidDirectHostExecution("capNarrow");
}

/** Asserts `condition` inside `.wasm`, faulting & rolling back if `false`. */
export function assert(
  _condition: boolean,
  _errorCode: string,
  _message: string,
): asserts _condition {
  forbidDirectHostExecution("assert");
}

/** Tests whether an optional parameter or nullable tuple slot is `null`. */
export function isNull<T>(_value: T | null | undefined): _value is null {
  return forbidDirectHostExecution("isNull");
}

/** Trims leading and trailing Unicode whitespace (`str_trim` in `.wasm`). */
export function strTrim(_text: string): string {
  return forbidDirectHostExecution("strTrim");
}

/** Lowercases UTF-8 text deterministically (`str_to_lower` in `.wasm`). */
export function strToLower(_text: string): string {
  return forbidDirectHostExecution("strToLower");
}

/** Formats a 64-bit integer as base-10 UTF-8 (`i64_to_utf8` in `.wasm`). */
export function i64ToUtf8(_value: number): string {
  return forbidDirectHostExecution("i64ToUtf8");
}

/** Parses base-10 UTF-8 into a 64-bit integer (`utf8_to_i64` in `.wasm`). */
export function utf8ToI64(_text: string): number {
  return forbidDirectHostExecution("utf8ToI64");
}

/** Extracts the first non-backtracking Thompson NFA regex match in `.wasm`. */
export function regexExtract(_text: string, _pattern: string): string {
  return forbidDirectHostExecution("regexExtract");
}

/** Extracts all deduplicated NFA regex matches (`"\n"`-joined) in `.wasm`. */
export function regexExtractAll(_text: string, _pattern: string): string {
  return forbidDirectHostExecution("regexExtractAll");
}

/** Counts `sep`-delimited segments (`0` when `text` is `""`) in `.wasm`. */
export function strSplitCount(_text: string, _sep: string): number {
  return forbidDirectHostExecution("strSplitCount");
}

/** Reads the `index`-th `sep`-delimited segment in `.wasm`. */
export function strSplitAt(
  _text: string,
  _sep: string,
  _index: number,
): string {
  return forbidDirectHostExecution("strSplitAt");
}

/** Validates a single extended Unicode emoji cluster in `.wasm`. */
export function isSingleEmoji(_text: string): boolean {
  return forbidDirectHostExecution("isSingleEmoji");
}

/** Symbolic pattern display name slot key. */
export const NAME: unique symbol = Symbol.for("cf.NAME");

/** Symbolic pattern UI surface slot key. */
export const UI: unique symbol = Symbol.for("cf.UI");

/** Companion cross-space wish declaration lowered into `UiSurfaceManifest`. */
export function wish(_spec: { readonly query: string }): {
  readonly result: unknown;
} {
  return forbidDirectHostExecution("wish");
}

/** Pure derived expression marker lowered at compile time. */
export function computed<T>(_fn: () => T): T {
  return forbidDirectHostExecution("computed");
}

/** Top-level Common Fabric pattern module wrapper evaluated by AOT compiler. */
export function pattern<Out = Record<PropertyKey, unknown>>(
  _factory: () => Out,
): Out {
  return forbidDirectHostExecution("pattern");
}
