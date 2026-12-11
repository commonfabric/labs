/**
 * Shared foundational types across the compiled relational runtime: verified
 * `PlanBundle` artifacts, `GraphIr`, `TypedSsa`, split interned CFC identifiers
 * and §8.12.8 row headers, `TupleStore` contracts, demand frontiers, UI surface
 * manifests, federated server leases, and deterministic work counters.
 */

/** Low-cardinality interned confidentiality CNF class identifier (`u32`). */
export type ConfClassId = number;

/** Interned sorted-slice integrity record identifier (`u32`). */
export type IntegRecordId = number;

/** Permanent lineage-scoped column identifier, never reused after drop. */
export type FieldUid = number;

/** Space-scoped relation or aspect table identifier (`u32`). */
export type RelationId = number;

/** Zero-based slot index within a relation descriptor (`u16`). */
export type SlotId = number;

/** Monotonic space commit sequence number. */
export type SeqNo = number;

/** Monotonic isolated per-user partition sequence number. */
export type UserSeqNo = number;

/** Content-addressed digest string (`blake3:...` or `sha256:...`). */
export type ContentDigest = string;

/** Compile-time CFC §8.17 row-skip policy on a statement or aspect. */
export type SkipPolicy = "forbidden" | "audited";

/** Reader query evaluation mode for uncleared rows under CFC §8.17. */
export type RowMode = "fail" | "cleared";

/** Reader acceptance scope over statement issuer authority. */
export type AcceptScope =
  | "currentUser"
  | "spaceOwner"
  | "anySpaceMember"
  | "namedPrincipals";

/** Server demand lifecycle state for a derived view or operator subgraph. */
export type DemandState = "Maintained" | "Parked" | "Cold" | "COLD";

/** Server-driven initial cold-load delivery mode. */
export type ColdLoadMode = "mode-a" | "mode-b" | "mode-c";

/** Scalar or structured tuple slot value before binary encoding. */
export type ScalarValue =
  | null
  | boolean
  | number
  | bigint
  | string
  | Uint8Array
  | CapabilityRef
  | readonly ScalarValue[]
  | { readonly [key: string]: ScalarValue };

/** Unforgeable kernel object-capability slot reference. */
export interface CapabilityRef {
  /** Discriminant tag distinguishing capabilities from plain objects. */
  readonly kind: "cap";
  /** Narrowed capability right (`compare`, `read`, `write`, or `stream`). */
  readonly right: "compare" | "read" | "write" | "stream";
  /** Kernel handle slot index or deterministic entity key inside the space. */
  readonly handleId: string;
  /** Target space DID owning the referenced entity. */
  readonly targetSpaceDid: string;
  /** Cross-space grant identifier checked on dereference when foreign. */
  readonly grantId?: string;
  /** Link-carried confidentiality class (`cap.linkConf`). */
  readonly linkConfId: ConfClassId;
  /** Link-carried integrity record. */
  readonly linkIntegId: IntegRecordId;
}

/** Primitive storage kind of a descriptor slot. */
export type ColumnKind =
  | "null"
  | "bool"
  | "i64"
  | "f64"
  | "decimal128"
  | "utf8"
  | "bytes"
  | "cap"
  | "crdtText";

/** Permanent lineage-owned column descriptor inside a relation layout. */
export interface ColumnDescriptor {
  /** Zero-based physical slot position in this layout version. */
  readonly slotId: SlotId;
  /** Permanent column UID across additive or renaming schema evolutions. */
  readonly fieldUid: FieldUid;
  /** Source property name in TypeScript schema. */
  readonly name: string;
  /** Physical value encoding tag. */
  readonly kind: ColumnKind;
  /** Whether `null` is permitted in this slot. */
  readonly nullable: boolean;
  /** Schema-declared confidentiality class (`declared`). */
  readonly declaredConfId?: ConfClassId;
  /** Schema-declared required writer integrity floor (`declaredWriteFloor`). */
  readonly requiredIntegFloor?: readonly string[];
  /** Optional default value stamped with `(declaredConf, EMPTY_INTEG)`. */
  readonly defaultValue?: ScalarValue;
}

/** Descriptor for an owned `Relation<T>` or stand-off `Statement<R>`. */
export interface RelationSchema {
  /** Stable numeric relation ID within the space manifest. */
  readonly relationId: RelationId;
  /** Layout descriptor version ID for `O(1)` projection table lookup. */
  readonly descriptorId: number;
  /** Relation or aspect symbolic name. */
  readonly name: string;
  /** Storage role: single-owner record table vs. multi-issuer statement. */
  readonly tableKind: "relation" | "statement";
  /** Ordered primary-key `fieldUid`s clustering `WITHOUT ROWID` storage. */
  readonly primaryKeyFieldUids: readonly FieldUid[];
  /** Physical slot descriptors in layout order. */
  readonly columns: readonly ColumnDescriptor[];
  /** Compile-time CFC §8.17 skip policy (`"forbidden"` default). */
  readonly skipPolicy: SkipPolicy;
  /** Optional default row confidentiality class when `Rel.set` omits a 3rd arg. */
  readonly declaredConfId?: ConfClassId;
  /** Maximum existence confidentiality admitted into the shared partition. */
  readonly sharedPartitionMaxExistenceConfId: ConfClassId;
  /** Whether cross-space statements emit rate-bounded target `notice`s. */
  readonly announcedAcrossSpaces: boolean;
  /** Principals or roles authorized to write to an owned relation. */
  readonly writeAuthorizedPrincipals: readonly string[];
  /** Optional slot holding the row owner's principal DID. */
  readonly ownerPrincipalSlot?: SlotId;
  /** Optional slot holding a recipient principal DID for targeted visibility. */
  readonly recipientPrincipalSlot?: SlotId;
  /** Whether writes to this relation stamp `authored-by` for the caller DID. */
  readonly stampAuthoredByCaller?: boolean;
  /** Whether writes to this relation stamp `represents-principal` for the caller DID. */
  readonly stampRepresentsCaller?: boolean;
  /** Optional cross-space `wish` view source for read-only imported relations. */
  readonly foreignSource?: {
    readonly spaceAlias: string;
    readonly viewName: string;
  };
  /** Physical slot positions forming a stand-off statement composite key. */
  readonly statementKeyLayout?: {
    readonly subjectSlot: SlotId;
    readonly targetSlot: SlotId;
    readonly issuerSlot: SlotId;
    readonly idSlot: SlotId;
    readonly payloadSlot: SlotId;
  };
}

