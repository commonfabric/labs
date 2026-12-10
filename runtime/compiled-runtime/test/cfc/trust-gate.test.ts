/**
 * Differential and contract tests for `SplitCfcEngine`, §8.12.8 row-label
 * separation, `DeclaredPolicyRatchet`, Two-Stage `TrustGate` exchange, and
 * §8.9.1.2 / §8.10.2.1 checks against `@commonfabric/runner/cfc`.
 */

import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE, type CfcAtom, cfcAtom } from "@commonfabric/api/cfc";
import {
  buildCfcPolicySnapshot,
  buildCfcTrustConfig,
  cfcCanonicalClauseDigest,
  type CfcConfClause,
  collectDeclaredMonotonicityViolations,
  createTrustResolver,
  evaluateExchangeRules,
  type ExchangeRule,
  type PolicySnapshot,
} from "@commonfabric/runner/cfc";
import { defaultDisplayCeiling } from "@commonfabric/runner/cfc/default-display-ceiling";
import { atomsOutsideCeiling } from "@commonfabric/runner/cfc/observation";

import { PUBLIC_CONF_ID } from "../../src/cfc/conf-interner.ts";
import { EMPTY_INTEG_ID } from "../../src/cfc/integ-record.ts";
import {
  type AttemptedWriteSpec,
  createRowLabelHeader,
  effectiveDerivedInteg,
  effectiveReadConf,
  SingleUseGrantLedger,
  SplitCfcEngine,
} from "../../src/cfc/trust-gate.ts";
import {
  createWorkCounters,
  type RelationSchema,
  type TupleSlotMeta,
} from "../../src/types.ts";

const ALICE = "did:key:z6MkAlice";
const BOB = "did:key:z6MkBob";
const SPACE_TEAM = "did:key:z6MkTeamSpace";
const VERIFIER_ALICE = "did:key:z6MkVerifierAlice";
const CONCEPT_SCREENED =
  "https://commonfabric.org/cfc/concepts/prompt-injection-risk-value-screened";

