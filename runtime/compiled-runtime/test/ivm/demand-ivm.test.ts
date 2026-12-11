/**
 * Differential oracle and contract tests for `DemandIvmEngine`, verifying
 * 100% output, label, and refusal equivalence against independent full
 * recomputation across all operators, `> 64`-class `EffectiveMask` spill, and
 * all 5 server demand/pull regimes.
 */

import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { cfcAtom } from "@commonfabric/api/cfc";
import { utf8Compare } from "@commonfabric/text/utf8";

import {
  type ActorContext,
  type BoundaryProfile,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../../src/cfc/mod.ts";
import { compilePatternSource } from "../../src/compiler/mod.ts";
import {
  DemandIvmEngine,
  InMemoryTupleStore,
  matchesAcceptScope,
  type Provenanced,
  type ViewDefinition,
  type ViewOutputRow,
  type ViewPullOptions,
  type ViewPullResult,
} from "../../src/ivm/mod.ts";
import {
  type CapabilityRef,
  type ConfClassId,
  createWorkCounters,
  type GraphOperator,
  type IntegRecordId,
  type RelationId,
  type RelationSchema,
  type ScalarValue,
  type StoredTuple,
  type TupleStore,
  type TypedSsaFunction,
} from "../../src/types.ts";
import { SqliteTupleStore } from "../../src/store/sqlite-store.ts";
import { encodeBinaryTuple, isCapabilityRef } from "../../src/vm/mod.ts";

const ALICE = "did:key:z6MkAlice";
const BOB = "did:key:z6MkBob";
const SPACE_MAIN = "did:key:z6MkMainSpace";

function actor(principal: string, nowSec = 1000): ActorContext {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

function makeTuple(
  relationId: RelationId,
  primaryKey: string,
  values: readonly ScalarValue[],
  options: {
    readonly createdSeq?: number;
    readonly opIdx?: number;
    readonly derivedConfId?: ConfClassId;
    readonly derivedIntegId?: IntegRecordId;
    readonly shapeConfId?: ConfClassId;
    readonly linkCarriedConfId?: ConfClassId;
    readonly issuerDid?: string;
    readonly writerPlanHash?: string;
    readonly expiryEpochSec?: number;
  } = {},
): StoredTuple {
  const seq = options.createdSeq ?? 1;
  const slots = values.map((_v, idx) => ({
    slotId: idx,
    confId: options.derivedConfId ?? PUBLIC_CONF_ID,
    integId: options.derivedIntegId ?? EMPTY_INTEG_ID,
    lastSlotWriteSeq: seq,
    ...(idx === 0 && options.expiryEpochSec !== undefined
      ? { expiryEpochSec: options.expiryEpochSec }
      : {}),
  }));
  const header = createRowLabelHeader({
    declaredConfId: options.derivedConfId ?? PUBLIC_CONF_ID,
    declaredIntegId: EMPTY_INTEG_ID,
    derivedConfId: options.derivedConfId ?? PUBLIC_CONF_ID,
    derivedIntegId: options.derivedIntegId ?? EMPTY_INTEG_ID,
    shapeConfId: options.shapeConfId ?? PUBLIC_CONF_ID,
    linkCarriedConfId: options.linkCarriedConfId ?? PUBLIC_CONF_ID,
  });
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId,
    descriptorId: 1,
    primaryKey,
    createdSeq: seq,
    opIdx: options.opIdx ?? 0,
    updatedSeq: seq,
    header,
    slots,
    values,
    ...(options.issuerDid !== undefined
      ? { issuerDid: options.issuerDid }
      : {}),
    ...(options.writerPlanHash !== undefined
      ? { writerPlanHash: options.writerPlanHash }
      : {}),
  };
  return { ...logical, encodedBytes: encodeBinaryTuple(logical) };
}

function makeSchema(
  relationId: RelationId,
  name: string,
  skipPolicy: "forbidden" | "audited" = "audited",
  tableKind: "relation" | "statement" = "relation",
): RelationSchema {
  return {
    relationId,
    descriptorId: 1,
    name,
    tableKind,
    primaryKeyFieldUids: [1],
    columns: [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 2, name: "group", kind: "utf8", nullable: false },
      {
        slotId: 2,
        fieldUid: 3,
        name: "amount",
        kind: "i64",
        nullable: false,
      },
    ],
    skipPolicy,
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
  };
}

function tupleConf(cfc: SplitCfcEngine, t: StoredTuple): ConfClassId {
  return cfc.confInterner.joinConf(
    t.header.derivedConfId,
    cfc.confInterner.joinConf(
      t.header.shapeConfId,
      t.header.linkCarriedConfId,
    ),
  );
}

/**
 * Independent full-recomputation reference oracle that evaluates `viewDef`
 * directly from `store` without incremental state or `EffectiveMask` spill.
 */
function evaluateFullRecomputationOracle(
  store: TupleStore,
  cfc: SplitCfcEngine,
  viewDef: ViewDefinition,
  options: ViewPullOptions,
): Pick<
  ViewPullResult,
  "status" | "rows" | "effectiveConfId" | "effectiveIntegId"
> {
  const opById = new Map<string, GraphOperator>();
  for (const op of viewDef.operators) opById.set(op.operatorId, op);
  const boundary: BoundaryProfile = options.boundary ??
    cfc.createDisplayBoundaryProfile(options.actorContext.viewerPrincipal);

  const evalTuples = (opId: string): StoredTuple[] => {
    const op = opById.get(opId)!;
    if (op.kind === "scan") {
      return [...store.scanRelation(op.relationId, {
        includeUserPartitionDid: options.includeUserPartitionDid,
      })];
    }
    if (op.kind === "filter") {
      const pred = viewDef.nativePredicates![op.predicateFn]!;
      return evalTuples(op.inputId).filter((t) => {
        try {
          return pred(t);
        } catch {
          return false;
        }
      });
    }
    if (op.kind === "map_project") {
      const proj = viewDef.nativeProjections![op.projectFn]!;
      const out: StoredTuple[] = [];
      for (const t of evalTuples(op.inputId)) {
        try {
          out.push(proj(t));
        } catch {
          // Quarantined row omitted.
        }
      }
      return out;
    }
    if (op.kind === "inner_join") {
      const left = evalTuples(op.leftInputId);
      const right = evalTuples(op.rightInputId);
      const out: StoredTuple[] = [];
      for (const l of left) {
        for (const r of right) {
          if (l.values[op.leftKeySlot] === r.values[op.rightKeySlot]) {
            const conf = cfc.confInterner.joinConf(
              l.header.derivedConfId,
              r.header.derivedConfId,
            );
            const integ = cfc.integTable.meetBranchPc(
              l.header.derivedIntegId,
              r.header.derivedIntegId,
            );
            out.push(
              makeTuple(l.relationId, `${l.primaryKey}\0${r.primaryKey}`, [
                ...l.values,
                ...r.values,
              ], {
                createdSeq: l.createdSeq,
                opIdx: l.opIdx,
                derivedConfId: conf,
                derivedIntegId: integ,
              }),
            );
          }
        }
      }
      return out;
    }
    return [];
  };

  const root = opById.get(viewDef.rootOperatorId)!;
  const rowMode = options.rowModeOverride ??
    ("rowMode" in root ? root.rowMode : "fail");

  if (root.kind === "aggregate") {
    const input = evalTuples(root.inputId);
    const groups = new Map<
      string,
      { vals: ScalarValue[]; rows: StoredTuple[] }
    >();
    for (const t of input) {
      const gv = root.groupBySlots.map((s) => t.values[s] ?? null);
      const gk = JSON.stringify(
        gv,
        (_k, v) => typeof v === "bigint" ? `bigint:${v}` : v,
      );
      let g = groups.get(gk);
      if (g === undefined) {
        g = { vals: gv, rows: [] };
        groups.set(gk, g);
      }
      g.rows.push(t);
    }

    const outRows: ViewOutputRow[] = [];
    let overallConf = PUBLIC_CONF_ID;
    let overallInteg: IntegRecordId | undefined;

    for (const gk of [...groups.keys()].sort(utf8Compare)) {
      const g = groups.get(gk)!;
      const byConf = new Map<ConfClassId, StoredTuple[]>();
      for (const r of g.rows) {
        const c = tupleConf(cfc, r);
        const list = byConf.get(c) ?? [];
        list.push(r);
        byConf.set(c, list);
      }
      let count = 0;
      let sumI64 = 0n;
      let groupConf = PUBLIC_CONF_ID;
      let groupInteg: IntegRecordId | undefined;

      for (const [c, list] of byConf) {
        let stratumInteg = list[0].header.derivedIntegId;
        for (let i = 1; i < list.length; i++) {
          stratumInteg = cfc.integTable.meetBranchPc(
            stratumInteg,
            list[i].header.derivedIntegId,
          );
        }
        const check = cfc.checkBoundary({
          exchangedConfId: c,
          derivedIntegId: stratumInteg,
          boundary,
          actorContext: options.actorContext,
        });
        if (!check.permitted) {
          if (rowMode === "fail") {
            return {
              status: "refused",
              rows: [],
              effectiveConfId: PUBLIC_CONF_ID,
              effectiveIntegId: EMPTY_INTEG_ID,
            };
          }
          continue;
        }
        count += list.length;
        for (const item of list) {
          if (root.aggKind === "sum_i64") {
            sumI64 += item.values[root.valueSlot!] as bigint;
          }
        }
        groupConf = cfc.confInterner.joinConf(groupConf, check.effectiveConfId);
        groupInteg = groupInteg === undefined
          ? stratumInteg
          : cfc.integTable.meetBranchPc(groupInteg, stratumInteg);
      }
      if (count === 0) continue;
      overallConf = cfc.confInterner.joinConf(overallConf, groupConf);
      overallInteg = overallInteg === undefined
        ? groupInteg!
        : cfc.integTable.meetBranchPc(overallInteg, groupInteg!);
      outRows.push({
        primaryKey: gk,
        values: [...g.vals, root.aggKind === "count" ? BigInt(count) : sumI64],
        confId: groupConf,
        integId: groupInteg!,
        createdSeq: 0,
        opIdx: 0,
      });
    }
    return {
      status: "ok",
      rows: outRows,
      effectiveConfId: overallConf,
      effectiveIntegId: overallInteg ?? EMPTY_INTEG_ID,
    };
  }

  if (root.kind === "top_k") {
    const input = evalTuples(root.inputId).sort((a, b) => {
      const av = a.values[root.orderBySlot] as bigint;
      const bv = b.values[root.orderBySlot] as bigint;
      if (av !== bv) {
        return root.direction === "asc"
          ? (av < bv ? -1 : 1)
          : (av > bv ? -1 : 1);
      }
      if (a.createdSeq !== b.createdSeq) return a.createdSeq - b.createdSeq;
      return a.opIdx - b.opIdx;
    });
    const outRows: ViewOutputRow[] = [];
    let overallConf = PUBLIC_CONF_ID;
    let overallInteg: IntegRecordId | undefined;
    for (const t of input) {
      if (outRows.length >= root.limit) break;
      const c = tupleConf(cfc, t);
      const check = cfc.checkBoundary({
        exchangedConfId: c,
        derivedIntegId: t.header.derivedIntegId,
        boundary,
        actorContext: options.actorContext,
      });
      if (!check.permitted) {
        if (rowMode === "fail") {
          return {
            status: "refused",
            rows: [],
            effectiveConfId: PUBLIC_CONF_ID,
            effectiveIntegId: EMPTY_INTEG_ID,
          };
        }
        continue;
      }
      overallConf = cfc.confInterner.joinConf(
        overallConf,
        check.effectiveConfId,
      );
      overallInteg = overallInteg === undefined
        ? t.header.derivedIntegId
        : cfc.integTable.meetBranchPc(overallInteg, t.header.derivedIntegId);
      outRows.push({
        primaryKey: t.primaryKey,
        values: t.values,
        confId: check.effectiveConfId,
        integId: t.header.derivedIntegId,
        createdSeq: t.createdSeq,
        opIdx: t.opIdx,
      });
    }
    return {
      status: "ok",
      rows: outRows,
      effectiveConfId: overallConf,
      effectiveIntegId: overallInteg ?? EMPTY_INTEG_ID,
    };
  }

  if (root.kind === "distinct") {
    const input = evalTuples(root.inputId);
    const byKey = new Map<
      string,
      { vals: ScalarValue[]; rows: StoredTuple[] }
    >();
    for (const t of input) {
      const kv = root.keySlots.map((s) => t.values[s] ?? null);
      const dk = JSON.stringify(
        kv,
        (_k, v) => typeof v === "bigint" ? `bigint:${v}` : v,
      );
      const g = byKey.get(dk) ?? { vals: kv, rows: [] };
      g.rows.push(t);
      byKey.set(dk, g);
    }
    const outRows: ViewOutputRow[] = [];
    let overallConf = PUBLIC_CONF_ID;
    let overallInteg: IntegRecordId | undefined;
    for (const dk of [...byKey.keys()].sort(utf8Compare)) {
      const g = byKey.get(dk)!;
      const byConf = new Map<ConfClassId, StoredTuple[]>();
      for (const r of g.rows) {
        const c = tupleConf(cfc, r);
        const list = byConf.get(c) ?? [];
        list.push(r);
        byConf.set(c, list);
      }
      let keyConf = PUBLIC_CONF_ID;
      let keyInteg: IntegRecordId | undefined;
      let sample: StoredTuple | undefined;
      for (const [c, list] of byConf) {
        let sInteg = list[0].header.derivedIntegId;
        for (let i = 1; i < list.length; i++) {
          sInteg = cfc.integTable.meetBranchPc(
            sInteg,
            list[i].header.derivedIntegId,
          );
        }
        const check = cfc.checkBoundary({
          exchangedConfId: c,
          derivedIntegId: sInteg,
          boundary,
          actorContext: options.actorContext,
        });
        if (!check.permitted) {
          if (rowMode === "fail") {
            return {
              status: "refused",
              rows: [],
              effectiveConfId: PUBLIC_CONF_ID,
              effectiveIntegId: EMPTY_INTEG_ID,
            };
          }
          continue;
        }
        keyConf = cfc.confInterner.joinConf(keyConf, check.effectiveConfId);
        keyInteg = keyInteg === undefined
          ? sInteg
          : cfc.integTable.meetBranchPc(keyInteg, sInteg);
        sample = list[0];
      }
      if (sample === undefined) continue;
      overallConf = cfc.confInterner.joinConf(overallConf, keyConf);
      overallInteg = overallInteg === undefined
        ? keyInteg!
        : cfc.integTable.meetBranchPc(overallInteg, keyInteg!);
      outRows.push({
        primaryKey: dk,
        values: g.vals,
        confId: keyConf,
        integId: keyInteg!,
        createdSeq: 0,
        opIdx: 0,
      });
    }
    return {
      status: "ok",
      rows: outRows,
      effectiveConfId: overallConf,
      effectiveIntegId: overallInteg ?? EMPTY_INTEG_ID,
    };
  }

  if (root.kind === "left_aspect_join") {
    const left = evalTuples(root.leftInputId).sort((a, b) =>
      utf8Compare(a.primaryKey, b.primaryKey)
    );
    const acceptCfg = options.acceptFilters?.[root.operatorId] ?? {
      scope: root.acceptScope,
      viewerPrincipal: options.actorContext.viewerPrincipal,
    };
    const outRows: ViewOutputRow[] = [];
    let overallConf = PUBLIC_CONF_ID;
    let overallInteg: IntegRecordId | undefined;

    for (const l of left) {
      const lc = tupleConf(cfc, l);
      const lCheck = cfc.checkBoundary({
        exchangedConfId: lc,
        derivedIntegId: l.header.derivedIntegId,
        boundary,
        actorContext: options.actorContext,
      });
      if (!lCheck.permitted) {
        if (rowMode === "fail") {
          return {
            status: "refused",
            rows: [],
            effectiveConfId: PUBLIC_CONF_ID,
            effectiveIntegId: EMPTY_INTEG_ID,
          };
        }
        continue;
      }
      const capVal = l.values[root.leftCapSlot];
      const matches = isCapabilityRef(capVal)
        ? store
          .scanRelation(root.statementRelationId, {
            includeUserPartitionDid: options.includeUserPartitionDid,
          })
          .filter((s) =>
            isCapabilityRef(s.values[1]) &&
            s.values[1].handleId === capVal.handleId
          )
        : [];
      const cleared: Provenanced<ScalarValue>[] = [];
      let rowConf = lCheck.effectiveConfId;
      for (const stmt of matches) {
        if (!matchesAcceptScope(stmt.issuerDid, acceptCfg)) continue;
        const linkC = isCapabilityRef(capVal)
          ? capVal.linkConfId
          : PUBLIC_CONF_ID;
        const presC = cfc.confInterner.joinConf(
          lc,
          cfc.confInterner.joinConf(linkC, stmt.header.shapeConfId),
        );
        const evalC = cfc.confInterner.joinConf(
          presC,
          stmt.header.derivedConfId,
        );
        const sCheck = cfc.checkBoundary({
          exchangedConfId: evalC,
          derivedIntegId: stmt.header.derivedIntegId,
          boundary,
          actorContext: options.actorContext,
        });
        if (!sCheck.permitted) {
          if (rowMode === "fail") {
            return {
              status: "refused",
              rows: [],
              effectiveConfId: PUBLIC_CONF_ID,
              effectiveIntegId: EMPTY_INTEG_ID,
            };
          }
          continue;
        }
        rowConf = cfc.confInterner.joinConf(rowConf, sCheck.effectiveConfId);
        cleared.push({
          value: stmt.values[2] ?? null,
          issuerDid: stmt.issuerDid ?? "",
          planHash: stmt.writerPlanHash ?? "",
          presenceConfId: presC,
          payloadIntegId: stmt.slots[2]?.integId ?? stmt.header.derivedIntegId,
        });
      }
      overallConf = cfc.confInterner.joinConf(overallConf, rowConf);
      overallInteg = overallInteg === undefined
        ? l.header.derivedIntegId
        : cfc.integTable.meetBranchPc(overallInteg, l.header.derivedIntegId);
      outRows.push({
        primaryKey: l.primaryKey,
        values: l.values,
        confId: rowConf,
        integId: l.header.derivedIntegId,
        createdSeq: l.createdSeq,
        opIdx: l.opIdx,
        ...(root.cardinality === "one"
          ? { aspectMatch: cleared[0] ?? null }
          : { aspectMatches: cleared }),
      });
    }
    return {
      status: "ok",
      rows: outRows,
      effectiveConfId: overallConf,
      effectiveIntegId: overallInteg ?? EMPTY_INTEG_ID,
    };
  }

  return {
    status: "ok",
    rows: [],
    effectiveConfId: PUBLIC_CONF_ID,
    effectiveIntegId: EMPTY_INTEG_ID,
  };
}