/**
 * CFC §8.12.8 four-component row label header. Components stay strictly
 * separated so integrity is never unioned across components.
 */
export interface RowLabelHeader {
  /** Explicit writer or policy declared confidentiality (`declared`). */
  readonly declaredConfId: ConfClassId;
  /** Explicit writer declared integrity claims (`declared`). */
  readonly declaredIntegId: IntegRecordId;
  /** Computed dataflow confidentiality (`derived`). */
  readonly derivedConfId: ConfClassId;
  /** Computed dataflow integrity (`derived`). */
  readonly derivedIntegId: IntegRecordId;
  /** Freeze-at-creation existence/shape confidentiality (`shape`). */
  readonly shapeConfId: ConfClassId;
  /** Confidentiality carried via traversed capability links (`linkCarried`). */
  readonly linkCarriedConfId: ConfClassId;
}

/** Per-slot metadata inside a 16-byte-per-slot binary tuple directory. */
export interface TupleSlotMeta {
  /** Slot index in the writer's `descriptorId`. */
  readonly slotId: SlotId;
  /** Slot-level derived confidentiality class. */
  readonly confId: ConfClassId;
  /** Slot-level derived integrity record. */
  readonly integId: IntegRecordId;
  /** Sequence number of the last write to this specific slot (`u48`). */
  readonly lastSlotWriteSeq: SeqNo;
  /** Optional exact `Expires(epochSec)` deadline on this slot. */
  readonly expiryEpochSec?: number;
}

/** Decoded logical view of a descriptor-indexed binary tuple. */
export interface StoredTuple {
  /** Owning relation or statement table ID. */
  readonly relationId: RelationId;
  /** Writer descriptor layout ID used to encode `encodedBytes`. */
  readonly descriptorId: number;
  /** Canonical primary-key string or encoded key bytes hex. */
  readonly primaryKey: string;
  /** Creation sequence number for deterministic `topK` tie-breaking. */
  readonly createdSeq: SeqNo;
  /** Intra-commit operation index for deterministic `topK` tie-breaking. */
  readonly opIdx: number;
  /** Sequence number of the latest row update. */
  readonly updatedSeq: SeqNo;
  /** Separated CFC §8.12.8 row label header. */
  readonly header: RowLabelHeader;
  /** Per-slot label and write-sequence directory entries. */
  readonly slots: readonly TupleSlotMeta[];
  /** Slot values indexed by `slotId`. */
  readonly values: readonly ScalarValue[];
  /** Wire/storage binary encoding with 16-byte-per-slot directory header. */
  readonly encodedBytes: Uint8Array;
  /** Authenticated issuer DID when `tableKind === "statement"`. */
  readonly issuerDid?: string;
  /** Verified `PlanBundle` digest that produced this statement or row. */
  readonly writerPlanHash?: ContentDigest;
}

/** Signed Z-set delta over a base or derived relation (`weight` is `+1`/`-1`). */
export interface ZSetDelta {
  /** Relation or operator output ID. */
  readonly relationId: RelationId;
  /** Tuple payload added (`+1`) or retracted (`-1`). */
  readonly tuple: StoredTuple;
  /** Multiplicative Z-set delta weight (`+1` insert, `-1` retract). */
  readonly weight: 1 | -1;
}

/** Deterministic work counters enforced across `N = 100` vs. `N = 10,000`. */
export interface WorkCounters {
  /** Base or index tuples read during the operation. */
  rowsVisited: number;
  /** Primary, covering-index, or `refin` B-tree/arena seeks performed. */
  indexSeeks: number;
  /** CFC interner misses or boundary evaluations executed. */
  cfcChecks: number;
  /** Number of durable WAL batch records appended (`1` per input wave). */
  walRecordsWritten: number;
  /** Total bytes appended to the durable WAL. */
  walBytesWritten: number;
  /** Client DOM template-hole or list-slot mutations applied. */
  domSlotMutations: number;
  /** Application round trips traversed on the client↔server link. */
  clientRoundTripCount: number;
  /** Application round trips traversed across federated server WAN links. */
  interServerRoundTripCount: number;
}

/** Creates a zero-initialized `WorkCounters` accumulator. */
export function createWorkCounters(): WorkCounters {
  return {
    rowsVisited: 0,
    indexSeeks: 0,
    cfcChecks: 0,
    walRecordsWritten: 0,
    walBytesWritten: 0,
    domSlotMutations: 0,
    clientRoundTripCount: 0,
    interServerRoundTripCount: 0,
  };
}

