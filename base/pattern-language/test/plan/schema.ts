/**
 * Version 1 compiled-row plan schema. Declaration order within records and the
 * explicit variant tags match the Rust IR in `runtime/core/ir/src/plan`.
 * The codecs and TypeScript model share these declarations.
 */

import {
  blob,
  bool,
  type Codec,
  component,
  fixedBytes,
  i64,
  lazy,
  list,
  map,
  number,
  option,
  record,
  set,
  tagged,
  text,
  u32,
  u64,
  utf8,
  type Value,
} from "./wire.ts";

const digest = fixedBytes(32);

/** Constant identifier. */
export type ConstantId = number;

/** Effect identifier. */
export type EffectId = number;

/** Export field identifier. */
export type ExportFieldId = number;

/** Export query identifier. */
export type ExportQueryId = number;

/** Field identifier. */
export type FieldId = number;

/** Function identifier. */
export type FunctionId = number;

/** Handler identifier. */
export type HandlerId = number;

/** Hole identifier. */
export type HoleId = number;

/** Input identifier. */
export type InputId = number;

/** Interface identifier. */
export type InterfaceId = number;

/** Library op identifier. */
export type LibraryOpId = number;

/** Lineage identifier. */
export type LineageId = Uint8Array;

/** Local identifier. */
export type LocalId = number;

/** Node identifier. */
export type NodeId = number;

/** Parameter identifier. */
export type ParameterId = number;

/** SHA-256 digest of the canonical executable frame. */
export type PlanHash = Uint8Array;

/** Policy identifier. */
export type PolicyId = number;

/** Profile hash identifier. */
export type ProfileHash = Uint8Array;

/** Query identifier. */
export type QueryId = number;

/** Relation identifier. */
export type RelationId = number;

/** Rule identifier. */
export type RuleId = number;

/** Search index identifier. */
export type SearchIndexId = number;

/** Permanent identity site encoded as 32 bytes. */
export type SiteId = Uint8Array;

/** Sub-plan use identifier. */
export type SubPlanUseId = number;

/** Template identifier. */
export type TemplateId = number;

/** Type identifier. */
export type TypeId = number;

/** Value identifier. */
export type ValueId = number;

/** Verb identifier. */
export type VerbId = number;

/** View identifier. */
export type ViewId = number;

const formatVersion: Codec<number> = {
  read(reader) {
    const version = u32.read(reader);
    if (version !== 1) reader.fail("UnsupportedFormat");
    return version;
  },
  write(writer, version) {
    if (version !== 1) writer.fail("UnsupportedFormat");
    u32.write(writer, version);
  },
};

const header = record({
  formatVersion,
  languageVersion: u32,
  executionProfile: digest,
  lineage: digest,
});

/** Header. */
export type Header = Value<typeof header>;

const refKind = tagged({
  RowRef: [0, { rowType: u32 }],
  FieldRef: [1, { rowType: u32, field: u32 }],
  Writable: [2, { rowType: u32, field: u32 }],
  Collection: [3, { rowType: u32 }],
  Output: [4, { rowType: u32 }],
  Query: [5, { signature: u32 }],
  Members: [6, { interface: u32 }],
  PerRowRef: [7, { interface: u32, owner: u32 }],
  PatternRef: [8, { interface: u32 }],
  Verb: [9, { signature: u32 }],
  Instance: [10, { interface: u32 }],
});

/** Ref kind. */
export type RefKind = Value<typeof refKind>;

const vectorSource = tagged({
  Numbers: [0],
  Effect: [1, { sink: u32 }],
  Embedding: [2, { sink: utf8, repeatable: bool }],
});

/** Vector source. */
export type VectorSource = Value<typeof vectorSource>;

const unavailableReason = tagged({
  Pending: [0],
  Syncing: [1],
  Refused: [2],
  Error: [3],
  Obsolete: [4],
});

/** Unavailable reason. */
export type UnavailableReason = Value<typeof unavailableReason>;

const fieldType = record({
  ty: u32,
  optional: bool,
  requiresIntegrity: option(u32),
});

/** Field type. */
export type FieldType = Value<typeof fieldType>;

const scope = tagged({
  PerSpace: [0],
  PerUser: [1],
  PerSession: [2],
});

/** Scope. */
export type Scope = Value<typeof scope>;

const rowKind = tagged({
  Record: [0],
  Statement: [1, { subject: u32 }],
});

/** Row kind. */
export type RowKind = Value<typeof rowKind>;

const storageClass = tagged({
  Packed: [0],
  Column: [1],
  CollaborativeText: [2],
  Presence: [3],
});

/** Storage class. */
export type StorageClass = Value<typeof storageClass>;

const nestedMember = tagged({
  RecordField: [0, { slot: u32 }],
  UnionCase: [1, { tag: u32 }],
});

/** Nested member. */
export type NestedMember = Value<typeof nestedMember>;

const derivedKind = tagged({
  Grouped: [0],
  PerRow: [1],
  Kept: [2],
});

/** Derived kind. */
export type DerivedKind = Value<typeof derivedKind>;

const textSearchField = record({
  column: u32,
  weight: number,
});

/** Text search field. */
export type TextSearchField = Value<typeof textSearchField>;

const metric = tagged({
  Cosine: [0],
  Euclidean: [1],
});

const searchSpec = tagged({
  Text: [0, { weights: option(list(number)), any: bool, prefix: bool }],
  Vector: [1, { metric }],
});

/** Settings for exact scoring over the selected search keys. */
export type SearchSpec = Value<typeof searchSpec>;
/** Metric. */
export type Metric = Value<typeof metric>;

const constant = tagged({
  Value: [0, { ty: u32, value: lazy<Literal>(() => literal) }],
  Regex: [1, {
    source: text,
    global: bool,
    ignoreCase: bool,
    multiline: bool,
    dotAll: bool,
    unicode: bool,
  }],
  RegexSets: [2, {
    source: text,
    global: bool,
    ignoreCase: bool,
    multiline: bool,
    dotAll: bool,
  }],
});

/** Constant. */
export type Constant = Value<typeof constant>;

const literalField = record({
  field: u32,
  value: lazy<Literal>(() => literal),
});

/** Literal field. */
export type LiteralField = Value<typeof literalField>;

const vectorOrigin = tagged({
  Numbers: [0],
  Model: [1, { digest: digest }],
});

/** Vector origin. */
export type VectorOrigin = Value<typeof vectorOrigin>;

const effectDef = record({
  sink: text,
  request: u32,
  response: u32,
  repeatable: bool,
  receiver: u32,
  requestLabel: lazy<LabelExpr>(() => labelExpr),
});

/** Effect definition. */
export type EffectDef = Value<typeof effectDef>;

const subPlanTarget = tagged({
  Plan: [0, { hash: digest }],
  Reference: [1, { interface: u32 }],
});

/** Sub plan target. */
export type SubPlanTarget = Value<typeof subPlanTarget>;

const subPlanMode = tagged({
  Once: [0],
  PerRow: [1, { query: u32 }],
});

/** Sub plan mode. */
export type SubPlanMode = Value<typeof subPlanMode>;

/** Binding in the executable plan. */
export type Binding =
  | { readonly variant: "Input"; readonly input: InputId }
  | { readonly variant: "Constant"; readonly constant: ConstantId }
  | { readonly variant: "Compute"; readonly function: FunctionId }
  | {
    readonly variant: "Query";
    readonly query: QueryId;
    readonly captured: ReadonlyMap<ParameterId, Binding>;
  }
  | { readonly variant: "Column"; readonly field: FieldId }
  | {
    readonly variant: "FieldRef";
    readonly row: FieldId;
    readonly field: FieldId;
  }
  | { readonly variant: "Collection"; readonly relation: RelationId }
  | {
    readonly variant: "Verb";
    readonly handler: HandlerId;
    readonly state: ReadonlyMap<ParameterId, Binding>;
  }
  | {
    readonly variant: "Output";
    readonly instance: SubPlanUseId;
    readonly view: ViewId;
  };

