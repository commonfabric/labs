import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE, cfcAtom } from "@commonfabric/api/cfc";

import {
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../../src/cfc/mod.ts";
import {
  InMemoryTupleStore,
  MemberSnapshotVault,
  StatementUniverseManager,
} from "../../src/ivm/mod.ts";
import type { CapabilityRef, RelationSchema } from "../../src/types.ts";

const ALICE = "did:key:z6MkAlice";
const BOB = "did:key:z6MkBob";
const CAROL = "did:key:z6MkCarol";
const SPACE_HOME = "did:key:z6MkHomeSpace";
const SPACE_FOREIGN = "did:key:z6MkForeignSpace";

function makeOwnedSchema(
  overrides: Partial<RelationSchema> = {},
): RelationSchema {
  return {
    relationId: 1,
    descriptorId: 1,
    name: "posts",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      {
        slotId: 0,
        fieldUid: 1,
        name: "id",
        kind: "utf8",
        nullable: false,
      },
      {
        slotId: 1,
        fieldUid: 2,
        name: "title",
        kind: "utf8",
        nullable: false,
      },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE],
    ...overrides,
  };
}

function makeStatementSchema(
  overrides: Partial<RelationSchema> = {},
): RelationSchema {
  return {
    relationId: 2,
    descriptorId: 1,
    name: "notes",
    tableKind: "statement",
    primaryKeyFieldUids: [1],
    columns: [
      {
        slotId: 0,
        fieldUid: 1,
        name: "subject",
        kind: "cap",
        nullable: false,
      },
      {
        slotId: 1,
        fieldUid: 2,
        name: "target",
        kind: "cap",
        nullable: false,
      },
      {
        slotId: 2,
        fieldUid: 3,
        name: "payload",
        kind: "utf8",
        nullable: false,
      },
      {
        slotId: 3,
        fieldUid: 4,
        name: "statementId",
        kind: "utf8",
        nullable: false,
      },
      {
        slotId: 4,
        fieldUid: 5,
        name: "issuerDid",
        kind: "utf8",
        nullable: false,
      },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [],
    ...overrides,
  };
}

function actor(principal: string, nowSec = 1000) {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

function cap(
  handleId: string,
  targetSpaceDid = SPACE_HOME,
  linkConfId = PUBLIC_CONF_ID,
  linkIntegId = EMPTY_INTEG_ID,
): CapabilityRef {
  return {
    kind: "cap",
    right: "read",
    handleId,
    targetSpaceDid,
    linkConfId,
    linkIntegId,
  };
}

describe("statements", () => {
  describe("StatementUniverseManager", () => {
    it("enforces writeAuthorizedPrincipals and named capability universe bounds on owned relations", () => {
      const store = new InMemoryTupleStore(SPACE_HOME);
      const cfc = new SplitCfcEngine();
      const mgr = new StatementUniverseManager(store, cfc);
      const schema = makeOwnedSchema({ writeAuthorizedPrincipals: [ALICE] });
      mgr.registerUniverse({
        universeId: "u:main",
        spaceDid: SPACE_HOME,
        relationIds: [1],
      });
      mgr.registerRelation("u:main", schema);

      const ok = mgr.writeRelation({
        universeId: "u:main",
        relationId: 1,
        primaryKey: "post:1",
        values: ["post:1", "Hello"],
        actorContext: actor(ALICE),
      });
      expect(ok.permitted).toBe(true);
      expect(store.headSeq()).toBe(1);

      const refused = mgr.writeRelation({
        universeId: "u:main",
        relationId: 1,
        primaryKey: "post:2",
        values: ["post:2", "Blocked"],
        actorContext: actor(BOB),
      });
      expect(refused.permitted).toBe(false);
      expect(store.headSeq()).toBe(1);

      expect(() =>
        mgr.writeRelation({
          universeId: "u:ambient",
          relationId: 1,
          primaryKey: "post:3",
          values: ["post:3", "NoUniverse"],
          actorContext: actor(ALICE),
        })
      ).toThrow();
    });

    it("stores multi-issuer statements independently and leaves other issuers intact on retraction", () => {
      const store = new InMemoryTupleStore(SPACE_HOME);
      const cfc = new SplitCfcEngine();
      const mgr = new StatementUniverseManager(store, cfc);
      const stmtSchema = makeStatementSchema();
      mgr.registerUniverse({
        universeId: "u:notes",
        spaceDid: SPACE_HOME,
        relationIds: [2],
      });
      mgr.registerAspect({
        relationId: 2,
        aspectName: "note",
        universeId: "u:notes",
        schema: stmtSchema,
      });

      const subj = cap("item:1");
      const tgt = cap("item:1");

      const rAlice = mgr.commitStatement({
        universeId: "u:notes",
        relationId: 2,
        subject: subj,
        target: tgt,
        issuerDid: ALICE,
        statementId: "s1",
        payload: "Alice endorsement",
        actorContext: actor(ALICE),
        writerPlanHash: "blake3:planA",
      });
      const rBob = mgr.commitStatement({
        universeId: "u:notes",
        relationId: 2,
        subject: subj,
        target: tgt,
        issuerDid: BOB,
        statementId: "s1",
        payload: "Bob endorsement",
        actorContext: actor(BOB),
        writerPlanHash: "blake3:planB",
      });
      expect(rAlice.permitted).toBe(true);
      expect(rBob.permitted).toBe(true);

      const impersonate = mgr.retractStatement({
        universeId: "u:notes",
        relationId: 2,
        subjectHandleId: "item:1",
        targetHandleId: "item:1",
        issuerDid: ALICE,
        statementId: "s1",
        actorContext: actor(BOB),
      });
      expect(impersonate.permitted).toBe(false);

      const retractAlice = mgr.retractStatement({
        universeId: "u:notes",
        relationId: 2,
        subjectHandleId: "item:1",
        targetHandleId: "item:1",
        issuerDid: ALICE,
        statementId: "s1",
        actorContext: actor(ALICE),
      });
      expect(retractAlice.permitted).toBe(true);
      if (retractAlice.permitted) {
        expect(retractAlice.retracted).toBe(true);
      }

      const res = mgr.queryStatements({
        queryId: "q:after-retract",
        universeId: "u:notes",
        relationId: 2,
        targetHandleId: "item:1",
        actorContext: actor(CAROL),
      });
      expect(res.status).toBe("ok");
      expect(res.items.map((i) => i.issuerDid)).toEqual([BOB]);
      expect(res.items.map((i) => i.value)).toEqual(["Bob endorsement"]);
    });

    it("includes §8.2.4 reference taint and routes existence-confidential statements to userSeq without advancing headSeq()", () => {
      const store = new InMemoryTupleStore(SPACE_HOME);
      const cfc = new SplitCfcEngine();
      const mgr = new StatementUniverseManager(store, cfc);
      const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);
      const pcConf = cfc.confInterner.intern([cfcAtom.expires(2000)]);

      mgr.registerUniverse({
        universeId: "u:notes",
        spaceDid: SPACE_HOME,
        relationIds: [2],
      });
      mgr.registerAspect({
        relationId: 2,
        aspectName: "note",
        universeId: "u:notes",
        schema: makeStatementSchema({
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
        }),
      });

      const commitRes = mgr.commitStatement({
        universeId: "u:notes",
        relationId: 2,
        subject: cap("alice:self", SPACE_HOME, aliceConf),
        target: cap("post:1", SPACE_HOME, PUBLIC_CONF_ID),
        issuerDid: ALICE,
        statementId: "priv-1",
        payload: "Secret note",
        pcConfId: pcConf,
        actorContext: actor(ALICE),
        writerPlanHash: "blake3:privPlan",
      });
      expect(commitRes.permitted).toBe(true);
      if (commitRes.permitted) {
        const expectedExist = cfc.confInterner.joinConf(pcConf, aliceConf);
        expect(commitRes.existenceConfId).toBe(expectedExist);
        expect(commitRes.tuple.header.shapeConfId).toBe(expectedExist);
        expect(commitRes.partition).toEqual({ kind: "user", ownerDid: ALICE });
      }
      expect(store.headSeq()).toBe(0);
      expect(store.userHeadSeq(ALICE)).toBe(1);

      // Shared-universe fail-mode query for Bob sees zero private rows and never fails.
      const bobShared = mgr.queryStatements({
        queryId: "q:bob-shared",
        universeId: "u:notes",
        relationId: 2,
        rowMode: "fail",
        actorContext: actor(BOB),
      });
      expect(bobShared.status).toBe("ok");
      expect(bobShared.items).toEqual([]);
    });

    it("gates cross-space notices by existence flow and rate-bounds per (issuer, targetSpace)", () => {
      const store = new InMemoryTupleStore(SPACE_HOME);
      const cfc = new SplitCfcEngine();
      const mgr = new StatementUniverseManager(store, cfc);
      const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);

      mgr.registerUniverse({
        universeId: "u:cross",
        spaceDid: SPACE_HOME,
        relationIds: [2],
      });
      mgr.registerAspect({
        relationId: 2,
        aspectName: "backlink",
        universeId: "u:cross",
        schema: makeStatementSchema({
          announcedAcrossSpaces: true,
          sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
        }),
        targetSpaceReaderCeilingConfId: PUBLIC_CONF_ID,
        maxNoticesPerWindow: 2,
        noticeWindowSec: 60,
      });

      // Existence-confidential foreign link emits zero cross-space notices.
      const privForeign = mgr.commitStatement({
        universeId: "u:cross",
        relationId: 2,
        subject: cap("doc:a", SPACE_HOME, aliceConf),
        target: cap("doc:remote", SPACE_FOREIGN),
        issuerDid: ALICE,
        statementId: "priv-link",
        payload: "private backlink",
        actorContext: actor(ALICE, 1000),
        writerPlanHash: "blake3:p1",
      });
      expect(privForeign.permitted).toBe(true);
      if (privForeign.permitted) {
        expect(privForeign.notice).toBeUndefined();
      }
      expect(mgr.noticesForTargetSpace(SPACE_FOREIGN)).toHaveLength(0);

      // Public foreign links emit up to maxNoticesPerWindow (2) per window.
      const n1 = mgr.commitStatement({
        universeId: "u:cross",
        relationId: 2,
        subject: cap("doc:p1"),
        target: cap("doc:remote", SPACE_FOREIGN),
        issuerDid: ALICE,
        statementId: "pub-1",
        payload: "link 1",
        actorContext: actor(ALICE, 1005),
        writerPlanHash: "blake3:p2",
      });
      const n2 = mgr.commitStatement({
        universeId: "u:cross",
        relationId: 2,
        subject: cap("doc:p2"),
        target: cap("doc:remote", SPACE_FOREIGN),
        issuerDid: ALICE,
        statementId: "pub-2",
        payload: "link 2",
        actorContext: actor(ALICE, 1010),
        writerPlanHash: "blake3:p2",
      });
      const n3 = mgr.commitStatement({
        universeId: "u:cross",
        relationId: 2,
        subject: cap("doc:p3"),
        target: cap("doc:remote", SPACE_FOREIGN),
        issuerDid: ALICE,
        statementId: "pub-3",
        payload: "link 3",
        actorContext: actor(ALICE, 1020),
        writerPlanHash: "blake3:p2",
      });
      if (n1.permitted && n2.permitted && n3.permitted) {
        expect(n1.notice).toBeDefined();
        expect(n1.rateLimited).toBe(false);
        expect(n2.notice).toBeDefined();
        expect(n2.rateLimited).toBe(false);
        expect(n3.notice).toBeUndefined();
        expect(n3.rateLimited).toBe(true);
      }
      expect(mgr.noticesForTargetSpace(SPACE_FOREIGN)).toHaveLength(2);
    });

    it("enforces the CFC §8.17 Alice vs. Bob truth table, AcceptScope, and base-column integrity", () => {
      const store = new InMemoryTupleStore(SPACE_HOME);
      const cfc = new SplitCfcEngine();
      const mgr = new StatementUniverseManager(store, cfc);
      const aliceConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);
      const baseInteg = cfc.integTable.internAtoms(["base-author-verified"]);
      const stmtInteg = cfc.integTable.internAtoms([
        { type: CFC_ATOM_TYPE.PolicyCertified, policy: "stmt-v1" },
      ]);

      // Test forbidden skipPolicy first, then audited skipPolicy on relation 3.
      mgr.registerUniverse({
        universeId: "u:truth",
        spaceDid: SPACE_HOME,
        relationIds: [2, 3],
      });
      mgr.registerAspect({
        relationId: 2,
        aspectName: "forbiddenNotes",
        universeId: "u:truth",
        schema: makeStatementSchema({
          relationId: 2,
          skipPolicy: "forbidden",
          sharedPartitionMaxExistenceConfId: aliceConf,
        }),
      });
      mgr.registerAspect({
        relationId: 3,
        aspectName: "auditedNotes",
        universeId: "u:truth",
        schema: makeStatementSchema({
          relationId: 3,
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: aliceConf,
        }),
      });

      const leftCap = cap("post:1", SPACE_HOME, PUBLIC_CONF_ID);
      for (const relId of [2, 3]) {
        mgr.commitStatement({
          universeId: "u:truth",
          relationId: relId,
          subject: cap("sub:bob"),
          target: leftCap,
          issuerDid: BOB,
          statementId: "shared-1",
          payload: "Public note",
          payloadIntegId: stmtInteg,
          actorContext: actor(BOB),
          writerPlanHash: "blake3:bob",
        });
        mgr.commitStatement({
          universeId: "u:truth",
          relationId: relId,
          subject: cap("sub:alice", SPACE_HOME, aliceConf),
          target: leftCap,
          issuerDid: ALICE,
          statementId: "alice-1",
          payload: "Alice private note",
          payloadIntegId: stmtInteg,
          actorContext: actor(ALICE),
          writerPlanHash: "blake3:alice",
        });
      }

      // 1. Fail mode: Alice sees both; Bob is refused.
      const aliceFail = mgr.queryStatements({
        queryId: "q:alice-fail",
        universeId: "u:truth",
        relationId: 2,
        rowMode: "fail",
        actorContext: actor(ALICE),
        leftContext: {
          rowConfId: PUBLIC_CONF_ID,
          cap: leftCap,
          baseIntegId: baseInteg,
        },
      });
      expect(aliceFail.status).toBe("ok");
      if (aliceFail.status === "ok") {
        expect(aliceFail.items).toHaveLength(2);
        // Base integrity stays untouched while aspect presence carries shapeConf.
        expect(aliceFail.baseIntegId).toBe(baseInteg);
        const aliceItem = aliceFail.items.find((i) => i.issuerDid === ALICE)!;
        expect(aliceItem.presenceConfId).toBe(aliceConf);
        expect(aliceItem.payloadIntegId).toBe(stmtInteg);
      }

      const bobFail = mgr.queryStatements({
        queryId: "q:bob-fail",
        universeId: "u:truth",
        relationId: 2,
        rowMode: "fail",
        actorContext: actor(BOB),
      });
      expect(bobFail.status).toBe("refused");

      // 2. Cleared mode under skipPolicy === "forbidden" refuses Bob.
      const bobForbiddenCleared = mgr.queryStatements({
        queryId: "q:bob-forbid",
        universeId: "u:truth",
        relationId: 2,
        rowMode: "cleared",
        actorContext: actor(BOB),
      });
      expect(bobForbiddenCleared.status).toBe("refused");
      if (bobForbiddenCleared.status === "refused") {
        expect(bobForbiddenCleared.reason).toBe("SKIP_POLICY_FORBIDDEN");
      }

      // 3. Cleared mode under skipPolicy === "audited" returns public rows + SkipAuditRecord.
      const bobAudited = mgr.queryStatements({
        queryId: "q:bob-audited",
        universeId: "u:truth",
        relationId: 3,
        rowMode: "cleared",
        actorContext: actor(BOB, 1234),
      });
      expect(bobAudited.status).toBe("ok");
      if (bobAudited.status === "ok") {
        expect(bobAudited.items.map((i) => i.value)).toEqual(["Public note"]);
        expect(bobAudited.skipAuditRecord).toEqual({
          queryId: "q:bob-audited",
          viewerPrincipal: BOB,
          skippedStrataCount: 1,
          timestampSec: 1234,
          relationId: 3,
        });
      }
      expect(mgr.skipAuditLog()).toHaveLength(1);

      // 4. AcceptScope filtering ("currentUser", "spaceOwner", "namedPrincipals").
      const acceptedCurrentUser = mgr.queryStatements({
        queryId: "q:accept-user",
        universeId: "u:truth",
        relationId: 3,
        accept: { scope: "currentUser", viewerPrincipal: ALICE },
        actorContext: actor(ALICE),
      });
      expect(acceptedCurrentUser.status).toBe("ok");
      if (acceptedCurrentUser.status === "ok") {
        expect(acceptedCurrentUser.items.map((i) => i.issuerDid)).toEqual([
          ALICE,
        ]);
      }

      const acceptedNamed = mgr.queryStatements({
        queryId: "q:accept-named",
        universeId: "u:truth",
        relationId: 3,
        accept: { scope: "namedPrincipals", namedPrincipals: new Set([BOB]) },
        actorContext: actor(ALICE),
      });
      expect(acceptedNamed.status).toBe("ok");
      if (acceptedNamed.status === "ok") {
        expect(acceptedNamed.items.map((i) => i.issuerDid)).toEqual([BOB]);
      }
    });
  });

  describe("MemberSnapshotVault", () => {
    it("resolves retained §8.17.6 MemberSnapshotHandle to frozen data across private reselection while live CapabilityRef reads live state", () => {
      const store = new InMemoryTupleStore(SPACE_HOME);
      const cfc = new SplitCfcEngine();
      const mgr = new StatementUniverseManager(store, cfc);
      const vault = new MemberSnapshotVault(cfc);

      const selectionConf = cfc.confInterner.intern([cfcAtom.user(ALICE)]);
      const membershipConf = PUBLIC_CONF_ID;
      const payloadInteg = cfc.integTable.internAtoms(["row-integ"]);

      mgr.registerUniverse({
        universeId: "u:docs",
        spaceDid: SPACE_HOME,
        relationIds: [1],
      });
      mgr.registerRelation("u:docs", makeOwnedSchema());

      mgr.writeRelation({
        universeId: "u:docs",
        relationId: 1,
        primaryKey: "doc:1",
        values: ["doc:1", "Original Title"],
        actorContext: actor(ALICE),
      });

      const snapshotHandle = vault.mintSnapshot({
        selectionConfId: selectionConf,
        membershipConfId: membershipConf,
        payloadConfId: PUBLIC_CONF_ID,
        payloadIntegId: payloadInteg,
        value: "Original Title",
      });
      const liveCap = cap("doc:1");

      // Private reselection updates the live row.
      mgr.writeRelation({
        universeId: "u:docs",
        relationId: 1,
        primaryKey: "doc:1",
        values: ["doc:1", "Updated After Reselection"],
        actorContext: actor(ALICE),
      });

      // Retained snapshot stays immutable and cannot be read by Bob without selection S.
      const bobSnap = vault.resolveSnapshot(snapshotHandle, actor(BOB));
      expect(bobSnap.status).toBe("refused");

      const aliceSnap = vault.resolveSnapshot<string>(
        snapshotHandle,
        actor(ALICE),
      );
      expect(aliceSnap.status).toBe("ok");
      if (aliceSnap.status === "ok") {
        expect(aliceSnap.value).toBe("Original Title");
        expect(aliceSnap.payloadIntegId).toBe(payloadInteg);
      }

      // Live capability resolves the updated target row.
      const liveRes = vault.resolveLiveCapability(
        liveCap,
        store,
        1,
        "doc:1",
        actor(ALICE),
      );
      expect(liveRes.status).toBe("ok");
      if (liveRes.status === "ok") {
        expect(liveRes.tuple.values[1]).toBe("Updated After Reselection");
      }
    });
  });
});