function makeTestRelation(
  overrides: Partial<RelationSchema> = {},
): RelationSchema {
  return {
    relationId: 1,
    descriptorId: 1,
    name: "notes",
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
        name: "body",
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

describe("trust-gate", () => {
  describe("§8.12.8 component separation and `DeclaredPolicyRatchet`", () => {
    it("joins `declared ⊔ slot ⊔ shape ⊔ iterate ⊔ linkCarried` in `effectiveReadConf()` and never leaks `declaredIntegId` into `effectiveDerivedInteg()`", () => {
      const engine = new SplitCfcEngine();
      const declaredConf = engine.confInterner.intern([cfcAtom.user(ALICE)]);
      const slotConf = engine.confInterner.intern([cfcAtom.user(BOB)]);
      const shapeConf = engine.confInterner.intern([cfcAtom.space(SPACE_TEAM)]);
      const iterateConf = engine.confInterner.intern([cfcAtom.expires(900)]);
      const linkConf = engine.confInterner.intern([
        cfcAtom.personalSpace(ALICE),
      ]);

      const declaredInteg = engine.integTable.internAtoms(["declared-only"]);
      const derivedInteg = engine.integTable.internAtoms([
        { type: CFC_ATOM_TYPE.PolicyCertified, policy: "v1" },
      ]);
      const header = createRowLabelHeader({
        declaredConfId: declaredConf,
        declaredIntegId: declaredInteg,
        derivedIntegId: derivedInteg,
        shapeConfId: shapeConf,
        linkCarriedConfId: linkConf,
      });

      const readConf = effectiveReadConf(
        engine.confInterner,
        header,
        slotConf,
        iterateConf,
      );
      expect(engine.confInterner.clausesOf(readConf)).toHaveLength(5);
      expect(effectiveDerivedInteg(header, EMPTY_INTEG_ID)).toBe(
        EMPTY_INTEG_ID,
      );
      expect(effectiveDerivedInteg(header)).toBe(derivedInteg);
    });

    it("refuses to satisfy value-intrinsic exchange from `declaredIntegId` when `slot.integId` is empty", () => {
      const screenedAtom = cfcAtom.caveatScreened({
        kind: "prompt-injection",
        source: "https://example.org/doc",
        stage: "value",
        detector: { name: "det-1" },
        verdict: "pass",
        valueRef: "ref-1",
      });
      const caveatClause = cfcAtom.caveat(
        "prompt-injection",
        "https://example.org/doc",
      );
      const snapshot = buildCfcPolicySnapshot([{
        id: "caveat-discharge",
        rules: [{
          id: "drop-screened-caveat",
          appliesTo: {
            type: CFC_ATOM_TYPE.Caveat,
            kind: "prompt-injection",
          },
          preCondition: {
            integrity: [{
              type: CFC_ATOM_TYPE.CaveatScreened,
              kind: "prompt-injection",
              verdict: "pass",
            }],
          },
          post: { dropClause: true },
        }],
      }]);

      const engine = new SplitCfcEngine({ policySnapshot: snapshot });
      const slotConfId = engine.confInterner.intern([caveatClause]);
      const declaredIntegId = engine.integTable.internAtoms([screenedAtom]);
      const header = createRowLabelHeader({ declaredIntegId });

      // Integrity sitting only in `declaredIntegId` never triggers derived exchange.
      const withoutDerived = engine.observeSlot({
        header,
        slot: {
          slotId: 0,
          confId: slotConfId,
          integId: EMPTY_INTEG_ID,
          lastSlotWriteSeq: 1,
        },
      });
      expect(withoutDerived.exchangedConfId).toBe(slotConfId);

      // The same atom in `slot.integId` discharges the caveat via Stage 1.
      const derivedIntegId = engine.integTable.internAtoms([screenedAtom]);
      const withDerived = engine.observeSlot({
        header,
        slot: {
          slotId: 0,
          confId: slotConfId,
          integId: derivedIntegId,
          lastSlotWriteSeq: 1,
        },
      });
      expect(withDerived.exchangedConfId).toBe(PUBLIC_CONF_ID);
    });

    it("matches `collectDeclaredMonotonicityViolations()` on §8.12.1 declared updates", () => {
      const engine = new SplitCfcEngine();
      const userA = cfcAtom.user(ALICE);
      const userB = cfcAtom.user(BOB);
      const orAB: CfcConfClause = { anyOf: [userA, userB] };

      const storedConfId = engine.confInterner.intern([orAB]);
      const strengthenedConfId = engine.confInterner.intern([userA]);
      const weakenedConfId = PUBLIC_CONF_ID;
      const storedIntegId = engine.integTable.internAtoms([
        "claim-a",
        "claim-b",
      ]);
      const shrunkIntegId = engine.integTable.internAtoms(["claim-a"]);
      const addedIntegId = engine.integTable.internAtoms([
        "claim-a",
        "claim-b",
        "claim-c",
      ]);

      // Strengthening confidentiality + shrinking integrity is monotone.
      expect(
        engine.ratchet.checkUpdate({
          storedDeclaredConfId: storedConfId,
          proposedDeclaredConfId: strengthenedConfId,
          storedDeclaredIntegId: storedIntegId,
          proposedDeclaredIntegId: shrunkIntegId,
        }).allowed,
      ).toBe(true);

      // Dropping confidentiality violates monotonicity unless exempt.
      const dropResult = engine.ratchet.checkUpdate({
        storedDeclaredConfId: storedConfId,
        proposedDeclaredConfId: weakenedConfId,
        storedDeclaredIntegId: storedIntegId,
        proposedDeclaredIntegId: storedIntegId,
      });
      expect(dropResult.allowed).toBe(false);
      const referenceViolations = collectDeclaredMonotonicityViolations({
        space: "did:key:compiled-runtime",
        docId: "of:compiled-row",
        storedEntries: [{
          path: [],
          origin: "declared",
          label: { confidentiality: [orAB], integrity: ["claim-a", "claim-b"] },
        }],
        proposedEntries: [{
          path: [],
          origin: "declared",
          label: { confidentiality: [], integrity: ["claim-a", "claim-b"] },
        }],
      });
      expect(dropResult.violations.length).toBe(referenceViolations.length);

      // Adding a declared integrity atom is refused and never exemptable.
      expect(
        engine.ratchet.checkUpdate({
          storedDeclaredConfId: storedConfId,
          proposedDeclaredConfId: storedConfId,
          storedDeclaredIntegId: storedIntegId,
          proposedDeclaredIntegId: addedIntegId,
        }).allowed,
      ).toBe(false);

      // Canonical Route-2b `exemption` succeeds only when `(space, id, path, clauseDigest)` match.
      const clauseDigest = cfcCanonicalClauseDigest(
        engine.confInterner.clausesOf(storedConfId)[0] as CfcConfClause,
      );
      expect(
        engine.ratchet.checkUpdate({
          space: SPACE_TEAM,
          docId: "of:doc-1",
          storedDeclaredConfId: storedConfId,
          proposedDeclaredConfId: weakenedConfId,
          storedDeclaredIntegId: storedIntegId,
          proposedDeclaredIntegId: storedIntegId,
          exemption: {
            space: SPACE_TEAM,
            id: "of:other-doc",
            path: [],
            clauseDigest,
          },
        }).allowed,
      ).toBe(false);
      expect(
        engine.ratchet.checkUpdate({
          space: SPACE_TEAM,
          docId: "of:doc-1",
          storedDeclaredConfId: storedConfId,
          proposedDeclaredConfId: weakenedConfId,
          storedDeclaredIntegId: storedIntegId,
          proposedDeclaredIntegId: storedIntegId,
          exemption: {
            space: SPACE_TEAM,
            id: "of:doc-1",
            path: [],
            clauseDigest,
          },
        }).allowed,
      ).toBe(true);
    });
  });

  describe("Two-Stage `TrustGate` and differential checks against `@commonfabric/runner/cfc`", () => {
    it("agrees with `evaluateExchangeRules()` and `atomsOutsideCeiling()` across viewers and boundaries", () => {
      const screenerAtom: CfcAtom = {
        type: CFC_ATOM_TYPE.CaveatScreened,
        kind: "prompt-injection",
        source: "https://example.org/ext",
        stage: "value",
        detector: { name: "trusted-v1" },
        verdict: "pass",
        valueRef: "val-1",
      };
      const trustConfig = buildCfcTrustConfig({
        statements: [{
          concrete: screenerAtom,
          implements: CONCEPT_SCREENED,
          verifier: VERIFIER_ALICE,
        }],
        delegations: [{
          delegator: ALICE,
          verifier: VERIFIER_ALICE,
          concepts: [CONCEPT_SCREENED],
        }],
      });
      const trustResolver = createTrustResolver(trustConfig);

      const rules: ExchangeRule[] = [
        {
          id: "discharge-on-concept",
          appliesTo: { type: CFC_ATOM_TYPE.Space, id: SPACE_TEAM },
          preCondition: {
            integrity: [{ type: CFC_ATOM_TYPE.Concept, uri: CONCEPT_SCREENED }],
          },
          post: { dropClause: true },
        },
        {
          id: "has-role-display-release",
          appliesTo: { type: CFC_ATOM_TYPE.Space, id: "did:key:z6MkOther" },
          preCondition: {
            integrity: [{
              type: CFC_ATOM_TYPE.HasRole,
              principal: { var: "$p" },
              space: "did:key:z6MkOther",
              role: "reader",
            }],
            boundary: [{
              type: CFC_ATOM_TYPE.BoundaryContext,
              key: "sinkClass",
              value: "display",
            }],
          },
          post: {
            addAlternatives: [{
              type: CFC_ATOM_TYPE.User,
              subject: { var: "$p" },
            }],
          },
        },
      ];
      const snapshot = buildCfcPolicySnapshot([{
        id: "diff-policy",
        rules,
      }]);

      const engine = new SplitCfcEngine({ policySnapshot: snapshot });
      const testLabels: { conf: CfcConfClause[]; integ: CfcAtom[] }[] = [
        { conf: [], integ: [] },
        { conf: [cfcAtom.space(SPACE_TEAM)], integ: [screenerAtom] },
        { conf: [cfcAtom.space(SPACE_TEAM)], integ: [] },
        {
          conf: [cfcAtom.space("did:key:z6MkOther")],
          integ: [cfcAtom.hasRole(ALICE, "did:key:z6MkOther", "reader")],
        },
        {
          conf: [
            cfcAtom.user(ALICE),
            cfcAtom.space(SPACE_TEAM),
          ],
          integ: [screenerAtom],
        },
      ];
      const viewers = [ALICE, BOB] as const;
      const sinkClasses = ["display", "remote_load", "text_integrity"] as const;

      for (const viewer of viewers) {
        for (const sinkClass of sinkClasses) {
          const boundary = engine.createDisplayBoundaryProfile(
            viewer,
            sinkClass,
            "content",
          );
          const ceilingAtoms = defaultDisplayCeiling(viewer).atoms;
          for (const sample of testLabels) {
            const observed = engine.observeSlot({
              header: createRowLabelHeader(),
              slot: {
                slotId: 0,
                confId: engine.confInterner.intern(sample.conf),
                integId: engine.integTable.internAtoms(sample.integ),
                lastSlotWriteSeq: 1,
              },
            });
            const actual = engine.checkBoundary({
              exchangedConfId: observed.exchangedConfId,
              derivedIntegId: observed.derivedIntegId,
              boundary,
              actorContext: {
                viewerPrincipal: viewer,
                trustResolver,
                trustsFlowPrecisionVerifier: true,
                viewerEpoch: viewer === ALICE ? 1 : 2,
                policyEpoch: 1,
                grantEpoch: 1,
                nowSec: 100,
              },
            });

            const refEvaluated = evaluateExchangeRules(
              { confidentiality: sample.conf, integrity: sample.integ },
              snapshot,
              {
                boundary: [
                  cfcAtom.boundaryContext("sinkClass", sinkClass),
                  cfcAtom.boundaryContext("sink", "render"),
                  cfcAtom.boundaryContext("fieldRole", "content"),
                ],
                trustResolver,
                actingPrincipal: viewer,
              },
            );
            const expectedPermitted = atomsOutsideCeiling(
              (refEvaluated.label.confidentiality ?? []) as CfcConfClause[],
              ceilingAtoms,
            ).length === 0;
            expect(actual.permitted).toBe(expectedPermitted);
          }
        }
      }
    });

    it("preserves Stage 1 `TrustGate(I, C, homePolicyId)` evidence across Tier-1 joins so Alice passes and Bob fails from one shared `ConfClassId`", () => {
      const screenerAtom: CfcAtom = {
        type: CFC_ATOM_TYPE.CaveatScreened,
        kind: "prompt-injection",
        source: "https://example.org/ext",
        stage: "value",
        detector: { name: "alice-detector" },
        verdict: "pass",
        valueRef: "row-1-slot-0",
      };
      const trustConfig = buildCfcTrustConfig({
        statements: [{
          concrete: screenerAtom,
          implements: CONCEPT_SCREENED,
          verifier: VERIFIER_ALICE,
        }],
        delegations: [{
          delegator: ALICE,
          verifier: VERIFIER_ALICE,
          concepts: [CONCEPT_SCREENED],
        }],
      });
      const snapshot = buildCfcPolicySnapshot([{
        id: "trust-gate-policy",
        rules: [{
          id: "release-on-trusted-screener",
          appliesTo: { type: CFC_ATOM_TYPE.Space, id: SPACE_TEAM },
          preCondition: {
            integrity: [{ type: CFC_ATOM_TYPE.Concept, uri: CONCEPT_SCREENED }],
          },
          post: { dropClause: true },
        }],
      }]);

      const engine = new SplitCfcEngine({ policySnapshot: snapshot });
      const slot1Conf = engine.confInterner.intern([cfcAtom.space(SPACE_TEAM)]);
      const slot1Integ = engine.integTable.internAtoms([screenerAtom]);
      const slot2Conf = engine.confInterner.intern([
        { anyOf: [cfcAtom.user(ALICE), cfcAtom.user(BOB)] },
      ]);

      // Stage 1 runs at slot 1 read BEFORE Tier-1 join drops value-bound integrity.
      const obs1 = engine.observeSlot({
        header: createRowLabelHeader(),
        slot: {
          slotId: 0,
          confId: slot1Conf,
          integId: slot1Integ,
          lastSlotWriteSeq: 1,
        },
      });
      const obs2 = engine.observeSlot({
        header: createRowLabelHeader(),
        slot: {
          slotId: 0,
          confId: slot2Conf,
          integId: EMPTY_INTEG_ID,
          lastSlotWriteSeq: 1,
        },
      });

      const sharedTier1ConfId = engine.confInterner.joinConf(
        obs1.exchangedConfId,
        obs2.exchangedConfId,
      );
      const joinedIntegId = engine.integTable.transformValue([
        obs1.derivedIntegId,
        obs2.derivedIntegId,
      ]);
      // Value-bound `screenerAtom` was dropped by the multi-input join, yet
      // `TrustGate` remains inside `sharedTier1ConfId`.
      expect(joinedIntegId).toBe(EMPTY_INTEG_ID);
      expect(engine.confInterner.hasTrustGate(sharedTier1ConfId)).toBe(true);

      const counters = createWorkCounters();
      const aliceBoundary = engine.createDisplayBoundaryProfile(ALICE);
      const bobBoundary = engine.createDisplayBoundaryProfile(BOB);

      const aliceFirst = engine.checkBoundary(
        {
          exchangedConfId: sharedTier1ConfId,
          derivedIntegId: joinedIntegId,
          boundary: aliceBoundary,
          actorContext: {
            viewerPrincipal: ALICE,
            trustConfig,
            trustsFlowPrecisionVerifier: true,
            viewerEpoch: 1,
            policyEpoch: 1,
            grantEpoch: 1,
            nowSec: 1000,
          },
        },
        counters,
      );
      expect(aliceFirst.permitted).toBe(true);
      expect(aliceFirst.cacheHit).toBe(false);

      // Second evaluation for Alice hits the `O(1)` Stage 2 memo table.
      const aliceSecond = engine.checkBoundary(
        {
          exchangedConfId: sharedTier1ConfId,
          derivedIntegId: joinedIntegId,
          boundary: aliceBoundary,
          actorContext: {
            viewerPrincipal: ALICE,
            trustConfig,
            trustsFlowPrecisionVerifier: true,
            viewerEpoch: 1,
            policyEpoch: 1,
            grantEpoch: 1,
            nowSec: 1001,
          },
        },
        counters,
      );
      expect(aliceSecond.permitted).toBe(true);
      expect(aliceSecond.cacheHit).toBe(true);

      // Bob evaluates the exact same `sharedTier1ConfId` and is refused.
      const bobResult = engine.checkBoundary(
        {
          exchangedConfId: sharedTier1ConfId,
          derivedIntegId: joinedIntegId,
          boundary: bobBoundary,
          actorContext: {
            viewerPrincipal: BOB,
            trustConfig,
            trustsFlowPrecisionVerifier: true,
            viewerEpoch: 2,
            policyEpoch: 1,
            grantEpoch: 1,
            nowSec: 1000,
          },
        },
        counters,
      );
      expect(bobResult.permitted).toBe(false);
      expect(counters.cfcChecks).toBe(2);
    });

    it("distinguishes §8.10.5 `routing` vs `content` field roles at boundaries", () => {
      const engine = new SplitCfcEngine();
      const userAliceConf = engine.confInterner.intern([cfcAtom.user(ALICE)]);
      const contentBoundary = engine.createDisplayBoundaryProfile(
        ALICE,
        "display",
        "content",
      );
      const routingBoundary = engine.createDisplayBoundaryProfile(
        ALICE,
        "display",
        "routing",
      );
      const ctx = {
        viewerPrincipal: ALICE,
        trustsFlowPrecisionVerifier: true,
        viewerEpoch: 1,
        policyEpoch: 1,
        grantEpoch: 1,
        nowSec: 100,
      };
      expect(
        engine.checkBoundary({
          exchangedConfId: userAliceConf,
          derivedIntegId: EMPTY_INTEG_ID,
          boundary: contentBoundary,
          actorContext: ctx,
        }).permitted,
      ).toBe(true);
      expect(
        engine.checkBoundary({
          exchangedConfId: userAliceConf,
          derivedIntegId: EMPTY_INTEG_ID,
          boundary: routingBoundary,
          actorContext: ctx,
        }).permitted,
      ).toBe(false);
    });
  });

  describe("Single-use grants, `valueRef` discharges, §8.9.1.2 fallback, and §8.10.2.1 attempted writes", () => {
    it("admits a single-use grant once in `consuming` mode and never caches the decision", () => {
      const snapshot: PolicySnapshot = buildCfcPolicySnapshot([{
        id: "share-grant-policy",
        rules: [{
          id: "share-grant-release",
          appliesTo: { type: CFC_ATOM_TYPE.User, subject: { var: "$owner" } },
          preCondition: {
            policyState: [{
              kind: "ShareGrant",
              owner: { var: "$owner" },
              resource: "of:doc-1",
              audience: { var: "$recipient" },
            }],
          },
          post: {
            addAlternatives: [{ var: "$recipient" }],
          },
        }],
      }])!;

      const engine = new SplitCfcEngine({ policySnapshot: snapshot });
      const ledger = new SingleUseGrantLedger();
      ledger.add({
        grantId: "grant-once-1",
        kind: "ShareGrant",
        owner: ALICE,
        resource: "of:doc-1",
        audience: [cfcAtom.user(BOB)],
        singleUse: true,
      });

      const docConf = engine.confInterner.intern([cfcAtom.user(ALICE)]);
      const bobBoundary = engine.createDisplayBoundaryProfile(BOB);

      // Observing context never consumes or resolves a single-use grant.
      const observing = engine.checkBoundary({
        exchangedConfId: docConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: bobBoundary,
        actorContext: {
          viewerPrincipal: BOB,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          singleUseGrants: ledger,
          grantConsumption: "observing",
        },
      });
      expect(observing.permitted).toBe(false);
      expect(ledger.isConsumed("grant-once-1")).toBe(false);

      // Consuming context admits once and marks the grant spent.
      const firstConsume = engine.checkBoundary({
        exchangedConfId: docConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: bobBoundary,
        actorContext: {
          viewerPrincipal: BOB,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          singleUseGrants: ledger,
          grantConsumption: "consuming",
        },
      });
      expect(firstConsume.permitted).toBe(true);
      expect(firstConsume.consumedSingleUseGrant).toBe(true);
      expect(firstConsume.cacheHit).toBe(false);
      expect(ledger.isConsumed("grant-once-1")).toBe(true);

      // Second identical consuming call is never served from cache and fails.
      const secondConsume = engine.checkBoundary({
        exchangedConfId: docConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: bobBoundary,
        actorContext: {
          viewerPrincipal: BOB,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          singleUseGrants: ledger,
          grantConsumption: "consuming",
        },
      });
      expect(secondConsume.permitted).toBe(false);
      expect(secondConsume.cacheHit).toBe(false);
    });

    it("never caches decisions that consult `valueRef` discharges", () => {
      const screenedAtom = cfcAtom.caveatScreened({
        kind: "prompt-injection",
        source: "https://example.org/doc",
        stage: "value",
        detector: { name: "det" },
        verdict: "pass",
        valueRef: "val-ref-99",
      });
      const snapshot = buildCfcPolicySnapshot([{
        id: "valref-discharge",
        rules: [{
          id: "drop-caveat-on-valref",
          appliesTo: {
            type: CFC_ATOM_TYPE.Caveat,
            kind: "prompt-injection",
          },
          preCondition: {
            integrity: [{
              type: CFC_ATOM_TYPE.CaveatScreened,
              valueRef: "val-ref-99",
              verdict: "pass",
            }],
          },
          post: { dropClause: true },
        }],
      }]);
      const engine = new SplitCfcEngine({ policySnapshot: snapshot });
      const confId = engine.confInterner.intern([
        cfcAtom.caveat("prompt-injection", "https://example.org/doc"),
      ]);
      const boundary: ReturnType<typeof engine.createDisplayBoundaryProfile> = {
        boundaryProfileId: "egress:public",
        sinkClass: "network",
        ceilingConfId: PUBLIC_CONF_ID,
      };
      const discharges = [{
        valueRef: "val-ref-99",
        atom: screenedAtom,
        singleUse: true,
      }];

      const first = engine.checkBoundary({
        exchangedConfId: confId,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary,
        valueRef: "val-ref-99",
        actorContext: {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          valueRefDischarges: discharges,
        },
      });
      expect(first.permitted).toBe(true);
      expect(first.usedValueRefDischarge).toBe(true);
      expect(first.cacheHit).toBe(false);

      const second = engine.checkBoundary({
        exchangedConfId: confId,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary,
        valueRef: "val-ref-99",
        actorContext: {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          valueRefDischarges: discharges,
        },
      });
      expect(second.permitted).toBe(false);
      expect(second.cacheHit).toBe(false);
    });

    it("refuses `valueRef` discharges across distinct `valueRef` targets, prevents failed checks from burning single-use grants, rejects omitted grant resources, and isolates Stage 2 memo keys by `viewerPrincipal`", () => {
      const screenedA = cfcAtom.caveatScreened({
        kind: "prompt-injection",
        source: "https://example.org/doc",
        stage: "value",
        detector: { name: "det" },
        verdict: "pass",
        valueRef: "val-A",
      });
      const snapshot = buildCfcPolicySnapshot([{
        id: "hardened-gate-policy",
        rules: [
          {
            id: "drop-caveat-any-screened",
            appliesTo: {
              type: CFC_ATOM_TYPE.Caveat,
              kind: "prompt-injection",
            },
            preCondition: {
              integrity: [{
                type: CFC_ATOM_TYPE.CaveatScreened,
                verdict: "pass",
              }],
            },
            post: { dropClause: true },
          },
          {
            id: "share-grant-release",
            appliesTo: { type: CFC_ATOM_TYPE.User, subject: { var: "$owner" } },
            preCondition: {
              policyState: [{
                kind: "ShareGrant",
                owner: { var: "$owner" },
                resource: "of:doc-atomic",
                audience: { var: "$recipient" },
              }],
            },
            post: {
              addAlternatives: [{ var: "$recipient" }],
            },
          },
          {
            id: "concept-public-egress",
            appliesTo: { type: CFC_ATOM_TYPE.Space, id: SPACE_TEAM },
            preCondition: {
              integrity: [{
                type: CFC_ATOM_TYPE.Concept,
                uri: CONCEPT_SCREENED,
              }],
            },
            post: { dropClause: true },
          },
        ],
      }])!;

      const trustConfig = buildCfcTrustConfig({
        statements: [{
          concrete: screenedA,
          implements: CONCEPT_SCREENED,
          verifier: VERIFIER_ALICE,
        }],
        delegations: [{
          delegator: ALICE,
          verifier: VERIFIER_ALICE,
          concepts: [CONCEPT_SCREENED],
        }],
      });

      const engine = new SplitCfcEngine({ policySnapshot: snapshot });
      const publicNetworkBoundary = {
        boundaryProfileId: "egress:public",
        sinkClass: "network" as const,
        ceilingConfId: PUBLIC_CONF_ID,
      };

      // 1. A discharge for `"val-A"` must not discharge `"val-B"` or an omitted `valueRef`.
      const caveatConf = engine.confInterner.intern([
        cfcAtom.caveat("prompt-injection", "https://example.org/doc"),
      ]);
      const dischargeA: {
        readonly valueRef: string;
        readonly atom: typeof screenedA;
        readonly singleUse: boolean;
        consumed?: boolean;
      } = {
        valueRef: "val-A",
        atom: screenedA,
        singleUse: true,
      };
      const mismatchValB = engine.checkBoundary({
        exchangedConfId: caveatConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: publicNetworkBoundary,
        valueRef: "val-B",
        actorContext: {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          valueRefDischarges: [dischargeA],
        },
      });
      expect(mismatchValB.permitted).toBe(false);
      expect(mismatchValB.usedValueRefDischarge).toBe(false);
      expect(dischargeA.consumed).not.toBe(true);

      const omittedValRef = engine.checkBoundary({
        exchangedConfId: caveatConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: publicNetworkBoundary,
        actorContext: {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          valueRefDischarges: [dischargeA],
        },
      });
      expect(omittedValRef.permitted).toBe(false);
      expect(dischargeA.consumed).not.toBe(true);

      // Matching `"val-A"` succeeds and consumes `dischargeA`.
      const matchValA = engine.checkBoundary({
        exchangedConfId: caveatConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: publicNetworkBoundary,
        valueRef: "val-A",
        actorContext: {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          valueRefDischarges: [dischargeA],
        },
      });
      expect(matchValA.permitted).toBe(true);
      expect(dischargeA.consumed).toBe(true);

      // 2. Grant queries omitting `resource` return `[]` rather than wildcard-scanning.
      const ledger = new SingleUseGrantLedger();
      ledger.add({
        grantId: "grant-atomic-1",
        kind: "ShareGrant",
        owner: ALICE,
        resource: "of:doc-atomic",
        audience: [cfcAtom.user(BOB)],
        singleUse: true,
      });
      const directResolver = ledger.createResolver(100, "consuming");
      expect(
        directResolver({
          kind: "ShareGrant",
          fields: { owner: ALICE },
        }),
      ).toEqual([]);
      expect(ledger.isConsumed("grant-atomic-1")).toBe(false);

      // 3. Failed boundary check (due to second unsatisfied clause) must not burn `grant-atomic-1`.
      const compoundConf = engine.confInterner.intern([
        cfcAtom.user(ALICE),
        cfcAtom.space(SPACE_TEAM),
      ]);
      const bobBoundary = engine.createDisplayBoundaryProfile(BOB);
      const failedConsume = engine.checkBoundary({
        exchangedConfId: compoundConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: bobBoundary,
        actorContext: {
          viewerPrincipal: BOB,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          singleUseGrants: ledger,
          grantConsumption: "consuming",
        },
      });
      expect(failedConsume.permitted).toBe(false);
      expect(failedConsume.consumedSingleUseGrant).toBe(false);
      expect(ledger.isConsumed("grant-atomic-1")).toBe(false);

      // Subsequent valid check against `[User(Alice)]` still succeeds and consumes the grant.
      const aliceOnlyConf = engine.confInterner.intern([cfcAtom.user(ALICE)]);
      const succeededConsume = engine.checkBoundary({
        exchangedConfId: aliceOnlyConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: bobBoundary,
        actorContext: {
          viewerPrincipal: BOB,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          singleUseGrants: ledger,
          grantConsumption: "consuming",
        },
      });
      expect(succeededConsume.permitted).toBe(true);
      expect(succeededConsume.consumedSingleUseGrant).toBe(true);
      expect(ledger.isConsumed("grant-atomic-1")).toBe(true);

      // 4. Shared `boundaryProfileId` + identical `viewerEpoch: 1` isolates Stage 2 memo across viewers.
      const obs = engine.observeSlot({
        header: createRowLabelHeader(),
        slot: {
          slotId: 0,
          confId: engine.confInterner.intern([cfcAtom.space(SPACE_TEAM)]),
          integId: engine.integTable.internAtoms([screenedA]),
          lastSlotWriteSeq: 1,
        },
      });
      const aliceEgress = engine.checkBoundary({
        exchangedConfId: obs.exchangedConfId,
        derivedIntegId: obs.derivedIntegId,
        boundary: publicNetworkBoundary,
        actorContext: {
          viewerPrincipal: ALICE,
          trustConfig,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
        },
      });
      expect(aliceEgress.permitted).toBe(true);

      const bobEgressSameEpoch = engine.checkBoundary({
        exchangedConfId: obs.exchangedConfId,
        derivedIntegId: obs.derivedIntegId,
        boundary: publicNetworkBoundary,
        actorContext: {
          viewerPrincipal: BOB,
          trustConfig,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
        },
      });
      expect(bobEgressSameEpoch.permitted).toBe(false);
      expect(bobEgressSameEpoch.cacheHit).toBe(false);

      // 5. Sorted `roles` hit the Stage 2 cache in any order while distinct
      // `roles` or standing grant ledger mutations never alias at the same
      // `(viewerEpoch, policyEpoch, grantEpoch)`.
      const standingLedger = new SingleUseGrantLedger();
      standingLedger.add({
        grantId: "standing-1",
        kind: "ShareGrant",
        owner: ALICE,
        resource: "of:doc-atomic",
        audience: [cfcAtom.user(BOB)],
      });
      const bobStandingBeforeRevoke = engine.checkBoundary({
        exchangedConfId: aliceOnlyConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: bobBoundary,
        actorContext: {
          viewerPrincipal: BOB,
          roles: ["member", "auditor"],
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          singleUseGrants: standingLedger,
          grantConsumption: "observing",
        },
      });
      expect(bobStandingBeforeRevoke.permitted).toBe(true);
      expect(bobStandingBeforeRevoke.cacheHit).toBe(false);

      const bobSameRolesPermuted = engine.checkBoundary({
        exchangedConfId: aliceOnlyConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: bobBoundary,
        actorContext: {
          viewerPrincipal: BOB,
          roles: ["auditor", "member"],
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          singleUseGrants: standingLedger,
          grantConsumption: "observing",
        },
      });
      expect(bobSameRolesPermuted.permitted).toBe(true);
      expect(bobSameRolesPermuted.cacheHit).toBe(true);

      const bobDifferentRoles = engine.checkBoundary({
        exchangedConfId: aliceOnlyConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: bobBoundary,
        actorContext: {
          viewerPrincipal: BOB,
          roles: ["guest"],
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          singleUseGrants: standingLedger,
          grantConsumption: "observing",
        },
      });
      expect(bobDifferentRoles.permitted).toBe(true);
      expect(bobDifferentRoles.cacheHit).toBe(false);

      // Revoking `standing-1` without bumping `grantEpoch` still invalidates
      // the Stage 2 memo entry via `SingleUseGrantLedger.revision`.
      standingLedger.revoke("standing-1");
      const bobStandingAfterRevoke = engine.checkBoundary({
        exchangedConfId: aliceOnlyConf,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: bobBoundary,
        actorContext: {
          viewerPrincipal: BOB,
          roles: ["member", "auditor"],
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          singleUseGrants: standingLedger,
          grantConsumption: "observing",
        },
      });
      expect(bobStandingAfterRevoke.permitted).toBe(false);
      expect(bobStandingAfterRevoke.cacheHit).toBe(false);
    });

    it("falls back conservatively to transaction-consumed read labels when `trustsFlowPrecisionVerifier === false` (§8.9.1.2)", () => {
      const engine = new SplitCfcEngine();
      const secretConf = engine.confInterner.intern([cfcAtom.user(BOB)]);
      const aliceDisplay = engine.createDisplayBoundaryProfile(ALICE);

      const trustedResult = engine.checkBoundary({
        exchangedConfId: PUBLIC_CONF_ID,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: aliceDisplay,
        actorContext: {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          txConsumedReadConfIds: [secretConf],
        },
      });
      expect(trustedResult.permitted).toBe(true);

      const untrustedResult = engine.checkBoundary({
        exchangedConfId: PUBLIC_CONF_ID,
        derivedIntegId: EMPTY_INTEG_ID,
        boundary: aliceDisplay,
        actorContext: {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: false,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
          txConsumedReadConfIds: [secretConf],
        },
      });
      expect(untrustedResult.permitted).toBe(false);
      expect(untrustedResult.effectiveConfId).toBe(secretConf);
    });

    it("refuses attempted no-op writes under secret `pcConf` and enforces integrity floors and `writeAuthorizedPrincipals` (§8.10.2.1)", () => {
      const engine = new SplitCfcEngine();
      const relation = makeTestRelation({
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
            name: "body",
            kind: "utf8",
            nullable: false,
            requiredIntegFloor: ["reviewed-input"],
          },
        ],
      });
      const secretPcConf = engine.confInterner.intern([cfcAtom.user(ALICE)]);
      const floorIntegId = engine.integTable.internRecord({
        hereditary: ["reviewed-input"],
      });
      const counters = createWorkCounters();

      // No-op write (written value matches stored value) under secret `pcConf`
      // against a public target relation MUST be refused.
      const secretNoOp = engine.verifyCommitAttempt(
        {
          actorContext: {
            viewerPrincipal: ALICE,
            trustsFlowPrecisionVerifier: true,
            viewerEpoch: 1,
            policyEpoch: 1,
            grantEpoch: 1,
            nowSec: 100,
          },
          pcConfId: secretPcConf,
          writes: [{
            relation,
            slotId: 1,
            writtenConfId: PUBLIC_CONF_ID,
            writtenIntegId: floorIntegId,
            isNoOp: true,
          }],
        },
        counters,
      );
      expect(secretNoOp.permitted).toBe(false);
      expect(secretNoOp.verdicts[0].isNoOp).toBe(true);
      expect(counters.cfcChecks).toBeGreaterThan(0);

      // Missing integrity write floor is refused.
      const missingFloor = engine.verifyCommitAttempt({
        actorContext: {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
        },
        writes: [{
          relation,
          slotId: 1,
          writtenConfId: PUBLIC_CONF_ID,
          writtenIntegId: EMPTY_INTEG_ID,
        }],
      });
      expect(missingFloor.permitted).toBe(false);

      // Unauthorized principal is refused.
      const unauthorizedPrincipal = engine.verifyCommitAttempt({
        actorContext: {
          viewerPrincipal: BOB,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 2,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
        },
        writes: [{
          relation,
          slotId: 1,
          writtenConfId: PUBLIC_CONF_ID,
          writtenIntegId: floorIntegId,
        }],
      });
      expect(unauthorizedPrincipal.permitted).toBe(false);

      // Authorized principal with hereditary floor succeeds.
      const authorizedWithFloor = engine.verifyCommitAttempt({
        actorContext: {
          viewerPrincipal: ALICE,
          trustsFlowPrecisionVerifier: true,
          viewerEpoch: 1,
          policyEpoch: 1,
          grantEpoch: 1,
          nowSec: 100,
        },
        writes: [{
          relation,
          slotId: 1,
          writtenConfId: PUBLIC_CONF_ID,
          writtenIntegId: floorIntegId,
        }],
      });
      expect(authorizedWithFloor.permitted).toBe(true);
    });
  });

  describe("Wide commit verification latency", () => {
    it("verifies `800` reads and `200` writes across `1,000` entities in well under `1 ms` warm", () => {
      const snapshot = buildCfcPolicySnapshot([{
        id: "wide-policy",
        rules: [{
          id: "wide-space-discharge",
          appliesTo: { type: CFC_ATOM_TYPE.Space, id: SPACE_TEAM },
          preCondition: {
            integrity: [{ type: CFC_ATOM_TYPE.Concept, uri: CONCEPT_SCREENED }],
          },
          post: { dropClause: true },
        }],
      }]);
      const screenerAtom: CfcAtom = {
        type: CFC_ATOM_TYPE.CaveatScreened,
        kind: "prompt-injection",
        source: "https://example.org/ext",
        stage: "value",
        detector: { name: "wide-det" },
        verdict: "pass",
        valueRef: "wide-ref",
      };
      const trustConfig = buildCfcTrustConfig({
        statements: [{
          concrete: screenerAtom,
          implements: CONCEPT_SCREENED,
          verifier: VERIFIER_ALICE,
        }],
        delegations: [{
          delegator: ALICE,
          verifier: VERIFIER_ALICE,
          concepts: [CONCEPT_SCREENED],
        }],
      });
      const trustResolver = createTrustResolver(trustConfig);
      const engine = new SplitCfcEngine({ policySnapshot: snapshot });

      const spaceConfId = engine.confInterner.intern([
        cfcAtom.space(SPACE_TEAM),
      ]);
      const aliceConfId = engine.confInterner.intern([cfcAtom.user(ALICE)]);
      const integId = engine.integTable.internAtoms([screenerAtom]);
      const relation = makeTestRelation({
        sharedPartitionMaxExistenceConfId: aliceConfId,
        writeAuthorizedPrincipals: [ALICE],
      });

      const header = createRowLabelHeader();
      const readSlots: TupleSlotMeta[] = [];
      for (let i = 0; i < 800; i++) {
        readSlots.push({
          slotId: 0,
          confId: i % 2 === 0 ? spaceConfId : aliceConfId,
          integId,
          lastSlotWriteSeq: 1,
        });
      }
      const writes: AttemptedWriteSpec[] = [];
      for (let i = 0; i < 200; i++) {
        writes.push({
          relation,
          slotId: 1,
          writtenConfId: aliceConfId,
          writtenIntegId: integId,
        });
      }
      const actorContext = {
        viewerPrincipal: ALICE,
        trustResolver,
        trustsFlowPrecisionVerifier: true,
        viewerEpoch: 1,
        policyEpoch: 1,
        grantEpoch: 1,
        nowSec: 1000,
      };
      const displayBoundary = engine.createDisplayBoundaryProfile(ALICE);

      const runPass = (counters: ReturnType<typeof createWorkCounters>) => {
        for (let i = 0; i < readSlots.length; i++) {
          const obs = engine.observeSlot(
            { header, slot: readSlots[i] },
            counters,
          );
          const check = engine.checkBoundary(
            {
              exchangedConfId: obs.exchangedConfId,
              derivedIntegId: obs.derivedIntegId,
              boundary: displayBoundary,
              actorContext,
            },
            counters,
          );
          if (!check.permitted) {
            throw new Error("Expected wide read boundary check to pass");
          }
        }
        const commit = engine.verifyCommitAttempt(
          { actorContext, writes },
          counters,
        );
        if (!commit.permitted) {
          throw new Error("Expected wide write commit check to pass");
        }
      };

      // Warm up low-cardinality Stage 1 and Stage 2 memo tables.
      const coldCounters = createWorkCounters();
      runPass(coldCounters);
      expect(coldCounters.cfcChecks).toBeLessThanOrEqual(10);

      // Measure best-of-5 warm iterations to avoid JIT/GC noise.
      let bestMs = Infinity;
      for (let iter = 0; iter < 5; iter++) {
        const warmCounters = createWorkCounters();
        const t0 = performance.now();
        runPass(warmCounters);
        const dt = performance.now() - t0;
        if (dt < bestMs) bestMs = dt;
        expect(warmCounters.cfcChecks).toBe(0);
      }
      expect(bestMs).toBeLessThan(1.0);
    });
  });
});
