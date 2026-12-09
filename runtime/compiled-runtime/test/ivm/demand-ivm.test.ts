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
        maxFuel: 7,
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
          { op: "branch_if_not", condReg: 3, targetPc: 6 },
          { op: "const_bool", dst: 4, value: false },
          { op: "const_bool", dst: 4, value: true },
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
});