/** Compile-time cost or fallback diagnostic recorded in a `PlanBundle`. */
export interface CompileDiagnostic {
  /** Diagnostic code (`"UNINDEXED_SCAN"`, `"LEGACY_COMPARTMENT"`, etc.). */
  readonly code:
    | "UNINDEXED_SCAN"
    | "UNBOUNDED_RESULT"
    | "LEGACY_COMPARTMENT"
    | "REACTIVE_WRITE_FORBIDDEN"
    | "NON_INCREMENTAL_FALLBACK"
    | "UNSAFE_SKIP_POLICY"
    | "UNRESOLVED_SECURITY_POLICY"
    | "UNSUPPORTED_TYPE_POLICY_WRAPPER"
    | "UNSUPPORTED_SYNTAX";
  /** Severity (`"error"` blocks compilation; `"cost-opt-in"` requires flag). */
  readonly severity: "error" | "cost-opt-in" | "info";
  /** Source file path relative to repository or pattern root. */
  readonly file: string;
  /** One-based source line number. */
  readonly line: number;
  /** Human-readable explanation of cost or rule violation. */
  readonly message: string;
}

/** Static `TypedSSA` register type checked by `PlanVerifier`. */
export type SsaValueType =
  | "null"
  | "bool"
  | "i64"
  | "f64"
  | "decimal128"
  | "utf8"
  | "bytes"
  | "cap_compare"
  | "cap_read"
  | "cap_write"
  | "cap_stream"
  | "tuple";

/** Deterministic, fuel-metered `TypedSSA` bytecode instruction. */
export type SsaInstruction =
  | {
    readonly op: "const_null";
    readonly dst: number;
  }
  | {
    readonly op: "const_bool";
    readonly dst: number;
    readonly value: boolean;
  }
  | {
    readonly op: "const_i64";
    readonly dst: number;
    readonly value: bigint;
  }
  | {
    readonly op: "const_f64";
    readonly dst: number;
    readonly value: number;
  }
  | {
    readonly op: "const_utf8";
    readonly dst: number;
    readonly value: string;
  }
  | {
    readonly op: "load_arg";
    readonly dst: number;
    readonly argIndex: number;
    readonly expectedType: SsaValueType;
  }
  | {
    readonly op: "add_i64" | "sub_i64" | "mul_i64" | "div_i64" | "rem_i64";
    readonly dst: number;
    readonly lhs: number;
    readonly rhs: number;
  }
  | {
    readonly op: "add_f64" | "sub_f64" | "mul_f64" | "div_f64";
    readonly dst: number;
    readonly lhs: number;
    readonly rhs: number;
  }
  | {
    readonly op: "eq" | "lt_i64" | "le_i64" | "lt_f64" | "le_f64";
    readonly dst: number;
    readonly lhs: number;
    readonly rhs: number;
  }
  | {
    readonly op: "and_bool" | "or_bool";
    readonly dst: number;
    readonly lhs: number;
    readonly rhs: number;
  }
  | {
    readonly op: "not_bool";
    readonly dst: number;
    readonly src: number;
  }
  | {
    readonly op: "str_concat";
    readonly dst: number;
    readonly lhs: number;
    readonly rhs: number;
  }
  | {
    readonly op: "str_len_utf16";
    readonly dst: number;
    readonly src: number;
  }
  | {
    readonly op: "str_slice_utf16";
    readonly dst: number;
    readonly src: number;
    readonly start: number;
    readonly end: number;
  }
  | {
    readonly op: "regex_extract";
    readonly dst: number;
    readonly src: number;
    readonly pattern: string;
  }
  | {
    readonly op: "cap_eq";
    readonly dst: number;
    readonly lhs: number;
    readonly rhs: number;
  }
  | {
    readonly op: "cap_narrow";
    readonly dst: number;
    readonly src: number;
    readonly targetRight: "compare" | "read";
  }
  | {
    readonly op: "seeded_rand_u64";
    readonly dst: number;
    readonly domainTag: string;
  }
  | {
    readonly op: "tuple_get";
    readonly dst: number;
    readonly tupleReg: number;
    readonly slotId: SlotId;
    readonly expectedType: SsaValueType;
  }
  | {
    readonly op: "read_tuple";
    readonly dst: number;
    readonly relationId: RelationId;
    readonly keyReg: number;
  }
  | {
    readonly op: "write_tuple";
    readonly relationId: RelationId;
    readonly keyReg: number;
    readonly slotValues: readonly {
      readonly slotId: SlotId;
      readonly reg: number;
    }[];
    readonly targetMaxConfId: ConfClassId;
  }
  | {
    readonly op: "delete_tuple";
    readonly relationId: RelationId;
    readonly keyReg: number;
    readonly targetMaxConfId: ConfClassId;
  }
  | {
    readonly op: "stage_outbox";
    readonly sinkName: string;
    readonly destinationReg: number;
    readonly payloadReg: number;
    readonly idempotencyKeyReg: number;
    readonly targetMaxConfId: ConfClassId;
  }
  | {
    readonly op: "pc_push";
    readonly condReg: number;
  }
  | {
    readonly op: "pc_pop";
  }
  | {
    readonly op: "select";
    readonly dst: number;
    readonly condReg: number;
    readonly whenTrueReg: number;
    readonly whenFalseReg: number;
  }
  | {
    readonly op: "branch_if_not";
    readonly condReg: number;
    readonly targetPc: number;
  }
  | {
    readonly op: "ret";
    readonly src: number;
  }
  | {
    readonly op: "tuple_exists";
    readonly dst: number;
    readonly relationId: RelationId;
    readonly keyReg: number;
  }
  | {
    readonly op: "tuple_slot_is_null";
    readonly dst: number;
    readonly tupleReg: number;
    readonly slotId: SlotId;
  }
  | {
    readonly op: "arg_is_null";
    readonly dst: number;
    readonly argIndex: number;
  }
  | {
    readonly op: "assert_true";
    readonly condReg: number;
    readonly errorCode: string;
    readonly message: string;
  }
  | {
    readonly op:
      | "str_trim"
      | "str_to_lower"
      | "i64_to_utf8"
      | "utf8_to_i64"
      | "i64_to_f64"
      | "f64_to_i64";
    readonly dst: number;
    readonly src: number;
  }
  | {
    readonly op: "regex_extract_all" | "regex_match";
    readonly dst: number;
    readonly src: number;
    readonly pattern: string;
  }
  | {
    readonly op: "str_split_count";
    readonly dst: number;
    readonly src: number;
    readonly sep: string;
  }
  | {
    readonly op: "str_split_at";
    readonly dst: number;
    readonly src: number;
    readonly sep: string;
    readonly indexReg: number;
  }
  | {
    readonly op: "str_grapheme_count";
    readonly dst: number;
    readonly src: number;
  }
  | {
    readonly op: "str_grapheme_at";
    readonly dst: number;
    readonly src: number;
    readonly indexReg: number;
  }
  | {
    readonly op: "str_codepoint_slice";
    readonly dst: number;
    readonly src: number;
    readonly startReg: number;
    readonly endReg: number;
  }
  | {
    readonly op: "str_index_of";
    readonly dst: number;
    readonly src: number;
    readonly needleReg: number;
  }
  | {
    readonly op: "str_replace_all";
    readonly dst: number;
    readonly src: number;
    readonly fromReg: number;
    readonly toReg: number;
  }
  | {
    readonly op: "relation_keys";
    readonly dst: number;
    readonly relationId: RelationId;
    readonly prefixReg: number;
    readonly limit: number;
  }
  | {
    readonly op: "tuple_author_did";
    readonly dst: number;
    readonly relationId: RelationId;
    readonly keyReg: number;
  }
  | {
    readonly op: "caller_has_clearance";
    readonly dst: number;
    readonly confId: ConfClassId;
  }
  | {
    readonly op: "mint_cap";
    readonly dst: number;
    readonly targetSpaceReg: number;
    readonly domainTag: string;
    readonly right: CapabilityRef["right"];
  }
  | {
    readonly op: "cap_handle_id" | "cap_target_space";
    readonly dst: number;
    readonly src: number;
  }
  | {
    readonly op: "make_tuple";
    readonly dst: number;
    readonly relationId: RelationId;
    readonly keyReg: number;
    readonly slotValues: readonly {
      readonly slotId: SlotId;
      readonly reg: number;
    }[];
  };

