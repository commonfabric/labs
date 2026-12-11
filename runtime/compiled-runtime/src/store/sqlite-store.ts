/**
 * WAL-mode `WITHOUT ROWID` SQLite `TupleStore` (`SqliteTupleStore`) maintaining
 * `schemas`, `cur`, isolated `user_cur` / `user_seq_heads`, `hist`, `idx`,
 * `refin`, `log`, `aspect_postings`, `mat`, `outbox` / `egress` (§8.10.7),
 * `BLAKE3-LtHash`, and an append-only BLAKE3 `MMR` log root inside a single
 * `meta` row.
 */

import { dirname } from "@std/path";

import { Database, type Statement } from "@db/sqlite";

import type {
  CommitWaveInput,
  CommitWaveResult,
  ContentDigest,
  EgressOutcomeRecord,
  RelationId,
  RelationSchema,
  ScalarValue,
  SeqNo,
  SlotId,
  StagedOutboxIntent,
  StoredTuple,
  TupleStore,
  UserSeqNo,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import { ByteWriter, decodeBinaryTuple } from "../vm/mod.ts";
import {
  Blake3LtHash,
  Blake3Mmr,
  encodeLtHashElement,
  encodeWaveMmrLeaf,
  ensureTupleEncoded,
  extractCapHandleIds,
} from "./mmr-slotted-store.ts";

const TEXT_ENCODER = new TextEncoder();
const EMPTY_BYTES = new Uint8Array(0);
const SYS_META_PLAN_HASH: ContentDigest =
  "blake3:__cf_sys_meta__" as ContentDigest;
const EVENT_NONCE_META_KEY = "__cf_event_nonce__";

/** Secondary covering index definition over one slot of a relation. */
export interface SecondaryIndexSpec {
  /** Logical name of the secondary index. */
  readonly indexName: string;

  /** Target relation ID indexed by this specification. */
  readonly relationId: RelationId;

  /** Slot index whose scalar value forms `index_key`. */
  readonly slotId: SlotId;
}

/** Configuration options for {@link SqliteTupleStore}. */
export interface SqliteTupleStoreOptions {
  /** Space DID hosted by this store instance. */
  readonly spaceDid: string;

  /** On-disk `.sqlite` database file path. */
  readonly dbPath: string;
}

interface PreparedStatements {
  readonly selectMeta: Statement;
  readonly upsertMeta: Statement;
  readonly selectSchemas: Statement;
  readonly upsertSchema: Statement;
  readonly selectCur: Statement;
  readonly upsertCur: Statement;
  readonly deleteCur: Statement;
  readonly selectUserSeq: Statement;
  readonly upsertUserSeq: Statement;
  readonly selectUserCur: Statement;
  readonly selectUserCurByRelation: Statement;
  readonly upsertUserCur: Statement;
  readonly deleteUserCur: Statement;
  readonly insertHist: Statement;
  readonly selectHistPreImage: Statement;
  readonly selectHistSince: Statement;
  readonly selectAllCur: Statement;
  readonly insertRefin: Statement;
  readonly deleteRefin: Statement;
  readonly probeRefin: Statement;
  readonly insertIdx: Statement;
  readonly deleteIdx: Statement;
  readonly probeIdx: Statement;
  readonly insertLog: Statement;
  readonly insertAspectPosting: Statement;
  readonly selectAspectPostingsSince: Statement;
  readonly selectMaxRelationSeq: Statement;
  readonly upsertMat: Statement;
  readonly selectMat: Statement;
  readonly insertOutbox: Statement;
  readonly selectOutboxById: Statement;
  readonly deleteOutboxById: Statement;
  readonly selectAllOutbox: Statement;
  readonly insertEgress: Statement;
  readonly selectEgressById: Statement;
  readonly selectAllEgress: Statement;
}

function encodeSecondaryKey(value: ScalarValue): string {
  if (value === null) return "n:";
  if (typeof value === "boolean") return value ? "b:1" : "b:0";
  if (typeof value === "number") return `f:${value}`;
  if (typeof value === "bigint") return `i:${value}`;
  if (typeof value === "string") return `s:${value}`;
  return `j:${JSON.stringify(value)}`;
}

function encodeLogPayload(wave: CommitWaveInput): Uint8Array {
  const w = new ByteWriter(128);
  w.writeStr(wave.eventId);
  w.writeStr(wave.actorDid);
  w.writeF64(wave.timeSec);
  w.writeU32(wave.deltas.length);
  w.writeU32(wave.stagedOutboxIntents.length);
  w.writeU8(wave.egressOutcome !== undefined ? 1 : 0);
  return w.toUint8Array();
}

/**
 * WAL-mode `WITHOUT ROWID` SQLite `TupleStore` persisting all space state,
 * isolated per-user partitions, `refin`, `aspect_postings`, `mat`, `outbox` /
 * `egress`, `BLAKE3-LtHash`, and `MMR` roots atomically per transaction.
 */
export class SqliteTupleStore implements TupleStore {
  readonly #spaceDid: string;
  readonly #dbPath: string;

  #db: Database | undefined;
  #stmts: PreparedStatements | undefined;
  #parkedCold = false;
  #closed = false;

  #headSeq = 0;
  #eventNonce = 0;
  readonly #ltHash = new Blake3LtHash();
  readonly #mmr = new Blake3Mmr();
  readonly #schemas = new Map<RelationId, RelationSchema>();
  readonly #userSeqHeads = new Map<string, UserSeqNo>();
  readonly #relationSeqHeads = new Map<RelationId, SeqNo>();
  readonly #secondaryIndexes = new Map<RelationId, SecondaryIndexSpec[]>();

  /** Constructs or opens a WAL `WITHOUT ROWID` `SqliteTupleStore` at `dbPath`. */
  constructor(options: SqliteTupleStoreOptions) {
    this.#spaceDid = options.spaceDid;
    this.#dbPath = options.dbPath;
    if (options.dbPath !== ":memory:") {
      Deno.mkdirSync(dirname(options.dbPath), { recursive: true });
    }
    this.#openDatabase(true);
  }

  //
  // Instance members
  //

  /** @inheritDoc */
  get spaceDid(): string {
    return this.#spaceDid;
  }

  /** On-disk `.sqlite` database path. */
  get dbPath(): string {
    return this.#dbPath;
  }

  /**
   * Internal database handle presence and statement cache state exposed for
   * unit tests verifying zero-FD `COLD` parking.
   */
  get accessForTestingOnly(): {
    readonly hasOpenDatabase: boolean;
    readonly cachedSchemaCount: number;
  } {
    return {
      hasOpenDatabase: this.#db !== undefined,
      cachedSchemaCount: this.#schemas.size,
    };
  }

  /** @inheritDoc */
  headSeq(): SeqNo {
    return this.#headSeq;
  }

  /** Returns the latest shared-partition sequence number touching `relationId`. */
  relationHeadSeq(relationId: RelationId): SeqNo {
    const cached = this.#relationSeqHeads.get(relationId);
    if (cached !== undefined) {
      return cached;
    }
    if (this.#parkedCold || this.#closed) {
      return this.#headSeq;
    }
    const row = this.#stmts!.selectMaxRelationSeq.get<
      { max_seq: number | null }
    >(relationId);
    const seq = row?.max_seq ?? 0;
    this.#relationSeqHeads.set(relationId, seq);
    return seq;
  }

  /** Returns the current persisted monotonic event nonce watermark. */
  currentEventNonce(): number {
    return this.#eventNonce;
  }

  /**
   * Allocates and durably persists the next strictly monotonic event nonce so
   * default `eventId`s never collide across process restarts.
   */
  allocateEventNonce(): number {
    this.#assertActive();
    const next = Math.max(this.#eventNonce, this.#headSeq) + 1;
    this.#eventNonce = next;
    this.#stmts!.upsertMat.run(
      EVENT_NONCE_META_KEY,
      SYS_META_PLAN_HASH,
      next,
      EMPTY_BYTES,
    );
    return next;
  }

  /** Persists a named runtime metadata blob inside the durable store. */
  saveMetadataBlob(key: string, payload: Uint8Array): void {
    this.#assertActive();
    this.#stmts!.upsertMat.run(
      `__cf_meta__:${key}`,
      SYS_META_PLAN_HASH,
      this.#headSeq,
      payload,
    );
  }

  /** Loads a named runtime metadata blob previously persisted via `saveMetadataBlob()`. */
  loadMetadataBlob(key: string): Uint8Array | undefined {
    this.#assertActive();
    const row = this.#stmts!.selectMat.get<
      { at_seq: number; payload: Uint8Array }
    >(`__cf_meta__:${key}`, SYS_META_PLAN_HASH);
    return row !== undefined ? row.payload.slice() : undefined;
  }

  /** @inheritDoc */
  userHeadSeq(ownerDid: string): UserSeqNo {
    if (this.#parkedCold || this.#closed) {
      return this.#userSeqHeads.get(ownerDid) ?? 0;
    }
    const cached = this.#userSeqHeads.get(ownerDid);
    if (cached !== undefined) {
      return cached;
    }
    const row = this.#stmts!.selectUserSeq.get<{ user_seq: number }>(ownerDid);
    const seq = row?.user_seq ?? 0;
    this.#userSeqHeads.set(ownerDid, seq);
    return seq;
  }

  /** @inheritDoc */
  currentLtHashHex(): string {
    return this.#ltHash.digestHex();
  }

  /** @inheritDoc */
  currentMmrRootHex(): string {
    return this.#mmr.rootHex();
  }

  /** @inheritDoc */
  isParkedCold(): boolean {
    return this.#parkedCold;
  }

  /** Returns all registered relation schemas sorted by `relationId`. */
  registeredSchemas(): readonly RelationSchema[] {
    return [...this.#schemas.values()].sort(
      (a, b) => a.relationId - b.relationId,
    );
  }

  /** Registers a secondary covering index over `(relationId, slotId)`. */
  registerSecondaryIndex(spec: SecondaryIndexSpec): void {
    this.#assertActive();
    let list = this.#secondaryIndexes.get(spec.relationId);
    if (list === undefined) {
      list = [];
      this.#secondaryIndexes.set(spec.relationId, list);
    }
    if (!list.some((s) => s.indexName === spec.indexName)) {
      list.push(spec);
      if (this.#headSeq > 0 && this.#db !== undefined) {
        const hasAny = this.#db
          .prepare(
            "SELECT 1 FROM idx WHERE relation_id = ? AND index_name = ? LIMIT 1",
          )
          .value<[number]>(spec.relationId, spec.indexName);
        if (hasAny === undefined) {
          const curRows = this.#db
            .prepare(
              "SELECT primary_key, encoded_bytes FROM cur WHERE relation_id = ?",
            )
            .values<[string, Uint8Array]>(spec.relationId);
          if (curRows.length > 0) {
            const tx = this.#db.transaction(() => {
              for (const [pk, encoded] of curRows) {
                const tuple = decodeBinaryTuple(encoded);
                if (spec.slotId < tuple.values.length) {
                  this.#stmts!.insertIdx.run(
                    spec.relationId,
                    spec.indexName,
                    encodeSecondaryKey(tuple.values[spec.slotId]),
                    pk,
                    encoded,
                  );
                }
              }
            });
            tx();
          }
        }
      }
    }
  }

  /** Returns whether `indexName` is registered on `relationId`. */
  hasSecondaryIndex(relationId: RelationId, indexName: string): boolean {
    return (
      this.#secondaryIndexes
        .get(relationId)
        ?.some((s) => s.indexName === indexName) === true
    );
  }

  /** Queries a registered secondary covering index in `O(log N + |matches|)`. */
  probeSecondaryIndex(
    relationId: RelationId,
    indexName: string,
    keyValue: ScalarValue,
    counters?: WorkCounters,
  ): readonly StoredTuple[] {
    this.#assertActive();
    const indexKey = encodeSecondaryKey(keyValue);
    const rows = this.#stmts!.probeIdx.values<[Uint8Array]>(
      relationId,
      indexName,
      indexKey,
    );
    if (counters !== undefined) {
      counters.indexSeeks += 1;
      counters.rowsVisited += rows.length;
    }
    return rows.map((r) => decodeBinaryTuple(r[0]));
  }

  /** @inheritDoc */
  registerSchema(schema: RelationSchema): void {
    this.#assertActive();
    this.#stmts!.upsertSchema.run(
      schema.relationId,
      schema.descriptorId,
      schema.name,
      schema.tableKind,
      JSON.stringify(schema),
    );
    this.#schemas.set(schema.relationId, schema);
  }

  /** @inheritDoc */
  commitWave(
    wave: CommitWaveInput,
    counters?: WorkCounters,
  ): CommitWaveResult {
    return this.commitGroup([wave], counters)[0];
  }

  /** @inheritDoc */
  commitGroup(
    waves: readonly CommitWaveInput[],
    counters?: WorkCounters,
  ): readonly CommitWaveResult[] {
    this.#assertActive();
    if (waves.length === 0) {
      return [];
    }

    const db = this.#db!;
    const savedHeadSeq = this.#headSeq;
    const savedEventNonce = this.#eventNonce;
    const savedLtHash = this.#ltHash.exportBytes();
    const savedMmrLeaves = this.#mmr.leafCount;
    const savedMmrPeaks = this.#mmr.exportPeaks();
    const savedUserHeads = new Map(this.#userSeqHeads);
    const savedRelationHeads = new Map(this.#relationSeqHeads);

    const results: CommitWaveResult[] = [];
    let approxWalBytes = 0;

    db.exec("BEGIN IMMEDIATE;");
    try {
      for (const wave of waves) {
        const committedSeq = this.#applyWaveInTx(wave);
        approxWalBytes += this.#estimateWaveBytes(wave);
        results.push({
          committedSeq,
          ltHashHex: this.#ltHash.digestHex(),
          mmrRootHex: this.#mmr.rootHex(),
        });
      }

      if (this.#headSeq > this.#eventNonce) {
        this.#eventNonce = this.#headSeq;
      }

      this.#stmts!.upsertMeta.run(
        this.#spaceDid,
        this.#headSeq,
        this.#ltHash.exportBytes(),
        this.#mmr.leafCount,
        this.#mmr.exportPeaks(),
      );
      db.exec("COMMIT;");
    } catch (err) {
      try {
        db.exec("ROLLBACK;");
      } catch {
        // Ignore secondary rollback failure if SQLite already aborted.
      }
      this.#headSeq = savedHeadSeq;
      this.#eventNonce = savedEventNonce;
      this.#ltHash.loadBytes(savedLtHash);
      this.#mmr.loadState(savedMmrLeaves, savedMmrPeaks);
      this.#userSeqHeads.clear();
      for (const [k, v] of savedUserHeads) {
        this.#userSeqHeads.set(k, v);
      }
      this.#relationSeqHeads.clear();
      for (const [k, v] of savedRelationHeads) {
        this.#relationSeqHeads.set(k, v);
      }
      throw err;
    }

    if (counters !== undefined) {
      counters.walRecordsWritten += waves.length;
      counters.walBytesWritten += approxWalBytes;
    }
    return results;
  }

  /** @inheritDoc */
  getTuple(
    relationId: RelationId,
    primaryKey: string,
    options?: {
      readonly userPartitionDid?: string;
      readonly counters?: WorkCounters;
    },
  ): StoredTuple | undefined {
    this.#assertActive();
    if (options?.counters !== undefined) {
      options.counters.indexSeeks += 1;
    }
    if (options?.userPartitionDid !== undefined) {
      const row = this.#stmts!.selectUserCur.get<{ encoded_bytes: Uint8Array }>(
        options.userPartitionDid,
        relationId,
        primaryKey,
      );
      if (row === undefined) return undefined;
      if (options.counters !== undefined) {
        options.counters.rowsVisited += 1;
      }
      return decodeBinaryTuple(row.encoded_bytes);
    }

    const row = this.#stmts!.selectCur.get<{ encoded_bytes: Uint8Array }>(
      relationId,
      primaryKey,
    );
    if (row === undefined) return undefined;
    if (options?.counters !== undefined) {
      options.counters.rowsVisited += 1;
    }
    return decodeBinaryTuple(row.encoded_bytes);
  }

  /** @inheritDoc */
  scanRelation(
    relationId: RelationId,
    options?: {
      readonly afterPrimaryKey?: string;
      readonly limit?: number;
      readonly includeUserPartitionDid?: string;
      readonly counters?: WorkCounters;
    },
  ): readonly StoredTuple[] {
    this.#assertActive();
    const afterKey = options?.afterPrimaryKey;
    const limit = options?.limit;
    const merged = new Map<string, Uint8Array>();

    const db = this.#db!;
    const sharedSql = afterKey !== undefined
      ? "SELECT primary_key, encoded_bytes FROM cur WHERE relation_id = ? AND primary_key > ? ORDER BY primary_key ASC"
      : "SELECT primary_key, encoded_bytes FROM cur WHERE relation_id = ? ORDER BY primary_key ASC";
    const sharedRows = afterKey !== undefined
      ? (limit !== undefined && options?.includeUserPartitionDid === undefined
        ? db.prepare(`${sharedSql} LIMIT ?`).values<[string, Uint8Array]>(
          relationId,
          afterKey,
          limit,
        )
        : db.prepare(sharedSql).values<[string, Uint8Array]>(
          relationId,
          afterKey,
        ))
      : (limit !== undefined && options?.includeUserPartitionDid === undefined
        ? db.prepare(`${sharedSql} LIMIT ?`).values<[string, Uint8Array]>(
          relationId,
          limit,
        )
        : db.prepare(sharedSql).values<[string, Uint8Array]>(relationId));

    for (const row of sharedRows) {
      merged.set(row[0], row[1]);
    }

    if (options?.includeUserPartitionDid !== undefined) {
      const userSql = afterKey !== undefined
        ? "SELECT primary_key, encoded_bytes FROM user_cur WHERE owner_did = ? AND relation_id = ? AND primary_key > ? ORDER BY primary_key ASC"
        : "SELECT primary_key, encoded_bytes FROM user_cur WHERE owner_did = ? AND relation_id = ? ORDER BY primary_key ASC";
      const userRows = afterKey !== undefined
        ? db.prepare(userSql).values<[string, Uint8Array]>(
          options.includeUserPartitionDid,
          relationId,
          afterKey,
        )
        : db.prepare(userSql).values<[string, Uint8Array]>(
          options.includeUserPartitionDid,
          relationId,
        );
      for (const row of userRows) {
        merged.set(row[0], row[1]);
      }
    }

    const sortedKeys = [...merged.keys()].sort();
    const take = limit !== undefined
      ? Math.min(limit, sortedKeys.length)
      : sortedKeys.length;
    const out: StoredTuple[] = [];
    for (let i = 0; i < take; i++) {
      out.push(decodeBinaryTuple(merged.get(sortedKeys[i])!));
    }
    if (options?.counters !== undefined) {
      options.counters.indexSeeks += 1;
      options.counters.rowsVisited += out.length;
    }
    return out;
  }

  /** @inheritDoc */
  probeByTargetCap(
    relationId: RelationId,
    targetHandleId: string,
    counters?: WorkCounters,
  ): readonly StoredTuple[] {
    this.#assertActive();
    const rows = this.#stmts!.probeRefin.values<[Uint8Array]>(
      relationId,
      targetHandleId,
    );
    if (counters !== undefined) {
      counters.indexSeeks += 1;
      counters.rowsVisited += rows.length;
    }
    return rows.map((r) => decodeBinaryTuple(r[0]));
  }

  /** @inheritDoc */
  scanUserPartition(
    relationId: RelationId,
    ownerDid: string,
    counters?: WorkCounters,
  ): readonly StoredTuple[] {
    this.#assertActive();
    const rows = this.#stmts!.selectUserCurByRelation.values<[Uint8Array]>(
      ownerDid,
      relationId,
    );
    if (counters !== undefined) {
      counters.indexSeeks += 1;
      counters.rowsVisited += rows.length;
    }
    return rows.map((r) => decodeBinaryTuple(r[0]));
  }

  /** @inheritDoc */
  readAspectDeltasSince(
    relationId: RelationId,
    sinceSeq: SeqNo,
    counters?: WorkCounters,
  ): readonly ZSetDelta[] {
    this.#assertActive();
    const rows = this.#stmts!.selectAspectPostingsSince.values<
      [number, Uint8Array]
    >(relationId, sinceSeq);
    if (counters !== undefined) {
      counters.indexSeeks += 1;
      counters.rowsVisited += rows.length;
    }
    const out: ZSetDelta[] = [];
    for (const row of rows) {
      out.push({
        relationId,
        tuple: decodeBinaryTuple(row[1]),
        weight: row[0] === 1 ? 1 : -1,
      });
    }
    return out;
  }

  /** @inheritDoc */
  pendingOutboxIntents(): readonly StagedOutboxIntent[] {
    this.#assertActive();
    const rows = this.#stmts!.selectAllOutbox.values<
      [
        string,
        number,
        string,
        string,
        string,
        string,
        string,
        number,
        number,
        string | null,
      ]
    >();
    return rows.map((r) => ({
      outboxId: r[0],
      stagedAtSeq: r[1],
      sinkName: r[2],
      destination: r[3],
      valueDigest: r[4],
      payloadText: r[5],
      idempotencyKey: r[6],
      payloadConfId: r[7],
      payloadIntegId: r[8],
      ...(r[9] !== null ? { consumedGrantId: r[9] } : {}),
    }));
  }

  /** @inheritDoc */
  egressOutcomes(): readonly EgressOutcomeRecord[] {
    this.#assertActive();
    const rows = this.#stmts!.selectAllEgress.values<
      [string, number, number, string, string, string]
    >();
    return rows.map((r) => ({
      outboxId: r[0],
      stagedAtSeq: r[1],
      recordedAtSeq: r[2],
      status: r[3] as "sent" | "fenced-ambiguous",
      destination: r[4],
      valueDigest: r[5],
    }));
  }

  /** @inheritDoc */
  saveMatCheckpoint(
    key: string,
    planHash: ContentDigest,
    atSeq: SeqNo,
    payload: Uint8Array,
  ): void {
    this.#assertActive();
    this.#stmts!.upsertMat.run(key, planHash, atSeq, payload);
  }

  /** @inheritDoc */
  loadMatCheckpoint(
    key: string,
    expectedPlanHash: ContentDigest,
  ): { readonly atSeq: SeqNo; readonly payload: Uint8Array } | undefined {
    this.#assertActive();
    const row = this.#stmts!.selectMat.get<
      { at_seq: number; payload: Uint8Array }
    >(key, expectedPlanHash);
    if (row === undefined) return undefined;
    return { atSeq: row.at_seq, payload: row.payload.slice() };
  }

  /**
   * Returns the pre-image of `(relationId, primaryKey)` immediately prior to
   * `seq` (`null` if `seq` created the row, `undefined` if untouched at `seq`).
   */
  readPreImageAtSeq(
    relationId: RelationId,
    primaryKey: string,
    seq: SeqNo,
  ): StoredTuple | null | undefined {
    this.#assertActive();
    const row = this.#stmts!.selectHistPreImage.get<
      { was_absent: number; encoded_bytes: Uint8Array }
    >(relationId, primaryKey, seq);
    if (row === undefined) return undefined;
    return row.was_absent === 1 ? null : decodeBinaryTuple(row.encoded_bytes);
  }

  /** Reconstructs the shared-partition snapshot as of `targetSeq`. */
  readSnapshotAtSeq(targetSeq: SeqNo): readonly StoredTuple[] {
    this.#assertActive();
    if (targetSeq < 0 || targetSeq > this.#headSeq) {
      throw new RangeError(
        `targetSeq ${targetSeq} out of bounds [0, ${this.#headSeq}]`,
      );
    }
    const dirty = new Map<
      string,
      {
        relationId: number;
        primaryKey: string;
        wasAbsent: boolean;
        bytes: Uint8Array;
      }
    >();
    const histRows = this.#stmts!.selectHistSince.values<
      [number, string, number, number, Uint8Array]
    >(targetSeq);
    for (const r of histRows) {
      const key = `${r[0]}\0${r[1]}`;
      if (!dirty.has(key)) {
        dirty.set(key, {
          relationId: r[0],
          primaryKey: r[1],
          wasAbsent: r[3] === 1,
          bytes: r[4],
        });
      }
    }

    const tuples: StoredTuple[] = [];
    const curRows = this.#stmts!.selectAllCur.values<
      [number, string, Uint8Array]
    >();
    for (const r of curRows) {
      const key = `${r[0]}\0${r[1]}`;
      if (!dirty.has(key)) {
        tuples.push(decodeBinaryTuple(r[2]));
      }
    }
    for (const entry of dirty.values()) {
      if (!entry.wasAbsent) {
        tuples.push(decodeBinaryTuple(entry.bytes));
      }
    }
    tuples.sort((a, b) =>
      a.relationId !== b.relationId
        ? a.relationId - b.relationId
        : a.primaryKey < b.primaryKey
        ? -1
        : a.primaryKey > b.primaryKey
        ? 1
        : 0
    );
    return tuples;
  }

  /** @inheritDoc */
  parkCold(): void {
    if (this.#closed || this.#parkedCold) return;
    this.#finalizeStatements();
    this.#db?.close();
    this.#db = undefined;
    this.#schemas.clear();
    this.#userSeqHeads.clear();
    this.#relationSeqHeads.clear();
    this.#parkedCold = true;
  }

  /** @inheritDoc */
  wakeFromCold(): void {
    if (this.#closed) {
      throw new Error("Cannot wake permanently closed SqliteTupleStore");
    }
    if (!this.#parkedCold) return;
    this.#parkedCold = false;
    this.#openDatabase(false);
  }

  /** @inheritDoc */
  close(): void {
    if (this.#closed) return;
    if (!this.#parkedCold) {
      this.#finalizeStatements();
      this.#db?.close();
      this.#db = undefined;
    }
    this.#secondaryIndexes.clear();
    this.#closed = true;
    this.#parkedCold = false;
  }

  #assertActive(): void {
    if (this.#closed) {
      throw new Error("SqliteTupleStore is closed");
    }
    if (this.#parkedCold) {
      throw new Error(
        "SqliteTupleStore is parked COLD; call wakeFromCold() first",
      );
    }
  }

  #openDatabase(createDdl: boolean): void {
    const db = new Database(this.#dbPath);
    db.exec("PRAGMA journal_mode = WAL;");
    db.exec("PRAGMA synchronous = FULL;");
    db.exec("PRAGMA foreign_keys = ON;");

    if (createDdl) {
      db.exec(`
        CREATE TABLE IF NOT EXISTS meta (
          id INTEGER PRIMARY KEY,
          space_did TEXT NOT NULL,
          head_seq INTEGER NOT NULL,
          lt_hash BLOB NOT NULL,
          mmr_leaf_count INTEGER NOT NULL,
          mmr_peaks BLOB NOT NULL
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS schemas (
          relation_id INTEGER PRIMARY KEY,
          descriptor_id INTEGER NOT NULL,
          name TEXT NOT NULL,
          table_kind TEXT NOT NULL,
          schema_json TEXT NOT NULL
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS cur (
          relation_id INTEGER NOT NULL,
          primary_key TEXT NOT NULL,
          encoded_bytes BLOB NOT NULL,
          created_seq INTEGER NOT NULL,
          updated_seq INTEGER NOT NULL,
          op_idx INTEGER NOT NULL,
          PRIMARY KEY (relation_id, primary_key)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS user_cur (
          owner_did TEXT NOT NULL,
          relation_id INTEGER NOT NULL,
          primary_key TEXT NOT NULL,
          encoded_bytes BLOB NOT NULL,
          created_seq INTEGER NOT NULL,
          updated_seq INTEGER NOT NULL,
          op_idx INTEGER NOT NULL,
          PRIMARY KEY (owner_did, relation_id, primary_key)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS user_seq_heads (
          owner_did TEXT PRIMARY KEY,
          user_seq INTEGER NOT NULL
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS hist (
          relation_id INTEGER NOT NULL,
          primary_key TEXT NOT NULL,
          replaced_at_seq INTEGER NOT NULL,
          was_absent INTEGER NOT NULL,
          encoded_bytes BLOB NOT NULL,
          PRIMARY KEY (relation_id, primary_key, replaced_at_seq)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS idx (
          relation_id INTEGER NOT NULL,
          index_name TEXT NOT NULL,
          index_key TEXT NOT NULL,
          primary_key TEXT NOT NULL,
          covered_bytes BLOB NOT NULL,
          PRIMARY KEY (relation_id, index_name, index_key, primary_key)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS refin (
          relation_id INTEGER NOT NULL,
          target_handle_id TEXT NOT NULL,
          primary_key TEXT NOT NULL,
          PRIMARY KEY (relation_id, target_handle_id, primary_key)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS log (
          wal_seq INTEGER PRIMARY KEY,
          partition_kind TEXT NOT NULL,
          owner_did TEXT NOT NULL,
          committed_seq INTEGER NOT NULL,
          event_id TEXT NOT NULL,
          actor_did TEXT NOT NULL,
          time_sec INTEGER NOT NULL,
          payload BLOB NOT NULL
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS aspect_postings (
          relation_id INTEGER NOT NULL,
          seq INTEGER NOT NULL,
          op_idx INTEGER NOT NULL,
          weight INTEGER NOT NULL,
          encoded_bytes BLOB NOT NULL,
          PRIMARY KEY (relation_id, seq, op_idx)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS mat (
          mat_key TEXT NOT NULL,
          plan_hash TEXT NOT NULL,
          at_seq INTEGER NOT NULL,
          payload BLOB NOT NULL,
          PRIMARY KEY (mat_key, plan_hash)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS outbox (
          outbox_id TEXT PRIMARY KEY,
          staged_at_seq INTEGER NOT NULL,
          sink_name TEXT NOT NULL,
          destination TEXT NOT NULL,
          value_digest TEXT NOT NULL,
          payload_text TEXT NOT NULL,
          idempotency_key TEXT NOT NULL,
          payload_conf_id INTEGER NOT NULL,
          payload_integ_id INTEGER NOT NULL,
          consumed_grant_id TEXT
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS egress (
          outbox_id TEXT PRIMARY KEY,
          staged_at_seq INTEGER NOT NULL,
          recorded_at_seq INTEGER NOT NULL,
          status TEXT NOT NULL,
          destination TEXT NOT NULL,
          value_digest TEXT NOT NULL
        ) WITHOUT ROWID;
      `);
    }

    this.#db = db;
    this.#stmts = this.#prepareStatements(db);

    const metaRow = this.#stmts.selectMeta.get<{
      space_did: string;
      head_seq: number;
      lt_hash: Uint8Array;
      mmr_leaf_count: number;
      mmr_peaks: Uint8Array;
    }>();
    if (metaRow !== undefined) {
      if (metaRow.space_did !== this.#spaceDid) {
        throw new Error(
          `Database spaceDid mismatch: expected ${this.#spaceDid}, got ${metaRow.space_did}`,
        );
      }
      this.#headSeq = metaRow.head_seq;
      this.#ltHash.loadBytes(metaRow.lt_hash);
      this.#mmr.loadState(metaRow.mmr_leaf_count, metaRow.mmr_peaks);
    } else {
      this.#headSeq = 0;
      this.#ltHash.reset();
      this.#mmr.loadState(0, EMPTY_BYTES);
      this.#stmts.upsertMeta.run(
        this.#spaceDid,
        0,
        this.#ltHash.exportBytes(),
        0,
        EMPTY_BYTES,
      );
    }

    const nonceRow = this.#stmts.selectMat.get<
      { at_seq: number; payload: Uint8Array }
    >(EVENT_NONCE_META_KEY, SYS_META_PLAN_HASH);
    this.#eventNonce = Math.max(nonceRow?.at_seq ?? 0, this.#headSeq);
    this.#relationSeqHeads.clear();

    this.#schemas.clear();
    const schemaRows = this.#stmts.selectSchemas.values<[string]>();
    for (const r of schemaRows) {
      const schema = JSON.parse(r[0]) as RelationSchema;
      this.#schemas.set(schema.relationId, schema);
    }
  }

  #prepareStatements(db: Database): PreparedStatements {
    return {
      selectMeta: db.prepare(
        "SELECT space_did, head_seq, lt_hash, mmr_leaf_count, mmr_peaks FROM meta WHERE id = 1",
      ),
      upsertMeta: db.prepare(
        "INSERT OR REPLACE INTO meta (id, space_did, head_seq, lt_hash, mmr_leaf_count, mmr_peaks) VALUES (1, ?, ?, ?, ?, ?)",
      ),
      selectSchemas: db.prepare(
        "SELECT schema_json FROM schemas ORDER BY relation_id ASC",
      ),
      upsertSchema: db.prepare(
        "INSERT OR REPLACE INTO schemas (relation_id, descriptor_id, name, table_kind, schema_json) VALUES (?, ?, ?, ?, ?)",
      ),
      selectCur: db.prepare(
        "SELECT encoded_bytes FROM cur WHERE relation_id = ? AND primary_key = ?",
      ),
      upsertCur: db.prepare(
        "INSERT OR REPLACE INTO cur (relation_id, primary_key, encoded_bytes, created_seq, updated_seq, op_idx) VALUES (?, ?, ?, ?, ?, ?)",
      ),
      deleteCur: db.prepare(
        "DELETE FROM cur WHERE relation_id = ? AND primary_key = ?",
      ),
      selectUserSeq: db.prepare(
        "SELECT user_seq FROM user_seq_heads WHERE owner_did = ?",
      ),
      upsertUserSeq: db.prepare(
        "INSERT OR REPLACE INTO user_seq_heads (owner_did, user_seq) VALUES (?, ?)",
      ),
      selectUserCur: db.prepare(
        "SELECT encoded_bytes FROM user_cur WHERE owner_did = ? AND relation_id = ? AND primary_key = ?",
      ),
      selectUserCurByRelation: db.prepare(
        "SELECT encoded_bytes FROM user_cur WHERE owner_did = ? AND relation_id = ? ORDER BY primary_key ASC",
      ),
      upsertUserCur: db.prepare(
        "INSERT OR REPLACE INTO user_cur (owner_did, relation_id, primary_key, encoded_bytes, created_seq, updated_seq, op_idx) VALUES (?, ?, ?, ?, ?, ?, ?)",
      ),
      deleteUserCur: db.prepare(
        "DELETE FROM user_cur WHERE owner_did = ? AND relation_id = ? AND primary_key = ?",
      ),
      insertHist: db.prepare(
        "INSERT OR IGNORE INTO hist (relation_id, primary_key, replaced_at_seq, was_absent, encoded_bytes) VALUES (?, ?, ?, ?, ?)",
      ),
      selectHistPreImage: db.prepare(
        "SELECT was_absent, encoded_bytes FROM hist WHERE relation_id = ? AND primary_key = ? AND replaced_at_seq = ?",
      ),
      selectHistSince: db.prepare(
        "SELECT relation_id, primary_key, replaced_at_seq, was_absent, encoded_bytes FROM hist WHERE replaced_at_seq > ? ORDER BY relation_id ASC, primary_key ASC, replaced_at_seq ASC",
      ),
      selectAllCur: db.prepare(
        "SELECT relation_id, primary_key, encoded_bytes FROM cur ORDER BY relation_id ASC, primary_key ASC",
      ),
      insertRefin: db.prepare(
        "INSERT OR IGNORE INTO refin (relation_id, target_handle_id, primary_key) VALUES (?, ?, ?)",
      ),
      deleteRefin: db.prepare(
        "DELETE FROM refin WHERE relation_id = ? AND target_handle_id = ? AND primary_key = ?",
      ),
      probeRefin: db.prepare(
        "SELECT cur.encoded_bytes FROM refin JOIN cur ON cur.relation_id = refin.relation_id AND cur.primary_key = refin.primary_key WHERE refin.relation_id = ? AND refin.target_handle_id = ? ORDER BY refin.primary_key ASC",
      ),
      insertIdx: db.prepare(
        "INSERT OR REPLACE INTO idx (relation_id, index_name, index_key, primary_key, covered_bytes) VALUES (?, ?, ?, ?, ?)",
      ),
      deleteIdx: db.prepare(
        "DELETE FROM idx WHERE relation_id = ? AND index_name = ? AND index_key = ? AND primary_key = ?",
      ),
      probeIdx: db.prepare(
        "SELECT covered_bytes FROM idx WHERE relation_id = ? AND index_name = ? AND index_key = ? ORDER BY primary_key ASC",
      ),
      insertLog: db.prepare(
        "INSERT INTO log (wal_seq, partition_kind, owner_did, committed_seq, event_id, actor_did, time_sec, payload) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
      ),
      insertAspectPosting: db.prepare(
        "INSERT INTO aspect_postings (relation_id, seq, op_idx, weight, encoded_bytes) VALUES (?, ?, ?, ?, ?)",
      ),
      selectAspectPostingsSince: db.prepare(
        "SELECT weight, encoded_bytes FROM aspect_postings WHERE relation_id = ? AND seq > ? ORDER BY seq ASC, op_idx ASC",
      ),
      selectMaxRelationSeq: db.prepare(
        "SELECT MAX(seq) AS max_seq FROM aspect_postings WHERE relation_id = ?",
      ),
      upsertMat: db.prepare(
        "INSERT OR REPLACE INTO mat (mat_key, plan_hash, at_seq, payload) VALUES (?, ?, ?, ?)",
      ),
      selectMat: db.prepare(
        "SELECT at_seq, payload FROM mat WHERE mat_key = ? AND plan_hash = ?",
      ),
      insertOutbox: db.prepare(
        "INSERT INTO outbox (outbox_id, staged_at_seq, sink_name, destination, value_digest, payload_text, idempotency_key, payload_conf_id, payload_integ_id, consumed_grant_id) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
      ),
      selectOutboxById: db.prepare(
        "SELECT staged_at_seq FROM outbox WHERE outbox_id = ?",
      ),
      deleteOutboxById: db.prepare(
        "DELETE FROM outbox WHERE outbox_id = ?",
      ),
      selectAllOutbox: db.prepare(
        "SELECT outbox_id, staged_at_seq, sink_name, destination, value_digest, payload_text, idempotency_key, payload_conf_id, payload_integ_id, consumed_grant_id FROM outbox ORDER BY staged_at_seq ASC, outbox_id ASC",
      ),
      insertEgress: db.prepare(
        "INSERT INTO egress (outbox_id, staged_at_seq, recorded_at_seq, status, destination, value_digest) VALUES (?, ?, ?, ?, ?, ?)",
      ),
      selectEgressById: db.prepare(
        "SELECT outbox_id FROM egress WHERE outbox_id = ?",
      ),
      selectAllEgress: db.prepare(
        "SELECT outbox_id, staged_at_seq, recorded_at_seq, status, destination, value_digest FROM egress ORDER BY recorded_at_seq ASC, outbox_id ASC",
      ),
    };
  }

  #finalizeStatements(): void {
    if (this.#stmts === undefined) return;
    for (const stmt of Object.values(this.#stmts) as Statement[]) {
      stmt.finalize();
    }
    this.#stmts = undefined;
  }

  #applyWaveInTx(wave: CommitWaveInput): number {
    const stmts = this.#stmts!;
    let committedSeq: number;
    if (wave.partition.kind === "space") {
      this.#headSeq += 1;
      committedSeq = this.#headSeq;
    } else {
      const ownerDid = wave.partition.ownerDid;
      const prevSeq = this.userHeadSeq(ownerDid);
      committedSeq = prevSeq + 1;
      this.#userSeqHeads.set(ownerDid, committedSeq);
      stmts.upsertUserSeq.run(ownerDid, committedSeq);
    }

    // CFC §8.10.7: write permanent create-only egress BEFORE retiring outbox.
    if (wave.egressOutcome !== undefined) {
      const outcome = wave.egressOutcome;
      if (committedSeq <= outcome.stagedAtSeq) {
        throw new Error(
          `CFC §8.10.7 violation: egress outcome at seq=${committedSeq} must be > stagedAtSeq=${outcome.stagedAtSeq}`,
        );
      }
      const dupEgress = stmts.selectEgressById.get<{ outbox_id: string }>(
        outcome.outboxId,
      );
      if (dupEgress !== undefined) {
        throw new Error(
          `Duplicate create-only egress record for outboxId=${outcome.outboxId}`,
        );
      }
      const staged = stmts.selectOutboxById.get<{ staged_at_seq: number }>(
        outcome.outboxId,
      );
      if (
        staged === undefined || staged.staged_at_seq !== outcome.stagedAtSeq
      ) {
        throw new Error(
          `Missing matching staged outbox intent ${outcome.outboxId} at seq=${outcome.stagedAtSeq}`,
        );
      }
      stmts.insertEgress.run(
        outcome.outboxId,
        outcome.stagedAtSeq,
        committedSeq,
        outcome.status,
        outcome.destination,
        outcome.valueDigest,
      );
      stmts.deleteOutboxById.run(outcome.outboxId);
    }

    for (const intent of wave.stagedOutboxIntents) {
      if (intent.stagedAtSeq !== 0 && intent.stagedAtSeq !== committedSeq) {
        throw new Error(
          `Outbox intent ${intent.outboxId} stagedAtSeq=${intent.stagedAtSeq} disagrees with committed seq=${committedSeq}`,
        );
      }
      stmts.insertOutbox.run(
        intent.outboxId,
        committedSeq,
        intent.sinkName,
        intent.destination,
        intent.valueDigest,
        intent.payloadText,
        intent.idempotencyKey,
        intent.payloadConfId,
        intent.payloadIntegId,
        intent.consumedGrantId ?? null,
      );
    }

    if (wave.partition.kind === "space") {
      for (let i = 0; i < wave.deltas.length; i++) {
        const delta = wave.deltas[i];
        const relId = delta.tuple.relationId;
        this.#relationSeqHeads.set(relId, committedSeq);
        const pk = delta.tuple.primaryKey;
        const encoded = ensureTupleEncoded(
          delta.tuple,
          this.#schemas.get(relId),
        );
        const existingRow = stmts.selectCur.get<{ encoded_bytes: Uint8Array }>(
          relId,
          pk,
        );
        const prevBytes = existingRow?.encoded_bytes;
        const prevTuple = prevBytes !== undefined
          ? decodeBinaryTuple(prevBytes)
          : undefined;

        stmts.insertHist.run(
          relId,
          pk,
          committedSeq,
          prevBytes === undefined ? 1 : 0,
          prevBytes ?? EMPTY_BYTES,
        );

        if (prevTuple !== undefined) {
          for (const oldHandle of extractCapHandleIds(prevTuple)) {
            stmts.deleteRefin.run(relId, oldHandle, pk);
          }
          this.#removeSecondaryIndexes(relId, pk, prevTuple);
        }

        if (delta.weight === 1) {
          if (prevBytes !== undefined) {
            this.#ltHash.removeElement(
              encodeLtHashElement("space", relId, pk, prevBytes),
            );
          }
          this.#ltHash.addElement(
            encodeLtHashElement("space", relId, pk, encoded),
          );
          stmts.upsertCur.run(
            relId,
            pk,
            encoded,
            delta.tuple.createdSeq,
            delta.tuple.updatedSeq,
            delta.tuple.opIdx,
          );
          for (const handle of extractCapHandleIds(delta.tuple)) {
            stmts.insertRefin.run(relId, handle, pk);
          }
          this.#insertSecondaryIndexes(relId, pk, delta.tuple, encoded);
        } else if (prevBytes !== undefined) {
          this.#ltHash.removeElement(
            encodeLtHashElement("space", relId, pk, prevBytes),
          );
          stmts.deleteCur.run(relId, pk);
        }

        stmts.insertAspectPosting.run(
          relId,
          committedSeq,
          i,
          delta.weight,
          encoded,
        );
      }
    } else {
      const ownerDid = wave.partition.ownerDid;
      const partitionTag = `user:${ownerDid}`;
      for (const delta of wave.deltas) {
        const relId = delta.tuple.relationId;
        const pk = delta.tuple.primaryKey;
        const encoded = ensureTupleEncoded(
          delta.tuple,
          this.#schemas.get(relId),
        );
        const existingRow = stmts.selectUserCur.get<
          { encoded_bytes: Uint8Array }
        >(ownerDid, relId, pk);
        const prevBytes = existingRow?.encoded_bytes;
        if (delta.weight === 1) {
          if (prevBytes !== undefined) {
            this.#ltHash.removeElement(
              encodeLtHashElement(partitionTag, relId, pk, prevBytes),
            );
          }
          this.#ltHash.addElement(
            encodeLtHashElement(partitionTag, relId, pk, encoded),
          );
          stmts.upsertUserCur.run(
            ownerDid,
            relId,
            pk,
            encoded,
            delta.tuple.createdSeq,
            delta.tuple.updatedSeq,
            delta.tuple.opIdx,
          );
        } else if (prevBytes !== undefined) {
          this.#ltHash.removeElement(
            encodeLtHashElement(partitionTag, relId, pk, prevBytes),
          );
          stmts.deleteUserCur.run(ownerDid, relId, pk);
        }
      }
    }

    const mmrLeaf = encodeWaveMmrLeaf(
      this.#spaceDid,
      committedSeq,
      wave,
      (relId) => this.#schemas.get(relId),
    );
    this.#mmr.appendLeaf(mmrLeaf);
    stmts.insertLog.run(
      this.#mmr.leafCount,
      wave.partition.kind,
      wave.partition.kind === "user" ? wave.partition.ownerDid : "",
      committedSeq,
      wave.eventId,
      wave.actorDid,
      wave.timeSec,
      encodeLogPayload(wave),
    );
    return committedSeq;
  }

  #insertSecondaryIndexes(
    relId: RelationId,
    pk: string,
    tuple: StoredTuple,
    encoded: Uint8Array,
  ): void {
    const specs = this.#secondaryIndexes.get(relId);
    if (specs === undefined) return;
    for (const spec of specs) {
      if (spec.slotId < tuple.values.length) {
        this.#stmts!.insertIdx.run(
          relId,
          spec.indexName,
          encodeSecondaryKey(tuple.values[spec.slotId]),
          pk,
          encoded,
        );
      }
    }
  }

  #removeSecondaryIndexes(
    relId: RelationId,
    pk: string,
    tuple: StoredTuple,
  ): void {
    const specs = this.#secondaryIndexes.get(relId);
    if (specs === undefined) return;
    for (const spec of specs) {
      if (spec.slotId < tuple.values.length) {
        this.#stmts!.deleteIdx.run(
          relId,
          spec.indexName,
          encodeSecondaryKey(tuple.values[spec.slotId]),
          pk,
        );
      }
    }
  }

  #estimateWaveBytes(wave: CommitWaveInput): number {
    let bytes = 64 + TEXT_ENCODER.encode(wave.eventId).length;
    for (const d of wave.deltas) {
      bytes += 16 + d.tuple.encodedBytes.length;
    }
    for (const o of wave.stagedOutboxIntents) {
      bytes += 32 + o.payloadText.length;
    }
    return bytes;
  }
}
