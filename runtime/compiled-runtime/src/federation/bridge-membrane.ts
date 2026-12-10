/**
 * Legacy `v2` coexistence bridge (`BridgeMembrane`) with kernel `WeakMap`
 * unforgeable capabilities & bind-compiled boundary JSON emitters, atomic
 * `SqliteSidecarAtomicCutover`, and `OfflineSpaceCloneMigrator` (§6.2).
 */

import type { CfcAtom } from "@commonfabric/api/cfc";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import type { CfcConfClause } from "@commonfabric/runner/cfc";

import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex } from "@noble/hashes/utils.js";

import {
  ConfClassInterner,
  createRowLabelHeader,
  DeclaredPolicyRatchet,
  EMPTY_INTEG_ID,
  IntegRecordTable,
  PUBLIC_CONF_ID,
} from "../cfc/mod.ts";
import type {
  CapabilityRef,
  ConfClassId,
  ContentDigest,
  FieldUid,
  IntegRecordId,
  RelationId,
  RelationSchema,
  ScalarValue,
  SeqNo,
  StoredTuple,
  TupleSlotMeta,
  TupleStore,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import { encodeBinaryTuple, isCapabilityRef } from "../vm/mod.ts";

const TEXT_ENCODER = new TextEncoder();

/** Default relation IDs provisioned by {@link OfflineSpaceCloneMigrator}. */
export const MIGRATED_ENTITY_RELATION_ID: RelationId = 9001;
export const MIGRATED_COLLAB_RELATION_ID: RelationId = 9002;
export const MIGRATED_ANCHOR_RELATION_ID: RelationId = 9003;

const CAP_RIGHT_RANK: Readonly<Record<CapabilityRef["right"], number>> = {
  compare: 0,
  read: 1,
  write: 2,
  stream: 3,
};

/**
 * Error thrown when a forged plain JSON object (such as `{ "$link": ... }`)
 * not registered in the kernel `WeakMap` crosses {@link BridgeMembrane}.
 */
export class ForgedBridgeCapabilityError extends Error {
  /** Constructs an error describing the rejected forged capability. */
  constructor(message: string) {
    super(message);
    this.name = "ForgedBridgeCapabilityError";
  }
}

/**
 * Error thrown when a cutover or migration fence fails pre-commit checks
 * (e.g., stale `headSeq` or non-monotonic declared CFC policy).
 */
export class CutoverFenceError extends Error {
  /** Constructs an error describing the failed cutover invariant. */
  constructor(message: string) {
    super(message);
    this.name = "CutoverFenceError";
  }
}

/** Frozen capability proxy exposed across the `v2` JavaScript membrane. */
export interface BridgeCellProxy {
  /** Legacy `v2`-compatible link string (`"/of:..."`). */
  readonly $link: string;

  /** Target space DID owning the referenced entity. */
  readonly targetSpaceDid: string;

  /** Kernel entity handle ID. */
  readonly handleId: string;

  /** Narrowed capability right exposed through this proxy. */
  readonly right: CapabilityRef["right"];
}

/** Single field binding compiled once into a flat slot index at bind time. */
export interface BoundaryFieldBinding {
  /** Output JSON property name emitted for legacy `v2` consumers. */
  readonly outputKey: string;

  /** Permanent `FieldUid` identifying the source column. */
  readonly fieldUid?: FieldUid;

  /** Source column name when `fieldUid` is omitted. */
  readonly columnName?: string;

  /** Whether `CapabilityRef` values in this slot wrap into `BridgeCellProxy`. */
  readonly wrapCapability?: boolean;
}

/** Schema projection specification compiled once by {@link BridgeMembrane}. */
export interface BoundaryProjectionSpec {
  /** Target relation ID projected by this emitter. */
  readonly relationId: RelationId;

  /** Source relation schema consulted once at bind time. */
  readonly schema: RelationSchema;

  /** Field mappings compiled into slot indices. */
  readonly fields: readonly BoundaryFieldBinding[];
}

interface CompiledSlotBinding {
  readonly outputKey: string;
  readonly slotIndex: number;
  readonly wrapCapability: boolean;
}

/** Reusable bind-compiled boundary emitter executing with zero schema walks. */
export interface CompiledBoundaryEmitter {
  /** Relation ID bound into this emitter. */
  readonly relationId: RelationId;

  /** Precomputed physical slot indices resolved at bind time. */
  readonly compiledSlotIndices: readonly number[];

  /** Emits a legacy-compatible JSON record from `tuple` with zero schema traversal. */
  emitBoundaryJson(tuple: StoredTuple): Record<string, unknown>;
}

/**
 * Kernel capability membrane wrapping `v3` `CapabilityRef`s as frozen
 * {@link BridgeCellProxy} handles backed by a private `WeakMap` and compiling
 * `v2` boundary emitters once at bind time.
 */
export class BridgeMembrane {
  readonly #capByProxy = new WeakMap<object, CapabilityRef>();

  //
  // Instance members
  //

  /**
   * Wraps `capRef` as a frozen {@link BridgeCellProxy} tracked in the private
   * kernel `WeakMap` so plain forged `{ "$link": ... }` objects cannot pass.
   */
  wrapCapability(capRef: CapabilityRef): BridgeCellProxy {
    const frozenCap: CapabilityRef = Object.freeze({ ...capRef });
    const linkPath = frozenCap.handleId.startsWith("/")
      ? frozenCap.handleId
      : `/${frozenCap.handleId}`;
    const proxy: BridgeCellProxy = Object.freeze({
      $link: linkPath,
      targetSpaceDid: frozenCap.targetSpaceDid,
      handleId: frozenCap.handleId,
      right: frozenCap.right,
    });
    this.#capByProxy.set(proxy, frozenCap);
    return proxy;
  }

  /**
   * Unwraps `candidate` through the private kernel `WeakMap`, throwing
   * {@link ForgedBridgeCapabilityError} for any object not minted here.
   */
  unwrapCapability(candidate: unknown): CapabilityRef {
    if (!isObjectNotArray(candidate)) {
      throw new ForgedBridgeCapabilityError(
        `Rejected non-object bridge capability candidate (${typeof candidate})`,
      );
    }
    const cap = this.#capByProxy.get(candidate);
    if (cap === undefined) {
      throw new ForgedBridgeCapabilityError(
        `Forged bridge capability rejected: object is not in kernel WeakMap`,
      );
    }
    return cap;
  }

  /** Returns `true` only when `candidate` is registered in the kernel `WeakMap`. */
  isAuthenticProxy(candidate: unknown): candidate is BridgeCellProxy {
    return isObjectNotArray(candidate) && this.#capByProxy.has(candidate);
  }

  /**
   * Attenuates an authentic `BridgeCellProxy` to `targetRight`, throwing
   * {@link ForgedBridgeCapabilityError} if `candidate` is forged or widened.
   */
  attenuate(
    candidate: unknown,
    targetRight: CapabilityRef["right"],
  ): BridgeCellProxy {
    const cap = this.unwrapCapability(candidate);
    if (CAP_RIGHT_RANK[targetRight] > CAP_RIGHT_RANK[cap.right]) {
      throw new ForgedBridgeCapabilityError(
        `Cannot widen capability right from "${cap.right}" to "${targetRight}"`,
      );
    }
    return this.wrapCapability({
      ...cap,
      right: targetRight,
    });
  }

  /**
   * Compiles `spec` once at bind time into a flat slot-index boundary emitter
   * (`emitBoundaryJson`) with zero recursive per-read schema traversal.
   */
  compileBoundaryEmitter(
    spec: BoundaryProjectionSpec,
  ): CompiledBoundaryEmitter {
    const compiled: CompiledSlotBinding[] = [];
    const compiledSlotIndices: number[] = [];

    for (const field of spec.fields) {
      let col = field.fieldUid !== undefined
        ? spec.schema.columns.find((c) => c.fieldUid === field.fieldUid)
        : undefined;
      if (col === undefined && field.columnName !== undefined) {
        col = spec.schema.columns.find((c) => c.name === field.columnName);
      }
      if (col === undefined) {
        throw new Error(
          `Boundary binding "${field.outputKey}" does not resolve in relation ${spec.relationId}`,
        );
      }
      compiled.push({
        outputKey: field.outputKey,
        slotIndex: col.slotId,
        wrapCapability: field.wrapCapability ?? col.kind === "cap",
      });
      compiledSlotIndices.push(col.slotId);
    }

    return {
      relationId: spec.relationId,
      compiledSlotIndices: Object.freeze(compiledSlotIndices),
      emitBoundaryJson: (tuple: StoredTuple): Record<string, unknown> => {
        if (tuple.relationId !== spec.relationId) {
          throw new Error(
            `Expected tuple for relation ${spec.relationId}, got ${tuple.relationId}`,
          );
        }
        const out: Record<string, unknown> = {
          primaryKey: tuple.primaryKey,
        };
        for (let i = 0; i < compiled.length; i++) {
          const binding = compiled[i];
          const val = tuple.values[binding.slotIndex] ?? null;
          if (binding.wrapCapability && isCapabilityRef(val)) {
            out[binding.outputKey] = this.wrapCapability(val);
          } else {
            out[binding.outputKey] = val;
          }
        }
        return out;
      },
    };
  }
}

/** Legacy `v2` SQLite sidecar row imported during atomic cutover. */
export interface V2SidecarRow {
  /** Legacy SQLite sidecar table name. */
  readonly tableName: string;

  /** Primary key within the sidecar table. */
  readonly rowKey: string;

  /** Sidecar column map serialized into the cutover tuple. */
  readonly columns: Readonly<Record<string, ScalarValue>>;

  /** Optional row confidentiality class (`PUBLIC_CONF_ID` default). */
  readonly confId?: ConfClassId;

  /** Optional row integrity record (`EMPTY_INTEG_ID` default). */
  readonly integId?: IntegRecordId;
}

/** Legacy `v2` pattern cell entry imported during atomic cutover. */
export interface V2LegacyCellEntry {
  /** Cell identifier / primary key. */
  readonly cellKey: string;

  /** Legacy cell value (`ScalarValue` or structured JSON object/array). */
  readonly value: unknown;

  /** Optional cell confidentiality class (`PUBLIC_CONF_ID` default). */
  readonly confId?: ConfClassId;

  /** Optional cell integrity record (`EMPTY_INTEG_ID` default). */
  readonly integId?: IntegRecordId;
}

/** Input parameters for {@link SqliteSidecarAtomicCutover.executeCutover}. */
export interface SqliteSidecarCutoverInput {
  /** Target `v3` `TupleStore` receiving the atomic cutover commit. */
  readonly store: TupleStore;

  /** Acting principal DID executing the cutover wave. */
  readonly actorDid: string;

  /** Coarse cutover timestamp in epoch seconds. */
  readonly timeSec: number;

  /** Governance group identifier anchored at the cutover `seq`. */
  readonly groupId: string;

  /** Target relation schema storing imported SQLite sidecar rows (`>= 3` slots: table, key, json). */
  readonly sidecarRelationSchema: RelationSchema;

  /** Target relation schema storing imported cell entries (`>= 3` slots: key, kind, value). */
  readonly cellRelationSchema: RelationSchema;

  /** Target governance metadata schema anchoring the initial replayable `seq`. */
  readonly governanceRelationSchema: RelationSchema;

  /** Sidecar rows imported atomically in the cutover wave. */
  readonly sidecarRows: readonly V2SidecarRow[];

  /** Legacy cell entries imported atomically in the cutover wave. */
  readonly cellEntries: readonly V2LegacyCellEntry[];

  /** Optional expected pre-cutover `headSeq()` fence. */
  readonly expectedHeadSeq?: SeqNo;

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Governance revision anchor written atomically on cutover. */
export interface GovernanceRevisionAnchor {
  /** Governance group identifier. */
  readonly groupId: string;

  /** Cutover commit sequence anchored as the group's initial replayable revision. */
  readonly initialReplayableSeq: SeqNo;

  /** Number of imported sidecar rows. */
  readonly importedSidecarCount: number;

  /** Number of imported legacy cell entries. */
  readonly importedCellCount: number;

  /** Cutover timestamp in epoch seconds. */
  readonly cutoverAtSec: number;
}

/** Result returned by {@link SqliteSidecarAtomicCutover.executeCutover}. */
export interface SqliteSidecarCutoverResult extends GovernanceRevisionAnchor {
  /** Committed `TupleStore` sequence number (`=== initialReplayableSeq`). */
  readonly committedSeq: SeqNo;

  /** Post-cutover BLAKE3 MMR root digest. */
  readonly mmrRootHex: string;

  /** Post-cutover homomorphic `BLAKE3-LtHash` digest. */
  readonly ltHashHex: string;
}

/** Encodes a cell entry value into `(kindTag, scalarPayload)` for `CFT1` binary tuples. */
const BIGINT_JSON_PREFIX = "__cf_bigint_:";
const BIGINT_VALUE_TAG = `${BIGINT_JSON_PREFIX}n:`;
const BIGINT_ESCAPE_TAG = `${BIGINT_JSON_PREFIX}s:`;

/** Serializes JSON with an injective `bigint` string-tag encoding. */
function stringifyBigIntSafeJson(value: unknown): string {
  return JSON.stringify(value ?? null, (_k, v) => {
    if (typeof v === "bigint") {
      return `${BIGINT_VALUE_TAG}${v.toString()}`;
    }
    if (typeof v === "string" && v.startsWith(BIGINT_JSON_PREFIX)) {
      return `${BIGINT_ESCAPE_TAG}${v}`;
    }
    return v;
  });
}

/** Parses JSON produced by {@link stringifyBigIntSafeJson}, restoring `bigint`s. */
function parseBigIntSafeJson(serialized: string): unknown {
  return JSON.parse(serialized, (_k, v) => {
    if (typeof v === "string") {
      if (v.startsWith(BIGINT_VALUE_TAG)) {
        return BigInt(v.slice(BIGINT_VALUE_TAG.length));
      }
      if (v.startsWith(BIGINT_ESCAPE_TAG)) {
        return v.slice(BIGINT_ESCAPE_TAG.length);
      }
    }
    return v;
  });
}

function encodeCutoverCellValue(value: unknown): {
  readonly kindTag: string;
  readonly encodedVal: ScalarValue;
} {
  if (
    value === null ||
    typeof value === "boolean" ||
    typeof value === "number" ||
    typeof value === "bigint" ||
    typeof value === "string" ||
    value instanceof Uint8Array
  ) {
    return { kindTag: "scalar", encodedVal: value };
  }
  return {
    kindTag: "json",
    encodedVal: stringifyBigIntSafeJson(value),
  };
}

/** Builds an encoded `StoredTuple` for cutover/migration commits. */
function buildEncodedTuple(
  relationId: RelationId,
  descriptorId: number,
  primaryKey: string,
  seq: SeqNo,
  opIdx: number,
  values: readonly ScalarValue[],
  declaredConfId: ConfClassId,
  declaredIntegId: IntegRecordId,
): StoredTuple {
  const slots: TupleSlotMeta[] = values.map((_, slotId) => ({
    slotId,
    confId: declaredConfId,
    integId: declaredIntegId,
    lastSlotWriteSeq: seq,
  }));
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId,
    primaryKey,
    createdSeq: seq,
    opIdx,
    updatedSeq: seq,
    header: createRowLabelHeader({
      declaredConfId,
      declaredIntegId,
      derivedConfId: declaredConfId,
      derivedIntegId: declaredIntegId,
      shapeConfId: declaredConfId,
      linkCarriedConfId: PUBLIC_CONF_ID,
    }),
    slots,
    values,
  };
  return {
    ...logical,
    encodedBytes: encodeBinaryTuple(logical),
  };
}

/**
 * Atomically imports legacy `v2` SQLite sidecar rows and cell state in one
 * fenced `commitWave`, anchoring the import `seq` in governance metadata.
 */
export class SqliteSidecarAtomicCutover {
  //
  // Instance members
  //

  /**
   * Executes the atomic fenced cutover wave onto `input.store`, throwing
   * {@link CutoverFenceError} without writing if `expectedHeadSeq` drifts.
   */
  executeCutover(
    input: SqliteSidecarCutoverInput,
  ): SqliteSidecarCutoverResult {
    input.store.wakeFromCold();
    const liveSeq = input.store.headSeq();
    if (
      input.expectedHeadSeq !== undefined &&
      liveSeq !== input.expectedHeadSeq
    ) {
      throw new CutoverFenceError(
        `Cutover fence mismatch: expected headSeq=${input.expectedHeadSeq}, got ${liveSeq}`,
      );
    }

    input.store.registerSchema(input.sidecarRelationSchema);
    input.store.registerSchema(input.cellRelationSchema);
    input.store.registerSchema(input.governanceRelationSchema);

    const targetSeq = liveSeq + 1;
    const deltas: ZSetDelta[] = [];
    let opIdx = 0;

    for (const row of input.sidecarRows) {
      const pk = `${row.tableName}:${row.rowKey}`;
      const payloadJson = stringifyBigIntSafeJson(row.columns);
      const tuple = buildEncodedTuple(
        input.sidecarRelationSchema.relationId,
        input.sidecarRelationSchema.descriptorId,
        pk,
        targetSeq,
        opIdx++,
        [row.tableName, row.rowKey, payloadJson],
        row.confId ?? PUBLIC_CONF_ID,
        row.integId ?? EMPTY_INTEG_ID,
      );
      deltas.push({
        relationId: input.sidecarRelationSchema.relationId,
        tuple,
        weight: 1,
      });
    }

    for (const cell of input.cellEntries) {
      const encoded = encodeCutoverCellValue(cell.value);
      const tuple = buildEncodedTuple(
        input.cellRelationSchema.relationId,
        input.cellRelationSchema.descriptorId,
        cell.cellKey,
        targetSeq,
        opIdx++,
        [cell.cellKey, encoded.kindTag, encoded.encodedVal],
        cell.confId ?? PUBLIC_CONF_ID,
        cell.integId ?? EMPTY_INTEG_ID,
      );
      deltas.push({
        relationId: input.cellRelationSchema.relationId,
        tuple,
        weight: 1,
      });
    }

    const governanceTuple = buildEncodedTuple(
      input.governanceRelationSchema.relationId,
      input.governanceRelationSchema.descriptorId,
      input.groupId,
      targetSeq,
      opIdx++,
      [
        input.groupId,
        BigInt(targetSeq),
        BigInt(input.sidecarRows.length),
        BigInt(input.cellEntries.length),
        input.timeSec,
      ],
      PUBLIC_CONF_ID,
      EMPTY_INTEG_ID,
    );
    deltas.push({
      relationId: input.governanceRelationSchema.relationId,
      tuple: governanceTuple,
      weight: 1,
    });

    const commitRes = input.store.commitWave(
      {
        eventId: `sqlite-cutover:${input.groupId}:${targetSeq}`,
        actorDid: input.actorDid,
        timeSec: input.timeSec,
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      },
      input.counters,
    );

    return {
      groupId: input.groupId,
      committedSeq: commitRes.committedSeq,
      initialReplayableSeq: commitRes.committedSeq,
      mmrRootHex: commitRes.mmrRootHex,
      ltHashHex: commitRes.ltHashHex,
      importedSidecarCount: input.sidecarRows.length,
      importedCellCount: input.cellEntries.length,
      cutoverAtSec: input.timeSec,
    };
  }

  /** Reads back the anchored {@link GovernanceRevisionAnchor} for `groupId`. */
  readGovernanceAnchor(
    store: TupleStore,
    governanceRelationId: RelationId,
    groupId: string,
  ): GovernanceRevisionAnchor | undefined {
    const tuple = store.getTuple(governanceRelationId, groupId);
    if (tuple === undefined) return undefined;
    return {
      groupId: String(tuple.values[0]),
      initialReplayableSeq: Number(tuple.values[1]),
      importedSidecarCount: Number(tuple.values[2]),
      importedCellCount: Number(tuple.values[3]),
      cutoverAtSec: Number(tuple.values[4]),
    };
  }
}

/** Snapshot document from `memory/v2` consumed by {@link OfflineSpaceCloneMigrator}. */
export interface V2SnapshotDocument {
  /** Document identifier (e.g. `"of:..."`, `"op_..."`, `"computed:..."`, `"[UI]:..."`). */
  readonly docId: string;

  /** Explicit document role; inferred from `docId` prefix when omitted. */
  readonly docKind?: "entity" | "collab_op" | "computed" | "ui";

  /** Optional entity schema/type tag for `of:` documents. */
  readonly entityType?: string;

  /** Document value payload. */
  readonly value: unknown;

  /** Optional collaborative text content for `op_*` documents. */
  readonly collabText?: string;

  /** Optional `memory/v2` CFC label metadata. */
  readonly cfc?: {
    readonly confidentiality?: readonly CfcConfClause[];
    readonly integrity?: readonly CfcAtom[];
  };
}

/** Input parameters for {@link OfflineSpaceCloneMigrator.migrateV2SnapshotOnClone}. */
export interface OfflineCloneMigrateInput {
  /** Space DID being migrated on the writable clone. */
  readonly spaceDid: string;

  /** Source `memory/v2` snapshot document corpus. */
  readonly snapshot: readonly V2SnapshotDocument[];

  /** Writable clone `TupleStore` receiving migrated state. */
  readonly cloneStore: TupleStore;

  /** Optional confidentiality interner for CFC label migration. */
  readonly confInterner?: ConfClassInterner;

  /** Optional integrity table for CFC label migration. */
  readonly integTable?: IntegRecordTable;

  /** Optional `DeclaredPolicyRatchet` verifying §8.12.1 monotonicity. */
  readonly ratchet?: DeclaredPolicyRatchet;

  /** Optional prior declared label baselines keyed by `docId`. */
  readonly priorDeclaredPolicies?: Readonly<
    Record<
      string,
      { readonly confId: ConfClassId; readonly integId: IntegRecordId }
    >
  >;

  /** Acting migrator principal DID. */
  readonly actorDid?: string;

  /** Coarse migration timestamp in epoch seconds. */
  readonly timeSec?: number;

  /** Optional work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Report returned by {@link OfflineSpaceCloneMigrator.migrateV2SnapshotOnClone}. */
export interface OfflineCloneMigrateResult {
  /** Space DID migrated. */
  readonly spaceDid: string;

  /** Total documents in the input `v2` snapshot. */
  readonly inputDocCount: number;

  /** Count of base entity & collaborative text rows written to `cloneStore`. */
  readonly migratedRowCount: number;

  /** Count of `computed:` and `[UI]` derived documents dropped. */
  readonly droppedDerivedDocCount: number;

  /** Fraction of input documents eliminated (`droppedDerivedDocCount / inputDocCount`). */
  readonly reductionRatio: number;

  /** Anchored canonical SHA-256 fingerprint (`sha256:...`) of the `v2` snapshot. */
  readonly v2SnapshotSha256: ContentDigest;

  /** Whether 100% exported base-entity & collab-text equivalence passed. */
  readonly equivalenceVerified: boolean;

  /** Whether the clone passed verification and is ready for cutover. */
  readonly readyForCutover: boolean;

  /** Committed `TupleStore` sequence number of the migration batch. */
  readonly committedSeq: SeqNo;

  /** Resulting BLAKE3 MMR root digest on `cloneStore`. */
  readonly mmrRootHex: string;

  /** Interned `ConfClassId` per migrated `docId`. */
  readonly migratedConfIdsByDocId: Readonly<Record<string, ConfClassId>>;

  /** Interned `IntegRecordId` per migrated `docId`. */
  readonly migratedIntegIdsByDocId: Readonly<Record<string, IntegRecordId>>;
}

function classifyV2Doc(
  doc: V2SnapshotDocument,
): "entity" | "collab_op" | "computed" | "ui" {
  if (doc.docKind !== undefined) return doc.docKind;
  if (doc.docId.startsWith("computed:")) return "computed";
  if (doc.docId.startsWith("[UI]")) return "ui";
  if (doc.docId.startsWith("op_")) return "collab_op";
  return "entity";
}

function makeMigrationSchemas(actorDid: string): {
  readonly entitySchema: RelationSchema;
  readonly collabSchema: RelationSchema;
  readonly anchorSchema: RelationSchema;
} {
  const entitySchema: RelationSchema = {
    relationId: MIGRATED_ENTITY_RELATION_ID,
    descriptorId: 1,
    name: "migrated_v2_entities",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "docId", kind: "utf8", nullable: false },
      {
        slotId: 1,
        fieldUid: 2,
        name: "entityType",
        kind: "utf8",
        nullable: false,
      },
      {
        slotId: 2,
        fieldUid: 3,
        name: "valueJson",
        kind: "utf8",
        nullable: false,
      },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [actorDid],
  };
  const collabSchema: RelationSchema = {
    relationId: MIGRATED_COLLAB_RELATION_ID,
    descriptorId: 1,
    name: "migrated_v2_collab_text",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "docId", kind: "utf8", nullable: false },
      {
        slotId: 1,
        fieldUid: 2,
        name: "collabText",
        kind: "crdtText",
        nullable: false,
      },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [actorDid],
  };
  const anchorSchema: RelationSchema = {
    relationId: MIGRATED_ANCHOR_RELATION_ID,
    descriptorId: 1,
    name: "v2_snapshot_anchor",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      {
        slotId: 0,
        fieldUid: 1,
        name: "spaceDid",
        kind: "utf8",
        nullable: false,
      },
      {
        slotId: 1,
        fieldUid: 2,
        name: "v2SnapshotSha256",
        kind: "utf8",
        nullable: false,
      },
      {
        slotId: 2,
        fieldUid: 3,
        name: "inputDocCount",
        kind: "i64",
        nullable: false,
      },
      {
        slotId: 3,
        fieldUid: 4,
        name: "migratedRowCount",
        kind: "i64",
        nullable: false,
      },
      {
        slotId: 4,
        fieldUid: 5,
        name: "droppedDerivedDocCount",
        kind: "i64",
        nullable: false,
      },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [actorDid],
  };
  return { entitySchema, collabSchema, anchorSchema };
}