const binding: Codec<Binding> = tagged({
  Input: [0, { input: u32 }],
  Constant: [1, { constant: u32 }],
  Compute: [2, { function: u32 }],
  Query: [3, { query: u32, captured: map(u32, lazy<Binding>(() => binding)) }],
  Column: [4, { field: u32 }],
  FieldRef: [5, { row: u32, field: u32 }],
  Collection: [6, { relation: u32 }],
  Verb: [7, { handler: u32, state: map(u32, lazy<Binding>(() => binding)) }],
  Output: [8, { instance: u32, view: u32 }],
});

const exportName = record({
  current: text,
  former: set(text),
});

/** Export name. */
export type ExportName = Value<typeof exportName>;

const contractField = record({
  name: exportName,
  ty: fieldType,
});

/** Contract field. */
export type ContractField = Value<typeof contractField>;

const contractVerb = record({
  name: exportName,
  argumentRowType: u32,
  result: u32,
  callerRequirements: option(u32),
});

/** Contract verb. */
export type ContractVerb = Value<typeof contractVerb>;

const workCounts = record({
  rowsReturned: bool,
  changesSinceRead: bool,
  relationsScanned: set(u32),
  referenceHops: u32,
  otherSpaces: u32,
  firstResultRoundTrips: u32,
});

/** Work counts. */
export type WorkCounts = Value<typeof workCounts>;

const collectionRead = tagged({
  None: [0],
  Point: [1],
  Set: [2],
  TextSearch: [3, { relations: set(u32), indexed: bool }],
  VectorSearch: [4, { relations: set(u32), indexed: bool }],
});

/** Collection read. */
export type CollectionRead = Value<typeof collectionRead>;

const sourceSpan = record({
  file: u32,
  start: u32,
  length: u32,
});

/** Source span. */
export type SourceSpan = Value<typeof sourceSpan>;

const diagnosticSeverity = tagged({
  Error: [0],
  Notice: [1],
});

/** Diagnostic severity. */
export type DiagnosticSeverity = Value<typeof diagnosticSeverity>;

const debugEntity = tagged({
  Type: [0, { ty: u32 }],
  Relation: [1, { relation: u32 }],
  Field: [2, { relation: u32, field: u32 }],
  Function: [3, { function: u32 }],
  Input: [4, { input: u32 }],
  View: [5, { view: u32 }],
  Verb: [6, { verb: u32 }],
  Policy: [7, { policy: u32 }],
});

/** Debug entity. */
export type DebugEntity = Value<typeof debugEntity>;

const influenceKind = tagged({
  Value: [0],
  Destination: [1],
  Branch: [2],
});

/** Influence kind. */
export type InfluenceKind = Value<typeof influenceKind>;

const functionType = tagged({
  Null: [0],
});

/** Types reserved for transient values in function bodies and signatures. */
export type FunctionType = Value<typeof functionType>;

const functionKind = tagged({
  Pure: [0],
  Handler: [1],
});

/** Function kind. */
export type FunctionKind = Value<typeof functionKind>;

const arm = record({
  arguments: list(u32),
  body: lazy<Block>(() => block),
});

/** Arm. */
export type Arm = Value<typeof arm>;

const branchKind = tagged({
  Leave: [0],
  Continue: [1],
});

/** Branch kind. */
export type BranchKind = Value<typeof branchKind>;

const recordEntry = record({
  field: u32,
  value: u32,
});

/** Record entry. */
export type RecordEntry = Value<typeof recordEntry>;

const mapEntry = record({
  key: u32,
  value: u32,
});

/** Map entry. */
export type MapEntry = Value<typeof mapEntry>;

const outOfRange = tagged({
  Fault: [0],
  Absent: [1],
});

/** Out of range. */
export type OutOfRange = Value<typeof outOfRange>;

const cardinality = tagged({
  Many: [0],
  OptionalRow: [1],
});

/** Cardinality. */
export type Cardinality = Value<typeof cardinality>;

const arithmetic = tagged({
  Add: [0],
  Subtract: [1],
  Multiply: [2],
  Divide: [3],
  Remainder: [4],
  Power: [5],
});

/** Arithmetic. */
export type Arithmetic = Value<typeof arithmetic>;

const comparison = tagged({
  Equal: [0],
  NotEqual: [1],
  Less: [2],
  LessEqual: [3],
  Greater: [4],
  GreaterEqual: [5],
});

/** Comparison. */
export type Comparison = Value<typeof comparison>;

const numericType = tagged({
  Number: [0],
  Int: [1],
  Decimal: [2, { scale: u32 }],
});

/** Numeric type. */
export type NumericType = Value<typeof numericType>;

const rounding = tagged({
  TowardZero: [0],
  Floor: [1],
  Ceiling: [2],
  HalfEven: [3],
  HalfAwayFromZero: [4],
});

/** Rounding. */
export type Rounding = Value<typeof rounding>;

const conversionLoss = tagged({
  Fault: [0],
  Round: [1, { rounding: rounding }],
  Saturate: [2],
});

/** Conversion loss. */
export type ConversionLoss = Value<typeof conversionLoss>;

const fieldUse = record({
  relation: u32,
  field: u32,
});

/** Field use. */
export type FieldUse = Value<typeof fieldUse>;

const eventTarget = tagged({
  Handler: [0, { handler: u32 }],
  Member: [1, { interface: u32, verb: u32 }],
  VerbParameter: [2, { parameter: u32 }],
});

/** Event target. */
export type EventTarget = Value<typeof eventTarget>;

const contextValue = tagged({
  Principal: [0],
  Time: [1],
  Random: [2],
  Owner: [3],
  SessionKey: [4],
});

/** Context value. */
export type ContextValue = Value<typeof contextValue>;

const instructionSite = record({
  function: u32,
  blockPath: list(u32),
  instruction: u32,
});

/** Instruction site. */
export type InstructionSite = Value<typeof instructionSite>;

const parameterSource = tagged({
  Caller: [0],
  Viewer: [1],
  CurrentDate: [2],
  TimeBucket: [3, { seconds: u64 }],
  Owner: [4],
  Locale: [5],
  TimeZone: [6],
  Input: [7, { input: u32 }],
});

/** Parameter source. */
export type ParameterSource = Value<typeof parameterSource>;

const guardedInput = record({
  parameter: u32,
  path: list(u32),
  consumer: u32,
});

/** Guarded input. */
export type GuardedInput = Value<typeof guardedInput>;

const queryEdge = record({
  node: u32,
  rowType: u32,
});

/** Query edge. */
export type QueryEdge = Value<typeof queryEdge>;

const subKey = record({
  key: u32,
  site: digest,
});

/** The key function and permanent identity site for a one-to-many projection. */
export type SubKey = Value<typeof subKey>;

const collectionSource = tagged({
  Relation: [0, { relation: u32 }],
  Binding: [1, { input: u32 }],
  Query: [2, { query: u32 }],
  Field: [3, { field: fieldUse }],
});

/** Collection source. */
export type CollectionSource = Value<typeof collectionSource>;

const queryArgument = tagged({
  Parameter: [0, { id: u32 }],
  Constant: [1, { id: u32 }],
  Column: [2, { field: u32 }],
  Compute: [3, { function: u32 }],
  GuardedParameter: [4, { id: u32, path: list(u32), available: bool }],
  ComputeWithParameter: [5, { id: u32, function: u32 }],
});

/** Query argument. */
export type QueryArgument = Value<typeof queryArgument>;

const joinKey = record({
  left: u32,
  right: u32,
});

/** Join key. */
export type JoinKey = Value<typeof joinKey>;

const joinKind = tagged({
  Inner: [0],
  Left: [1, { matched: u32 }],
});