/** Verified `TypedSSA` scalar kernel or deterministic event handler. */
export interface TypedSsaFunction {
  /** Unique function name inside the `PlanBundle`. */
  readonly name: string;
  /** Execution role: pure projection/predicate kernel vs. state handler. */
  readonly role: "kernel" | "handler";
  /** Parameter types in positional argument order. */
  readonly paramTypes: readonly SsaValueType[];
  /** Return register type. */
  readonly returnType: SsaValueType;
  /** Total virtual registers allocated (`0 .. registerCount - 1`). */
  readonly registerCount: number;
  /** Hard deterministic instruction fuel bound (`<= 50_000` per turn). */
  readonly maxFuel: number;
  /** Statically declared relation IDs this function may read. */
  readonly declaredReadRelations: readonly RelationId[];
  /** Statically declared relation IDs this function may write. */
  readonly declaredWriteRelations: readonly RelationId[];
  /** Linear or forward-branching verified instruction stream. */
  readonly instructions: readonly SsaInstruction[];
}

/** Unlowered dynamic JavaScript callback wrapped in a SES compartment node. */
export interface LegacyCompartmentNode {
  /** Node identifier inside `GraphIr`. */
  readonly nodeId: string;
  /** Source location for audit and census reporting. */
  readonly sourceLocation: string;
  /** Reason direct lowering was declined. */
  readonly reason: string;
  /** Declared input relation IDs whose labels conservatively join into output. */
  readonly inputRelations: readonly RelationId[];
  /** Declared output relation IDs if wrapping a legacy handler. */
  readonly outputRelations: readonly RelationId[];
}

/** Single aggregation measure specification inside a multi-measure `aggregate` operator. */
export interface AggregateMeasureSpec {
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
  /** Source slot index read by value-carrying accumulators. */
  readonly valueSlot?: SlotId;
  /** Separator string used by `"string_agg"` (`", "` default). */
  readonly separator?: string;
  /** Whether `"string_agg"` deduplicates repeated strings per group. */
  readonly distinct?: boolean;
}

