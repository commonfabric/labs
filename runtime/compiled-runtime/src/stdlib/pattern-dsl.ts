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
  /** Phantom capability right brand checked at compile time. */
  readonly __capBrand: Right;

  /** Public entity handle identifier within `targetSpaceDid`. */
  readonly handleId: string;

  /** Owning space DID of the referenced entity. */
  readonly targetSpaceDid: string;
}

/** Rich column specification in `defineRelation` or `defineStatement`. */
export interface DslColumnObjectSpec<K extends ColumnKind = ColumnKind> {
  /** Physical column storage encoding kind. */
  readonly kind: K;

  /** Whether `null` is permitted in this column (`false` default). */
  readonly nullable?: boolean;

  /** Optional permanent lineage-scoped column UID. */
  readonly fieldUid?: number;

  /** Optional bundle-local confidentiality class ID (`defineConfClass`). */
  readonly declaredConfId?: number;

  /** Optional writer integrity floor required to populate this column. */
  readonly requiredIntegFloor?: readonly string[];

  /** Optional default scalar value stamped when omitted on write. */
  readonly defaultValue?: string | number | boolean | null;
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
  : K extends "decimal128" ? number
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

/** Read-only typed relation handle imported via `defineWishRelation` or queried in handlers. */
export interface DslReadonlyRelationHandle<
  Cols extends Record<string, DslColumnSpec> = Record<string, DslColumnSpec>,
> {
  /** Phantom column map preserved for TypeScript row inference. */
  readonly __relationCols?: Cols;

  /** Returns `true` when `primaryKey` exists in the relation. */
  has(primaryKey: string): boolean;

  /** Point-reads the tuple at `primaryKey` (`read_tuple` in `.wasm`). */
  get(primaryKey: string): RowOfColumns<Cols>;

  /** Lists `\n`-joined primary keys matching `prefix` up to `limit` (`relation_keys` in `.wasm`). */
  keys(prefix?: string, limit?: number): string;

  /** Returns the authenticated author DID recorded on `primaryKey` (`tuple_author_did` in `.wasm`). */
  authorOf(primaryKey: string): string;
}

/** Typed mutable relation or statement handle available inside compiled handlers and views. */
export interface DslRelationHandle<
  Cols extends Record<string, DslColumnSpec> = Record<string, DslColumnSpec>,
> extends DslReadonlyRelationHandle<Cols> {
  /** Writes or updates the tuple at `primaryKey` (`write_tuple` in `.wasm`). */
  set(
    primaryKey: string,
    values: WriteRowOfColumns<Cols>,
    targetMaxConfId?: number,
  ): void;

  /** Deletes the tuple at `primaryKey` (`delete_tuple` in `.wasm`). */
  delete(primaryKey: string, targetMaxConfId?: number): void;
}

/** Declares a bundle-local confidentiality class ID mapped to CFC confidentiality atoms. */
export function defineConfClass(
  _id: number,
  _atoms: readonly string[],
): number {
  return forbidDirectHostExecution("defineConfClass");
}

/** Declarative schema options for `defineRelation`. */
export interface DefineRelationSpec<
  Cols extends Record<string, DslColumnSpec>,
> {
  /** Optional explicit numeric relation ID within the bundle. */
  readonly relationId?: number;

  /** Optional explicit layout descriptor version ID. */
  readonly descriptorId?: number;

  /** Primary-key column name or composite primary-key column tuple. */
  readonly primaryKey: (keyof Cols & string) | readonly (keyof Cols & string)[];

  /** Physical column map in layout order. */
  readonly columns: Cols;

  /** Compile-time CFC §8.17 row-skip policy (`"forbidden"` default). */
  readonly skipPolicy?: SkipPolicy;

  /** Optional default existence confidentiality class ID (`defineConfClass`). */
  readonly declaredConfId?: number;

  /** Maximum existence confidentiality admitted into the shared partition. */
  readonly sharedPartitionMaxExistenceConfId?: number;

  /** Principals or roles authorized to write to this relation. */
  readonly writeAuthorizedPrincipals?: readonly string[];

  /** Optional physical slot index holding the row owner's principal DID. */
  readonly ownerPrincipalSlot?: number;

  /** Optional column name holding the row owner's principal DID. */
  readonly ownerColumn?: keyof Cols & string;

  /** Optional physical slot index holding a recipient principal DID. */
  readonly recipientPrincipalSlot?: number;

  /** Optional column name holding a recipient principal DID. */
  readonly recipientColumn?: keyof Cols & string;

  /** Whether writes stamp `authored-by` for the authenticated caller DID. */
  readonly stampAuthoredByCaller?: boolean;

  /** Whether writes stamp `represents-principal` for the authenticated caller DID. */
  readonly stampRepresentsCaller?: boolean;
}

/** Declarative schema options for `defineStatement`. */
export interface DefineStatementSpec<
  Cols extends Record<string, DslColumnSpec>,
> {
  /** Optional explicit numeric relation ID within the bundle. */
  readonly relationId?: number;

  /** Optional explicit layout descriptor version ID. */
  readonly descriptorId?: number;

  /** Primary-key column name or composite primary-key column tuple. */
  readonly primaryKey: (keyof Cols & string) | readonly (keyof Cols & string)[];

  /** Physical column map in layout order. */
  readonly columns: Cols;

  /** Compile-time CFC §8.17 row-skip policy (`"forbidden"` default). */
  readonly skipPolicy?: SkipPolicy;

  /** Optional default existence confidentiality class ID (`defineConfClass`). */
  readonly declaredConfId?: number;

  /** Maximum existence confidentiality admitted into the shared partition. */
  readonly sharedPartitionMaxExistenceConfId?: number;

  /** Whether cross-space statements emit rate-bounded target notices. */
  readonly announcedAcrossSpaces?: boolean;

  /** Principals or roles authorized to write to this statement table. */
  readonly writeAuthorizedPrincipals?: readonly string[];

  /** Optional column name holding a recipient principal DID. */
  readonly recipientColumn?: keyof Cols & string;

  /** Whether writes stamp `authored-by` for the authenticated caller DID. */
  readonly stampAuthoredByCaller?: boolean;

  /** Physical column names forming a stand-off statement composite key. */
  readonly statementKeyColumns?: {
    readonly subject: keyof Cols & string;
    readonly target: keyof Cols & string;
    readonly issuer: keyof Cols & string;
    readonly id: keyof Cols & string;
    readonly payload: keyof Cols & string;
  };
}

/** Declarative schema options for `defineWishRelation`. */
export interface DefineWishRelationSpec<
  Cols extends Record<string, DslColumnSpec>,
> {
  /** Optional explicit numeric relation ID within the bundle. */
  readonly relationId?: number;

  /** Optional explicit layout descriptor version ID. */
  readonly descriptorId?: number;

  /** Symbolic alias bound to the wished foreign space. */
  readonly spaceAlias: string;

  /** Optional canonical wish query string (defaults to `spaceAlias`). */
  readonly wishQuery?: string;

  /** Exported view name read from the wished foreign space. */
  readonly viewName: string;

  /** Primary-key column name or composite primary-key column tuple. */
  readonly primaryKey: (keyof Cols & string) | readonly (keyof Cols & string)[];

  /** Expected foreign view output column map in layout order. */
  readonly columns: Cols;

  /** Compile-time CFC §8.17 row-skip policy (`"audited"` default for foreign views). */
  readonly skipPolicy?: SkipPolicy;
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

/** Declares a read-only cross-space `wish` relation backed by a foreign view. */
export function defineWishRelation<Cols extends Record<string, DslColumnSpec>>(
  _name: string,
  _spec: DefineWishRelationSpec<Cols>,
): DslReadonlyRelationHandle<Cols> {
  return forbidDirectHostExecution("defineWishRelation");
}

/** Parameter spec for `defineHandler` and parameterized `defineView`. */
export interface DslHandlerParamSpec {
  /** Parameter identifier in source order. */
  readonly name: string;

  /** Static `TypedSSA` value type expected at this argument index. */
  readonly kind: SsaValueType;

  /** Whether callers may omit the argument (passing `null` to `arg_is_null`). */
  readonly optional?: boolean;

  /** Automatic kernel-injected context binding when omitted by caller input. */
  readonly systemBinding?:
    | "callerDid"
    | "callerCap"
    | "viewerDid"
    | "spaceDid"
    | "nowMs"
    | "nowNsec"
    | "nowIso"
    | "tzOffsetMin"
    | "eventId";
}

/** Declarative security and parameter manifest for `defineHandler`. */
export interface DefineHandlerSpec<
  Params extends readonly DslHandlerParamSpec[],
> {
  /** Ordered parameter descriptors aligned with `TypedSsaFunction.paramTypes`. */
  readonly params: Params;

  /** Optional explicit `TypedSSA` return type. */
  readonly returnType?: SsaValueType;

  /** Optional hard instruction fuel bound (`<= 50_000`). */
  readonly maxFuel?: number;

  /** Optional attested `<TrustedSurface>` gesture requirement. */
  readonly trustedSurface?: {
    readonly surfaceId: string;
    readonly actionId: string;
  };

  /** Optional caller integrity floor atom kinds required on dispatch. */
  readonly requiredIntegFloor?: readonly string[];

  /** Optional caller confidentiality clearance class ID required on dispatch. */
  readonly requiredClearanceConfId?: number;

  /** Tuples whose `authored-by` integrity claim must match the caller DID. */
  readonly authoredByTupleChecks?: readonly {
    readonly relation: DslReadonlyRelationHandle | number;
    readonly keyParam: string;
  }[];

  /** Parameter name whose string value must equal the authenticated caller DID. */
  readonly ownerKeyParam?: string;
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

/** Declarative UI dispatch options attached to a JSX handler invocation. */
export interface DispatchUiOptions {
  /** Client `uiState` keys cleared to `""` after successful handler commit. */
  readonly clearUiState?: readonly string[];

  /** Client `uiState` key updates applied after successful handler commit. */
  readonly setUiStateAfter?: Readonly<Record<string, unknown>>;

  /** Explicit attested `<TrustedSurface>` action identifier override. */
  readonly actionId?: string;

  /** Explicit attested `<TrustedSurface>` surface identifier override. */
  readonly surfaceId?: string;
}

/** Compiled handler token referenced in JSX or pattern exports. */
export interface CompiledHandlerRef<
  Args = Record<string, unknown>,
  Ret = unknown,
> {
  /** Phantom argument map preserved for TypeScript inference. */
  readonly __handlerArgs?: Args;

  /** Phantom return type preserved for TypeScript inference. */
  readonly __handlerRet?: Ret;

  /** Binds declarative JSX event arguments and post-commit UI state mutations. */
  (
    bindings?: Partial<Record<keyof Args, unknown>>,
    uiOptions?: DispatchUiOptions,
  ): () => void;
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

/** Single measure specification inside a multi-measure `.aggregate(...)` call. */
export interface DslAggregateMeasureSpec<ColName extends string = string> {
  /** Output column name emitted for this measure. */
  readonly name: string;

  /** Aggregation accumulator kind. */
  readonly kind:
    | "count"
    | "sum_i64"
    | "sum_decimal128"
    | "min_i64"
    | "max_i64"
    | "min_utf8"
    | "max_utf8"
    | "string_agg";

  /** Source column read by value-carrying accumulators. */
  readonly valueColumn?: ColName;

  /** Separator string used by `"string_agg"` (`", "` default). */
  readonly separator?: string;

  /** Whether `"string_agg"` deduplicates repeated values per group. */
  readonly distinct?: boolean;
}

type MeasureTsType<M extends DslAggregateMeasureSpec> = M["kind"] extends
  "string_agg" ? string
  : M["kind"] extends "min_utf8" | "max_utf8" ? string | null
  : M["kind"] extends "min_i64" | "max_i64" ? number | null
  : number;

type InferJoinRow<R> = R extends DslQueryChain<infer Row> ? Row
  : R extends DslReadonlyRelationHandle<infer Cols> ? RowOfColumns<Cols>
  : Record<string, unknown>;

type PrefixedJoinRow<
  RightRow,
  Prefix extends string | undefined,
> = Prefix extends undefined ? Partial<RightRow>
  : Prefix extends "" ? Partial<RightRow>
  : Prefix extends `${string}_` | `${string}.` | `${string}:` ? {
      readonly [K in keyof RightRow & string as `${Prefix}${K}`]: RightRow[K];
    }
  : {
    readonly [K in keyof RightRow & string as `${Prefix}${Capitalize<K>}`]:
      RightRow[K];
  };

/** Fluent relational query builder lowered to `GraphIr` + `.wasm` kernels. */
export interface DslQueryChain<Row> {
  /** Retains rows satisfying `predicate` (`filter` operator + `.wasm` kernel). */
  filter(predicate: (row: Row) => boolean): DslQueryChain<Row>;

  /** Projects each row into a typed output row (`map_project` + `.wasm` kernel). */
  map<OutRow extends Record<string, unknown>>(
    project: (row: Row) => OutRow,
  ): DslQueryChain<OutRow>;

  /** Left-joins a stand-off `Statement` table under CFC §8.17 `acceptScope` and `rowMode`. */
  withAspect<StmtCols extends Record<string, DslColumnSpec>>(
    statement: DslReadonlyRelationHandle<StmtCols>,
    options?: {
      readonly leftCapColumn?: keyof Row & string;
      readonly cardinality?: "one" | "many";
      readonly acceptScope?: AcceptScope;
      readonly rowMode?: RowMode;
    },
  ): DslQueryChain<Row>;

  /** Equi-joins `right` on `leftColumn === rightColumn` (`inner_join`). */
  // deno-lint-ignore no-explicit-any
  join<R extends DslQueryChain<any> | DslReadonlyRelationHandle<any>>(
    right: R,
    leftColumn: keyof Row & string,
    rightColumn: string,
  ): DslQueryChain<Row & InferJoinRow<R>>;

  /** Left-equi-joins `right` with schema-derived defaults when unmatched (`left_join`). */
  leftJoin<
    // deno-lint-ignore no-explicit-any
    R extends DslQueryChain<any> | DslReadonlyRelationHandle<any>,
    Prefix extends string | undefined = undefined,
  >(
    right: R,
    leftColumn: keyof Row & string,
    rightColumn: string,
    options?: { readonly rightPrefix?: Prefix },
  ): DslQueryChain<Row & PrefixedJoinRow<InferJoinRow<R>, Prefix>>;

  /** Groups by `groupBy` and computes multiple typed incremental measures (`aggregate`). */
  aggregate<
    const GroupBy extends readonly (keyof Row & string)[],
    const Measures extends readonly DslAggregateMeasureSpec<
      keyof Row & string
    >[],
  >(options: {
    readonly groupBy: GroupBy;
    readonly measures: Measures;
    readonly rowMode?: RowMode;
  }): DslQueryChain<
    & Pick<Row, GroupBy[number]>
    & {
      readonly [M in Measures[number] as M["name"]]: MeasureTsType<M>;
    }
  >;

  /** Groups by `groupBy` and computes a single `count` or `sum` measure (`aggregate`). */
  aggregate(options: {
    readonly groupBy: readonly (keyof Row & string)[];
    readonly kind: "count" | "sum_i64" | "sum_decimal128";
    readonly valueColumn?: keyof Row & string;
    readonly rowMode?: RowMode;
  }): DslQueryChain<Record<string, string | number>>;

  /** Deduplicates projected key columns (`distinct`). */
  distinct(columns: readonly (keyof Row & string)[]): DslQueryChain<Row>;

  /** Retains the top `limit` rows ordered by `orderByColumn` (`top_k`). */
  topK(
    orderByColumn: keyof Row & string,
    direction: "asc" | "desc",
    limit: number,
  ): DslQueryChain<Row>;
}

/** Starts a relational `GraphIr` pipeline over `relation`. */
export function scan<Cols extends Record<string, DslColumnSpec>>(
  _relation: DslReadonlyRelationHandle<Cols>,
): DslQueryChain<RowOfColumns<Cols>> {
  return forbidDirectHostExecution("scan");
}

/** Options for `defineView`. */
export interface DefineViewOptions<
  Params extends readonly DslHandlerParamSpec[] =
    readonly DslHandlerParamSpec[],
> {
  /** Optional query or environment parameters passed to view kernels. */
  readonly params?: Params;

  /** Optional output column name enabling `O(1)` keyed view lookups. */
  readonly keyLookupColumn?: string;

  /** Optional explicit output relation descriptor override. */
  readonly outputRelation?: DslReadonlyRelationHandle;
}

/** Compiled view reference token usable in exports and declarative JSX templates. */
export interface CompiledViewRef<Row = unknown> {
  /** Phantom row type preserved for TypeScript inference. */
  readonly __viewRow?: Row;

  /** Renders each cleared view row through a declarative JSX `repeat` template. */
  map<U>(render: (row: Row) => U): U;
}

/**
 * Declares a compiled incremental `GraphIr` view with `.wasm` scalar kernels,
 * either directly from a query chain or parameterized over typed `params`.
 */
// Unparameterized or options-trailing query chain view.
export function defineView<Row>(
  _name: string,
  _query: DslQueryChain<Row>,
  _options?: DefineViewOptions,
): CompiledViewRef<Row>;
// Parameterized view receiving typed `env` bindings in `.filter` / `.map` kernels.
export function defineView<
  const Params extends readonly DslHandlerParamSpec[],
  Row,
>(
  _name: string,
  _spec: DefineViewOptions<Params>,
  _build: (env: HandlerArgsObject<Params>) => DslQueryChain<Row>,
): CompiledViewRef<Row>;
export function defineView<Row>(
  _name: string,
  _queryOrSpec: unknown,
  _optionsOrBuild?: unknown,
): CompiledViewRef<Row> {
  return forbidDirectHostExecution("defineView");
}

/** Constructs an immutable projected tuple inside a pure `.wasm` `map` kernel. */
export function makeTuple<Cols extends Record<string, DslColumnSpec>>(
  _relation: DslReadonlyRelationHandle<Cols>,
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

/** Returns `true` when the caller holds clearance for `confId` (`caller_has_clearance` in `.wasm`). */
export function callerHasClearance(_confId: number): boolean {
  return forbidDirectHostExecution("callerHasClearance");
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

/** Converts a 64-bit integer register to canonical IEEE-754 `f64` (`i64_to_f64` in `.wasm`). */
export function i64ToF64(_value: number): number {
  return forbidDirectHostExecution("i64ToF64");
}

/** Truncates an `f64` register to saturating 64-bit integer (`f64_to_i64` in `.wasm`). */
export function f64ToI64(_value: number): number {
  return forbidDirectHostExecution("f64ToI64");
}

/** Tests whether `text` matches non-backtracking Thompson NFA `pattern` (`regex_match` in `.wasm`). */
export function regexMatch(_text: string, _pattern: string): boolean {
  return forbidDirectHostExecution("regexMatch");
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

/** Counts extended Unicode grapheme clusters in `text` (`str_grapheme_count` in `.wasm`). */
export function strGraphemeCount(_text: string): number {
  return forbidDirectHostExecution("strGraphemeCount");
}

/** Reads the `index`-th extended Unicode grapheme cluster (`str_grapheme_at` in `.wasm`). */
export function strGraphemeAt(_text: string, _index: number): string {
  return forbidDirectHostExecution("strGraphemeAt");
}

/** Slices `text` by Unicode scalar codepoint indices `[start, end)` (`str_codepoint_slice` in `.wasm`). */
export function strCodepointSlice(
  _text: string,
  _start: number,
  _end: number,
): string {
  return forbidDirectHostExecution("strCodepointSlice");
}

/** Finds the first Unicode scalar codepoint index of `needle` in `text`, or `-1` (`str_index_of` in `.wasm`). */
export function strIndexOf(_text: string, _needle: string): number {
  return forbidDirectHostExecution("strIndexOf");
}

/** Replaces all occurrences of `from` with `to` in `text` (`str_replace_all` in `.wasm`). */
export function strReplaceAll(
  _text: string,
  _from: string,
  _to: string,
): string {
  return forbidDirectHostExecution("strReplaceAll");
}

/** Reads a client-local UI state slot inside a declarative JSX `[UI]` template. */
export function uiState(_key: string, _defaultValue?: string): string {
  return forbidDirectHostExecution("uiState");
}

/** Binds an input/change event in JSX directly to a client-local `uiState` key. */
export function bindUiState(_key: string): (event?: unknown) => void {
  return forbidDirectHostExecution("bindUiState");
}

/** Mutates one or more client-local `uiState` keys from a declarative JSX event. */
export function setUiState(
  _updates: Readonly<Record<string, unknown>>,
): () => void {
  return forbidDirectHostExecution("setUiState");
}

/** Reads the live cleared row count of a compiled view inside a JSX `[UI]` template. */
export function viewCount(_view: CompiledViewRef): number {
  return forbidDirectHostExecution("viewCount");
}

/**
 * Compile-time attribute contract for `<cf-markdown>` elements in compiled
 * pattern JSX. Global `JSX.IntrinsicElements["cf-markdown"]` is supplied by
 * `@commonfabric/html`'s `jsx.d.ts` alongside the rest of the `cf-*` suite.
 */
export interface CfMarkdownIntrinsicProps {
  /** Markdown document string rendered inside `<cf-markdown>`. */
  readonly content?: string;

  /** Reduces paragraph spacing for compact list or comment display. */
  readonly compact?: boolean;

  /** Visual variant (`"default"` or `"inverse"`). */
  readonly variant?: "default" | "inverse";

  /** Displays a streaming cursor indicator at the end of the content. */
  readonly streaming?: boolean;
}

declare global {
  namespace JSX {
    interface IntrinsicElements {
      "cf-each": {
        // deno-lint-ignore no-explicit-any
        readonly view: CompiledViewRef<any>;
        readonly params?: Readonly<Record<string, unknown>>;
        readonly key?: string;
        readonly empty?: unknown;
        // deno-lint-ignore no-explicit-any
        readonly children?: ((row: any) => unknown) | unknown;
      };
    }
  }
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