/** Join kind. */
export type JoinKind = Value<typeof joinKind>;

const aggregateKind = tagged({
  Count: [0],
  Sum: [1],
  Min: [2],
  Max: [3],
  Exists: [4],
  Average: [5],
  Collect: [6],
});

/** Aggregate kind. */
export type AggregateKind = Value<typeof aggregateKind>;

const windowAnchor = tagged({
  Start: [0],
  End: [1],
  Cursor: [2, { value: queryArgument }],
  Slice: [3],
});

/** Window anchor. */
export type WindowAnchor = Value<typeof windowAnchor>;

const orderColumn = tagged({
  Field: [0, { field: u32 }],
  InputOrder: [1],
  RowIdentity: [2],
});

/** Order column. */
export type OrderColumn = Value<typeof orderColumn>;

const direction = tagged({
  Ascending: [0],
  Descending: [1],
});

/** Direction. */
export type Direction = Value<typeof direction>;

const textMatch = tagged({
  All: [0],
  Any: [1],
});

/** Text match. */
export type TextMatch = Value<typeof textMatch>;

const elementIdentity = tagged({
  Untraced: [0],
  Input: [1, { from: u32 }],
  Join: [2, { left: u32, right: u32, site: digest }],
  Group: [3, { key: u32, site: digest }],
  Distinct: [4, { key: u32, site: digest }],
  SubKey: [5, { from: u32, key: u32, site: digest }],
});

/** How an output element obtains its identity. Derived traces carry the operator's site. */
export type ElementIdentity = Value<typeof elementIdentity>;

const viewInput = tagged({
  Relation: [0, { relation: u32 }],
  ThroughField: [1, { field: fieldUse, target: u32 }],
  Binding: [2, { input: u32 }],
  BindingRelation: [3, { input: u32, relation: u32 }],
  Override: [4, { field: fieldUse }],
  PolicyPosition: [5],
  GrantPosition: [6],
  Viewer: [7],
  CurrentDate: [8],
  TimeBucket: [9, { seconds: u64 }],
  NextExpiry: [10, { relation: u32 }],
  MirrorPosition: [11, { input: u32 }],
  Members: [12, { collection: collectionSource, interface: u32 }],
  View: [13, { view: u32 }],
});

/** View input. */
export type ViewInput = Value<typeof viewInput>;

const rowSetMode = tagged({
  Strict: [0],
  Skip: [1],
});

/** Row set mode. */
export type RowSetMode = Value<typeof rowSetMode>;

const evaluation = tagged({
  Recompute: [0],
  Incremental: [1],
});

/** Evaluation. */
export type Evaluation = Value<typeof evaluation>;

const demand = tagged({
  Maintained: [0],
  Parked: [1],
  Cold: [2],
});

/** Demand. */
export type Demand = Value<typeof demand>;

const ruleTrigger = tagged({
  Change: [0],
  Demand: [1, { view: u32 }],
  Schedule: [2, { schedule: text }],
  Freshness: [3, { seconds: u64 }],
});

/** Rule trigger. */
export type RuleTrigger = Value<typeof ruleTrigger>;

const ruleMode = tagged({
  EveryOccurrence: [0],
  LatestState: [1],
});

/** Rule mode. */
export type RuleMode = Value<typeof ruleMode>;

const ruleBudget = record({
  fuel: u64,
  effects: u32,
  intervalSeconds: u64,
});

/** Rule budget. */
export type RuleBudget = Value<typeof ruleBudget>;

/** AtomParameter in the executable plan. */
export type AtomParameter =
  | { readonly variant: "Bool"; readonly value: boolean }
  | { readonly variant: "Int"; readonly value: bigint }
  | { readonly variant: "Text"; readonly value: string }
  | { readonly variant: "Principal"; readonly value: string }
  | { readonly variant: "Time"; readonly ticks: bigint }
  | { readonly variant: "Digest"; readonly bytes: Uint8Array }
  | { readonly variant: "Field"; readonly field: FieldUse }
  | { readonly variant: "Input"; readonly input: InputId }
  | { readonly variant: "Parameter"; readonly parameter: ParameterId }
  | { readonly variant: "Context"; readonly value: ContextValue }
  | { readonly variant: "Tuple"; readonly values: readonly AtomParameter[] }
  | { readonly variant: "Policy"; readonly policy: PolicyId }
  | { readonly variant: "Bytes"; readonly bytes: Uint8Array };

const atomParameter: Codec<AtomParameter> = tagged({
  Bool: [0, { value: bool }],
  Int: [1, { value: i64 }],
  Text: [2, { value: text }],
  Principal: [3, { value: text }],
  Time: [4, { ticks: i64 }],
  Digest: [5, { bytes: digest }],
  Field: [6, { field: fieldUse }],
  Input: [7, { input: u32 }],
  Parameter: [8, { parameter: u32 }],
  Context: [9, { value: contextValue }],
  Tuple: [10, { values: list(lazy<AtomParameter>(() => atomParameter)) }],
  Policy: [11, { policy: u32 }],
  Bytes: [12, { bytes: blob }],
});

const evidenceBinding = record({
  evidenceKind: u32,
  bindings: map(u32, lazy<AtomParameter>(() => atomParameter)),
});

/** Evidence binding. */
export type EvidenceBinding = Value<typeof evidenceBinding>;

const relationPolicies = record({
  existence: option(u32),
  declaredFloor: option(u32),
  writeCeiling: option(u32),
  authorship: option(u32),
  representedPrincipal: option(u32),
  authorizedWriters: option(u32),
});

/** Relation policies. */
export type RelationPolicies = Value<typeof relationPolicies>;

/** LabelExpr in the executable plan. */
export type LabelExpr =
  | { readonly variant: "Declared"; readonly policy: PolicyId }
  | { readonly variant: "Param"; readonly parameter: ParameterId }
  | { readonly variant: "Field"; readonly field: FieldUse }
  | { readonly variant: "Existence"; readonly relation: RelationId }
  | { readonly variant: "Context"; readonly value: ContextValue }
  | { readonly variant: "Join"; readonly terms: readonly LabelExpr[] }
  | { readonly variant: "Dynamic" };

const labelExpr: Codec<LabelExpr> = tagged({
  Declared: [0, { policy: u32 }],
  Param: [1, { parameter: u32 }],
  Field: [2, { field: fieldUse }],
  Existence: [3, { relation: u32 }],
  Context: [4, { value: contextValue }],
  Join: [5, { terms: list(lazy<LabelExpr>(() => labelExpr)) }],
  Dynamic: [6],
});

const labelTarget = tagged({
  OperatorColumn: [0, { query: u32, node: u32, field: u32 }],
  ElementExistence: [1, { query: u32, node: u32 }],
  ElementOrder: [2, { query: u32, node: u32 }],
  TemplateExistence: [3, { template: u32, node: u32 }],
  FunctionResult: [4, { function: u32 }],
  EffectRequest: [5, { effect: u32 }],
  SinkValue: [6, { site: instructionSite }],
  SinkDestination: [7, { site: instructionSite }],
  SinkBranch: [8, { site: instructionSite }],
});

/** Label target. */
export type LabelTarget = Value<typeof labelTarget>;

const attribute = tagged({
  Constant: [0, { value: u32 }],
  Hole: [1, { hole: u32 }],
});

/** Attribute. */
export type Attribute = Value<typeof attribute>;

const sinkClass = tagged({
  Text: [0],
  Attribute: [1],
  Url: [2],
  Style: [3],
  Trusted: [4, { policy: u32 }],
  ComponentProperty: [5, { property: text }],
  BlobSource: [6],
  InsideLink: [7],
  OutsideLink: [8],
  Title: [9],
});

/** Sink class. */
export type SinkClass = Value<typeof sinkClass>;

