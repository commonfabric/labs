import { afterEach, beforeEach, describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { join } from "@std/path";
import { CFC_ATOM_TYPE, cfcAtom } from "@commonfabric/api/cfc";
import { blake3 } from "@noble/hashes/blake3.js";

import {
  type ConfClassId,
  createWorkCounters,
  type RelationId,
  type RelationSchema,
  type StoredTuple,
} from "../../src/types.ts";
import {
  ConfClassInterner,
  createRowLabelHeader,
  DeclaredPolicyRatchet,
  EMPTY_INTEG_ID,
  IntegRecordTable,
  PUBLIC_CONF_ID,
} from "../../src/cfc/mod.ts";
import { encodeBinaryTuple } from "../../src/vm/mod.ts";
import {
  applyOwnerSpaceRecovery,
  applyUserUndo,
  bytesToHex,
  FieldUidReuseError,
  forkBranch,
  IntegrityFloorLaunderingError,
  LinearNullifierAlreadyConsumedError,
  LinearNullifierSet,
  NullifierProbeDeniedError,
  OutboxDispatcher,
  ReadBasisStaleEpochError,
  RecoveryFenceError,
  RecoveryFloorViolationError,
  SchemaEvolutionEngine,
  type ScopedBreakCertificate,
  signWitnessAttestation,
  SpaceSecurityPlane,
  SqliteTupleStore,
  UnauthorizedRecoveryError,
  UndoCasMismatchError,
  type VerbSignature,
  WitnessQuorumError,
  WitnessQuorumFence,
  type WriteAuthBindings,
} from "../../src/store/mod.ts";

const SPACE_DID = "did:key:z6MkSecPlaneSpace";
const OWNER = "did:key:z6MkOwner";
const ALICE = "did:key:z6MkAlice";
const BOB = "did:key:z6MkBob";
const TEXT_ENCODER = new TextEncoder();

function makeSchema(
  relationId: RelationId,
  descriptorId = 1,
  columns?: RelationSchema["columns"],
): RelationSchema {
  return {
    relationId,
    descriptorId,
    name: "records",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: columns ?? [
      { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 2, name: "value", kind: "utf8", nullable: false },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [OWNER, ALICE, BOB],
  };
}

function makeLabeledTuple(opts: {
  readonly relationId: RelationId;
  readonly descriptorId?: number;
  readonly primaryKey: string;
  readonly seq: number;
  readonly value: string;
  readonly declaredConfId?: ConfClassId;
  readonly derivedConfId?: ConfClassId;
  readonly shapeConfId?: ConfClassId;
  readonly slotConfId?: ConfClassId;
  readonly slotIntegId?: number;
  readonly headerIntegId?: number;
  readonly expiryEpochSec?: number;
  readonly issuerDid?: string;
  readonly writerPlanHash?: string;
}): StoredTuple {
  const header = createRowLabelHeader({
    declaredConfId: opts.declaredConfId ?? PUBLIC_CONF_ID,
    declaredIntegId: opts.headerIntegId ?? EMPTY_INTEG_ID,
    derivedConfId: opts.derivedConfId ?? PUBLIC_CONF_ID,
    derivedIntegId: opts.slotIntegId ?? EMPTY_INTEG_ID,
    shapeConfId: opts.shapeConfId ?? PUBLIC_CONF_ID,
  });
  const slots = [
    {
      slotId: 0,
      confId: PUBLIC_CONF_ID,
      integId: EMPTY_INTEG_ID,
      lastSlotWriteSeq: opts.seq,
    },
    {
      slotId: 1,
      confId: opts.slotConfId ?? PUBLIC_CONF_ID,
      integId: opts.slotIntegId ?? EMPTY_INTEG_ID,
      lastSlotWriteSeq: opts.seq,
      ...(opts.expiryEpochSec !== undefined
        ? { expiryEpochSec: opts.expiryEpochSec }
        : {}),
    },
  ];
  const draft: Omit<StoredTuple, "encodedBytes"> = {
    relationId: opts.relationId,
    descriptorId: opts.descriptorId ?? 1,
    primaryKey: opts.primaryKey,
    createdSeq: opts.seq,
    opIdx: 0,
    updatedSeq: opts.seq,
    header,
    slots,
    values: [opts.primaryKey, opts.value],
    ...(opts.issuerDid !== undefined ? { issuerDid: opts.issuerDid } : {}),
    ...(opts.writerPlanHash !== undefined
      ? { writerPlanHash: opts.writerPlanHash }
      : {}),
  };
  return {
    ...draft,
    encodedBytes: encodeBinaryTuple(draft),
  };
}

describe("security-planes", () => {
  let tempDir: string;
  let store: SqliteTupleStore;
  let confInterner: ConfClassInterner;
  let integTable: IntegRecordTable;

  beforeEach(() => {
    tempDir = Deno.makeTempDirSync({ prefix: "cf-sec-planes-" });
    store = new SqliteTupleStore({
      spaceDid: SPACE_DID,
      dbPath: join(tempDir, "space.sqlite"),
    });
    store.registerSchema(makeSchema(1));
    confInterner = new ConfClassInterner();
    integTable = new IntegRecordTable();
  });

  afterEach(() => {
    store.close();
    Deno.removeSync(tempDir, { recursive: true });
  });

  describe("SpaceSecurityPlane (branch-global space.sec)", () => {
    it("enforces live revocations now while preserving historical authorization intervals for replay then", () => {
      const sec = new SpaceSecurityPlane();
      const s1 = sec.grantAcl(ALICE, "writer");
      const s2 = sec.addGrant({
        grantId: "g-1",
        granteeDid: ALICE,
        resource: "https://api.example/send",
        expiresAtSec: 2000,
      });
      const s3 = sec.registerLongIntent("intent-9", ALICE);
      const s4 = sec.registerIngestChannel("chan-1", ALICE);

      expect(sec.isAuthorizedNow(ALICE, "writer")).toBe(true);
      expect(sec.isGrantAuthorizedNow("g-1", 1500)).toBe(true);
      expect(sec.isLongIntentActiveNow("intent-9")).toBe(true);
      expect(sec.isIngestChannelActiveNow("chan-1")).toBe(true);

      const revAclSeq = sec.revokeAcl(ALICE, "writer")!;
      const revGrantSeq = sec.revokeGrant("g-1")!;
      const cancelSeq = sec.cancelLongIntent("intent-9", "user stopped")!;
      const revChanSeq = sec.revokeIngestChannel("chan-1", "compromised")!;

      // Live ("now") checks fail closed after revocation.
      expect(sec.isAuthorizedNow(ALICE, "writer")).toBe(false);
      expect(sec.isGrantAuthorizedNow("g-1", 1500)).toBe(false);
      expect(sec.isLongIntentActiveNow("intent-9")).toBe(false);
      expect(sec.isIngestChannelActiveNow("chan-1")).toBe(false);

      // Historical ("then") checks preserve exact [effectiveFrom, revokedAt) intervals.
      expect(sec.wasAuthorizedAt(ALICE, "writer", s1)).toBe(true);
      expect(sec.wasAuthorizedAt(ALICE, "writer", revAclSeq - 1)).toBe(true);
      expect(sec.wasAuthorizedAt(ALICE, "writer", revAclSeq)).toBe(false);

      expect(sec.wasGrantAuthorizedAt("g-1", s2)).toBe(true);
      expect(sec.wasGrantAuthorizedAt("g-1", revGrantSeq)).toBe(false);

      expect(sec.wasLongIntentActiveAt("intent-9", s3)).toBe(true);
      expect(sec.wasLongIntentActiveAt("intent-9", cancelSeq)).toBe(false);

      expect(sec.wasIngestChannelActiveAt("chan-1", s4)).toBe(true);
      expect(sec.wasIngestChannelActiveAt("chan-1", revChanSeq)).toBe(false);
    });
  });

  describe("LinearNullifierSet", () => {
    it("enforces linear single-use consumption and blocks low-confidentiality probing", () => {
      const secretConf = confInterner.intern([cfcAtom.user(ALICE)]);
      const nullifiers = new LinearNullifierSet((src, dst) =>
        confInterner.canFlowStructural(src, dst)
      );

      nullifiers.recordAttempt("pay-1", secretConf, secretConf, ALICE, 1);
      nullifiers.consume("pay-1", secretConf, secretConf, ALICE, 2);

      expect(() =>
        nullifiers.consume("pay-1", secretConf, secretConf, ALICE, 3)
      ).toThrow(LinearNullifierAlreadyConsumedError);

      // Low-confidentiality caller cannot probe either by domain or by key.
      expect(() => nullifiers.probe("pay-1", PUBLIC_CONF_ID, secretConf))
        .toThrow(NullifierProbeDeniedError);
      expect(() => nullifiers.probe("pay-1", PUBLIC_CONF_ID)).toThrow(
        NullifierProbeDeniedError,
      );
      expect(() =>
        nullifiers.probe("never-inserted", PUBLIC_CONF_ID, secretConf)
      ).toThrow(NullifierProbeDeniedError);

      // Secret caller observes the consumed record cleanly.
      const observed = nullifiers.probe("pay-1", secretConf, secretConf);
      expect(observed?.state).toBe("IntentConsumed");
      expect(observed?.seq).toBe(2);
    });
  });

  describe("CFC §8.10.7 OutboxDispatcher and WitnessQuorumFence", () => {
    it("executes send -> record at seq' > seq -> clear, fences ambiguous crashes, and refuses revoked or expired intents", async () => {
      const sec = new SpaceSecurityPlane();
      sec.grantAcl(ALICE, "writer");
      sec.addGrant({
        grantId: "g-send",
        granteeDid: ALICE,
        resource: "https://sink.example/1",
        expiresAtSec: 2000,
      });

      const expiryConf = confInterner.intern([cfcAtom.expires(1500)]);
      const payload1 = '{"msg":"hello"}';
      const digest1 = `blake3:${
        bytesToHex(blake3(TEXT_ENCODER.encode(payload1), { dkLen: 32 }))
      }`;
      const payload2 = '{"msg":"crash"}';
      const digest2 = `blake3:${
        bytesToHex(blake3(TEXT_ENCODER.encode(payload2), { dkLen: 32 }))
      }`;

      store.commitWave({
        eventId: "stage-both",
        actorDid: ALICE,
        timeSec: 1000,
        partition: { kind: "space" },
        deltas: [],
        stagedOutboxIntents: [
          {
            outboxId: "ob-ok",
            stagedAtSeq: 1,
            sinkName: "https",
            destination: "https://sink.example/1",
            valueDigest: digest1,
            payloadText: payload1,
            idempotencyKey: "k-1",
            payloadConfId: expiryConf,
            payloadIntegId: EMPTY_INTEG_ID,
            consumedGrantId: "g-send",
          },
          {
            outboxId: "ob-crash",
            stagedAtSeq: 1,
            sinkName: "https",
            destination: "https://sink.example/2",
            valueDigest: digest2,
            payloadText: payload2,
            idempotencyKey: "k-2",
            payloadConfId: expiryConf,
            payloadIntegId: EMPTY_INTEG_ID,
          },
        ],
      });

      const dispatcher = new OutboxDispatcher({
        store,
        securityPlane: sec,
        confInterner,
      });

      // Expired timestamp refuses dispatch before touching transport.
      const sentCalls: string[] = [];
      const expiredReport = await dispatcher.dispatchPending({
        actorDid: ALICE,
        nowSec: 1600,
        transport: (intent) => {
          sentCalls.push(intent.outboxId);
        },
      });
      expect(sentCalls).toHaveLength(0);
      expect(expiredReport.refused).toHaveLength(2);

      // Fence ob-crash as ambiguous after simulated mid-send crash.
      const fenceRes = dispatcher.fenceAmbiguousInFlight(
        "ob-crash",
        ALICE,
        1100,
      );
      expect(fenceRes.committedSeq).toBe(2);

      // Dispatch ob-ok validly at nowSec = 1200; ob-crash is already retired as fenced-ambiguous.
      const okReport = await dispatcher.dispatchPending({
        actorDid: ALICE,
        nowSec: 1200,
        transport: (intent) => {
          sentCalls.push(intent.outboxId);
        },
      });
      expect(okReport.sentOutboxIds).toEqual(["ob-ok"]);
      expect(sentCalls).toEqual(["ob-ok"]);
      expect(store.pendingOutboxIntents()).toHaveLength(0);
      expect(store.egressOutcomes()).toEqual([
        {
          outboxId: "ob-crash",
          stagedAtSeq: 1,
          recordedAtSeq: 2,
          status: "fenced-ambiguous",
          destination: "https://sink.example/2",
          valueDigest: digest2,
        },
        {
          outboxId: "ob-ok",
          stagedAtSeq: 1,
          recordedAtSeq: 3,
          status: "sent",
          destination: "https://sink.example/1",
          valueDigest: digest1,
        },
      ]);
    });

    it("enforces 2f + 1 witness quorum and readOnlyRecoveryFence until suffix confirmation", async () => {
      const sec = new SpaceSecurityPlane();
      sec.grantAcl(ALICE, "writer");

      const keys = new Map<string, Uint8Array>([
        ["w1", new Uint8Array(32).fill(1)],
        ["w2", new Uint8Array(32).fill(2)],
        ["w3", new Uint8Array(32).fill(3)],
      ]);
      const fence = new WitnessQuorumFence({
        spaceDid: SPACE_DID,
        f: 1,
        trustedWitnessIds: ["w1", "w2", "w3"],
        witnessKeys: keys,
        initialRecoveryFence: true,
      });
      expect(fence.quorumThreshold).toBe(3);
      expect(fence.readOnlyRecoveryFence).toBe(true);

      const dispatcher = new OutboxDispatcher({
        store,
        securityPlane: sec,
        confInterner,
        witnessFence: fence,
      });

      await expect(
        dispatcher.dispatchPending({
          actorDid: ALICE,
          nowSec: 100,
          transport: () => {},
        }),
      ).rejects.toThrow(RecoveryFenceError);

      const mmrRoot = store.currentMmrRootHex();
      const att1 = signWitnessAttestation(
        "w1",
        SPACE_DID,
        0,
        mmrRoot,
        keys.get("w1"),
      );
      const att2 = signWitnessAttestation(
        "w2",
        SPACE_DID,
        0,
        mmrRoot,
        keys.get("w2"),
      );
      const att3 = signWitnessAttestation(
        "w3",
        SPACE_DID,
        0,
        mmrRoot,
        keys.get("w3"),
      );

      // 2 of 3 (even with duplicate w1) fails 2f + 1 quorum.
      expect(() => fence.confirmRecoverySuffix(0, mmrRoot, [att1, att2, att1]))
        .toThrow(WitnessQuorumError);
      expect(fence.readOnlyRecoveryFence).toBe(true);

      // 3 distinct trusted attestations lift the recovery fence.
      fence.confirmRecoverySuffix(0, mmrRoot, [att1, att2, att3]);
      expect(fence.readOnlyRecoveryFence).toBe(false);
      fence.finalizeHighConsequenceCommit(0, mmrRoot, [att1, att2, att3]);
    });

    it("fails closed on omitted witnessKeys, missing per-witness MAC keys, unkeyed signing, and cross-witness signature replay", () => {
      const mmrRoot = store.currentMmrRootHex();
      const sharedKey = new Uint8Array(32).fill(0x42);

      // Signing without a 32-byte key throws WitnessQuorumError instead of falling back to unkeyed BLAKE3.
      expect(() => signWitnessAttestation("w1", SPACE_DID, 0, mmrRoot)).toThrow(
        WitnessQuorumError,
      );

      const att1 = signWitnessAttestation(
        "w1",
        SPACE_DID,
        0,
        mmrRoot,
        sharedKey,
      );
      const att2 = signWitnessAttestation(
        "w2",
        SPACE_DID,
        0,
        mmrRoot,
        sharedKey,
      );
      const att3 = signWitnessAttestation(
        "w3",
        SPACE_DID,
        0,
        mmrRoot,
        sharedKey,
      );

      // 1. Omitted `witnessKeys` fails closed.
      const keylessFence = new WitnessQuorumFence({
        spaceDid: SPACE_DID,
        f: 1,
        trustedWitnessIds: ["w1", "w2", "w3"],
        initialRecoveryFence: true,
      });
      expect(() =>
        keylessFence.confirmRecoverySuffix(0, mmrRoot, [att1, att2, att3])
      ).toThrow(WitnessQuorumError);
      expect(keylessFence.readOnlyRecoveryFence).toBe(true);

      // 2. Missing key entry for `w3` leaves validCount = 2 < 3 and fails closed.
      const partialKeyFence = new WitnessQuorumFence({
        spaceDid: SPACE_DID,
        f: 1,
        trustedWitnessIds: ["w1", "w2", "w3"],
        witnessKeys: new Map([
          ["w1", sharedKey],
          ["w2", sharedKey],
        ]),
        initialRecoveryFence: true,
      });
      expect(() =>
        partialKeyFence.confirmRecoverySuffix(0, mmrRoot, [att1, att2, att3])
      ).toThrow(WitnessQuorumError);
      expect(partialKeyFence.readOnlyRecoveryFence).toBe(true);

      // 3. Replaying `att1.signatureHex` under `witnessId: "w3"` fails even when keys match,
      // because `witnessId` is bound into the authenticated MAC payload.
      const fullKeyFence = new WitnessQuorumFence({
        spaceDid: SPACE_DID,
        f: 1,
        trustedWitnessIds: ["w1", "w2", "w3"],
        witnessKeys: new Map([
          ["w1", sharedKey],
          ["w2", sharedKey],
          ["w3", sharedKey],
        ]),
        initialRecoveryFence: true,
      });
      const replayedAsW3 = { ...att1, witnessId: "w3" };
      expect(() =>
        fullKeyFence.confirmRecoverySuffix(0, mmrRoot, [
          att1,
          att2,
          replayedAsW3,
        ])
      ).toThrow(WitnessQuorumError);
      expect(fullKeyFence.readOnlyRecoveryFence).toBe(true);
    });
  });

  describe("TimelineBranchOverlay, applyUserUndo, and §8.12.10 PITR recovery", () => {
    it("isolates branch policy ratchets and writeAuthBindings from main while sharing live space.sec", () => {
      const sec = new SpaceSecurityPlane();
      sec.grantAcl(ALICE, "writer");
      sec.grantAcl(BOB, "writer");

      const ratchet = new DeclaredPolicyRatchet(confInterner, integTable);
      const mainAuth: WriteAuthBindings = new Map([[
        1,
        new Set([ALICE, BOB]),
      ]]);
      const mainPolicies = new Map([[
        1,
        { declaredConfId: PUBLIC_CONF_ID, declaredIntegId: EMPTY_INTEG_ID },
      ]]);

      const branch = forkBranch(
        store,
        ratchet,
        confInterner,
        integTable,
        mainAuth,
        sec,
        mainPolicies,
      );
      expect(branch.sinkPolicy).toBe("quarantine");

      // Tighten policy and narrow WriteAuthBindings on branch only.
      const aliceConf = confInterner.intern([cfcAtom.user(ALICE)]);
      branch.tightenDeclaredPolicy(1, aliceConf, EMPTY_INTEG_ID);
      branch.setWriteAuthorizedPrincipals(1, [ALICE]);

      expect(branch.getDeclaredPolicy(1)?.declaredConfId).toBe(aliceConf);
      expect(mainPolicies.get(1)?.declaredConfId).toBe(PUBLIC_CONF_ID);
      expect(mainAuth.get(1)?.has(BOB)).toBe(true);
      expect(branch.canWriteOnBranch(BOB, 1)).toBe(false);
      expect(branch.canWriteOnBranch(ALICE, 1)).toBe(true);

      // Stage a branch tuple; parentStore remains untouched before mergeToMain.
      branch.applyBranchWave({
        eventId: "br-1",
        actorDid: ALICE,
        timeSec: 500,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeLabeledTuple({
            relationId: 1,
            primaryKey: "k-branch",
            seq: 1,
            value: "rehearsal",
          }),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });
      expect(branch.getTuple(1, "k-branch")?.values[1]).toBe("rehearsal");
      expect(store.getTuple(1, "k-branch")).toBeUndefined();

      // Revoking ALICE in branch-global space.sec immediately blocks branch merge.
      sec.revokeAcl(ALICE, "writer");
      expect(() =>
        branch.mergeToMain({
          actorDid: ALICE,
          timeSec: 501,
          eventId: "merge-fail",
        })
      ).toThrow();

      sec.grantAcl(ALICE, "writer");
      branch.mergeToMain({
        actorDid: ALICE,
        timeSec: 502,
        eventId: "merge-ok",
      });
      expect(store.getTuple(1, "k-branch")?.values[1]).toBe("rehearsal");
      expect(mainPolicies.get(1)?.declaredConfId).toBe(aliceConf);
      expect(mainAuth.get(1)?.has(BOB)).toBe(false);
    });

    it("strips foreign valueBound/provenance on applyUserUndo, checks CAS and CounterDelta, and leaves space.sec untouched", () => {
      const sec = new SpaceSecurityPlane();
      sec.grantAcl(ALICE, "writer");
      const secSeqBefore = sec.headSecSeq;

      const certifiedAtom = {
        type: CFC_ATOM_TYPE.PolicyCertified,
        policy: "hereditary-v1",
      };
      const foreignValueAtom = cfcAtom.caveatScreened({
        kind: "injection",
        source: "https://alice.example",
        stage: "value",
        detector: { name: "det-1" },
        verdict: "pass",
      });
      const foreignProvAtom = {
        type: CFC_ATOM_TYPE.Origin,
        source: "https://alice.example/doc",
      };
      const origIntegId = integTable.internAtoms([
        certifiedAtom,
        foreignValueAtom,
        foreignProvAtom,
      ]);

      // Seq 1: Alice inserts v1 with hereditary + valueBound + provenance.
      store.commitWave({
        eventId: "w1",
        actorDid: ALICE,
        timeSec: 100,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeLabeledTuple({
            relationId: 1,
            primaryKey: "doc-1",
            seq: 1,
            value: "v1",
            slotIntegId: origIntegId,
            headerIntegId: origIntegId,
          }),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });

      // Seq 2: Bob overwrites doc-1 to v2.
      store.commitWave({
        eventId: "w2",
        actorDid: BOB,
        timeSec: 101,
        partition: { kind: "space" },
        deltas: [{
          relationId: 1,
          tuple: makeLabeledTuple({
            relationId: 1,
            primaryKey: "doc-1",
            seq: 2,
            value: "v2",
          }),
          weight: 1,
        }],
        stagedOutboxIntents: [],
      });

      // CAS mismatch refuses undo.
      const undoPcConf = confInterner.intern([cfcAtom.user(BOB)]);
      const freshShapeConf = confInterner.intern([cfcAtom.space(SPACE_DID)]);
      expect(() =>
        applyUserUndo({
          store,
          integTable,
          confInterner,
          actorDid: BOB,
          relationId: 1,
          primaryKey: "doc-1",
          targetUndoSeq: 2,
          undoGesturePcConfId: undoPcConf,
          freshShapeConfId: freshShapeConf,
          timeSec: 102,
          eventId: "undo-bad-cas",
          expectedCurrentValues: ["doc-1", "stale-v"],
        })
      ).toThrow(UndoCasMismatchError);

      // Valid CAS + CounterDelta undo restores "v1" at seq 3 with stripped foreign provenance.
      const counterState = new Map<ConfClassId, number>([[PUBLIC_CONF_ID, 5]]);
      const undoRes = applyUserUndo({
        store,
        integTable,
        confInterner,
        actorDid: BOB,
        relationId: 1,
        primaryKey: "doc-1",
        targetUndoSeq: 2,
        undoGesturePcConfId: undoPcConf,
        freshShapeConfId: freshShapeConf,
        timeSec: 103,
        eventId: "undo-ok",
        expectedCurrentValues: ["doc-1", "v2"],
        counterState,
        counterDelta: new Map([[PUBLIC_CONF_ID, 2]]),
      });

      expect(undoRes.committedSeq).toBe(3);
      expect(counterState.get(PUBLIC_CONF_ID)).toBe(3);
      expect(sec.headSecSeq).toBe(secSeqBefore);

      const restored = store.getTuple(1, "doc-1")!;
      expect(restored.values[1]).toBe("v1");
      expect(restored.slots[1].confId).toBe(undoPcConf);

      const restoredSlotInteg = restored.slots[1].integId;
      expect(integTable.hereditaryAtomsOf(restoredSlotInteg)).toEqual([
        certifiedAtom,
      ]);
      expect(integTable.provenanceAtomsOf(restoredSlotInteg)).toEqual([]);
      const vbAtoms = integTable.valueBoundAtomsOf(restoredSlotInteg);
      expect(vbAtoms).toHaveLength(1);
      expect((vbAtoms[0] as { type?: unknown }).type).toBe(
        CFC_ATOM_TYPE.TransformedBy,
      );

      // Deleting at seq 4 then undoing seq 4 mints freshShapeConf on re-creation.
      store.commitWave({
        eventId: "w4-del",
        actorDid: BOB,
        timeSec: 104,
        partition: { kind: "space" },
        deltas: [{ relationId: 1, tuple: restored, weight: -1 }],
        stagedOutboxIntents: [],
      });
      applyUserUndo({
        store,
        integTable,
        confInterner,
        actorDid: ALICE,
        relationId: 1,
        primaryKey: "doc-1",
        targetUndoSeq: 4,
        undoGesturePcConfId: PUBLIC_CONF_ID,
        freshShapeConfId: freshShapeConf,
        timeSec: 105,
        eventId: "undo-recreate",
      });
      expect(store.getTuple(1, "doc-1")?.header.shapeConfId).toBe(
        freshShapeConf,
      );
    });

    it("executes §8.12.10 PITR RecoveryCommit preserving original evidence, filtering expired rows, and refusing tightened-floor violations atomically", () => {
      const sec = new SpaceSecurityPlane();
      sec.grantAcl(OWNER, "owner");
      sec.grantAcl(ALICE, "writer");

      const writerInteg = integTable.internAtoms([
        { type: CFC_ATOM_TYPE.PolicyCertified, policy: "v1" },
        {
          type: CFC_ATOM_TYPE.Origin,
          source: "https://alice.example/original",
        },
      ]);
      const branchConf = confInterner.intern([cfcAtom.space(SPACE_DID)]);

      // Seq 1: valid durable row + expiring row (expires at 500).
      store.commitWave({
        eventId: "pitr-1",
        actorDid: ALICE,
        timeSec: 100,
        partition: { kind: "space" },
        deltas: [
          {
            relationId: 1,
            tuple: makeLabeledTuple({
              relationId: 1,
              primaryKey: "keep-me",
              seq: 1,
              value: "authentic-data",
              slotIntegId: writerInteg,
              headerIntegId: writerInteg,
              issuerDid: ALICE,
              writerPlanHash: "blake3:plan-alice",
            }),
            weight: 1,
          },
          {
            relationId: 1,
            tuple: makeLabeledTuple({
              relationId: 1,
              primaryKey: "expired-row",
              seq: 1,
              value: "ephemeral",
              expiryEpochSec: 500,
            }),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });

      // Seq 2: overwrite keep-me and insert later-row.
      store.commitWave({
        eventId: "pitr-2",
        actorDid: BOB,
        timeSec: 200,
        partition: { kind: "space" },
        deltas: [
          {
            relationId: 1,
            tuple: makeLabeledTuple({
              relationId: 1,
              primaryKey: "keep-me",
              seq: 2,
              value: "corrupted-later",
            }),
            weight: 1,
          },
          {
            relationId: 1,
            tuple: makeLabeledTuple({
              relationId: 1,
              primaryKey: "later-row",
              seq: 2,
              value: "should-disappear",
            }),
            weight: 1,
          },
        ],
        stagedOutboxIntents: [],
      });

      // Non-owner recovery is refused.
      expect(() =>
        applyOwnerSpaceRecovery({
          store,
          securityPlane: sec,
          confInterner,
          integTable,
          ownerDid: ALICE,
          targetSeq: 1,
          restoreTimeSec: 600,
          eventId: "rec-unauth",
        })
      ).toThrow(UnauthorizedRecoveryError);

      // Tightened requiredIntegFloor that keep-me fails refuses the entire restore atomically.
      const tightenedSchema = makeSchema(1, 1, [
        { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
        {
          slotId: 1,
          fieldUid: 2,
          name: "value",
          kind: "utf8",
          nullable: false,
          requiredIntegFloor: ["never-satisfied-floor"],
        },
      ]);
      expect(() =>
        applyOwnerSpaceRecovery({
          store,
          securityPlane: sec,
          confInterner,
          integTable,
          ownerDid: OWNER,
          targetSeq: 1,
          restoreTimeSec: 600,
          eventId: "rec-floor-fail",
          schemaOverrides: new Map([[1, tightenedSchema]]),
        })
      ).toThrow(RecoveryFloorViolationError);
      // State must remain unchanged at seq 2 after atomic refusal.
      expect(store.headSeq()).toBe(2);
      expect(store.getTuple(1, "keep-me")?.values[1]).toBe("corrupted-later");

      // Revoking ALICE in space.sec stays untouched by PITR recovery.
      sec.revokeAcl(ALICE, "writer");
      const secSeqBefore = sec.headSecSeq;

      const recRes = applyOwnerSpaceRecovery({
        store,
        securityPlane: sec,
        confInterner,
        integTable,
        ownerDid: OWNER,
        targetSeq: 1,
        restoreTimeSec: 600,
        eventId: "rec-ok",
        currentBranchDeclaredConfId: branchConf,
      });

      expect(recRes.committedSeq).toBe(3);
      expect(sec.headSecSeq).toBe(secSeqBefore);
      expect(sec.isAuthorizedNow(ALICE, "writer")).toBe(false);
      expect(store.getTuple(1, "expired-row")).toBeUndefined();
      expect(store.getTuple(1, "later-row")).toBeUndefined();

      const restored = store.getTuple(1, "keep-me")!;
      expect(restored.values[1]).toBe("authentic-data");
      expect(restored.header.declaredConfId).toBe(branchConf);
      expect(restored.slots[1].confId).toBe(branchConf);
      expect(restored.slots[1].integId).toBe(writerInteg);
      expect(restored.issuerDid).toBe(ALICE);
      expect(restored.writerPlanHash).toBe("blake3:plan-alice");
    });
  });

  describe("SchemaEvolutionEngine", () => {
    it("enforces non-reused fieldUid lineage, pieceCodeEpoch readBasis fencing, floor-laundering prevention, micro-batches, and verb variance", () => {
      const evo = new SchemaEvolutionEngine(1);
      const schemaV1 = makeSchema(1, 1, [
        { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
        {
          slotId: 1,
          fieldUid: 2,
          name: "title",
          kind: "utf8",
          nullable: false,
        },
        {
          slotId: 2,
          fieldUid: 3,
          name: "legacy",
          kind: "utf8",
          nullable: true,
        },
      ]);
      evo.registerInitialSchema(schemaV1);

      // Evolve v1 -> v2: rename `title` -> `headline` (same fieldUid=2), drop `legacy` (fieldUid=3).
      const schemaV2 = makeSchema(1, 2, [
        { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
        {
          slotId: 1,
          fieldUid: 2,
          name: "headline",
          kind: "utf8",
          nullable: false,
        },
      ]);
      evo.evolveSchema(schemaV1, schemaV2);
      expect(evo.retiredFieldUidsFor(1).has(3)).toBe(true);

      // Reusing retired fieldUid=3 is refused permanently.
      const badReuse = makeSchema(1, 3, [
        { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
        {
          slotId: 1,
          fieldUid: 3,
          name: "recycled",
          kind: "utf8",
          nullable: true,
        },
      ]);
      expect(() => evo.evolveSchema(schemaV2, badReuse)).toThrow(
        FieldUidReuseError,
      );

      // Seed 5 pre-upgrade descriptorId=1 tuples and advance pieceCodeEpoch to 2.
      for (let i = 1; i <= 5; i++) {
        store.commitWave({
          eventId: `v1-row-${i}`,
          actorDid: ALICE,
          timeSec: 100 + i,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            tuple: makeLabeledTuple({
              relationId: 1,
              descriptorId: 1,
              primaryKey: `r-${i}`,
              seq: i,
              value: `title-${i}`,
            }),
            weight: 1,
          }],
          stagedOutboxIntents: [],
        });
      }
      evo.advancePieceCodeEpoch(2);
      expect(() => evo.assertReadBasis(1)).toThrow(ReadBasisStaleEpochError);

      // Tightening requiredIntegFloor on v2 prevents migrating unverified v1 rows.
      const strictV2 = makeSchema(1, 2, [
        { slotId: 0, fieldUid: 1, name: "id", kind: "utf8", nullable: false },
        {
          slotId: 1,
          fieldUid: 2,
          name: "headline",
          kind: "utf8",
          nullable: false,
          requiredIntegFloor: ["trusted-v2"],
        },
      ]);
      expect(() =>
        evo.migrateBatchCommit(store, schemaV1, strictV2, integTable, {
          pieceCodeEpoch: 2,
          batchSize: 2,
          actorDid: OWNER,
          timeSec: 200,
        })
      ).toThrow(IntegrityFloorLaunderingError);

      // Valid micro-batch migration upgrades at most batchSize=2 rows per wave.
      let cursor: string | undefined;
      const batchCounts: number[] = [];
      let done = false;
      while (!done) {
        const res = evo.migrateBatchCommit(
          store,
          schemaV1,
          schemaV2,
          integTable,
          {
            pieceCodeEpoch: 2,
            batchSize: 2,
            afterPrimaryKey: cursor,
            actorDid: OWNER,
            timeSec: 201,
            counters: createWorkCounters(),
          },
        );
        if (res.migratedCount > 0) {
          batchCounts.push(res.migratedCount);
        }
        cursor = res.nextCursorPrimaryKey;
        done = res.done;
      }
      expect(batchCounts).toEqual([2, 2, 1]);
      for (const row of store.scanRelation(1)) {
        expect(row.descriptorId).toBe(2);
      }

      // Contravariant input / covariant output verb evolution checks.
      const aliceConf = confInterner.intern([cfcAtom.user(ALICE)]);
      const canFlow = (s: ConfClassId, d: ConfClassId) =>
        confInterner.canFlowStructural(s, d);

      const oldVerb: VerbSignature = {
        verbName: "publish",
        inputTypes: [{ baseType: "utf8", nullable: false, confId: aliceConf }],
        outputType: { baseType: "utf8", nullable: false, confId: aliceConf },
      };
      // Safe evolution: widen input (nullable: true) and narrow output (confId: PUBLIC).
      const safeVerb: VerbSignature = {
        verbName: "publish",
        inputTypes: [{ baseType: "utf8", nullable: true, confId: aliceConf }],
        outputType: {
          baseType: "utf8",
          nullable: false,
          confId: PUBLIC_CONF_ID,
        },
      };
      expect(
        evo.checkVerbEvolution(oldVerb, safeVerb, 1, 2, canFlow).compatible,
      ).toBe(true);

      // Breaking evolution: narrow input (confId: PUBLIC) & widen output (nullable: true).
      const breakingVerb: VerbSignature = {
        verbName: "publish",
        inputTypes: [{
          baseType: "utf8",
          nullable: false,
          confId: PUBLIC_CONF_ID,
        }],
        outputType: { baseType: "utf8", nullable: true, confId: aliceConf },
      };
      const refused = evo.checkVerbEvolution(
        oldVerb,
        breakingVerb,
        1,
        2,
        canFlow,
      );
      expect(refused.compatible).toBe(false);
      expect(refused.breakingChanges).toHaveLength(2);

      const certs: ScopedBreakCertificate[] = [
        {
          verbName: "publish",
          breakKind: "input-narrowing",
          fromEpoch: 1,
          toEpoch: 2,
          issuedBy: OWNER,
        },
        {
          verbName: "publish",
          breakKind: "output-widening",
          fromEpoch: 1,
          toEpoch: 2,
          issuedBy: OWNER,
        },
      ];
      const certified = evo.checkVerbEvolution(
        oldVerb,
        breakingVerb,
        1,
        2,
        canFlow,
        certs,
      );
      expect(certified.compatible).toBe(true);
      expect(certified.usedCertificates).toHaveLength(2);
    });
  });
});