/** Relational and incremental dataflow operator inside `GraphIr`. */
export type GraphOperator =
  | {
    readonly kind: "scan";
    readonly operatorId: string;
    readonly relationId: RelationId;
  }
  | {
    readonly kind: "filter";
    readonly operatorId: string;
    readonly inputId: string;
    readonly predicateFn: string;
    readonly indexEqDisjuncts?: readonly {
      readonly slot: SlotId;
      readonly keyFn: string;
      readonly primaryKeyIsSlot0?: boolean;
    }[];
  }
  | {
    readonly kind: "map_project";
    readonly operatorId: string;
    readonly inputId: string;
    readonly projectFn: string;
    readonly preservedSlots?: readonly SlotId[];
  }
  | {
    readonly kind: "inner_join";
    readonly operatorId: string;
    readonly leftInputId: string;
    readonly rightInputId: string;
    readonly leftKeySlot: SlotId;
    readonly rightKeySlot: SlotId;
  }
  | {
    readonly kind: "left_join";
    readonly operatorId: string;
    readonly leftInputId: string;
    readonly rightInputId: string;
    readonly leftKeySlot: SlotId;
    readonly rightKeySlot: SlotId;
    readonly rightColumnDefaults: readonly ScalarValue[];
  }
  | {
    readonly kind: "left_aspect_join";
    readonly operatorId: string;
    readonly leftInputId: string;
    readonly statementRelationId: RelationId;
    readonly leftCapSlot: SlotId;
    readonly cardinality: "one" | "many";
    readonly acceptScope: AcceptScope;
    readonly rowMode: RowMode;
  }
  | {
    readonly kind: "aggregate";
    readonly operatorId: string;
    readonly inputId: string;
    readonly groupBySlots: readonly SlotId[];
    readonly aggKind: "count" | "sum_i64" | "sum_decimal128";
    readonly valueSlot?: SlotId;
    readonly measures?: readonly AggregateMeasureSpec[];
    readonly rowMode: RowMode;
  }
  | {
    readonly kind: "top_k";
    readonly operatorId: string;
    readonly inputId: string;
    readonly orderBySlot: SlotId;
    readonly direction: "asc" | "desc";
    readonly limit: number;
  }
  | {
    readonly kind: "distinct";
    readonly operatorId: string;
    readonly inputId: string;
    readonly keySlots: readonly SlotId[];
  };

/** Declarative data or UI-state value expression inside a compiled UI template. */
export type UiValueExpr =
  | {
    readonly kind: "literal";
    readonly value: string | number | boolean | null;
  }
  | {
    readonly kind: "field";
    readonly itemVar?: string;
    readonly field: string;
  }
  | {
    readonly kind: "uiState";
    readonly key: string;
    readonly fallback?: string;
  }
  | { readonly kind: "viewCount"; readonly viewName: string }
  | { readonly kind: "length"; readonly target: UiValueExpr }
  | { readonly kind: "concat"; readonly parts: readonly UiValueExpr[] }
  | { readonly kind: "coalesce"; readonly candidates: readonly UiValueExpr[] }
  | {
    readonly kind: "ternary";
    readonly cond: UiCondExpr;
    readonly whenTrue: UiValueExpr;
    readonly whenFalse: UiValueExpr;
  };

/** Declarative boolean predicate inside a compiled UI template. */
export type UiCondExpr =
  | { readonly kind: "truthy"; readonly value: UiValueExpr }
  | { readonly kind: "not"; readonly inner: UiCondExpr }
  | {
    readonly kind: "cmp";
    readonly op: "eq" | "neq" | "gt" | "gte" | "lt" | "lte";
    readonly lhs: UiValueExpr;
    readonly rhs: UiValueExpr;
  }
  | {
    readonly kind: "logic";
    readonly op: "and" | "or";
    readonly items: readonly UiCondExpr[];
  };

/** Declarative client UI state mutation or compiled handler dispatch binding. */
export type UiActionSpec =
  | {
    readonly kind: "dispatchHandler";
    readonly handlerName: string;
    readonly surfaceId?: string;
    readonly actionId?: string;
    readonly args: Readonly<Record<string, UiValueExpr>>;
    readonly clearUiStateKeys?: readonly string[];
    readonly setUiStateAfter?: Readonly<Record<string, UiValueExpr>>;
  }
  | {
    readonly kind: "setUiState";
    readonly updates: Readonly<Record<string, UiValueExpr>>;
  };

/** Pattern-agnostic declarative UI template node inside `UiSurfaceManifest`. */
export type UiNode =
  | {
    readonly kind: "element";
    readonly tag: string;
    readonly attrs?: Readonly<Record<string, UiValueExpr>>;
    readonly uiStateBindKey?: string;
    readonly onClick?: UiActionSpec;
    readonly onSubmit?: UiActionSpec;
    readonly onChangeSetUiStateKey?: string;
    readonly children: readonly UiNode[];
  }
  | {
    readonly kind: "text";
    readonly value: UiValueExpr;
  }
  | {
    readonly kind: "repeat";
    readonly viewName: string;
    readonly viewParams?: Readonly<Record<string, UiValueExpr>>;
    readonly itemVar: string;
    readonly keyField: string;
    readonly emptyChildren?: readonly UiNode[];
    readonly children: readonly UiNode[];
  }
  | {
    readonly kind: "cond";
    readonly cond: UiCondExpr;
    readonly thenChildren: readonly UiNode[];
    readonly elseChildren?: readonly UiNode[];
  };

/** Static `<TrustedSurface>` or cold-load UI template manifest. */
export interface UiSurfaceManifest {
  /** Surface identifier within `PlanBundle`. */
  readonly surfaceId: string;
  /** Whether this surface backs an attested `<TrustedSurface>` action. */
  readonly trusted: boolean;
  /** Root dataflow operator feeding this surface. */
  readonly sourceOperatorId: string;
  /** HTML template markup with `data-cf-slot` binding markers. */
  readonly htmlTemplate: string;
  /** Ordered slot bindings mapping template holes to tuple `slotId`s. */
  readonly slotBindings: readonly {
    readonly holeName: string;
    readonly slotId: SlotId;
    readonly sinkClass: "display" | "remote_load" | "text_integrity";
  }[];
  /** Empty-mounted user-typed input slot names (`UserInput<T>`). */
  readonly userInputSlots: readonly string[];
  /** Foreign companion edges prefetched in 1-RTT transitive first-screen mode. */
  readonly firstScreenCompanionEdges: readonly {
    readonly edgeName: string;
    readonly targetSpaceDid?: string;
    readonly subPlanOperatorId: string;
  }[];
  /** Optional compiled pattern-agnostic declarative UI tree. */
  readonly uiTree?: UiNode;
  /** Optional default client UI state slots declared by the surface. */
  readonly initialUiState?: Readonly<Record<string, string>>;
}