const eventBindingTarget = tagged({
  Reviewed: [3, { handler: u32, node: u32, discloses: set(u32) }],
  Handler: [0, { handler: u32 }],
  VerbRef: [1, { reference: lazy<Binding>(() => binding) }],
  FieldRef: [2, { reference: lazy<Binding>(() => binding) }],
});

/** The destination of a gesture. Reference bindings are resolved in the template's context. */
export type EventBindingTarget = Value<typeof eventBindingTarget>;

const eventArgument = tagged({
  Column: [0, { field: u32 }],
  Compute: [1, { function: u32 }],
  Handle: [2, { name: text }],
  Constant: [3, { value: u32 }],
  Payload: [4, { name: text }],
  GuestRow: [5, { name: text, collection: u32 }],
});

/** Event argument. */
export type EventArgument = Value<typeof eventArgument>;

const eventLookup = record({
  query: u32,
  parameters: map(u32, eventArgument),
});

/** Event lookup. */
export type EventLookup = Value<typeof eventLookup>;

const prediction = tagged({
  ConfirmedOnly: [0],
  Predict: [1, { holes: set(u32) }],
  SessionLocal: [2],
});

/** Prediction. */
export type Prediction = Value<typeof prediction>;

const typeDef = tagged({
  Unit: [0],
  Bool: [1],
  Number: [2],
  Int: [3],
  Decimal: [4, { scale: u32 }],
  String: [5],
  Bytes: [6],
  Principal: [7],
  Time: [8],
  Date: [9],
  Opaque: [10],
  Enum: [11, { cases: map(u32, text) }],
  Record: [12, { fields: map(u32, fieldType) }],
  Union: [13, { cases: map(u32, u32) }],
  Array: [14, { element: u32 }],
  Optional: [15, { value: u32 }],
  Row: [16, { fields: map(u32, fieldType) }],
  Reference: [17, { kind: refKind }],
  Signature: [18, { parameters: list(u32), result: u32 }],
  Map: [19, { key: u32, value: u32 }],
  Set: [20, { element: u32 }],
  Available: [21, { value: u32 }],
  UnavailableReason: [22],
  Vector: [23, { source: vectorSource }],
  // Reserved tags: 24.
  FunctionLocal: [25, { ty: functionType }],
  Blob: [26],
});

/** Type definition. */
export type TypeDef = Value<typeof typeDef>;

const nestedPath = record({
  root: u32,
  members: list(nestedMember),
});

/** Nested path. */
export type NestedPath = Value<typeof nestedPath>;

const relationSource = tagged({
  Stored: [0],
  Derived: [1, { query: u32, key: list(u32), kind: derivedKind }],
  Interface: [2, {
    collection: collectionSource,
    interface: u32,
    fields: map(u32, u32),
  }],
  Occurrences: [3, { member: u32, order: u32 }],
});

/** Relation source. */
export type RelationSource = Value<typeof relationSource>;

/** Data literals, including the values used as stored defaults. */
export type Literal =
  | { readonly variant: "Unit" }
  | { readonly variant: "Bool"; readonly value: boolean }
  | { readonly variant: "Number"; readonly value: number }
  | { readonly variant: "Int"; readonly value: bigint }
  | {
    readonly variant: "Decimal";
    readonly coefficient: bigint;
    readonly scale: number;
  }
  | { readonly variant: "String"; readonly value: string }
  | { readonly variant: "Bytes"; readonly value: Uint8Array }
  | { readonly variant: "Time"; readonly ticks: bigint }
  | { readonly variant: "Date"; readonly days: bigint }
  | { readonly variant: "Opaque"; readonly value: Uint8Array }
  | { readonly variant: "Enum"; readonly tag: number }
  | { readonly variant: "Record"; readonly fields: readonly LiteralField[] }
  | {
    readonly variant: "Union";
    readonly tag: number;
    readonly payload: Literal;
  }
  | { readonly variant: "Array"; readonly elements: readonly Literal[] }
  | { readonly variant: "None" }
  | { readonly variant: "Some"; readonly value: Literal }
  | {
    readonly variant: "Vector";
    readonly origin: VectorOrigin;
    readonly components: readonly number[];
  };

const literal: Codec<Literal> = tagged({
  Unit: [0],
  Bool: [1, { value: bool }],
  Number: [2, { value: number }],
  Int: [3, { value: i64 }],
  Decimal: [4, { coefficient: i64, scale: u32 }],
  String: [5, { value: text }],
  Bytes: [6, { value: blob }],
  // Reserved tags: 7.
  Time: [8, { ticks: i64 }],
  Date: [9, { days: i64 }],
  Opaque: [10, { value: blob }],
  Enum: [11, { tag: u32 }],
  Record: [12, { fields: list(literalField) }],
  Union: [13, { tag: u32, payload: lazy<Literal>(() => literal) }],
  Array: [14, { elements: list(lazy<Literal>(() => literal)) }],
  None: [15],
  Some: [16, { value: lazy<Literal>(() => literal) }],
  Vector: [17, { origin: vectorOrigin, components: list(component) }],
  // Tag 18 is reserved.
}, (frame, value) => {
  if (value.variant === "Record") {
    const seen = new Set<number>();
    for (const { field } of value.fields) {
      if (seen.has(field)) frame.fail("DuplicateField", String(field));
      seen.add(field);
    }
  }
});

const subPlanUse = record({
  site: digest,
  target: subPlanTarget,
  bindings: map(u32, lazy<Binding>(() => binding)),
  mode: subPlanMode,
});

/** Sub plan use. */
export type SubPlanUse = Value<typeof subPlanUse>;

const exportField = record({
  name: exportName,
  field: u32,
  ty: fieldType,
});

/** Export field. */
export type ExportField = Value<typeof exportField>;

const diagnostic = record({
  severity: diagnosticSeverity,
  message: utf8,
  span: option(u32),
  related: list(u32),
});

/** Diagnostic. */
export type Diagnostic = Value<typeof diagnostic>;

const influence = record({
  span: u32,
  kind: influenceKind,
  callChain: list(instructionSite),
});

/** Influence. */
export type Influence = Value<typeof influence>;

const branch = record({
  depth: u32,
  kind: branchKind,
  arguments: list(u32),
});

/** A structured branch. Depth zero targets the innermost block or loop. */
export type Branch = Value<typeof branch>;

const exit = tagged({
  Yield: [0, { value: option(u32) }],
  Branch: [1, { target: branch }],
  BranchIf: [2, { condition: u32, yes: branch, no: branch }],
  Return: [3, { value: option(u32) }],
  Fault: [4, { reason: u32 }],
  InvalidValue: [5],
});

/** Exit. */
export type Exit = Value<typeof exit>;