/**
 * Offline clone migrator (§6.2) that drops `computed:` / `[UI]` docs, interns
 * `cfc` envelopes under `DeclaredPolicyRatchet`, anchors the `v2` SHA-256
 * snapshot fingerprint, and verifies 100% exported base-entity equivalence.
 */
export class OfflineSpaceCloneMigrator {
  //
  // Instance members
  //

  /** Migrates a `memory/v2` snapshot onto `input.cloneStore` and verifies equivalence. */
  migrateV2SnapshotOnClone(
    input: OfflineCloneMigrateInput,
  ): OfflineCloneMigrateResult {
    input.cloneStore.wakeFromCold();
    const confInterner = input.confInterner ?? new ConfClassInterner();
    const integTable = input.integTable ?? new IntegRecordTable();
    const ratchet = input.ratchet ??
      new DeclaredPolicyRatchet(confInterner, integTable);
    const actorDid = input.actorDid ?? input.spaceDid;
    const timeSec = input.timeSec ?? 1000;

    const canonicalSnapshotJson = stringifyBigIntSafeJson(input.snapshot);
    const v2SnapshotSha256 = `sha256:${
      bytesToHex(sha256(TEXT_ENCODER.encode(canonicalSnapshotJson)))
    }`;

    const schemas = makeMigrationSchemas(actorDid);
    input.cloneStore.registerSchema(schemas.entitySchema);
    input.cloneStore.registerSchema(schemas.collabSchema);
    input.cloneStore.registerSchema(schemas.anchorSchema);

    const expectedEntities = new Map<
      string,
      {
        readonly value: unknown;
        readonly confId: ConfClassId;
        readonly integId: IntegRecordId;
      }
    >();
    const expectedCollab = new Map<
      string,
      {
        readonly text: string;
        readonly confId: ConfClassId;
        readonly integId: IntegRecordId;
      }
    >();

    const targetSeq = input.cloneStore.headSeq() + 1;
    const deltas: ZSetDelta[] = [];
    const migratedConfIdsByDocId: Record<string, ConfClassId> = {};
    const migratedIntegIdsByDocId: Record<string, IntegRecordId> = {};

    let droppedDerivedDocCount = 0;
    let migratedRowCount = 0;
    let opIdx = 0;

    for (const doc of input.snapshot) {
      const kind = classifyV2Doc(doc);
      if (kind === "computed" || kind === "ui") {
        droppedDerivedDocCount += 1;
        continue;
      }

      const confId = doc.cfc?.confidentiality !== undefined
        ? confInterner.intern(doc.cfc.confidentiality, input.counters)
        : PUBLIC_CONF_ID;
      const integId = doc.cfc?.integrity !== undefined
        ? integTable.internAtoms(doc.cfc.integrity)
        : EMPTY_INTEG_ID;

      const existingRow =
        input.cloneStore.getTuple(MIGRATED_ENTITY_RELATION_ID, doc.docId) ??
          input.cloneStore.getTuple(MIGRATED_COLLAB_RELATION_ID, doc.docId);
      const prior = input.priorDeclaredPolicies?.[doc.docId];
      if (
        existingRow !== undefined &&
        input.priorDeclaredPolicies !== undefined &&
        prior === undefined &&
        (existingRow.header.declaredConfId !== PUBLIC_CONF_ID ||
          existingRow.header.declaredIntegId !== EMPTY_INTEG_ID)
      ) {
        throw new CutoverFenceError(
          `priorDeclaredPolicies omitted existing protected document ${doc.docId}`,
        );
      }
      if (existingRow !== undefined) {
        if (
          existingRow.header.declaredConfId >= confInterner.size ||
          existingRow.header.declaredIntegId >= integTable.recordCount
        ) {
          throw new CutoverFenceError(
            `Clone store baseline policy IDs for ${doc.docId} are unknown to migration interners`,
          );
        }
        const storeRatchetRes = ratchet.checkUpdate({
          space: input.spaceDid as `did:${string}:${string}`,
          docId: doc.docId,
          storedDeclaredConfId: existingRow.header.declaredConfId,
          proposedDeclaredConfId: confId,
          storedDeclaredIntegId: existingRow.header.declaredIntegId,
          proposedDeclaredIntegId: integId,
        });
        if (!storeRatchetRes.allowed) {
          throw new CutoverFenceError(
            `DeclaredPolicyRatchet rejected migration of ${doc.docId}: ${
              storeRatchetRes.violations.join("; ")
            }`,
          );
        }
      }
      if (prior !== undefined) {
        const priorRatchetRes = ratchet.checkUpdate({
          space: input.spaceDid as `did:${string}:${string}`,
          docId: doc.docId,
          storedDeclaredConfId: prior.confId,
          proposedDeclaredConfId: confId,
          storedDeclaredIntegId: prior.integId,
          proposedDeclaredIntegId: integId,
        });
        if (!priorRatchetRes.allowed) {
          throw new CutoverFenceError(
            `DeclaredPolicyRatchet rejected migration of ${doc.docId}: ${
              priorRatchetRes.violations.join("; ")
            }`,
          );
        }
      }

      migratedConfIdsByDocId[doc.docId] = confId;
      migratedIntegIdsByDocId[doc.docId] = integId;

      if (kind === "collab_op") {
        const text = doc.collabText ?? String(doc.value ?? "");
        const tuple = buildEncodedTuple(
          MIGRATED_COLLAB_RELATION_ID,
          schemas.collabSchema.descriptorId,
          doc.docId,
          targetSeq,
          opIdx++,
          [doc.docId, text],
          confId,
          integId,
        );
        deltas.push({
          relationId: MIGRATED_COLLAB_RELATION_ID,
          tuple,
          weight: 1,
        });
        expectedCollab.set(doc.docId, { text, confId, integId });
      } else {
        const serializedVal = stringifyBigIntSafeJson(doc.value);
        const tuple = buildEncodedTuple(
          MIGRATED_ENTITY_RELATION_ID,
          schemas.entitySchema.descriptorId,
          doc.docId,
          targetSeq,
          opIdx++,
          [doc.docId, doc.entityType ?? "entity", serializedVal],
          confId,
          integId,
        );
        deltas.push({
          relationId: MIGRATED_ENTITY_RELATION_ID,
          tuple,
          weight: 1,
        });
        expectedEntities.set(doc.docId, {
          value: parseBigIntSafeJson(serializedVal),
          confId,
          integId,
        });
      }
      migratedRowCount += 1;
    }

    const anchorTuple = buildEncodedTuple(
      MIGRATED_ANCHOR_RELATION_ID,
      schemas.anchorSchema.descriptorId,
      input.spaceDid,
      targetSeq,
      opIdx++,
      [
        input.spaceDid,
        v2SnapshotSha256,
        BigInt(input.snapshot.length),
        BigInt(migratedRowCount),
        BigInt(droppedDerivedDocCount),
      ],
      PUBLIC_CONF_ID,
      EMPTY_INTEG_ID,
    );
    deltas.push({
      relationId: MIGRATED_ANCHOR_RELATION_ID,
      tuple: anchorTuple,
      weight: 1,
    });

    const commitRes = input.cloneStore.commitWave(
      {
        eventId: `v2-clone-migrate:${input.spaceDid}:${targetSeq}`,
        actorDid,
        timeSec,
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      },
      input.counters,
    );

    const exportedEntities = input.cloneStore.scanRelation(
      MIGRATED_ENTITY_RELATION_ID,
      { counters: input.counters },
    );
    const exportedCollab = input.cloneStore.scanRelation(
      MIGRATED_COLLAB_RELATION_ID,
      { counters: input.counters },
    );

    let equivalenceVerified =
      exportedEntities.length === expectedEntities.size &&
      exportedCollab.length === expectedCollab.size;

    if (equivalenceVerified) {
      for (const row of exportedEntities) {
        const expected = expectedEntities.get(row.primaryKey);
        if (expected === undefined) {
          equivalenceVerified = false;
          break;
        }
        const exportedVal = parseBigIntSafeJson(String(row.values[2]));
        if (
          !deepEqual(exportedVal, expected.value) ||
          row.header.declaredConfId !== expected.confId ||
          row.header.declaredIntegId !== expected.integId
        ) {
          equivalenceVerified = false;
          break;
        }
      }
    }

    if (equivalenceVerified) {
      for (const row of exportedCollab) {
        const expected = expectedCollab.get(row.primaryKey);
        if (expected === undefined) {
          equivalenceVerified = false;
          break;
        }
        if (
          String(row.values[1]) !== expected.text ||
          row.header.declaredConfId !== expected.confId ||
          row.header.declaredIntegId !== expected.integId
        ) {
          equivalenceVerified = false;
          break;
        }
      }
    }

    const inputDocCount = input.snapshot.length;
    const reductionRatio = inputDocCount > 0
      ? droppedDerivedDocCount / inputDocCount
      : 0;

    return {
      spaceDid: input.spaceDid,
      inputDocCount,
      migratedRowCount,
      droppedDerivedDocCount,
      reductionRatio,
      v2SnapshotSha256,
      equivalenceVerified,
      readyForCutover: equivalenceVerified,
      committedSeq: commitRes.committedSeq,
      mmrRootHex: commitRes.mmrRootHex,
      migratedConfIdsByDocId,
      migratedIntegIdsByDocId,
    };
  }
}

/** Convenience function executing {@link OfflineSpaceCloneMigrator.migrateV2SnapshotOnClone}. */
export function migrateV2SnapshotOnClone(
  input: OfflineCloneMigrateInput,
): OfflineCloneMigrateResult {
  return new OfflineSpaceCloneMigrator().migrateV2SnapshotOnClone(input);
}