/** Declared autonomous background `Rule` inside `PlanBundle`. */
export interface RuleManifest {
  /** Stable rule identifier. */
  readonly ruleId: string;
  /** Principal DID sponsoring and authorizing rule execution. */
  readonly sponsorDid: string;
  /** Trigger operator or relation ID. */
  readonly triggerSourceId: string;
  /** Wake semantics: every transition (`on_event`) vs. net delta (`coalesce`). */
  readonly wakeMode: "on_event" | "coalesce";
  /** Verified `TypedSSA` handler invoked when triggered. */
  readonly handlerFn: string;
  /** Maximum cross-space cascade depth (`<= 8`). */
  readonly maxHops: number;
  /** Per-window fuel ceiling partitioned by `(ruleId, ceilingClass)`. */
  readonly fuelBudgetPerWindow: number;
}

/** Parameter metadata and optional host system binding for a compiled handler. */
export interface HandlerParamDescriptor {
  /** Parameter identifier in source order. */
  readonly name: string;

  /** Static `TypedSSA` value type expected at this argument index. */
  readonly kind: SsaValueType;

  /** Whether callers may omit the argument (passing `null` to `arg_is_null`). */
  readonly optional: boolean;

  /** Automatic kernel-injected context binding when omitted by user input. */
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

/** Declarative authorization and parameter binding manifest for a compiled handler. */
export interface HandlerManifest {
  /** Public handler or action name exposed by the pattern. */
  readonly name: string;

  /** Target `TypedSsaFunction.name` inside `PlanBundle.functions`. */
  readonly ssaFunctionName: string;

  /** Ordered parameter descriptors aligned with `TypedSsaFunction.paramTypes`. */
  readonly params: readonly HandlerParamDescriptor[];

  /** Required attested `<TrustedSurface>` gesture binding, when applicable. */
  readonly trustedSurface?: {
    readonly surfaceId: string;
    readonly actionId: string;
  };

  /** Required caller integrity floor atom kinds or expressions. */
  readonly requiredIntegFloor?: readonly string[];

  /** Optional required caller confidentiality clearance class ID. */
  readonly requiredClearanceConfId?: ConfClassId;

  /** Tuples whose `authored-by` integrity claim must match the caller DID. */
  readonly authoredByTupleChecks?: readonly {
    readonly relationId: RelationId;
    readonly keyParam: string;
  }[];

  /** Parameter name whose string value must equal the authenticated caller DID. */
  readonly ownerKeyParam?: string;
}

/** Declarative read-view manifest binding a `GraphIr` root operator to output columns. */
export interface ViewManifest {
  /** Public view or query name exposed by the pattern. */
  readonly name: string;

  /** Root `GraphOperator.operatorId` producing this view's tuples. */
  readonly rootOperatorId: string;

  /** Primary base relation identifier backing point lookups or scans. */
  readonly baseRelationId: RelationId;

  /** Ordered output column descriptors projected by the view. */
  readonly outputColumns: readonly ColumnDescriptor[];

  /** Optional slot used for `O(1)` keyed view lookups. */
  readonly keyLookupSlot?: SlotId;