const operation = tagged({
  Constant: [0, { constant: u32 }],
  Not: [1, { value: u32 }],
  BoolEq: [2, { left: u32, right: u32 }],
  NumberArithmetic: [3, { op: arithmetic, left: u32, right: u32 }],
  IntArithmetic: [4, { op: arithmetic, left: u32, right: u32 }],
  DecimalArithmetic: [5, {
    op: arithmetic,
    left: u32,
    right: u32,
    scale: u32,
    rounding: option(rounding),
  }],
  NumberCompare: [6, { op: comparison, left: u32, right: u32 }],
  IntCompare: [7, { op: comparison, left: u32, right: u32 }],
  DecimalCompare: [8, { op: comparison, left: u32, right: u32 }],
  NumberNegate: [9, { value: u32 }],
  IntNegate: [10, { value: u32 }],
  DecimalNegate: [11, { value: u32 }],
  Convert: [12, {
    from: numericType,
    to: numericType,
    value: u32,
    loss: conversionLoss,
  }],
  Library: [13, { op: u32, arguments: list(u32), regex: option(u32) }],
  RecordNew: [14, { fields: list(recordEntry) }],
  RecordGet: [15, { record: u32, field: u32 }],
  RecordWith: [16, { record: u32, fields: list(recordEntry) }],
  OptionalNone: [17],
  OptionalSome: [18, { value: u32 }],
  OptionalIsSome: [19, { value: u32 }],
  OptionalGet: [20, { value: u32 }],
  UnionNew: [21, { tag: u32, value: u32 }],
  UnionTag: [22, { value: u32 }],
  UnionGet: [23, { union: u32, tag: u32 }],
  EnumEq: [24, { left: u32, right: u32 }],
  ArrayNew: [25, { elements: list(u32) }],
  ArrayLen: [26, { array: u32 }],
  ArrayGet: [27, { array: u32, index: u32, outOfRange: outOfRange }],
  ArrayPush: [28, { array: u32, value: u32 }],
  ArraySet: [29, { array: u32, index: u32, value: u32 }],
  ArraySlice: [30, { array: u32, start: u32, end: option(u32) }],
  ArrayConcat: [31, { arrays: list(u32) }],
  MapNew: [32, { entries: list(mapEntry) }],
  MapGet: [33, { map: u32, key: u32 }],
  MapSet: [34, { map: u32, key: u32, value: u32 }],
  MapHas: [35, { map: u32, key: u32 }],
  MapDelete: [36, { map: u32, key: u32 }],
  MapSize: [37, { map: u32 }],
  MapEntries: [38, { map: u32 }],
  SetNew: [39, { values: list(u32) }],
  SetAdd: [40, { set: u32, value: u32 }],
  SetHas: [41, { set: u32, value: u32 }],
  SetDelete: [42, { set: u32, value: u32 }],
  SetSize: [43, { set: u32 }],
  SetValues: [44, { set: u32 }],
  RefEq: [45, { left: u32, right: u32 }],
  RowGet: [46, { row: u32, field: u32 }],
  RowExists: [47, { row: u32 }],
  FieldGet: [48, { reference: u32 }],
  Query: [49, { query: u32, arguments: list(u32), cardinality: cardinality }],
  RowCreate: [50, { relation: u32, site: digest, record: u32 }],
  RowSet: [51, { row: u32, field: u32, value: u32 }],
  RowRemove: [52, { row: u32 }],
  FieldSet: [53, { reference: u32, value: u32 }],
  CollectionAppend: [54, { collection: u32, value: u32 }],
  CollectionInsert: [55, { collection: u32, value: u32, before: u32 }],
  CollectionMove: [56, {
    collection: u32,
    occurrence: u32,
    before: option(u32),
  }],
  CollectionRemove: [57, { collection: u32, occurrence: u32 }],
  InstanceCreate: [58, { subPlan: u32, bindings: map(u32, u32) }],
  PatternRef: [59, { subPlan: u32 }],
  PatternBind: [60, { reference: u32, bindings: map(u32, u32) }],
  InstanceCreateRef: [61, {
    subPlan: u32,
    reference: u32,
    bindings: map(u32, u32),
  }],
  LabelMeets: [62, { value: u32, requirement: u32 }],
  ReasonOf: [63, { input: u32 }],
  Send: [64, { handler: u32, event: u32 }],
  Enqueue: [65, { effect: u32, request: u32 }],
  SendMember: [66, { member: u32, interface: u32, verb: u32, event: u32 }],
  SendVerb: [67, { reference: u32, event: u32 }],
  Context: [68, { value: contextValue }],
  LocalGet: [69, { local: u32 }],
  LocalSet: [70, { local: u32, value: u32 }],
  Block: [71, { arm: arm }],
  If: [72, { condition: u32, yes: arm, no: arm }],
  Switch: [73, { value: u32, arms: map(u32, arm), default: option(arm) }],
  Loop: [74, { initial: list(u32), body: lazy<Block>(() => block) }],
  Call: [75, { function: u32, arguments: list(u32) }],
  ToVector: [76, { numbers: u32 }],
  Distance: [77, { left: u32, right: u32, metric: metric }],
  TextSearch: [78, { query: u32, arguments: list(u32) }],
  Nearest: [79, { query: u32, arguments: list(u32) }],
  Copy: [80, { value: u32 }],
  QueryRef: [81, {
    reference: u32,
    arguments: list(u32),
    cardinality: cardinality,
  }],
  ArrayPop: [82, { array: u32 }],
  ArrayShift: [83, { array: u32 }],
  ArraySplice: [84, { array: u32, start: u32, delete: u32, insert: list(u32) }],
  ArrayReverse: [85, { array: u32 }],
  ArrayFill: [86, { array: u32, value: u32, start: u32, end: option(u32) }],
  ArraySort: [87, { array: u32, compare: u32, captures: list(u32) }],
  MapClear: [88, { map: u32 }],
  SetClear: [89, { set: u32 }],
  CollectionRead: [90, { collection: u32 }],
  OutputRead: [91, { output: u32, cardinality: cardinality }],
  ReasonIs: [92, { value: u32, reason: unavailableReason }],
  CollectionPointRead: [93, { collection: u32, reference: u32 }],
  Null: [94],
  ContextNumber: [95, { value: u32 }],
  RequireIntegrity: [96, { value: u32, meets: u32 }],
  SearchRanks: [97, { keys: u32, target: u32, spec: searchSpec }],
  RowScan: [98, { relation: u32 }],
  RowResolve: [99, { relation: u32, row: u32 }],
  RowMoveAfter: [100, { row: u32, previous: u32 }],
  Embedding: [101, { sink: utf8, text: u32 }],
  BlobType: [102, { value: u32 }],
  BlobSize: [103, { value: u32 }],
  BlobEq: [104, { left: u32, right: u32 }],
  PrincipalOf: [105, { kind: u32, values: list(u32) }],
  RowProbe: [106, {
    relation: u32,
    row: u32,
    field: u32,
    reason: option(unavailableReason),
  }],
  RowSeek: [108, { relation: u32, index: u32, values: list(u32), first: bool }],
  MyRole: [107, { viewer: u32, reference: option(u32) }],
});

/** Operation. */
export type Operation = Value<typeof operation>;

const readSummary = record({
  relations: set(u32),
  fields: set(fieldUse),
  throughParameters: map(u32, set(u32)),
  queries: set(u32),
  inputs: set(u32),
});

/** Read summary. */
export type ReadSummary = Value<typeof readSummary>;

const effectSummary = record({
  reads: readSummary,
  writes: set(fieldUse),
  writesThroughParameters: map(u32, set(u32)),
  creates: set(u32),
  createsInstances: set(u32),
  removes: set(u32),
  sends: set(eventTarget),
  effects: set(u32),
  context: set(contextValue),
});

/** Effect summary. */
export type EffectSummary = Value<typeof effectSummary>;

const parameter = record({
  id: u32,
  ty: u32,
  source: parameterSource,
});

/** Parameter. */
export type Parameter = Value<typeof parameter>;

const aggregate = record({
  kind: aggregateKind,
  value: option(u32),
  predicate: option(u32),
  empty: option(u32),
});

/** Aggregate. */
export type Aggregate = Value<typeof aggregate>;

const orderKey = record({
  column: orderColumn,
  direction: direction,
});

/** A column order with absent fields after present values in either direction. */
export type OrderKey = Value<typeof orderKey>;

const viewDef = record({
  query: u32,
  rowType: u32,
  demand: demand,
  inputs: set(viewInput),
  kept: option(u32),
  template: option(u32),
  label: lazy<LabelExpr>(() => labelExpr),
});

/** View definition. */
export type ViewDef = Value<typeof viewDef>;

/** Portable IDs of declared policy atoms in the core IR. */
export const atomKinds = {
  User: 0,
  Service: 1,
  DisplayableToUser: 2,
  Expires: 3,
  TTL: 4,
  Handler: 5,
  AuthoredBy: 6,
  RepresentsPrincipal: 7,
} as const;