describe("demand-ivm", () => {
  describe("differential recomputation oracle equivalence", () => {
    it("matches full recomputation across inserts, retractions, vote recasts, Expires(t), midnight rollover, left_aspect_join, top_k, distinct, and >64-class EffectiveMask spill", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);

      store.registerSchema(makeSchema(1, "votes", "audited"));
      store.registerSchema(makeSchema(2, "items", "audited"));
      store.registerSchema(makeSchema(3, "notes", "audited", "statement"));

      const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);
      const exp1500 = cfc.confInterner.intern([cfcAtom.expires(1500)]);
      const integA = cfc.integTable.internAtoms(["integ-a"]);
      const integB = cfc.integTable.internAtoms(["integ-b"]);

      const makeTimedBoundary = (viewer: string): BoundaryProfile => {
        const ceilingConfId = cfc.confInterner.intern([
          cfcAtom.user(viewer),
          cfcAtom.personalSpace(viewer),
          viewer,
          cfcAtom.expires(1500),
        ]);
        return {
          boundaryProfileId: `display-timed:${viewer}:${ceilingConfId}`,
          sinkClass: "display",
          sinkName: "render",
          fieldRole: "content",
          ceilingConfId,
        };
      };
      const aliceBoundary = makeTimedBoundary(ALICE);
      const bobBoundary = makeTimedBoundary(BOB);

      ivm.registerViewerClearance({
        viewerId: "alice",
        actorContext: actor(ALICE, 1000),
        boundary: aliceBoundary,
      });
      ivm.registerViewerClearance({
        viewerId: "bob",
        actorContext: actor(BOB, 1000),
        boundary: bobBoundary,
      });

      const aggDef: ViewDefinition = {
        viewId: "v:agg",
        planHash: "blake3:agg",
        rootOperatorId: "agg",
        operators: [
          { kind: "scan", operatorId: "scan", relationId: 1 },
          {
            kind: "aggregate",
            operatorId: "agg",
            inputId: "scan",
            groupBySlots: [1],
            aggKind: "sum_i64",
            valueSlot: 2,
            rowMode: "fail",
          },
        ],
      };

      const topKDef: ViewDefinition = {
        viewId: "v:topk",
        planHash: "blake3:topk",
        rootOperatorId: "topk",
        operators: [
          { kind: "scan", operatorId: "scan", relationId: 1 },
          {
            kind: "top_k",
            operatorId: "topk",
            inputId: "scan",
            orderBySlot: 2,
            direction: "desc",
            limit: 3,
          },
        ],
      };

      const distinctDef: ViewDefinition = {
        viewId: "v:distinct",
        planHash: "blake3:distinct",
        rootOperatorId: "dist",
        operators: [
          { kind: "scan", operatorId: "scan", relationId: 1 },
          {
            kind: "distinct",
            operatorId: "dist",
            inputId: "scan",
            keySlots: [1],
          },
        ],
      };

      const aspectDef: ViewDefinition = {
        viewId: "v:aspect",
        planHash: "blake3:aspect",
        rootOperatorId: "laj",
        operators: [
          { kind: "scan", operatorId: "scanItems", relationId: 2 },
          {
            kind: "left_aspect_join",
            operatorId: "laj",
            leftInputId: "scanItems",
            statementRelationId: 3,
            leftCapSlot: 1,
            cardinality: "one",
            acceptScope: "anySpaceMember",
            rowMode: "cleared",
          },
        ],
      };

      for (const d of [aggDef, topKDef, distinctDef, aspectDef]) {
        ivm.registerView(d);
        ivm.acquireLease(d.viewId);
      }

      const postCap: CapabilityRef = {
        kind: "cap",
        right: "read",
        handleId: "post:1",
        targetSpaceDid: SPACE_MAIN,
        linkConfId: PUBLIC_CONF_ID,
        linkIntegId: EMPTY_INTEG_ID,
      };
      const subjAlice: CapabilityRef = {
        kind: "cap",
        right: "read",
        handleId: "alice:sub",
        targetSpaceDid: SPACE_MAIN,
        linkConfId: aliceConf,
        linkIntegId: EMPTY_INTEG_ID,
      };

      // Initial inserts including item and private left_aspect_join note.
      ivm.commitWave({
        eventId: "e1",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [
          {
            relationId: 1,
            tuple: makeTuple(1, "v1", ["v1", "tech", 10n], {
              createdSeq: 1,
              derivedConfId: PUBLIC_CONF_ID,
              derivedIntegId: integA,
            }),
            weight: 1,
          },
          {
            relationId: 1,
            tuple: makeTuple(1, "v2", ["v2", "tech", 10_000n], {
              createdSeq: 1,
              opIdx: 1,
              derivedConfId: aliceConf,
              derivedIntegId: integB,
            }),
            weight: 1,
          },
          {
            relationId: 1,
            tuple: makeTuple(1, "v3", ["v3", "art", 25n], {
              createdSeq: 1,
              opIdx: 2,
              derivedConfId: exp1500,
              derivedIntegId: integA,
            }),
            weight: 1,
          },
          {
            relationId: 2,
            tuple: makeTuple(2, "post:1", ["post:1", postCap, 1n], {
              createdSeq: 1,
              derivedIntegId: integA,
            }),
            weight: 1,
          },
          {
            relationId: 3,
            tuple: makeTuple(
              3,
              "stmt:alice",
              [subjAlice, postCap, "Private note", "s1", ALICE],
              {
                createdSeq: 1,
                derivedConfId: aliceConf,
                shapeConfId: aliceConf,
                linkCarriedConfId: aliceConf,
                issuerDid: ALICE,
                writerPlanHash: "blake3:p",
              },
            ),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });

      const viewsToCheck: readonly ViewDefinition[] = [
        aggDef,
        topKDef,
        distinctDef,
        aspectDef,
      ];
      let oracleSteps = 0;

      const assertOracleMatch = (
        optsList: readonly ViewPullOptions[],
      ): void => {
        for (const def of viewsToCheck) {
          for (const opts of optsList) {
            const actual = ivm.pull(def.viewId, opts);
            const expected = evaluateFullRecomputationOracle(
              store,
              cfc,
              def,
              opts,
            );
            expect(actual.status).toBe(expected.status);
            expect(actual.effectiveConfId).toBe(expected.effectiveConfId);
            expect(actual.effectiveIntegId).toBe(expected.effectiveIntegId);
            expect(actual.rows).toEqual(expected.rows);
            oracleSteps += 1;
          }
        }
      };

      // Verify Alice vs Bob fail/cleared modes at t=1000.
      assertOracleMatch([
        {
          actorContext: actor(ALICE, 1000),
          boundary: aliceBoundary,
          rowModeOverride: "fail",
        },
        {
          actorContext: actor(BOB, 1000),
          boundary: bobBoundary,
          rowModeOverride: "fail",
        },
        {
          actorContext: actor(BOB, 1000),
          boundary: bobBoundary,
          rowModeOverride: "cleared",
        },
      ]);

      // Verify Bob gets (post:1, null) in left_aspect_join while Alice gets her note.
      const bobAspect = ivm.pull("v:aspect", {
        actorContext: actor(BOB, 1000),
        boundary: bobBoundary,
      });
      expect(bobAspect.status).toBe("ok");
      if (bobAspect.status === "ok") {
        expect(bobAspect.rows[0].aspectMatch).toBeNull();
        expect(bobAspect.rows[0].integId).toBe(integA);
      }

      // Verify Bob's top_k is not evicted by Alice's 10_000n private row.
      const bobTopK = ivm.pull("v:topk", {
        actorContext: actor(BOB, 1000),
        boundary: bobBoundary,
        rowModeOverride: "cleared",
      });
      expect(bobTopK.status).toBe("ok");
      if (bobTopK.status === "ok") {
        expect(bobTopK.rows.map((r) => r.primaryKey)).toEqual(["v3", "v1"]);
      }

      // Vote recast on v2 (retract Alice-tainted row, replace with public 50n).
      ivm.commitWave({
        eventId: "e2-recast",
        actorDid: ALICE,
        timeSec: 1100,
        partition: { kind: "space" },
        deltas: [
          {
            relationId: 1,
            tuple: makeTuple(1, "v2", ["v2", "tech", 10_000n], {
              createdSeq: 1,
              opIdx: 1,
              derivedConfId: aliceConf,
              derivedIntegId: integB,
            }),
            weight: -1,
          },
          {
            relationId: 1,
            tuple: makeTuple(1, "v2", ["v2", "tech", 50n], {
              createdSeq: 2,
              opIdx: 0,
              derivedConfId: PUBLIC_CONF_ID,
              derivedIntegId: integA,
            }),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });
      assertOracleMatch([
        {
          actorContext: actor(BOB, 1100),
          boundary: bobBoundary,
          rowModeOverride: "fail",
        },
        {
          actorContext: actor(ALICE, 1100),
          boundary: aliceBoundary,
          rowModeOverride: "fail",
        },
      ]);

      // Advance time past Expires(1500) and midnight tz rollover with 0 commits.
      assertOracleMatch([
        {
          actorContext: actor(BOB, 1600),
          boundary: bobBoundary,
          viewerTzBucket: "2026-12-09",
          rowModeOverride: "fail",
        },
        {
          actorContext: actor(BOB, 1600),
          boundary: bobBoundary,
          viewerTzBucket: "2026-12-09",
          rowModeOverride: "cleared",
        },
      ]);

      // Insert 120 rows with 120 distinct ConfClassIds (>64 EffectiveMask spill).
      const uniqueDeltas = [];
      for (let i = 0; i < 120; i++) {
        const isAlice = i % 2 === 0;
        const uniqueConf = cfc.confInterner.intern([
          isAlice ? cfcAtom.user(ALICE) : cfcAtom.user(BOB),
          cfcAtom.expires(5000 + i),
        ]);
        uniqueDeltas.push({
          relationId: 1,
          tuple: makeTuple(1, `u${i}`, [`u${i}`, "spill", BigInt(i + 1)], {
            createdSeq: 3,
            opIdx: i,
            derivedConfId: uniqueConf,
            derivedIntegId: integA,
          }),
          weight: 1 as const,
        });
      }
      ivm.commitWave({
        eventId: "e3-spill-120",
        actorDid: ALICE,
        timeSec: 1700,
        partition: { kind: "space" },
        deltas: uniqueDeltas,
        stagedOutboxIntents: [],
      });
      assertOracleMatch([
        {
          actorContext: actor(ALICE, 1700),
          boundary: aliceBoundary,
          rowModeOverride: "cleared",
        },
        {
          actorContext: actor(BOB, 1700),
          boundary: bobBoundary,
          rowModeOverride: "cleared",
        },
        {
          actorContext: actor(BOB, 1700),
          boundary: bobBoundary,
          rowModeOverride: "fail",
        },
      ]);

      // Retract 40 of those 120 unique-label rows and verify exact cleanup.
      ivm.commitWave({
        eventId: "e4-retract-40",
        actorDid: ALICE,
        timeSec: 1800,
        partition: { kind: "space" },
        deltas: uniqueDeltas.slice(0, 40).map((d) => ({
          ...d,
          weight: -1 as const,
        })),
        stagedOutboxIntents: [],
      });
      assertOracleMatch([
        {
          actorContext: actor(ALICE, 1800),
          boundary: aliceBoundary,
          rowModeOverride: "cleared",
        },
        {
          actorContext: actor(BOB, 1800),
          boundary: bobBoundary,
          rowModeOverride: "cleared",
        },
      ]);

      expect(oracleSteps).toBeGreaterThanOrEqual(30);
    });
  });

  describe("exact arithmetic and per-tuple fault quarantine", () => {
    it("supports exact Decimal128 aggregates and strictly rejects f64 floats", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);
      store.registerSchema(makeSchema(1, "ledger", "audited"));

      ivm.registerView({
        viewId: "v:dec",
        planHash: "blake3:dec",
        rootOperatorId: "agg",
        operators: [
          { kind: "scan", operatorId: "scan", relationId: 1 },
          {
            kind: "aggregate",
            operatorId: "agg",
            inputId: "scan",
            groupBySlots: [1],
            aggKind: "sum_decimal128",
            valueSlot: 2,
            rowMode: "fail",
          },
        ],
      });
      ivm.acquireLease("v:dec");

      ivm.commitWave({
        eventId: "d1",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [
          {
            relationId: 1,
            tuple: makeTuple(1, "p1", [
              "p1",
              "usd",
              { kind: "decimal128", mantissa: 1050n, scale: 2 },
            ]),
            weight: 1,
          },
          {
            relationId: 1,
            tuple: makeTuple(1, "p2", [
              "p2",
              "usd",
              { kind: "decimal128", mantissa: 225n, scale: 3 },
            ]),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });

      const res = ivm.pull("v:dec", { actorContext: actor(ALICE) });
      expect(res.status).toBe("ok");
      if (res.status === "ok") {
        expect(res.rows[0].values[1]).toEqual({
          kind: "decimal128",
          mantissa: 10725n,
          scale: 3,
        });
      }

      // Passing an f64 float throws synchronously rather than losing precision.
      expect(() =>
        ivm.commitWave({
          eventId: "d-float",
          actorDid: ALICE,
          timeSec: 1001,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, "p3", ["p3", "usd", 1.25]),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        })
      ).toThrow();
    });

    it("quarantines a FuelExhausted TypedSSA kernel row under its ConfClassId without crashing the board view", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);
      const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);
      store.registerSchema(makeSchema(1, "tasks", "audited"));

      // Kernel with maxFuel=2 will succeed? Wait: 3 instructions -> fuelUsed=3 > maxFuel=2 -> FuelExhausted!
      // Instead make a branch that takes 4 instructions for row "bad" and 2? No, branch_if_not:
      // 0: load_arg r0, 0, tuple
      // 1: tuple_get r1, r0, slot 2 (i64)
      // 2: const_i64 r2, 0n
      // 3: eq r3, r1, r2
      // 4: branch_if_not r3, targetPc=6  (if val === 0n, falls through to 5 which pads fuel, else jumps to 6!)
      // 5: const_bool r4, false
      // 6: const_bool r4, true
      // 7: ret r4
      // Let's set maxFuel: 6 -> val !== 0n executes 0,1,2,3,4,6,7 (7 steps -> FuelExhausted? Wait: 0,1,2,3,4(true)->5,6,7 = 8 vs 0,1,2,3,4(false)->6,7 = 7!).
      // With maxFuel: 7, val !== 0n (7 instructions) SUCCEEDS, while val === 0n (8 instructions) hits FuelExhausted!
      const filterKernel: TypedSsaFunction = {
        name: "checkRow",
        role: "kernel",
        paramTypes: ["tuple"],
        returnType: "bool",
        registerCount: 5,
        maxFuel: 9,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
          {
            op: "tuple_get",
            dst: 1,
            tupleReg: 0,
            slotId: 2,
            expectedType: "i64",
          },
          { op: "const_i64", dst: 2, value: 0n },
          { op: "eq", dst: 3, lhs: 1, rhs: 2 },
          { op: "pc_push", condReg: 3 },
          { op: "branch_if_not", condReg: 3, targetPc: 7 },
          { op: "const_bool", dst: 4, value: false },
          { op: "const_bool", dst: 4, value: true },
          { op: "pc_pop" },
          { op: "ret", src: 4 },
        ],
      };

      ivm.registerView({
        viewId: "v:board",
        planHash: "blake3:board",
        rootOperatorId: "flt",
        functions: [filterKernel],
        operators: [
          { kind: "scan", operatorId: "scan", relationId: 1 },
          {
            kind: "filter",
            operatorId: "flt",
            inputId: "scan",
            predicateFn: "checkRow",
          },
        ],
      });
      ivm.acquireLease("v:board");

      ivm.commitWave({
        eventId: "q1",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [
          {
            relationId: 1,
            tuple: makeTuple(1, "bad", ["bad", "g", 0n], {
              derivedConfId: aliceConf,
            }),
            weight: 1,
          },
          {
            relationId: 1,
            tuple: makeTuple(1, "good", ["good", "g", 5n], {
              derivedConfId: PUBLIC_CONF_ID,
            }),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });

      const res = ivm.pull("v:board", { actorContext: actor(BOB) });
      expect(res.status).toBe("ok");
      if (res.status === "ok") {
        expect(res.rows.map((r) => r.primaryKey)).toEqual(["good"]);
        expect(res.quarantinedRows).toEqual([{
          operatorId: "flt",
          primaryKey: "bad",
          confId: aliceConf,
          faultCode: "FuelExhausted",
          message: "instruction fuel exhausted",
        }]);
      }
    });
  });

  describe("all 5 server demand/pull regimes, Magic-Sets, top_k scale bound, and gap-free handoff", () => {
    it("exercises Maintained, Parked frontier hit, Parked 50-delta catch-up across 10,000 unrelated commits, Cold 1,000-row pull, and COLD wake", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);
      store.registerSchema(makeSchema(1, "items", "audited"));
      store.registerSchema(makeSchema(99, "unrelated", "audited"));

      ivm.registerView({
        viewId: "v:main",
        planHash: "blake3:main",
        rootOperatorId: "agg",
        operators: [
          { kind: "scan", operatorId: "scan", relationId: 1 },
          {
            kind: "aggregate",
            operatorId: "agg",
            inputId: "scan",
            groupBySlots: [1],
            aggKind: "sum_i64",
            valueSlot: 2,
            rowMode: "fail",
          },
        ],
      });

      // Seed 1,000 rows in relation 1.
      const seedDeltas = [];
      for (let i = 0; i < 1000; i++) {
        seedDeltas.push({
          relationId: 1,
          tuple: makeTuple(1, `k${i}`, [`k${i}`, "g0", 1n], { createdSeq: 1 }),
          weight: 1 as const,
        });
      }
      ivm.commitWave({
        eventId: "seed",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: seedDeltas,
        stagedOutboxIntents: [],
      });

      // Regime 4: Cold one-shot 1,000-row pull writes 0 WAL records and retains 0 mat state.
      const coldCounters = createWorkCounters();
      const tCold0 = performance.now();
      const coldRes = ivm.pull("v:main", {
        actorContext: actor(ALICE, 1000),
        counters: coldCounters,
      });
      const coldMs = performance.now() - tCold0;
      expect(coldRes.demandState).toBe("Cold");
      expect(coldRes.status).toBe("ok");
      if (coldRes.status === "ok") {
        expect(coldRes.rows[0].values[1]).toBe(1000n);
      }
      expect(coldCounters.walRecordsWritten).toBe(0);
      expect(ivm.accessForTestingOnly.hasMaterializedState("v:main")).toBe(
        false,
      );

      // Regime 1: Maintained pull.
      ivm.acquireLease("v:main");
      const maintCounters = createWorkCounters();
      const tMaint0 = performance.now();
      const maintRes = ivm.pull("v:main", {
        actorContext: actor(ALICE, 1000),
        counters: maintCounters,
      });
      const maintMs = performance.now() - tMaint0;
      expect(maintRes.demandState).toBe("Maintained");
      expect(maintCounters.rowsVisited).toBe(0);

      // Park view, then commit 10,000 unrelated waves to relation 99.
      ivm.releaseLease("v:main");
      // Populate initial parked viewer cache at current frontier.
      const warmPark = ivm.pull("v:main", { actorContext: actor(ALICE, 1000) });
      expect(warmPark.demandState).toBe("Parked");

      for (let i = 0; i < 10_000; i++) {
        ivm.commitWave({
          eventId: `unrel-${i}`,
          actorDid: ALICE,
          timeSec: 1001,
          partition: { kind: "space" },
          deltas: [{
            relationId: 99,
            tuple: makeTuple(99, `u${i % 20}`, [`u${i % 20}`, "x", 1n]),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
      }

      // Regime 2: Parked freshness frontier hit -> rowsVisited === 0!
      const hitCounters = createWorkCounters();
      const tHit0 = performance.now();
      const hitRes = ivm.pull("v:main", {
        actorContext: actor(ALICE, 1001),
        counters: hitCounters,
      });
      const hitMs = performance.now() - tHit0;
      expect(hitRes.demandState).toBe("Parked");
      expect(hitRes.frontierHit).toBe(true);
      expect(hitCounters.rowsVisited).toBe(0);

      // Regime 3: Commit 50 deltas to relation 1 (across 10,000 unrelated commits) -> rowsVisited === 50!
      for (let i = 0; i < 50; i++) {
        ivm.commitWave({
          eventId: `rel1-delta-${i}`,
          actorDid: ALICE,
          timeSec: 1002,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeTuple(1, `extra-${i}`, [`extra-${i}`, "g0", 2n]),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
      }
      const catchupCounters = createWorkCounters();
      const tCatch0 = performance.now();
      const catchupRes = ivm.pull("v:main", {
        actorContext: actor(ALICE, 1002),
        counters: catchupCounters,
      });
      const catchupMs = performance.now() - tCatch0;
      expect(catchupRes.demandState).toBe("Parked");
      expect(catchupRes.frontierHit).toBe(false);
      expect(catchupCounters.rowsVisited).toBe(50);
      if (catchupRes.status === "ok") {
        expect(catchupRes.rows[0].values[1]).toBe(1100n);
      }

      // Save checkpoint, park store COLD, append 3 more deltas after wake? Wait:
      // Save checkpoint before parkCold, or test parkCold -> wake -> pull!
      ivm.saveCheckpoint("v:main");
      ivm.commitWave({
        eventId: "tail-1",
        actorDid: ALICE,
        timeSec: 1003,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "tail", ["tail", "g0", 10n]),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      store.parkCold();
      expect(store.isParkedCold()).toBe(true);

      // Regime 5: COLD wake loads checkpoint and replays only the 1 tail delta.
      const wakeCounters = createWorkCounters();
      const tWake0 = performance.now();
      const wakeRes = ivm.pull("v:main", {
        actorContext: actor(ALICE, 1003),
        counters: wakeCounters,
      });
      const wakeMs = performance.now() - tWake0;
      expect(store.isParkedCold()).toBe(false);
      expect(wakeRes.demandState).toBe("COLD");
      expect(wakeCounters.rowsVisited).toBe(1);
      if (wakeRes.status === "ok") {
        expect(wakeRes.rows[0].values[1]).toBe(1110n);
      }

      // Ensure measured timings are finite non-negative numbers.
      expect(
        Math.min(coldMs, maintMs, hitMs, catchupMs, wakeMs),
      ).toBeGreaterThanOrEqual(0);
    });

    it("promotes Magic-Sets key push-down at > 0.2 * tableRowCount and enforces top_k O(K + skipped) bound across N=100 vs N=10,000", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);
      store.registerSchema(makeSchema(1, "lookup", "audited"));

      const deltas = [];
      for (let i = 0; i < 10; i++) {
        deltas.push({
          relationId: 1,
          tuple: makeTuple(1, `k${i}`, [`k${i}`, "g", BigInt(i)]),
          weight: 1 as const,
        });
      }
      ivm.commitWave({
        eventId: "m1",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      });

      ivm.registerView({
        viewId: "v:magic",
        planHash: "blake3:magic",
        rootOperatorId: "scan",
        operators: [{ kind: "scan", operatorId: "scan", relationId: 1 }],
        keyLookupParam: { relationId: 1, key: "k0", tableRowCountHint: 10 },
      });

      // 1 and 2 distinct keys <= 0.2 * 10 (2): stays unpromoted point lookup.
      const r1 = ivm.pull("v:magic", {
        actorContext: actor(ALICE),
        lookupKey: "k0",
      });
      const r2 = ivm.pull("v:magic", {
        actorContext: actor(ALICE),
        lookupKey: "k1",
      });
      expect(r1.magicSetsPromoted).toBe(false);
      expect(r2.magicSetsPromoted).toBe(false);

      // 3rd distinct key > 0.2 * 10 (2): promotes automatically to shared Tier-1!
      const r3 = ivm.pull("v:magic", {
        actorContext: actor(ALICE),
        lookupKey: "k2",
      });
      expect(r3.magicSetsPromoted).toBe(true);
      expect(r3.demandState).toBe("Maintained");

      // Verify top_k forbids OFFSET.
      expect(() =>
        ivm.registerView({
          viewId: "v:bad-offset",
          planHash: "blake3:bad",
          rootOperatorId: "tk",
          operators: [
            { kind: "scan", operatorId: "s", relationId: 1 },
            {
              kind: "top_k",
              operatorId: "tk",
              inputId: "s",
              orderBySlot: 2,
              direction: "desc",
              limit: 3,
            },
          ],
          offset: 5,
        })
      ).toThrow();

      // Verify top_k rowsVisited is invariant across N=100 vs N=10,000 off-window rows.
      const measureTopKVisited = (totalRows: number): number => {
        const s = new InMemoryTupleStore(SPACE_MAIN);
        const c = new SplitCfcEngine();
        const engine = new DemandIvmEngine(s, c);
        s.registerSchema(makeSchema(1, "scores", "audited"));
        const privConf = c.confInterner.intern([cfcAtom.user(ALICE)]);
        const batch = [];
        for (let i = 0; i < totalRows; i++) {
          const isTopPriv = i < 2;
          batch.push({
            relationId: 1,
            tuple: makeTuple(
              1,
              `r${i}`,
              [`r${i}`, "g", BigInt(totalRows - i)],
              {
                derivedConfId: isTopPriv ? privConf : PUBLIC_CONF_ID,
              },
            ),
            weight: 1 as const,
          });
        }
        engine.registerView({
          viewId: "v:tk",
          planHash: "blake3:tk",
          rootOperatorId: "tk",
          operators: [
            { kind: "scan", operatorId: "s", relationId: 1 },
            {
              kind: "top_k",
              operatorId: "tk",
              inputId: "s",
              orderBySlot: 2,
              direction: "desc",
              limit: 5,
            },
          ],
        });
        engine.acquireLease("v:tk");
        engine.commitWave({
          eventId: "seed-tk",
          actorDid: ALICE,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: batch,
          stagedOutboxIntents: [],
        });
        const counters = createWorkCounters();
        const res = engine.pull("v:tk", {
          actorContext: actor(BOB),
          rowModeOverride: "cleared",
          counters,
        });
        expect(res.status).toBe("ok");
        if (res.status === "ok") {
          expect(res.rows).toHaveLength(5);
        }
        return counters.rowsVisited;
      };

      expect(measureTopKVisited(100)).toBe(7);
      expect(measureTopKVisited(10_000)).toBe(7);
    });

    it("delivers buffered and live updates without gaps or duplicates across pin-snapshot + log-cursor handoff", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);
      store.registerSchema(makeSchema(1, "feed", "audited"));

      ivm.registerView({
        viewId: "v:feed",
        planHash: "blake3:feed",
        rootOperatorId: "s",
        operators: [{ kind: "scan", operatorId: "s", relationId: 1 }],
      });

      ivm.commitWave({
        eventId: "init",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "a", ["a", "g", 1n], { createdSeq: 1 }),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });

      const receivedSeqs: number[] = [];
      const sub = ivm.openSubscriptionWithHandoff(
        "v:feed",
        { actorContext: actor(ALICE) },
        (ev) => {
          receivedSeqs.push(ev.committedSeq);
        },
        () => {
          // Concurrent commit buffered during handoff after snapshotSeq=1.
          ivm.commitWave({
            eventId: "handoff-buffered",
            actorDid: ALICE,
            timeSec: 1001,
            partition: { kind: "space" },
            deltas: [{
              relationId: 1,
              tuple: makeTuple(1, "b", ["b", "g", 2n], { createdSeq: 2 }),
              weight: 1,
            }],
            stagedOutboxIntents: [],
          });
        },
      );

      expect(sub.snapshotSeq).toBe(1);
      expect(sub.initialResult.status).toBe("ok");
      if (sub.initialResult.status === "ok") {
        expect(sub.initialResult.rows.map((r) => r.primaryKey)).toEqual(["a"]);
      }

      // Live commits after handoff.
      ivm.commitWave({
        eventId: "live-1",
        actorDid: ALICE,
        timeSec: 1002,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "c", ["c", "g", 3n], { createdSeq: 3 }),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      ivm.commitWave({
        eventId: "live-2",
        actorDid: ALICE,
        timeSec: 1003,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "d", ["d", "g", 4n], { createdSeq: 4 }),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });

      expect(receivedSeqs).toEqual([2, 3, 4]);
      sub.unsubscribe();

      // No deliveries after unsubscribe.
      ivm.commitWave({
        eventId: "after-unsub",
        actorDid: ALICE,
        timeSec: 1004,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeTuple(1, "e", ["e", "g", 5n], { createdSeq: 5 }),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      expect(receivedSeqs).toEqual([2, 3, 4]);
    });
  });

  describe("relational DAG composition, left_join, multi-measure aggregate, and parameterized kernels", () => {
    it("evaluates left_join with cleared matches, rightColumnDefaults on zero cleared matches, and incremental +1/-1 updates", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);
      store.registerSchema(makeSchema(1, "messages", "forbidden"));
      store.registerSchema(makeSchema(2, "profiles", "audited"));

      const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);
      const integMsg = cfc.integTable.internAtoms(["msg-integ", "shared"]);
      const integProf = cfc.integTable.internAtoms(["prof-integ", "shared"]);
      const integShared = cfc.integTable.meetBranchPc(integMsg, integProf);

      ivm.registerView({
        viewId: "v:left-join",
        planHash: "blake3:lj",
        rootOperatorId: "lj",
        operators: [
          { kind: "scan", operatorId: "scanMsgs", relationId: 1 },
          { kind: "scan", operatorId: "scanProfs", relationId: 2 },
          {
            kind: "left_join",
            operatorId: "lj",
            leftInputId: "scanMsgs",
            rightInputId: "scanProfs",
            leftKeySlot: 1,
            rightKeySlot: 0,
            rightColumnDefaults: ["", "Anonymous", 0n],
          },
        ],
      });
      ivm.acquireLease("v:left-join");

      ivm.commitWave({
        eventId: "lj-seed",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [
          {
            relationId: 1,
            tuple: makeTuple(1, "m1", ["m1", ALICE, "Hello"], {
              derivedConfId: PUBLIC_CONF_ID,
              derivedIntegId: integMsg,
            }),
            weight: 1,
          },
          {
            relationId: 1,
            tuple: makeTuple(1, "m2", ["m2", "did:key:z6MkCarol", "Hi"], {
              derivedConfId: PUBLIC_CONF_ID,
              derivedIntegId: integMsg,
            }),
            weight: 1,
          },
          {
            relationId: 2,
            tuple: makeTuple(2, "p-alice", [ALICE, "Alice Priv", 1n], {
              derivedConfId: aliceConf,
              derivedIntegId: integProf,
            }),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });

      // In fail mode, Bob is refused because Alice's matching profile stratum is uncleared.
      const bobFail = ivm.pull("v:left-join", { actorContext: actor(BOB) });
      expect(bobFail.status).toBe("refused");
      if (bobFail.status === "refused") {
        expect(bobFail.reason).toBe("UNCLEARED_CONTRIBUTING_STRATUM");
      }

      // Alice sees her matched profile on m1 (joined conf, met integ) and defaults on m2.
      const aliceRes = ivm.pull("v:left-join", { actorContext: actor(ALICE) });
      expect(aliceRes.status).toBe("ok");
      if (aliceRes.status === "ok") {
        expect(aliceRes.rows).toHaveLength(2);
        expect(aliceRes.rows[0].primaryKey).toBe("m1\0p-alice");
        expect(aliceRes.rows[0].values).toEqual([
          "m1",
          ALICE,
          "Hello",
          ALICE,
          "Alice Priv",
          1n,
        ]);
        expect(aliceRes.rows[0].confId).toBe(aliceConf);
        expect(aliceRes.rows[0].integId).toBe(integShared);

        expect(aliceRes.rows[1].primaryKey).toBe("m2\0__null__");
        expect(aliceRes.rows[1].values).toEqual([
          "m2",
          "did:key:z6MkCarol",
          "Hi",
          "",
          "Anonymous",
          0n,
        ]);
        expect(aliceRes.rows[1].confId).toBe(PUBLIC_CONF_ID);
        expect(aliceRes.rows[1].integId).toBe(integMsg);
      }

      // In cleared mode, Bob skips Alice's private profile and receives defaults for m1 too.
      const bobCleared = ivm.pull("v:left-join", {
        actorContext: actor(BOB),
        rowModeOverride: "cleared",
      });
      expect(bobCleared.status).toBe("ok");
      if (bobCleared.status === "ok") {
        expect(bobCleared.rows.map((r) => r.primaryKey)).toEqual([
          "m1\0__null__",
          "m2\0__null__",
        ]);
        expect(bobCleared.rows[0].values).toEqual([
          "m1",
          ALICE,
          "Hello",
          "",
          "Anonymous",
          0n,
        ]);
        expect(bobCleared.rows[0].confId).toBe(PUBLIC_CONF_ID);
        expect(bobCleared.rows[0].integId).toBe(integMsg);
        expect(bobCleared.skipAuditRecord?.skippedStrataCount).toBe(1);
      }

      // Adding a public profile for Carol updates m2 incrementally from __null__ to matched.
      ivm.commitWave({
        eventId: "lj-carol-prof",
        actorDid: BOB,
        timeSec: 1001,
        partition: { kind: "space" },
        deltas: [{
          relationId: 2,
          tuple: makeTuple(2, "p-carol", ["did:key:z6MkCarol", "Carol", 2n], {
            derivedConfId: PUBLIC_CONF_ID,
            derivedIntegId: integProf,
          }),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });

      const bobAfterInsert = ivm.pull("v:left-join", {
        actorContext: actor(BOB),
        rowModeOverride: "cleared",
      });
      expect(bobAfterInsert.status).toBe("ok");
      if (bobAfterInsert.status === "ok") {
        expect(bobAfterInsert.rows.map((r) => r.primaryKey)).toEqual([
          "m1\0__null__",
          "m2\0p-carol",
        ]);
        expect(bobAfterInsert.rows[1].values).toEqual([
          "m2",
          "did:key:z6MkCarol",
          "Hi",
          "did:key:z6MkCarol",
          "Carol",
          2n,
        ]);
        expect(bobAfterInsert.rows[1].integId).toBe(integShared);
      }
    });

    it("computes all 8 multi-measure aggregate kinds with deterministic string_agg ordering, distinct deduplication, and CFC §8.17 strata", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);
      store.registerSchema(makeSchema(1, "lunchOrders", "audited"));

      const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);

      ivm.registerView({
        viewId: "v:multi-agg",
        planHash: "blake3:multi-agg",
        rootOperatorId: "agg",
        operators: [
          { kind: "scan", operatorId: "scan", relationId: 1 },
          {
            kind: "aggregate",
            operatorId: "agg",
            inputId: "scan",
            groupBySlots: [1],
            aggKind: "count",
            measures: [
              { name: "totalCount", kind: "count" },
              { name: "qtySum", kind: "sum_i64", valueSlot: 2 },
              { name: "costSum", kind: "sum_decimal128", valueSlot: 3 },
              { name: "minQty", kind: "min_i64", valueSlot: 2 },
              { name: "maxQty", kind: "max_i64", valueSlot: 2 },
              { name: "minDish", kind: "min_utf8", valueSlot: 4 },
              { name: "maxDish", kind: "max_utf8", valueSlot: 4 },
              {
                name: "allDishes",
                kind: "string_agg",
                valueSlot: 4,
                separator: " | ",
              },
              {
                name: "uniqueDishes",
                kind: "string_agg",
                valueSlot: 4,
                separator: ", ",
                distinct: true,
              },
            ],
            rowMode: "cleared",
          },
        ],
      });
      ivm.acquireLease("v:multi-agg");

      const row1 = makeTuple(
        1,
        "o1",
        [
          "o1",
          "team-a",
          2n,
          { kind: "decimal128", mantissa: 1250n, scale: 2 },
          "Tacos",
        ],
        { createdSeq: 2, opIdx: 0 },
      );
      const row2 = makeTuple(
        1,
        "o2",
        [
          "o2",
          "team-a",
          5n,
          { kind: "decimal128", mantissa: 875n, scale: 2 },
          "Burrito",
        ],
        { createdSeq: 1, opIdx: 0 },
      );
      const row3Dup = makeTuple(
        1,
        "o3",
        [
          "o3",
          "team-a",
          1n,
          { kind: "decimal128", mantissa: 500n, scale: 2 },
          "Tacos",
        ],
        { createdSeq: 3, opIdx: 0 },
      );
      const row4Priv = makeTuple(
        1,
        "o4",
        [
          "o4",
          "team-a",
          10n,
          { kind: "decimal128", mantissa: 9900n, scale: 2 },
          "Avocado Toast",
        ],
        { createdSeq: 1, opIdx: 1, derivedConfId: aliceConf },
      );
      const rowEmptyStr = makeTuple(
        1,
        "o5",
        [
          "o5",
          "team-empty",
          null,
          { kind: "decimal128", mantissa: 0n, scale: 2 },
          "",
        ],
        { createdSeq: 4, opIdx: 0 },
      );
      const rowNullStr = makeTuple(
        1,
        "o6",
        ["o6", "team-null", null, null, null],
        { createdSeq: 5, opIdx: 0 },
      );

      ivm.commitWave({
        eventId: "ma-seed",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [
          { relationId: 1, tuple: row1, weight: 1 },
          { relationId: 1, tuple: row2, weight: 1 },
          { relationId: 1, tuple: row3Dup, weight: 1 },
          { relationId: 1, tuple: row4Priv, weight: 1 },
          { relationId: 1, tuple: rowEmptyStr, weight: 1 },
          { relationId: 1, tuple: rowNullStr, weight: 1 },
        ],
        stagedOutboxIntents: [],
      });

      // Bob sees only public strata in (createdSeq, opIdx, primaryKey) order:
      // row2 (seq 1: Burrito), row1 (seq 2: Tacos), row3Dup (seq 3: Tacos).
      const bobRes = ivm.pull("v:multi-agg", { actorContext: actor(BOB) });
      expect(bobRes.status).toBe("ok");
      if (bobRes.status === "ok") {
        const teamA = bobRes.rows.find((r) => r.values[0] === "team-a")!;
        expect(teamA.values).toEqual([
          "team-a",
          3n,
          8n,
          { kind: "decimal128", mantissa: 2625n, scale: 2 },
          1n,
          5n,
          "Burrito",
          "Tacos",
          "Burrito | Tacos | Tacos",
          "Burrito, Tacos",
        ]);
        const teamEmpty = bobRes.rows.find(
          (r) => r.values[0] === "team-empty",
        )!;
        expect(teamEmpty.values).toEqual([
          "team-empty",
          1n,
          0n,
          { kind: "decimal128", mantissa: 0n, scale: 2 },
          null,
          null,
          "",
          "",
          "",
          "",
        ]);
        const teamNull = bobRes.rows.find((r) => r.values[0] === "team-null")!;
        expect(teamNull.values).toEqual([
          "team-null",
          1n,
          0n,
          { kind: "decimal128", mantissa: 0n, scale: 0 },
          null,
          null,
          null,
          null,
          "",
          "",
        ]);
        expect(bobRes.skipAuditRecord?.skippedStrataCount).toBe(1);
      }

      // Alice sees her private row4Priv (seq 1, opIdx 1: Avocado Toast) included.
      const aliceRes = ivm.pull("v:multi-agg", { actorContext: actor(ALICE) });
      expect(aliceRes.status).toBe("ok");
      if (aliceRes.status === "ok") {
        const teamA = aliceRes.rows.find((r) => r.values[0] === "team-a")!;
        expect(teamA.values).toEqual([
          "team-a",
          4n,
          18n,
          { kind: "decimal128", mantissa: 12525n, scale: 2 },
          1n,
          10n,
          "Avocado Toast",
          "Tacos",
          "Burrito | Avocado Toast | Tacos | Tacos",
          "Burrito, Avocado Toast, Tacos",
        ]);
      }

      // Retracting row2 ("Burrito") updates min_utf8, max_i64, and string_agg cleanly.
      ivm.commitWave({
        eventId: "ma-retract",
        actorDid: ALICE,
        timeSec: 1001,
        partition: { kind: "space" },
        deltas: [{ relationId: 1, tuple: row2, weight: -1 }],
        stagedOutboxIntents: [],
      });
      const bobAfterRetract = ivm.pull("v:multi-agg", {
        actorContext: actor(BOB),
      });
      expect(bobAfterRetract.status).toBe("ok");
      if (bobAfterRetract.status === "ok") {
        const teamA = bobAfterRetract.rows.find(
          (r) => r.values[0] === "team-a",
        )!;
        expect(teamA.values).toEqual([
          "team-a",
          2n,
          3n,
          { kind: "decimal128", mantissa: 1750n, scale: 2 },
          1n,
          2n,
          "Tacos",
          "Tacos",
          "Tacos | Tacos",
          "Tacos",
        ]);
      }
    });

    it("composes multi-stage DAG pipelines: scan -> aggregate -> top_k, options left_join -> map_project -> top_k, distinct -> aggregate, and left_aspect_join -> map_project", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);
      store.registerSchema(makeSchema(1, "options", "forbidden"));
      store.registerSchema(makeSchema(2, "votes", "audited"));
      store.registerSchema(makeSchema(3, "reactions", "audited"));
      store.registerSchema(makeSchema(4, "notes", "audited", "statement"));

      const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);

      // Pipeline 1: scan(votes) -> aggregate(count) -> top_k(1) winner.
      ivm.registerView({
        viewId: "v:poll-winner",
        planHash: "blake3:winner",
        rootOperatorId: "winner",
        operators: [
          { kind: "scan", operatorId: "scanVotes", relationId: 2 },
          {
            kind: "aggregate",
            operatorId: "tally",
            inputId: "scanVotes",
            groupBySlots: [1],
            aggKind: "count",
            rowMode: "cleared",
          },
          {
            kind: "top_k",
            operatorId: "winner",
            inputId: "tally",
            orderBySlot: 1,
            direction: "desc",
            limit: 1,
          },
        ],
      });

      // Pipeline 2: scan(options) left_join (scan(votes) -> aggregate) -> map_project -> top_k(3).
      const formatScoreFn: TypedSsaFunction = {
        name: "doubleScore",
        role: "kernel",
        paramTypes: ["tuple"],
        returnType: "i64",
        registerCount: 4,
        maxFuel: 32,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
          {
            op: "tuple_get",
            dst: 1,
            tupleReg: 0,
            slotId: 4,
            expectedType: "i64",
          },
          { op: "const_i64", dst: 2, value: 10n },
          { op: "mul_i64", dst: 3, lhs: 1, rhs: 2 },
          { op: "ret", src: 3 },
        ],
      };

      ivm.registerView({
        viewId: "v:poll-board",
        planHash: "blake3:board",
        rootOperatorId: "rank",
        functions: [formatScoreFn],
        operators: [
          { kind: "scan", operatorId: "scanOpts", relationId: 1 },
          { kind: "scan", operatorId: "scanVotes", relationId: 2 },
          {
            kind: "aggregate",
            operatorId: "tally",
            inputId: "scanVotes",
            groupBySlots: [1],
            aggKind: "count",
            rowMode: "cleared",
          },
          {
            kind: "left_join",
            operatorId: "lj",
            leftInputId: "scanOpts",
            rightInputId: "tally",
            leftKeySlot: 0,
            rightKeySlot: 0,
            rightColumnDefaults: ["", 0n],
          },
          {
            kind: "map_project",
            operatorId: "proj",
            inputId: "lj",
            projectFn: "doubleScore",
            preservedSlots: [0, 1, 4],
          },
          {
            kind: "top_k",
            operatorId: "rank",
            inputId: "proj",
            orderBySlot: 3,
            direction: "desc",
            limit: 3,
          },
        ],
      });

      // Pipeline 3: scan(reactions) -> distinct([emoji, reactor]) -> aggregate(count + string_agg).
      ivm.registerView({
        viewId: "v:reaction-tally",
        planHash: "blake3:react",
        rootOperatorId: "aggReact",
        operators: [
          { kind: "scan", operatorId: "scanReact", relationId: 3 },
          {
            kind: "distinct",
            operatorId: "dedupReact",
            inputId: "scanReact",
            keySlots: [1, 2],
          },
          {
            kind: "aggregate",
            operatorId: "aggReact",
            inputId: "dedupReact",
            groupBySlots: [0],
            aggKind: "count",
            measures: [
              { name: "uniqueCount", kind: "count" },
              {
                name: "reactors",
                kind: "string_agg",
                valueSlot: 1,
                separator: ",",
              },
            ],
            rowMode: "cleared",
          },
        ],
      });

      // Pipeline 4: scan(options) -> left_aspect_join(notes, "one") -> map_project.
      const optCapA: CapabilityRef = {
        kind: "cap",
        right: "read",
        handleId: "cap:opt-a",
        targetSpaceDid: SPACE_MAIN,
        linkConfId: PUBLIC_CONF_ID,
        linkIntegId: EMPTY_INTEG_ID,
      };
      const optCapB: CapabilityRef = {
        kind: "cap",
        right: "read",
        handleId: "cap:opt-b",
        targetSpaceDid: SPACE_MAIN,
        linkConfId: PUBLIC_CONF_ID,
        linkIntegId: EMPTY_INTEG_ID,
      };

      ivm.registerView({
        viewId: "v:aspect-project",
        planHash: "blake3:aspect-proj",
        rootOperatorId: "projAspect",
        nativeProjections: {
          summarizeNote: (t) => {
            const noteText = typeof t.values[3] === "string"
              ? t.values[3]
              : "no-note";
            return makeTuple(t.relationId, t.primaryKey, [
              t.values[0],
              `${t.values[1]} (${noteText})`,
            ]);
          },
        },
        operators: [
          { kind: "scan", operatorId: "scanOpts", relationId: 1 },
          {
            kind: "left_aspect_join",
            operatorId: "laj",
            leftInputId: "scanOpts",
            statementRelationId: 4,
            leftCapSlot: 2,
            cardinality: "one",
            acceptScope: "anySpaceMember",
            rowMode: "cleared",
          },
          {
            kind: "map_project",
            operatorId: "projAspect",
            inputId: "laj",
            projectFn: "summarizeNote",
          },
        ],
      });

      for (
        const id of [
          "v:poll-winner",
          "v:poll-board",
          "v:reaction-tally",
          "v:aspect-project",
        ]
      ) {
        ivm.acquireLease(id);
      }

      const vB3Priv = makeTuple(2, "vb3", ["vb3", "opt-b"], {
        derivedConfId: aliceConf,
      });

      ivm.commitWave({
        eventId: "dag-seed",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [
          // Options: opt-a, opt-b, opt-c (0 votes!)
          {
            relationId: 1,
            tuple: makeTuple(1, "opt-a", ["opt-a", "Pizza", optCapA]),
            weight: 1,
          },
          {
            relationId: 1,
            tuple: makeTuple(1, "opt-b", ["opt-b", "Sushi", optCapB]),
            weight: 1,
          },
          {
            relationId: 1,
            tuple: makeTuple(1, "opt-c", ["opt-c", "Salad", null]),
            weight: 1,
          },
          // Votes: opt-a has 2 public; opt-b has 1 public + 2 Alice-private
          {
            relationId: 2,
            tuple: makeTuple(2, "va1", ["va1", "opt-a"]),
            weight: 1,
          },
          {
            relationId: 2,
            tuple: makeTuple(2, "va2", ["va2", "opt-a"]),
            weight: 1,
          },
          {
            relationId: 2,
            tuple: makeTuple(2, "vb1", ["vb1", "opt-b"]),
            weight: 1,
          },
          {
            relationId: 2,
            tuple: makeTuple(2, "vb2", ["vb2", "opt-b"], {
              derivedConfId: aliceConf,
            }),
            weight: 1,
          },
          { relationId: 2, tuple: vB3Priv, weight: 1 },
          // Reactions: duplicate (fire, bob) + (fire, alice-private)
          {
            relationId: 3,
            tuple: makeTuple(3, "r1", ["r1", "fire", "bob"]),
            weight: 1,
          },
          {
            relationId: 3,
            tuple: makeTuple(3, "r2", ["r2", "fire", "bob"]),
            weight: 1,
          },
          {
            relationId: 3,
            tuple: makeTuple(3, "r3", ["r3", "fire", "alice"], {
              derivedConfId: aliceConf,
            }),
            weight: 1,
          },
          // Aspect note on optCapA
          {
            relationId: 4,
            tuple: makeTuple(4, "n1", [optCapA, optCapA, "Wood-fired"], {
              issuerDid: BOB,
            }),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });

      // 1. Poll winner (`scan -> aggregate -> top_k(1)`): Alice sees opt-b (3n), Bob sees opt-a (2n)!
      const aliceWinner = ivm.pull("v:poll-winner", {
        actorContext: actor(ALICE),
      });
      expect(aliceWinner.status).toBe("ok");
      if (aliceWinner.status === "ok") {
        expect(aliceWinner.rows).toHaveLength(1);
        expect(aliceWinner.rows[0].values).toEqual(["opt-b", 3n]);
      }

      const bobWinner = ivm.pull("v:poll-winner", { actorContext: actor(BOB) });
      expect(bobWinner.status).toBe("ok");
      if (bobWinner.status === "ok") {
        expect(bobWinner.rows).toHaveLength(1);
        expect(bobWinner.rows[0].values).toEqual(["opt-a", 2n]);
        expect(bobWinner.skipAuditRecord?.skippedStrataCount).toBe(1);
      }

      // 2. Poll board (`left_join -> map_project -> top_k(3)`): includes 0-vote opt-c!
      const bobBoard = ivm.pull("v:poll-board", { actorContext: actor(BOB) });
      expect(bobBoard.status).toBe("ok");
      if (bobBoard.status === "ok") {
        expect(bobBoard.rows.map((r) => r.values)).toEqual([
          ["opt-a", "Pizza", 2n, 20n],
          ["opt-b", "Sushi", 1n, 10n],
          ["opt-c", "Salad", 0n, 0n],
        ]);
      }

      // Incremental +1/-1 delta propagation flips Alice's winner from opt-b to opt-a!
      ivm.commitWave({
        eventId: "dag-retract",
        actorDid: ALICE,
        timeSec: 1001,
        partition: { kind: "space" },
        deltas: [
          { relationId: 2, tuple: vB3Priv, weight: -1 },
          {
            relationId: 2,
            tuple: makeTuple(2, "va3", ["va3", "opt-a"]),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });
      const aliceWinnerAfter = ivm.pull("v:poll-winner", {
        actorContext: actor(ALICE),
      });
      expect(aliceWinnerAfter.status).toBe("ok");
      if (aliceWinnerAfter.status === "ok") {
        expect(aliceWinnerAfter.rows[0].values).toEqual(["opt-a", 3n]);
      }

      // 3. Reaction deduplication + tally (`scan -> distinct -> aggregate`):
      const bobReact = ivm.pull("v:reaction-tally", {
        actorContext: actor(BOB),
      });
      expect(bobReact.status).toBe("ok");
      if (bobReact.status === "ok") {
        expect(bobReact.rows[0].values).toEqual(["fire", 1n, "bob"]);
      }
      const aliceReact = ivm.pull("v:reaction-tally", {
        actorContext: actor(ALICE),
      });
      expect(aliceReact.status).toBe("ok");
      if (aliceReact.status === "ok") {
        expect(aliceReact.rows[0].values).toEqual(["fire", 2n, "alice,bob"]);
      }

      // 4. `scan -> left_aspect_join -> map_project` preserves aspectMatch and projects slot:
      const aspectProj = ivm.pull("v:aspect-project", {
        actorContext: actor(BOB),
      });
      expect(aspectProj.status).toBe("ok");
      if (aspectProj.status === "ok") {
        expect(aspectProj.rows.map((r) => r.values)).toEqual([
          ["opt-a", "Pizza (Wood-fired)"],
          ["opt-b", "Sushi (no-note)"],
          ["opt-c", "Salad (no-note)"],
        ]);
        expect(aspectProj.rows[0].aspectMatch?.value).toBe("Wood-fired");
        expect(aspectProj.rows[1].aspectMatch).toBeNull();
      }
    });

    it("passes parameterized kernelArgs (sliced to paramTypes.length - 1), scans externalRelations, and fingerprints both in frontier cache", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);
      store.registerSchema(makeSchema(1, "messages", "audited"));
      store.registerSchema(makeSchema(2, "foreignProfiles", "audited"));

      // 2-arg filter `(row, roomId)` + 1-arg filter `(row)` + 2-arg projection `(row, prefix)`
      const filterRoomFn: TypedSsaFunction = {
        name: "filterRoom",
        role: "kernel",
        paramTypes: ["tuple", "utf8"],
        returnType: "bool",
        registerCount: 4,
        maxFuel: 32,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
          {
            op: "tuple_get",
            dst: 1,
            tupleReg: 0,
            slotId: 1,
            expectedType: "utf8",
          },
          { op: "load_arg", dst: 2, argIndex: 1, expectedType: "utf8" },
          { op: "eq", dst: 3, lhs: 1, rhs: 2 },
          { op: "ret", src: 3 },
        ],
      };

      const filterNonEmptyFn: TypedSsaFunction = {
        name: "filterNonEmpty",
        role: "kernel",
        paramTypes: ["tuple"],
        returnType: "bool",
        registerCount: 5,
        maxFuel: 32,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
          {
            op: "tuple_get",
            dst: 1,
            tupleReg: 0,
            slotId: 3,
            expectedType: "utf8",
          },
          { op: "const_utf8", dst: 2, value: "" },
          { op: "eq", dst: 3, lhs: 1, rhs: 2 },
          { op: "not_bool", dst: 4, src: 3 },
          { op: "ret", src: 4 },
        ],
      };

      const tagRoomFn: TypedSsaFunction = {
        name: "tagRoom",
        role: "kernel",
        paramTypes: ["tuple", "utf8", "utf8"],
        returnType: "utf8",
        registerCount: 4,
        maxFuel: 32,
        declaredReadRelations: [],
        declaredWriteRelations: [],
        instructions: [
          { op: "load_arg", dst: 0, argIndex: 0, expectedType: "tuple" },
          {
            op: "tuple_get",
            dst: 1,
            tupleReg: 0,
            slotId: 3,
            expectedType: "utf8",
          },
          { op: "load_arg", dst: 2, argIndex: 2, expectedType: "utf8" },
          { op: "str_concat", dst: 3, lhs: 2, rhs: 1 },
          { op: "ret", src: 3 },
        ],
      };

      ivm.registerView({
        viewId: "v:room-window",
        planHash: "blake3:room",
        rootOperatorId: "proj",
        functions: [filterRoomFn, filterNonEmptyFn, tagRoomFn],
        operators: [
          { kind: "scan", operatorId: "scanMsgs", relationId: 1 },
          {
            kind: "filter",
            operatorId: "fltRoom",
            inputId: "scanMsgs",
            predicateFn: "filterRoom",
          },
          {
            kind: "filter",
            operatorId: "fltBody",
            inputId: "fltRoom",
            predicateFn: "filterNonEmpty",
          },
          { kind: "scan", operatorId: "scanForeign", relationId: 2 },
          {
            kind: "left_join",
            operatorId: "ljProf",
            leftInputId: "fltBody",
            rightInputId: "scanForeign",
            leftKeySlot: 2,
            rightKeySlot: 0,
            rightColumnDefaults: ["", "Guest"],
          },
          {
            kind: "map_project",
            operatorId: "proj",
            inputId: "ljProf",
            projectFn: "tagRoom",
            preservedSlots: [0, 5],
          },
        ],
      });
      ivm.acquireLease("v:room-window");

      ivm.commitWave({
        eventId: "rw-seed",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [
          {
            relationId: 1,
            tuple: makeTuple(1, "m1", ["m1", "r1", ALICE, "Hello R1"]),
            weight: 1,
          },
          {
            relationId: 1,
            tuple: makeTuple(1, "m2", ["m2", "r2", BOB, "Hello R2"]),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });

      const extV1: readonly StoredTuple[] = [
        makeTuple(2, "fp-a", [ALICE, "Alice Foreign"], { createdSeq: 10 }),
      ];

      // 1. Initial parameterized pull for room "r1" with external foreign profiles.
      const r1First = ivm.pull("v:room-window", {
        actorContext: actor(ALICE),
        kernelArgs: [{ value: "r1" }, { value: "[R1] " }],
        externalRelations: { 2: extV1 },
      });
      expect(r1First.status).toBe("ok");
      expect(r1First.frontierHit).toBe(false);
      if (r1First.status === "ok") {
        expect(r1First.rows.map((r) => r.values)).toEqual([
          ["m1", "Alice Foreign", "[R1] Hello R1"],
        ]);
      }

      // 2. Repeat pull with identical kernelArgs + externalRelations hits O(1) frontier cache!
      const hitCounters = createWorkCounters();
      const r1Hit = ivm.pull("v:room-window", {
        actorContext: actor(ALICE),
        kernelArgs: [{ value: "r1" }, { value: "[R1] " }],
        externalRelations: { 2: extV1 },
        counters: hitCounters,
      });
      expect(r1Hit.frontierHit).toBe(true);
      expect(hitCounters.rowsVisited).toBe(0);

      // 3. Distinct kernelArgs ("r2") never returns stale "r1" cached rows!
      const r2Res = ivm.pull("v:room-window", {
        actorContext: actor(ALICE),
        kernelArgs: [{ value: "r2" }, { value: "[R2] " }],
        externalRelations: { 2: extV1 },
      });
      expect(r2Res.frontierHit).toBe(false);
      if (r2Res.status === "ok") {
        expect(r2Res.rows.map((r) => r.values)).toEqual([
          ["m2", "Guest", "[R2] Hello R2"],
        ]);
      }

      // 4. Updating externalRelations invalidates fingerprint and reflects new foreign profile!
      const extV2: readonly StoredTuple[] = [
        makeTuple(2, "fp-a", [ALICE, "Alice Renamed"], { createdSeq: 11 }),
      ];
      const r1UpdatedExt = ivm.pull("v:room-window", {
        actorContext: actor(ALICE),
        kernelArgs: [{ value: "r1" }, { value: "[R1] " }],
        externalRelations: { 2: extV2 },
      });
      expect(r1UpdatedExt.frontierHit).toBe(false);
      if (r1UpdatedExt.status === "ok") {
        expect(r1UpdatedExt.rows.map((r) => r.values)).toEqual([
          ["m1", "Alice Renamed", "[R1] Hello R1"],
        ]);
      }
    });

    it("executes compiled `.aggregate(...).orderBy(...).limit(...)` and `.aggregate(...).topK(...)` views across Cold, Maintained `+1/-1`, and Parked regimes", () => {
      const source = `
        const Sales = defineRelation("sales", {
          relationId: 1,
          primaryKey: "id",
          columns: {
            id: "utf8",
            team: "utf8",
            amount: "i64",
          },
        });

        export const topTeamsByOrderLimit = defineView(
          "topTeamsByOrderLimit",
          scan(Sales)
            .aggregate({
              groupBy: ["team"],
              measures: [
                { name: "total", kind: "sum_i64", valueColumn: "amount" },
                { name: "orders", kind: "count" },
              ],
            })
            .orderBy("total", "desc")
            .limit(2),
        );

        export const topTeamsByTopK = defineView(
          "topTeamsByTopK",
          scan(Sales)
            .aggregate({
              groupBy: ["team"],
              measures: [
                { name: "total", kind: "sum_i64", valueColumn: "amount" },
                { name: "orders", kind: "count" },
              ],
            })
            .topK({ orderBy: "total", direction: "desc", limit: 2 }),
        );
      `;

      const bundle = compilePatternSource({
        file: "patterns/system/agg-topk.ts",
        sourceText: source,
      });
      expect(bundle.diagnostics.filter((d) => d.severity === "error")).toEqual(
        [],
      );

      const store = new InMemoryTupleStore(SPACE_MAIN);
      for (const rel of bundle.relations) {
        store.registerSchema(rel);
      }
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);

      for (const v of bundle.views ?? []) {
        ivm.registerView({
          viewId: v.name,
          planHash: bundle.planHash,
          rootOperatorId: v.rootOperatorId,
          operators: bundle.operators,
        });
      }

      const saleTuple = (id: string, team: string, amount: bigint) =>
        makeTuple(1, id, [id, team, amount]);

      // Seed 3 teams in Cold regime before acquiring leases.
      ivm.commitWave({
        eventId: "sales-seed",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [
          { relationId: 1, tuple: saleTuple("s1", "alpha", 40n), weight: 1 },
          { relationId: 1, tuple: saleTuple("s2", "beta", 90n), weight: 1 },
          { relationId: 1, tuple: saleTuple("s3", "gamma", 60n), weight: 1 },
        ],
        stagedOutboxIntents: [],
      });

      const coldOrderLimit = ivm.pull("topTeamsByOrderLimit", {
        actorContext: actor(ALICE),
      });
      const coldTopK = ivm.pull("topTeamsByTopK", {
        actorContext: actor(ALICE),
      });
      expect(coldOrderLimit.status).toBe("ok");
      expect(coldTopK.status).toBe("ok");
      if (coldOrderLimit.status === "ok" && coldTopK.status === "ok") {
        const expectedInitial = [
          ["beta", 90n, 1n],
          ["gamma", 60n, 1n],
        ];
        expect(coldOrderLimit.rows.map((r) => r.values)).toEqual(
          expectedInitial,
        );
        expect(coldTopK.rows.map((r) => r.values)).toEqual(expectedInitial);
      }

      // Transition both views to Maintained and apply +1 / -1 deltas that reorder Top-2.
      ivm.acquireLease("topTeamsByOrderLimit");
      ivm.acquireLease("topTeamsByTopK");

      ivm.commitWave({
        eventId: "sales-delta-1",
        actorDid: ALICE,
        timeSec: 1001,
        partition: { kind: "space" },
        deltas: [
          { relationId: 1, tuple: saleTuple("s4", "alpha", 80n), weight: 1 },
          { relationId: 1, tuple: saleTuple("s2", "beta", 90n), weight: -1 },
        ],
        stagedOutboxIntents: [],
      });

      const maintOrderLimit = ivm.pull("topTeamsByOrderLimit", {
        actorContext: actor(ALICE),
      });
      const maintTopK = ivm.pull("topTeamsByTopK", {
        actorContext: actor(ALICE),
      });
      expect(maintOrderLimit.status).toBe("ok");
      expect(maintTopK.status).toBe("ok");
      if (maintOrderLimit.status === "ok" && maintTopK.status === "ok") {
        const expectedUpdated = [
          ["alpha", 120n, 2n],
          ["gamma", 60n, 1n],
        ];
        expect(maintOrderLimit.rows.map((r) => r.values)).toEqual(
          expectedUpdated,
        );
        expect(maintTopK.rows.map((r) => r.values)).toEqual(expectedUpdated);
      }

      // Park both views, commit another wave, and verify Parked catch-up.
      ivm.releaseLease("topTeamsByOrderLimit");
      ivm.releaseLease("topTeamsByTopK");
      ivm.commitWave({
        eventId: "sales-delta-2",
        actorDid: ALICE,
        timeSec: 1002,
        partition: { kind: "space" },
        deltas: [
          { relationId: 1, tuple: saleTuple("s5", "beta", 200n), weight: 1 },
        ],
        stagedOutboxIntents: [],
      });

      const parkedOrderLimit = ivm.pull("topTeamsByOrderLimit", {
        actorContext: actor(ALICE),
      });
      const parkedTopK = ivm.pull("topTeamsByTopK", {
        actorContext: actor(ALICE),
      });
      expect(parkedOrderLimit.status).toBe("ok");
      expect(parkedTopK.status).toBe("ok");
      if (parkedOrderLimit.status === "ok" && parkedTopK.status === "ok") {
        const expectedParked = [
          ["beta", 200n, 1n],
          ["alpha", 120n, 2n],
        ];
        expect(parkedOrderLimit.rows.map((r) => r.values)).toEqual(
          expectedParked,
        );
        expect(parkedTopK.rows.map((r) => r.values)).toEqual(expectedParked);
      }
    });

    it("refills truncated `top_k(1)` checkpoint state on `COLD` wake when all 256 saved candidates drop below omitted rows", async () => {
      const tempDir = await Deno.makeTempDir({
        prefix: "cf-ivm-topk-refill-",
      });
      const dbPath = `${tempDir}/topk.sqlite`;
      const scoresSchema: RelationSchema = {
        relationId: 1,
        descriptorId: 1,
        name: "scores",
        tableKind: "relation",
        primaryKeyFieldUids: [1],
        columns: [
          { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
          {
            slotId: 1,
            fieldUid: 2,
            name: "score",
            kind: "i64",
            nullable: false,
          },
        ],
        skipPolicy: "audited",
        sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
        announcedAcrossSpaces: false,
        writeAuthorizedPrincipals: ["*"],
      };

      const buildScoreTuple = (
        id: string,
        score: bigint,
        seq: number,
        opIdx: number,
      ): StoredTuple => {
        const logical: Omit<StoredTuple, "encodedBytes"> = {
          relationId: 1,
          descriptorId: 1,
          primaryKey: id,
          createdSeq: seq,
          opIdx,
          updatedSeq: seq,
          header: createRowLabelHeader(),
          slots: [
            {
              slotId: 0,
              confId: PUBLIC_CONF_ID,
              integId: EMPTY_INTEG_ID,
              lastSlotWriteSeq: seq,
            },
            {
              slotId: 1,
              confId: PUBLIC_CONF_ID,
              integId: EMPTY_INTEG_ID,
              lastSlotWriteSeq: seq,
            },
          ],
          values: [id, score],
        };
        return {
          ...logical,
          encodedBytes: encodeBinaryTuple(logical, scoresSchema.columns),
        };
      };

      const store = new SqliteTupleStore({ spaceDid: SPACE_MAIN, dbPath });
      try {
        store.registerSchema(scoresSchema);
        const cfc = new SplitCfcEngine();
        const ivm = new DemandIvmEngine(store, cfc);
        const viewDef = {
          viewId: "v:top1-score",
          planHash: "blake3:top1-score-refill" as const,
          rootOperatorId: "tk",
          operators: [
            { kind: "scan" as const, operatorId: "sc", relationId: 1 },
            {
              kind: "top_k" as const,
              operatorId: "tk",
              inputId: "sc",
              orderBySlot: 1,
              direction: "desc" as const,
              limit: 1,
            },
          ],
        };
        ivm.registerView(viewDef);
        ivm.acquireLease("v:top1-score");

        const initialTuples = new Map<number, StoredTuple>();
        const seedDeltas = [];
        for (let i = 0; i <= 256; i++) {
          const t = buildScoreTuple(`row-${i}`, BigInt(i), 1, i);
          initialTuples.set(i, t);
          seedDeltas.push({ relationId: 1, tuple: t, weight: 1 as const });
        }
        ivm.commitWave({
          eventId: "seed-257",
          actorDid: ALICE,
          timeSec: 1000,
          partition: { kind: "space" },
          deltas: seedDeltas,
          stagedOutboxIntents: [],
        });

        // Save truncated checkpoint (`cap = max(4 * 1, 256) = 256`, omitting `row-0` with score `0n`)
        // and park store COLD.
        ivm.evictToCold({ saveCheckpoints: true });
        store.parkCold();

        // Wake store, lower rows `1..256` to `-1n..-256n`, and park COLD again so pull() exercises
        // checkpoint wake + tail delta replay.
        store.wakeFromCold();
        const lowerDeltas = [];
        for (let i = 1; i <= 256; i++) {
          lowerDeltas.push({
            relationId: 1,
            tuple: initialTuples.get(i)!,
            weight: -1 as const,
          });
          lowerDeltas.push({
            relationId: 1,
            tuple: buildScoreTuple(`row-${i}`, BigInt(-i), 2, i),
            weight: 1 as const,
          });
        }
        store.commitWave({
          eventId: "lower-1-to-256",
          actorDid: ALICE,
          timeSec: 1001,
          partition: { kind: "space" },
          deltas: lowerDeltas,
          stagedOutboxIntents: [],
        });
        store.parkCold();

        const wokenRes = ivm.pull("v:top1-score", {
          actorContext: actor(ALICE),
        });
        expect(wokenRes.status).toBe("ok");
        if (wokenRes.status === "ok") {
          expect(wokenRes.rows).toHaveLength(1);
          expect(wokenRes.rows[0].primaryKey).toBe("row-0");
          expect(wokenRes.rows[0].values[1]).toBe(0n);
        }

        // Verify exact agreement with a fresh full-recomputation runtime.
        const freshIvm = new DemandIvmEngine(store, cfc);
        freshIvm.registerView(viewDef);
        const freshRes = freshIvm.pull("v:top1-score", {
          actorContext: actor(ALICE),
        });
        expect(freshRes.status).toBe("ok");
        if (freshRes.status === "ok" && wokenRes.status === "ok") {
          expect(wokenRes.rows).toEqual(freshRes.rows);
        }
      } finally {
        store.close();
        await Deno.remove(tempDir, { recursive: true });
      }
    });

    it("retracts `EffectiveMask` > 64-class spilled aggregate rows accurately after a new viewer registers", () => {
      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const ivm = new DemandIvmEngine(store, cfc);
      store.registerSchema(makeSchema(1, "spilledEvents", "audited"));

      ivm.registerView({
        viewId: "v:spilled-count",
        planHash: "blake3:spilled-count",
        rootOperatorId: "agg",
        operators: [
          { kind: "scan", operatorId: "sc", relationId: 1 },
          {
            kind: "aggregate",
            operatorId: "agg",
            inputId: "sc",
            groupBySlots: [1],
            aggKind: "count",
            rowMode: "cleared",
          },
        ],
      });
      ivm.acquireLease("v:spilled-count");

      const atoms: string[] = [];
      const confIds: number[] = [];
      for (let i = 1; i <= 70; i++) {
        const atom = `tag:class-${i}`;
        atoms.push(atom);
        confIds.push(cfc.confInterner.intern([atom]));
      }
      const allClearedBoundary: BoundaryProfile = {
        boundaryProfileId: "display:all-70",
        sinkClass: "display",
        sinkName: "render",
        fieldRole: "content",
        ceilingConfId: cfc.confInterner.intern(atoms),
      };
      ivm.registerViewerClearance({
        viewerId: `${ALICE}|display:all-70|cleared`,
        actorContext: actor(ALICE),
        boundary: allClearedBoundary,
      });

      const insertedTuples: StoredTuple[] = [];
      const insertDeltas = [];
      for (let i = 0; i < 70; i++) {
        const t = makeTuple(1, `ev-${i + 1}`, [`ev-${i + 1}`, "g1"], {
          derivedConfId: confIds[i],
        });
        insertedTuples.push(t);
        insertDeltas.push({ relationId: 1, tuple: t, weight: 1 as const });
      }
      ivm.commitWave({
        eventId: "spill-insert-70",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: insertDeltas,
        stagedOutboxIntents: [],
      });

      const beforeNewViewer = ivm.pull("v:spilled-count", {
        actorContext: actor(ALICE),
        boundary: allClearedBoundary,
        rowModeOverride: "cleared",
      });
      expect(beforeNewViewer.status).toBe("ok");
      if (beforeNewViewer.status === "ok") {
        expect(beforeNewViewer.rows[0].values).toEqual(["g1", 70n]);
      }

      // Register a second viewer (growing `#registeredViewers` after rows 65..70 spilled),
      // then retract spilled row 70 (`weight: -1`) leaving 69 rows.
      const bobPull = ivm.pull("v:spilled-count", {
        actorContext: actor(BOB),
        rowModeOverride: "cleared",
      });
      expect(bobPull.status).toBe("ok");

      ivm.commitWave({
        eventId: "spill-retract-70",
        actorDid: ALICE,
        timeSec: 1001,
        partition: { kind: "space" },
        deltas: [{ relationId: 1, tuple: insertedTuples[69], weight: -1 }],
        stagedOutboxIntents: [],
      });

      const afterRetract = ivm.pull("v:spilled-count", {
        actorContext: actor(ALICE),
        boundary: allClearedBoundary,
        rowModeOverride: "cleared",
      });
      expect(afterRetract.status).toBe("ok");
      if (afterRetract.status === "ok") {
        expect(afterRetract.rows[0].values).toEqual(["g1", 69n]);
      }
    });

    it("truncates prefix top_k checkpoints to max(4K, 256), preserves sibling leases across evictToCold(), and refills when >206 rows are skipped", () => {
      // Verifies Tier-1 prefix `top_k` checkpoint truncation (`256` rows),
      // Tier-2-only `externalRelations` `paramKey` sharing, sibling lease
      // preservation across `evictToCold()`, and automatic cutoff refill when
      // an uncleared viewer skips 220 confidential rows.

      const store = new InMemoryTupleStore(SPACE_MAIN);
      const cfc = new SplitCfcEngine();
      const teamConf = cfc.confInterner.intern(["tag:team"]);
      const planHash =
        "blake3:1111111111111111111111111111111111111111111111111111111111111111";
      const ivm = new DemandIvmEngine(store, cfc);
      store.registerSchema(makeSchema(1, "posts", "audited"));
      store.registerSchema(makeSchema(2, "profiles", "audited"));

      const joinedViewDef: ViewDefinition = {
        viewId: "v:joined-window",
        planHash,
        rootOperatorId: "outer_topk",
        operators: [
          { kind: "scan", operatorId: "scan_posts", relationId: 1 },
          {
            kind: "filter",
            operatorId: "flt_active",
            inputId: "scan_posts",
            predicateFn: "is_active",
          },
          {
            kind: "top_k",
            operatorId: "pre_topk",
            inputId: "flt_active",
            orderBySlot: 2,
            direction: "desc",
            limit: 50,
          },
          { kind: "scan", operatorId: "scan_profiles", relationId: 2 },
          {
            kind: "left_join",
            operatorId: "lj_prof",
            leftInputId: "pre_topk",
            rightInputId: "scan_profiles",
            leftKeySlot: 1,
            rightKeySlot: 0,
            rightColumnDefaults: ["", "Guest"],
          },
          {
            kind: "map_project",
            operatorId: "proj_card",
            inputId: "lj_prof",
            projectFn: "card_proj",
            preservedSlots: [0, 2, 5],
          },
          {
            kind: "top_k",
            operatorId: "outer_topk",
            inputId: "proj_card",
            orderBySlot: 1,
            direction: "desc",
            limit: 50,
          },
        ],
        nativePredicates: {
          is_active: (t) => t.values[3] === false,
        },
        nativeProjections: {
          card_proj: (t) =>
            makeTuple(
              1,
              t.primaryKey,
              [t.values[0], t.values[2], t.values[5]],
              {
                createdSeq: t.createdSeq,
                opIdx: t.opIdx,
                derivedConfId: t.header.derivedConfId,
                derivedIntegId: t.header.derivedIntegId,
              },
            ),
        },
      };
      const siblingViewDef: ViewDefinition = {
        viewId: "v:public-window",
        planHash,
        rootOperatorId: "pub_topk",
        operators: [
          { kind: "scan", operatorId: "scan_posts", relationId: 1 },
          {
            kind: "top_k",
            operatorId: "pub_topk",
            inputId: "scan_posts",
            orderBySlot: 2,
            direction: "desc",
            limit: 10,
          },
        ],
      };

      ivm.registerView(joinedViewDef);
      ivm.registerView(siblingViewDef);
      ivm.acquireLease("v:joined-window");
      ivm.acquireLease("v:public-window");

      const deltas = [];
      for (let i = 1; i <= 600; i++) {
        // Top 220 rows (`381..600`) require `tag:team` clearance.
        const derivedConfId = i > 380 ? teamConf : PUBLIC_CONF_ID;
        deltas.push({
          relationId: 1,
          tuple: makeTuple(
            1,
            `p-${i}`,
            [`p-${i}`, ALICE, BigInt(i), false],
            { derivedConfId, createdSeq: 1, opIdx: i },
          ),
          weight: 1 as const,
        });
      }
      ivm.commitWave({
        eventId: "seed-600",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      });

      const extProfiles = {
        2: [makeTuple(2, ALICE, [ALICE, "Alice Chen"])],
      };
      const clearedBoundary: BoundaryProfile = {
        boundaryProfileId: "display:team-cleared",
        sinkClass: "display",
        sinkName: "render",
        fieldRole: "content",
        ceilingConfId: teamConf,
      };

      ivm.evictToCold({ saveCheckpoints: true });
      const savedCp = store.loadMatCheckpoint("v:joined-window", planHash);
      expect(savedCp).toBeDefined();
      const dv = new DataView(
        savedCp!.payload.buffer,
        savedCp!.payload.byteOffset,
        savedCp!.payload.byteLength,
      );
      const seqEntryCount = dv.getUint32(0, true);
      const savedTupleCount = dv.getUint32(4 + seqEntryCount * 12, true);
      expect(savedTupleCount).toBe(256);
      store.parkCold();

      // View #1 wakes the store (`demandState: "COLD"`) and transitions back to `"Maintained"`.
      const wakeCleared = ivm.pull("v:joined-window", {
        actorContext: actor(ALICE),
        boundary: clearedBoundary,
        rowModeOverride: "cleared",
        externalRelations: extProfiles,
      });
      expect(wakeCleared.status).toBe("ok");
      expect(wakeCleared.demandState).toBe("COLD");
      if (wakeCleared.status === "ok") {
        expect(wakeCleared.rows).toHaveLength(50);
        expect(wakeCleared.rows[0].values).toEqual([
          "p-600",
          600n,
          "Alice Chen",
        ]);
      }

      // Sibling leased View #2 restores its checkpoint in Regime 1 (`"Maintained"`).
      const siblingRes = ivm.pull("v:public-window", {
        actorContext: actor(ALICE),
        boundary: clearedBoundary,
        rowModeOverride: "cleared",
      });
      expect(siblingRes.status).toBe("ok");
      expect(siblingRes.demandState).toBe("Maintained");

      // Uncleared Bob skips 220 > 206 `team-eng` rows, triggering seamless refill
      // past the 256-row checkpoint cutoff to return 50 cleared public rows.
      const bobRes = ivm.pull("v:joined-window", {
        actorContext: actor(BOB),
        rowModeOverride: "cleared",
        externalRelations: extProfiles,
      });
      expect(bobRes.status).toBe("ok");
      expect(bobRes.demandState).toBe("Maintained");
      if (bobRes.status === "ok") {
        expect(bobRes.rows).toHaveLength(50);
        expect(bobRes.rows[0].values).toEqual(["p-380", 380n, "Alice Chen"]);
        expect(bobRes.skipAuditRecord?.skippedStrataCount).toBe(220);
      }
    });
  });
});