  /** Optional typed query or environment parameters passed to view kernels. */
  readonly params?: readonly HandlerParamDescriptor[];
}

/** Declarative confidentiality class mapping inside a `PlanBundle`. */
export interface ConfClassSpec {
  /** Bundle-local declarative confidentiality class ID (`>= 1`). */
  readonly id: ConfClassId;
  /** Confidentiality atom strings interned at bundle load time. */
  readonly atoms: readonly string[];
}

/** Declarative cross-space `wish` binding inside a `PlanBundle`. */
export interface WishBindingSpec {
  /** Symbolic alias referenced by `RelationSchema.foreignSource.spaceAlias`. */
  readonly alias: string;
  /** Canonical wish query string (for example `"#profile"`). */
  readonly query: string;
}

/** Signed, content-addressed ahead-of-time compiled pattern bundle. */
export interface PlanBundle {
  /** Content-addressed BLAKE3 digest over canonical bundle payload. */
  readonly planHash: ContentDigest;
  /** Pattern module identifier. */
  readonly patternName: string;
  /** Monotonic code epoch for `readBasis` fencing across live upgrades. */
  readonly pieceCodeEpoch: number;
  /** Pinned deterministic host execution profile digest. */
  readonly executionProfileCid: ContentDigest;
  /** Owned relations and stand-off statement schemas. */
  readonly relations: readonly RelationSchema[];
  /** Incremental relational dataflow graph (`GraphIr`). */
  readonly operators: readonly GraphOperator[];
  /** Verified `TypedSSA` scalar kernels and event handlers. */
  readonly functions: readonly TypedSsaFunction[];
  /** UI and `<TrustedSurface>` template manifests. */
  readonly surfaces: readonly UiSurfaceManifest[];
  /** Autonomous background rule declarations. */
  readonly rules: readonly RuleManifest[];
  /** Unlowered dynamic JS callbacks isolated in SES legacy compartments. */
  readonly legacyNodes: readonly LegacyCompartmentNode[];
  /** Explicit compile-time cost and fallback diagnostics. */
  readonly diagnostics: readonly CompileDiagnostic[];
  /** Declarative compiled event handler and action manifests. */
  readonly handlers?: readonly HandlerManifest[];
  /** Declarative compiled read-view projection manifests. */
  readonly views?: readonly ViewManifest[];
  /** Declarative confidentiality atom definitions keyed by bundle `ConfClassId`. */
  readonly confClasses?: readonly ConfClassSpec[];
  /** Declarative cross-space `wish` bindings requested by the pattern. */
  readonly wishBindings?: readonly WishBindingSpec[];
}

/** Freshness watermark vector checked in `O(1)` by `Parked` views. */
export interface FreshnessFrontier {
  /** Highest committed sequence numbers per bound relation capability. */
  readonly boundRelationSeqs: Readonly<Record<number, SeqNo>>;
  /** Highest observed sequence numbers per referenced remote space DID. */
  readonly remoteFrontiers: Readonly<Record<string, SeqNo>>;
  /** Monotonic policy and ACL epoch of the space. */
  readonly policyEpoch: number;
  /** Quantized viewer timezone bucket (for midnight rollover invalidation). */
  readonly viewerTzBucket: string;
  /** Earliest `Expires(t)` epoch second among contributing rows (`Infinity` if none). */
  readonly validUntilSec: number;
}

/** Staged causal outbox intent logged atomically at commit `seq` (§8.10.7). */
export interface StagedOutboxIntent {
  /** Deterministic intent ID derived from `(seq, opIdx)`. */
  readonly outboxId: string;
  /** Commit `seq` that staged the intent without claiming external delivery. */
  readonly stagedAtSeq: SeqNo;
  /** Target sink identifier (`"https"`, `"llm"`, `"cross-space"`, etc.). */
  readonly sinkName: string;
  /** Concrete verified destination URI or space DID. */
  readonly destination: string;
  /** Canonical digest of payload bytes bound at commit. */
  readonly valueDigest: ContentDigest;
  /** Serialized payload bytes or JSON text. */
  readonly payloadText: string;
  /** Stable idempotency key sent on retryable sinks. */
  readonly idempotencyKey: string;
  /** Confidentiality class of the released payload. */
  readonly payloadConfId: ConfClassId;
  /** Integrity record of the released payload. */
  readonly payloadIntegId: IntegRecordId;
  /** Optional single-use grant ID consumed atomically at `stagedAtSeq`. */
  readonly consumedGrantId?: string;
}

/** Post-send permanent egress record appended at `seq' > seq` (§8.10.7). */
export interface EgressOutcomeRecord {
  /** Matching `outboxId` retired by this outcome commit. */
  readonly outboxId: string;
  /** Commit `seq` where the intent was staged. */
  readonly stagedAtSeq: SeqNo;
  /** Strictly later commit `seq'` (`recordedAtSeq > stagedAtSeq`) post-send. */
  readonly recordedAtSeq: SeqNo;
  /** Final dispatch outcome (`"sent"` or `"fenced-ambiguous"`). */
  readonly status: "sent" | "fenced-ambiguous";
  /** Destination delivered to. */
  readonly destination: string;
  /** Payload digest verified at send time. */
  readonly valueDigest: ContentDigest;
}

/** Atomic input wave committed in a single sequential `TupleStore` WAL batch. */
export interface CommitWaveInput {
  /** Causal event or command identifier. */
  readonly eventId: string;
  /** Authenticated acting principal DID. */
  readonly actorDid: string;
  /** Coarse causal timestamp frozen to a `1 s` grid (`event.timeSec`). */
  readonly timeSec: number;
  /** Target partition: `"space"` shared state or isolated `"user"` partition. */
  readonly partition:
    | { readonly kind: "space" }
    | { readonly kind: "user"; readonly ownerDid: string };
  /** Signed Z-set base and statement deltas produced by the handler turn. */
  readonly deltas: readonly ZSetDelta[];
  /** Outbox intents staged atomically in this commit (`0` external sends yet). */
  readonly stagedOutboxIntents: readonly StagedOutboxIntent[];
  /** Optional post-send `EgressOutcome` retiring a prior staged outbox row. */
  readonly egressOutcome?: EgressOutcomeRecord;
}

/** Result returned from a durable `TupleStore` commit. */
export interface CommitWaveResult {
  /** Assigned monotonic sequence number (`seq` or isolated `userSeq`). */
  readonly committedSeq: number;
  /** Updated `O(|Δ|)` homomorphic `BLAKE3-LtHash` state digest (`hex`). */
  readonly ltHashHex: string;
  /** Updated BLAKE3 MMR log root digest (`hex`). */
  readonly mmrRootHex: string;
}

/** Storage abstraction implemented by SQLite `WITHOUT ROWID` and MMR stores. */
export interface TupleStore {
  /** Space DID hosted by this store instance. */
  readonly spaceDid: string;
  /** Current shared-partition head sequence number (`0` when empty). */
  headSeq(): SeqNo;
  /** Current isolated `userSeq` for `ownerDid` (`0` when empty). */
  userHeadSeq(ownerDid: string): UserSeqNo;
  /** Current `O(|Δ|)` homomorphic `BLAKE3-LtHash` accumulator digest (`hex`). */
  currentLtHashHex(): string;
  /** Current append-only WAL MMR root digest (`hex`). */
  currentMmrRootHex(): string;
  /** Registers a relation or statement schema in the descriptor sub-log. */
  registerSchema(schema: RelationSchema): void;
  /** Appends one atomic input wave and syncs the WAL (`1× fdatasync`). */
  commitWave(
    wave: CommitWaveInput,
    counters?: WorkCounters,
  ): CommitWaveResult;
  /** Commits multiple queued waves in one group-commit `fdatasync` batch. */
  commitGroup(
    waves: readonly CommitWaveInput[],
    counters?: WorkCounters,
  ): readonly CommitWaveResult[];
  /** Point-reads a tuple by primary key from shared or user partition. */
  getTuple(
    relationId: RelationId,
    primaryKey: string,
    options?: {
      readonly userPartitionDid?: string;
      readonly counters?: WorkCounters;
    },
  ): StoredTuple | undefined;
  /** Scans tuples in primary-key order with optional prefix or keyset bounds. */
  scanRelation(
    relationId: RelationId,
    options?: {
      readonly afterPrimaryKey?: string;
      readonly limit?: number;
      readonly includeUserPartitionDid?: string;
      readonly counters?: WorkCounters;
    },
  ): readonly StoredTuple[];
  /** Probes inverse-reference (`refin`) or target index for matching tuples. */
  probeByTargetCap(
    relationId: RelationId,
    targetHandleId: string,
    counters?: WorkCounters,
  ): readonly StoredTuple[];
  /** Scans only the isolated `user_cur` partition for `ownerDid`. */
  scanUserPartition?(
    relationId: RelationId,
    ownerDid: string,
    counters?: WorkCounters,
  ): readonly StoredTuple[];
  /** Registers a secondary covering index over `(relationId, slotId)`. */
  registerSecondaryIndex?(spec: {
    readonly indexName: string;
    readonly relationId: RelationId;
    readonly slotId: SlotId;
  }): void;
  /** Whether a secondary covering index `indexName` is registered on `relationId`. */
  hasSecondaryIndex?(relationId: RelationId, indexName: string): boolean;
  /** Probes a registered secondary covering index in `O(log N + |matches|)`. */
  probeSecondaryIndex?(
    relationId: RelationId,
    indexName: string,
    keyValue: ScalarValue,
    counters?: WorkCounters,
  ): readonly StoredTuple[];
  /** Reads only deltas for `relationId` strictly after `sinceSeq` (`O(|Δ|)`). */
  readAspectDeltasSince(
    relationId: RelationId,
    sinceSeq: SeqNo,
    counters?: WorkCounters,
  ): readonly ZSetDelta[];
  /** Lists pending staged outbox intents not yet retired by `EgressOutcome`. */
  pendingOutboxIntents(): readonly StagedOutboxIntent[];
  /** Lists permanent post-send egress records. */
  egressOutcomes(): readonly EgressOutcomeRecord[];
  /** Saves a disposable `mat` checkpoint outside the WAL and state root. */
  saveMatCheckpoint(
    key: string,
    planHash: ContentDigest,
    atSeq: SeqNo,
    payload: Uint8Array,
  ): void;
  /** Loads a disposable `mat` checkpoint if `(planHash)` matches. */
  loadMatCheckpoint(
    key: string,
    expectedPlanHash: ContentDigest,
  ): { readonly atSeq: SeqNo; readonly payload: Uint8Array } | undefined;
  /** Releases all file descriptors and RAM (`COLD` park); reopens on demand. */
  parkCold(): void;
  /** Wakes a `COLD` parked store back into active serving state. */
  wakeFromCold(): void;
  /** Whether the store is currently in `COLD` zero-FD state. */
  isParkedCold(): boolean;
  /** Closes the store permanently. */
  close(): void;
}

/** Per-callback census classification entry across `patterns/`. */
export interface PatternCallbackCensusEntry {
  /** Repository-relative pattern file path. */
  readonly file: string;
  /** Pattern category (`system`, `product`, `apps`, `examples`, `showcase`, `dev`). */
  readonly category: string;
  /** Construct kind (`computed`, `lift`, `derive`, `handler`, `action`, `pattern`). */
  readonly kind:
    | "computed"
    | "lift"
    | "derive"
    | "handler"
    | "action"
    | "pattern";
  /** One-based line number in `file`. */
  readonly line: number;
  /** Classification verdict. */
  readonly classification:
    | "direct-lowered"
    | "pure-local-loop-ssa"
    | "reactive-write-refactor"
    | "legacy-compartment";
  /** Specific syntactic reason when not `"direct-lowered"`. */
  readonly reason?: string;
  /** Whether the file compiled through `compilePatternSource` with zero errors and zero `legacyNodes`. */
  readonly compilerClean?: boolean;
}

/** Aggregate 221+ pattern lowering census report. */
export interface PatternCensusReport {
  /** Total pattern files analyzed. */
  readonly filesScanned: number;
  /** Total reactive callbacks (`computed`, `lift`, `derive`) analyzed. */
  readonly reactiveCallbacksTotal: number;
  /** Total handlers/actions analyzed. */
  readonly handlersTotal: number;
  /** Count of callbacks/handlers lowered without `LegacyCompartmentNode`. */
  readonly loweredDirectlyCount: number;
  /** Percentage lowered without `LegacyCompartmentNode` (`0..100`). */
  readonly loweredPercentage: number;
  /** Count requiring reactive-write refactoring (`computed`/`lift` calling `.set` etc.). */
  readonly reactiveWriteCount: number;
  /** Count requiring `LegacyCompartmentNode` fallback. */
  readonly legacyCompartmentCount: number;
  /** Count of files compiling cleanly through `compilePatternSource` with zero errors and zero `legacyNodes`. */
  readonly compilerCleanFileCount?: number;
  /** Count of callbacks in files compiling cleanly through `compilePatternSource` with zero errors and zero `legacyNodes`. */
  readonly compilerCleanCallbackCount?: number;
  /** Breakdown by category and blocker reason. */
  readonly reasonsBreakdown: Readonly<Record<string, number>>;
  /** Individual callback entries. */
  readonly entries: readonly PatternCallbackCensusEntry[];
}