/** Wire codec for policy atoms. */
export const policyAtom = record({
  kind: u32,
  parameters: list(lazy<AtomParameter>(() => atomParameter)),
  guards: map(u32, lazy<AtomParameter>(() => atomParameter)),
  evidence: map(u32, evidenceBinding),
});

/** A registry atom and its typed, positional parameters. */
export type PolicyAtom = Value<typeof policyAtom>;

/** IntegrityExpr in the executable plan. */
export type IntegrityExpr =
  | { readonly variant: "None" }
  | { readonly variant: "Atom"; readonly atom: PolicyAtom }
  | { readonly variant: "All"; readonly terms: readonly IntegrityExpr[] }
  | { readonly variant: "Any"; readonly terms: readonly IntegrityExpr[] };

/** Wire codec for integrity expressions. */
export const integrityExpr: Codec<IntegrityExpr> = tagged({
  None: [0],
  Atom: [1, { atom: policyAtom }],
  All: [2, { terms: list(lazy<IntegrityExpr>(() => integrityExpr)) }],
  Any: [3, { terms: list(lazy<IntegrityExpr>(() => integrityExpr)) }],
});

const hole = record({
  field: u32,
  ty: u32,
  sink: sinkClass,
});

/** Hole. */
export type Hole = Value<typeof hole>;

const eventBinding = record({
  target: eventBindingTarget,
  argumentRowType: u32,
  arguments: map(u32, eventArgument),
  lookups: list(eventLookup),
  sessionReads: set(fieldUse),
  prediction: prediction,
});

/** Event binding. */
export type EventBinding = Value<typeof eventBinding>;

const fieldDef = record({
  ty: fieldType,
  nestedPath: option(nestedPath),
  storage: storageClass,
  default: option(u32),
  floor: option(u32),
  writeCeiling: option(u32),
});

/** A stable field slot. The store assigns positions within each layout. */
export type FieldDef = Value<typeof fieldDef>;

const indexDef = tagged({
  Ordered: [0, { keys: list(orderKey) }],
  Text: [1, {
    site: digest,
    fields: list(textSearchField),
    filter: option(u32),
  }],
  Vector: [2, { site: digest, key: u32, metric: metric, filter: option(u32) }],
  Inverse: [3, { reference: u32 }],
  Owner: [4],
  Search: [5, {
    site: digest,
    key: u32,
    filter: option(u32),
    parts: list(u32),
    spec: searchSpec,
  }],
});

/** Index definition. */
export type IndexDef = Value<typeof indexDef>;

const inputKind = tagged({
  Value: [0],
  Reference: [1, { reads: set(u32), writes: set(u32) }],
  Query: [2, { parameters: list(parameter) }],
});

/** Input kind. */
export type InputKind = Value<typeof inputKind>;

const handlerDef = record({
  function: u32,
  argumentRowType: u32,
  result: u32,
  state: map(u32, u32),
  exportedVerb: option(u32),
  bound: bool,
  effects: effectSummary,
});

/** Handler definition. */
export type HandlerDef = Value<typeof handlerDef>;

const exportOutput = record({
  name: exportName,
  rowType: u32,
  fields: map(u32, exportField),
  label: lazy<LabelExpr>(() => labelExpr),
});

/** Export output. */
export type ExportOutput = Value<typeof exportOutput>;

const exportQuery = record({
  name: exportName,
  query: u32,
  parameters: list(parameter),
  rowType: u32,
  work: workCounts,
});

/** Export query. */
export type ExportQuery = Value<typeof exportQuery>;

const exportVerb = record({
  name: exportName,
  handler: u32,
  argumentRowType: u32,
  result: u32,
  effects: effectSummary,
  callerRequirements: option(u32),
  work: workCounts,
});

/** Export verb. */
export type ExportVerb = Value<typeof exportVerb>;

const contractQuery = record({
  name: exportName,
  parameters: list(parameter),
  rowType: u32,
});

/** Contract query. */
export type ContractQuery = Value<typeof contractQuery>;

export const debugFrame = record({
  compilerVersion: utf8,
  files: list(utf8),
  spans: list(sourceSpan),
  diagnostics: list(diagnostic),
  authorNames: map(debugEntity, utf8),
  influences: map(instructionSite, list(influence)),
});

/** Debug frame. */
export type DebugFrame = Value<typeof debugFrame>;

const functionBody = record({
  signature: u32,
  kind: functionKind,
  locals: list(u32),
  body: lazy<Block>(() => block),
  effects: effectSummary,
  calls: set(u32),
  resultLabel: lazy<LabelExpr>(() => labelExpr),
});

/** Function. */
export type Function = Value<typeof functionBody>;

const instruction = record({
  result: option(u32),
  operation: operation,
});

/** Instruction. */
export type Instruction = Value<typeof instruction>;

const window = record({
  order: list(orderKey),
  anchor: windowAnchor,
  direction: direction,
  offset: option(queryArgument),
  count: queryArgument,
});

/** Window. */
export type Window = Value<typeof window>;

const rulePrincipal = tagged({
  InstalledBy: [0],
  InstanceOwner: [1],
  Declared: [2, { principal: policyAtom }],
});

/** Rule principal. */
export type RulePrincipal = Value<typeof rulePrincipal>;

/** Wire codec for confidentiality clauses. */
export const policyClause = record({
  alternatives: set(policyAtom),
});

/** Policy clause. */
export type PolicyClause = Value<typeof policyClause>;

/** Bridge field names and verified wire types in projection order. */
type GuestShape = { name: string; kind: string; fields: readonly GuestShape[] };

const guestShape: Codec<GuestShape> = record({
  name: text,
  kind: text,
  fields: list(lazy<GuestShape>(() => guestShape)),
});
const guestFile = record({
  specifier: text,
  path: text,
  hash: digest,
  size: u32,
  mediaType: text,
});
const guestFrame = record({
  version: u32,
  document: guestFile,
  script: guestFile,
  assets: list(guestFile),
  grants: list(text),
  bindings: list(
    record({
      kind: text,
      name: text,
      hole: option(u32),
      ty: u32,
      shape: guestShape,
    }),
  ),
});

const templateDef = record({
  view: u32,
  root: lazy<TemplateNode>(() => templateNode),
  holes: map(u32, hole),
});

/** Template definition. */
export type TemplateDef = Value<typeof templateDef>;

/** TemplateNode in the executable plan. */
export type TemplateNode =
  | {
    readonly variant: "Element";
    readonly tag: string;
    readonly attributes: ReadonlyMap<string, Attribute>;
    readonly children: readonly TemplateNode[];
    readonly events: ReadonlyMap<string, EventBinding>;
  }
  | { readonly variant: "Text"; readonly value: string }
  | { readonly variant: "Hole"; readonly hole: HoleId }
  | {
    readonly variant: "Region";
    readonly selector: HoleId;
    readonly arms: ReadonlyMap<number, TemplateId>;
    readonly default: TemplateId | undefined;
  }
  | {
    readonly variant: "List";
    readonly view: ViewId;
    readonly window: Window;
    readonly item: TemplateId;
    readonly key: ElementIdentity;
  }
  | {
    readonly variant: "Application";
    readonly subPlan: SubPlanUseId;
    readonly bindings: ReadonlyMap<InputId, Binding>;
  }
  | { readonly variant: "Fragment"; readonly children: readonly TemplateNode[] }
  | {
    readonly variant: "Component";
    readonly component: string;
    readonly properties: ReadonlyMap<string, Attribute>;
    readonly events: ReadonlyMap<string, EventBinding>;
    readonly children: readonly TemplateNode[];
  }
  | {
    readonly variant: "Guest";
    readonly frame: Value<typeof guestFrame>;
    readonly events: ReadonlyMap<string, EventBinding>;
  }
  | {
    readonly variant: "MemberView";
    readonly member: HoleId;
    readonly interface: InterfaceId;
    readonly view: ViewId;
  };

const templateNode: Codec<TemplateNode> = tagged({
  Element: [0, {
    tag: text,
    attributes: map(text, attribute),
    children: list(lazy<TemplateNode>(() => templateNode)),
    events: map(text, eventBinding),
  }],
  Text: [1, { value: text }],
  Hole: [2, { hole: u32 }],
  Region: [3, { selector: u32, arms: map(u32, u32), default: option(u32) }],
  List: [4, { view: u32, window: window, item: u32, key: elementIdentity }],
  Application: [5, {
    subPlan: u32,
    bindings: map(u32, lazy<Binding>(() => binding)),
  }],
  Fragment: [6, { children: list(lazy<TemplateNode>(() => templateNode)) }],
  Component: [7, {
    component: text,
    properties: map(text, attribute),
    events: map(text, eventBinding),
    children: list(lazy<TemplateNode>(() => templateNode)),
  }],
  Guest: [9, { frame: guestFrame, events: map(text, eventBinding) }],
  MemberView: [8, { member: u32, interface: u32, view: u32 }],
});

const relationDef = record({
  rowType: u32,
  kind: rowKind,
  scope: scope,
  fields: map(u32, fieldDef),
  ownerColumn: option(u32),
  policies: relationPolicies,
  allowSkip: bool,
  indexes: map(u32, indexDef),
  source: relationSource,
});

/** Relation definition. */
export type RelationDef = Value<typeof relationDef>;

const wishSource = tagged({ Space: [0], Home: [1] });

/** Root selected relative to the reading instance or principal. */
export type WishSource = Value<typeof wishSource>;

const wishSpec = record({ source: wishSource, name: text });

/** A single export requested from the designated root. */
export type WishSpec = Value<typeof wishSpec>;

/** Declared input with an optional root lookup for unbound reads. */
export interface InputDef {
  readonly ty: TypeId;
  readonly kind: InputKind;
  readonly default: ConstantId | undefined;
  readonly requiresIntegrity: PolicyId | undefined;
  readonly wish?: WishSpec;
  readonly scope?: Scope;
}

const inputDef: Codec<InputDef> = {
  write(w, v) {
    w.nested(() => {
      u32.write(w, v.ty);
      if (v.wish || v.scope) {
        w.tag(0xfe);
        option(wishSpec).write(w, v.wish);
        option(scope).write(w, v.scope);
      }
      inputKind.write(w, v.kind);
      option(u32).write(w, v.default);
      option(u32).write(w, v.requiresIntegrity);
    });
  },
  read(r) {
    return r.nested(() => {
      const ty = u32.read(r);
      let extension = {};
      if (r.peekTag() === 0xfe) {
        r.tag();
        const wish = option(wishSpec).read(r);
        const declared = option(scope).read(r);
        if (!wish && !declared) {
          r.fail("InvalidInteger", "empty input extension");
        }
        extension = {
          ...(wish && { wish }),
          ...(declared && { scope: declared }),
        };
      }
      return {
        ty,
        ...extension,
        kind: inputKind.read(r),
        default: option(u32).read(r),
        requiresIntegrity: option(u32).read(r),
      };
    });
  },
};

const minimumInterface = record({
  inputs: map(u32, contractField),
  outputs: map(u32, contractField),
  queries: map(u32, contractQuery),
  verbs: map(u32, contractVerb),
  allowSkip: bool,
});

/** Minimum interface. */
export type MinimumInterface = Value<typeof minimumInterface>;

/** Block in the executable plan. */
export interface Block {
  readonly parameters: readonly TypeId[];
  readonly result: TypeId | undefined;
  readonly instructions: readonly Instruction[];
  readonly exit: Exit;
}

const block: Codec<Block> = record({
  parameters: list(u32),
  result: option(u32),
  instructions: list(instruction),
  exit: exit,
});

const searchSource = record({
  from: queryEdge,
  index: u32,
  parts: list(queryArgument),
  project: option(u32),
});

/** The index and selected partitions of one search branch. */
export type IndexedSearchSource = Value<typeof searchSource>;

const operator = tagged({
  Scan: [0, { relation: u32 }],
  Input: [1, { input: u32, arguments: map(u32, queryArgument) }],
  Lookup: [2, { from: queryEdge, field: u32 }],
  Filter: [3, { from: queryEdge, predicate: u32 }],
  Map: [4, { from: queryEdge, function: u32, subKey: option(subKey) }],
  Join: [5, {
    left: queryEdge,
    right: queryEdge,
    on: list(joinKey),
    kind: joinKind,
    site: digest,
  }],
  Group: [6, {
    from: queryEdge,
    key: u32,
    aggregates: map(u32, aggregate),
    site: digest,
  }],
  Window: [7, { from: queryEdge, spec: window }],
  Union: [8, { sources: list(queryEdge) }],
  PerRow: [9, { from: queryEdge, subPlan: u32 }],
  PerRowRef: [10, { from: queryEdge, pattern: u32, subPlan: u32 }],
  Members: [11, { from: queryEdge, interface: u32 }],
  Apply: [12, { sources: list(queryEdge), function: u32 }],
  Distinct: [13, { from: queryEdge, key: u32, site: digest }],
  TextSearch: [14, {
    from: queryEdge,
    index: u32,
    text: queryArgument,
    mode: textMatch,
    prefix: bool,
  }],
  Nearest: [15, { from: queryEdge, index: u32, target: queryArgument }],
  PointRead: [16, { relation: u32, reference: queryArgument }],
  CollectionPointRead: [17, {
    collection: collectionSource,
    reference: queryArgument,
  }],
  ApplyWithArguments: [18, {
    sources: list(queryEdge),
    arguments: list(queryArgument),
    function: u32,
    site: digest,
  }],
  IndexedSearch: [19, {
    sources: list(searchSource),
    target: queryArgument,
    rows: u32,
    function: u32,
    site: digest,
  }],
  Project: [21, {
    from: queryEdge,
    sources: list(queryEdge),
    arguments: list(queryArgument),
    function: u32,
    filter: bool,
    first: bool,
  }],
  Sort: [22, { from: queryEdge, compare: u32 }],
  FirstRows: [24, {
    from: queryEdge,
    key: u32,
    compare: option(u32),
    site: digest,
  }],
  Present: [23, { field: fieldUse }],
  RecomputedSearch: [20, {
    from: queryEdge,
    target: queryArgument,
    function: u32,
    direction,
  }],
});

/** Operator. */
export type Operator = Value<typeof operator>;

const ruleDef = record({
  query: u32,
  trigger: ruleTrigger,
  handler: u32,
  principal: rulePrincipal,
  mode: ruleMode,
  budget: ruleBudget,
});

/** Rule definition. */
export type RuleDef = Value<typeof ruleDef>;

const confidentiality = record({
  clauses: set(policyClause),
});

/** A conjunction of clauses, each containing alternative atoms. */
export type Confidentiality = Value<typeof confidentiality>;

const interfaceExports = record({
  outputs: map(u32, exportOutput),
  queries: map(u32, exportQuery),
  verbs: map(u32, exportVerb),
  provides: map(u32, minimumInterface),
  requires: map(u32, minimumInterface),
  relationWork: map(u32, workCounts),
  collectionReads: map(u32, map(u32, collectionRead)),
});

const collectionReadSites = map(digest, collectionRead);
const relationWorkSites = map(digest, workCounts);
const senderHandlers = set(u32);
const collectionDefaults = map(
  u32,
  record({ input: u32, rows: list(literal) }),
);
const refSites = map(u32, binding);
const refOutputs = map(u32, u32);
const recordNames = map(u32, list(text));
const sequences = set(u32);
const memberInputs = map(u32, record({ instance: u32, export: u32 }));
const indexReads = map(u32, record({ relation: u32, index: u32 }));

/** Interface definition, including work at authored expression sites. */
export interface InterfaceDef extends Value<typeof interfaceExports> {
  readonly collectionReadSites?: Value<typeof collectionReadSites>;
  readonly relationWorkSites?: Value<typeof relationWorkSites>;

  /** Handlers that admit the `sender` role. Other handlers require `writer`. */
  readonly senderHandlers?: ReadonlySet<HandlerId>;
  /** Queries backed by a declared ordered index. */
  readonly indexReads?: Value<typeof indexReads>;
  /** Handlers that return a reference for the gesturing client to open. */
  readonly openedHandlers?: ReadonlySet<HandlerId>;
  /** Ordered initial records for each stored collection. */
  readonly collectionDefaults?: Value<typeof collectionDefaults>;
  /** Handlers that require space ownership at admission and commit. */
  readonly ownerHandlers?: ReadonlySet<HandlerId>;
  readonly reviewedWriters?: ReadonlySet<HandlerId>;
  readonly refSites?: Value<typeof refSites>;
  readonly refOutputs?: Value<typeof refOutputs>;
  readonly refInputs?: Value<typeof refOutputs>;
  readonly recordNames?: Value<typeof recordNames>;
  readonly sequences?: Value<typeof sequences>;
  readonly memberInputs?: Value<typeof memberInputs>;
}

const interfaceDef: Codec<InterfaceDef> = {
  write(writer, value) {
    interfaceExports.write(writer, value);
    if (value.collectionReadSites?.size || value.relationWorkSites?.size) {
      writer.tag(0xfe);
      collectionReadSites.write(writer, value.collectionReadSites ?? new Map());
      relationWorkSites.write(writer, value.relationWorkSites ?? new Map());
    }
    if (value.senderHandlers?.size) {
      writer.tag(0xfd);
      senderHandlers.write(writer, value.senderHandlers);
    }
    if (
      value.reviewedWriters?.size || value.refSites?.size ||
      value.refInputs?.size
    ) {
      writer.tag(0xf9);
      senderHandlers.write(writer, value.reviewedWriters ?? new Set());
      refSites.write(writer, value.refSites ?? new Map());
      refOutputs.write(writer, value.refOutputs ?? new Map());
      refOutputs.write(writer, value.refInputs ?? new Map());
    }
    if (value.ownerHandlers?.size) {
      writer.tag(0xf8);
      senderHandlers.write(writer, value.ownerHandlers);
    }
    if (value.indexReads?.size) {
      writer.tag(0xf7);
      indexReads.write(writer, value.indexReads);
    }
    if (value.openedHandlers?.size) {
      writer.tag(0xf6);
      senderHandlers.write(writer, value.openedHandlers);
    }
    if (value.collectionDefaults?.size) {
      writer.tag(0xf5);
      collectionDefaults.write(writer, value.collectionDefaults);
    }
    if (value.recordNames?.size || value.sequences?.size) {
      writer.tag(0xf2);
      recordNames.write(writer, value.recordNames ?? new Map());
      sequences.write(writer, value.sequences ?? new Set());
    }
    if (value.memberInputs?.size) {
      writer.tag(0xf1);
      memberInputs.write(writer, value.memberInputs);
    }
  },
  read(reader) {
    let exports: InterfaceDef = interfaceExports.read(reader);
    // A complete plan's debug suffix starts with 0 or 1.
    if (reader.peekTag() === 0xfe) {
      reader.tag();
      const reads = collectionReadSites.read(reader);
      const work = relationWorkSites.read(reader);
      if (!reads.size && !work.size) {
        reader.fail("InvalidInteger", "empty interface extension");
      }
      exports = {
        ...exports,
        collectionReadSites: reads,
        relationWorkSites: work,
      };
    }
    if (reader.peekTag() === 0xfd) {
      reader.tag();
      const handlers = senderHandlers.read(reader);
      if (!handlers.size) {
        reader.fail("InvalidInteger", "empty sender handler set");
      }
      exports = { ...exports, senderHandlers: handlers };
    }
    if (reader.peekTag() === 0xf9) {
      reader.tag();
      const writers = senderHandlers.read(reader);
      const sites = refSites.read(reader);
      const outputs = refOutputs.read(reader);
      const inputs = refOutputs.read(reader);
      if (!writers.size && !sites.size && !inputs.size) {
        reader.fail("InvalidInteger", "empty slot extension");
      }
      exports = {
        ...exports,
        reviewedWriters: writers,
        refSites: sites,
        refOutputs: outputs,
        refInputs: inputs,
      };
    }
    if (reader.peekTag() === 0xf8) {
      reader.tag();
      const handlers = senderHandlers.read(reader);
      if (!handlers.size) {
        reader.fail("InvalidInteger", "empty owner handler set");
      }
      exports = { ...exports, ownerHandlers: handlers };
    }
    if (reader.peekTag() === 0xf7) {
      reader.tag();
      const reads = indexReads.read(reader);
      if (!reads.size) {
        reader.fail("InvalidInteger", "empty index read map");
      }
      exports = { ...exports, indexReads: reads };
    }
    if (reader.peekTag() === 0xf6) {
      reader.tag();
      const handlers = senderHandlers.read(reader);
      if (!handlers.size) {
        reader.fail("InvalidInteger", "empty opened handler set");
      }
      exports = { ...exports, openedHandlers: handlers };
    }
    if (reader.peekTag() === 0xf5) {
      reader.tag();
      const defaults = collectionDefaults.read(reader);
      if (!defaults.size) {
        reader.fail("InvalidInteger", "empty collection default map");
      }
      exports = { ...exports, collectionDefaults: defaults };
    }
    if (reader.peekTag() === 0xf2) {
      reader.tag();
      const names = recordNames.read(reader);
      const views = sequences.read(reader);
      if (!names.size && !views.size) {
        reader.fail("InvalidInteger", "empty query shape extension");
      }
      exports = { ...exports, recordNames: names, sequences: views };
    }
    if (reader.peekTag() === 0xf1) {
      reader.tag();
      const members = memberInputs.read(reader);
      if (!members.size) {
        reader.fail("InvalidInteger", "empty member input extension");
      }
      exports = { ...exports, memberInputs: members };
    }
    return exports;
  },
};

const queryNode = record({
  rowType: u32,
  operator: operator,
});

/** Query node. */
export type QueryNode = Value<typeof queryNode>;

const policyDef = record({
  confidentiality: confidentiality,
  integrity: lazy<IntegrityExpr>(() => integrityExpr),
  authorship: option(policyAtom),
  representedPrincipal: option(policyAtom),
  authorizedWriters: option(confidentiality),
});

/** Policy definition. */
export type PolicyDef = Value<typeof policyDef>;

const queryDef = record({
  parameters: list(parameter),
  nodes: list(queryNode),
  output: queryEdge,
  viewerDependent: bool,
  inputs: set(viewInput),
  identity: elementIdentity,
  rowSetMode: rowSetMode,
  evaluation: evaluation,
  guards: list(guardedInput),
});

/** Query definition. */
export type QueryDef = Value<typeof queryDef>;

export const executablePlan = record({
  header: header,
  types: list(typeDef),
  relations: map(u32, relationDef),
  inputs: map(u32, inputDef),
  queries: map(u32, queryDef),
  views: map(u32, viewDef),
  constants: list(constant),
  functions: list(functionBody),
  handlers: map(u32, handlerDef),
  rules: map(u32, ruleDef),
  effects: map(u32, effectDef),
  templates: map(u32, templateDef),
  subPlans: map(u32, subPlanUse),
  policies: map(u32, policyDef),
  labels: map(labelTarget, lazy<LabelExpr>(() => labelExpr)),
  interface: interfaceDef,
});

/** All sections that determine plan identity, in wire order. */
export type ExecutablePlan = Value<typeof executablePlan>;

/** Portable request payload shared with the kernel's static flow entry point. */
export const flowCheck = record({
  policies: map(u32, policyDef),
  pairs: list(record({ source: labelExpr, destination: labelExpr })),
});
