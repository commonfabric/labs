import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";

import {
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
} from "../../src/cfc/mod.ts";
import { InMemoryTupleStore } from "../../src/ivm/mod.ts";
import { SpaceSecurityPlane } from "../../src/store/mod.ts";
import { createWorkCounters, type StoredTuple } from "../../src/types.ts";
import {
  DuplicateGestureConsumptionError,
  StaleDisclosureConflictError,
  StaleGestureFreshnessError,
  stripBidiControlChars,
  TrustedSurfaceHostChrome,
  TrustedSurfaceIntegrityError,
  TrustedSurfacePolicyError,
  TrustedSurfaceVerifier,
} from "../../src/ui/mod.ts";
import { encodeBinaryTuple } from "../../src/vm/mod.ts";

const ALICE = "did:key:z6MkAlice";
const PLAN_HASH =
  "blake3:2222222222222222222222222222222222222222222222222222222222222222";

function makeInvoiceTuple(
  primaryKey: string,
  amount: string,
  recipient: string,
  authorship: string,
  writeSeq: number,
): StoredTuple {
  const base: StoredTuple = {
    relationId: 10,
    descriptorId: 1,
    primaryKey,
    createdSeq: writeSeq,
    opIdx: 0,
    updatedSeq: writeSeq,
    header: createRowLabelHeader(),
    slots: [
      {
        slotId: 0,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: writeSeq,
      },
      {
        slotId: 1,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: writeSeq,
      },
      {
        slotId: 2,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: writeSeq,
      },
    ],
    values: [amount, recipient, authorship],
    encodedBytes: new Uint8Array(0),
  };
  return { ...base, encodedBytes: encodeBinaryTuple(base) };
}

describe("trusted-surface", () => {
  describe("TrustedSurfaceHostChrome", () => {
    it("rejects optimistic state, session guards, <cf-iframe>, and spoofed or short-dwell gestures while stripping BiDi controls", () => {
      const chrome = new TrustedSurfaceHostChrome();
      const baseInput = {
        planHash: PLAN_HASH,
        surfaceId: "ApproveTransfer",
        sourceState: "confirmed" as const,
        guardScope: "space" as const,
        containsIframe: false,
        visualState: {
          chromeMode: "modal-dialog" as const,
          isTopLayerDialog: true,
          isTrusted: true,
          dwellMs: 450,
          opacity: 1,
          hasAncestorTransformOrFilter: false,
          boundingRectStationary: true,
        },
        renderSeq: 10,
        gestureTimeSec: 1_600,
        actorDid: ALICE,
        policyEpoch: 1,
        grantEpoch: 1,
        gestureNonce: "nonce-1",
        disclosedSlots: [{
          target: {
            relationId: 10,
            primaryKey: "inv_1",
            slotId: 0,
            slotRole: "disclosed" as const,
          },
          value: "Pay \u202E100\u202C USD",
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
        }],
      };

      expect(() =>
        chrome.renderAndAttest({ ...baseInput, sourceState: "optimistic" })
      ).toThrow(TrustedSurfaceIntegrityError);
      expect(() =>
        chrome.renderAndAttest({ ...baseInput, guardScope: "session" })
      ).toThrow(TrustedSurfaceIntegrityError);
      expect(() =>
        chrome.renderAndAttest({ ...baseInput, containsIframe: true })
      ).toThrow(TrustedSurfaceIntegrityError);
      expect(() =>
        chrome.renderAndAttest({
          ...baseInput,
          visualState: { ...baseInput.visualState, dwellMs: 150 },
        })
      ).toThrow(TrustedSurfaceIntegrityError);
      expect(() =>
        chrome.renderAndAttest({
          ...baseInput,
          visualState: {
            ...baseInput.visualState,
            hasAncestorTransformOrFilter: true,
          },
        })
      ).toThrow(TrustedSurfaceIntegrityError);
      expect(() =>
        chrome.renderAndAttest({
          ...baseInput,
          visualState: { ...baseInput.visualState, isTrusted: false },
        })
      ).toThrow(TrustedSurfaceIntegrityError);

      const attestation = chrome.renderAndAttest(baseInput);
      expect(attestation.sanitizedTexts).toEqual(["Pay 100 USD"]);
      expect(stripBidiControlChars("\u2066hello\u2069")).toBe("hello");
    });
  });

  describe("TrustedSurfaceVerifier", () => {
    it("verifies live point-witness read cone at head in < 50 us even after headSeq advances by 500,000 unrelated commits", () => {
      const store = new InMemoryTupleStore("did:key:z6MkTreasury");
      const securityPlane = new SpaceSecurityPlane();
      securityPlane.grantAcl(ALICE, "treasurer");
      const grantSeq = securityPlane.addGrant({
        grantId: "grant-pay-1",
        granteeDid: ALICE,
        resource: "treasury:send",
        expiresAtSec: 5_000,
      });
      expect(grantSeq).toBeGreaterThan(0);

      // Commit the reviewed invoice tuple at seq = 1.
      store.commitWave({
        eventId: "seed-inv",
        actorDid: ALICE,
        timeSec: 1_000,
        partition: { kind: "space" },
        deltas: [{
          relationId: 10,
          weight: 1,
          tuple: makeInvoiceTuple(
            "inv_1",
            "250.00",
            "did:key:z6MkVendor",
            "Created by Bob",
            1,
          ),
        }],
        stagedOutboxIntents: [],
      });

      const chrome = new TrustedSurfaceHostChrome();
      const attestation = chrome.renderAndAttest({
        planHash: PLAN_HASH,
        surfaceId: "ApproveTransfer",
        sourceState: "confirmed",
        guardScope: "space",
        containsIframe: false,
        visualState: {
          chromeMode: "modal-dialog",
          isTopLayerDialog: true,
          isTrusted: true,
          dwellMs: 500,
          opacity: 1,
          hasAncestorTransformOrFilter: false,
          boundingRectStationary: true,
        },
        renderSeq: 1,
        renderTimeSec: 1_000,
        gestureTimeSec: 1_600,
        actorDid: ALICE,
        policyEpoch: 1,
        grantEpoch: 1,
        gestureNonce: "nonce-fast-500k",
        disclosedSlots: [
          {
            target: {
              relationId: 10,
              primaryKey: "inv_1",
              slotId: 0,
              slotRole: "disclosed",
            },
            value: "250.00",
            confId: PUBLIC_CONF_ID,
            integId: EMPTY_INTEG_ID,
          },
          {
            target: {
              relationId: 10,
              primaryKey: "inv_1",
              slotId: 1,
              slotRole: "bound-arg",
            },
            value: "did:key:z6MkVendor",
            confId: PUBLIC_CONF_ID,
            integId: EMPTY_INTEG_ID,
          },
          {
            target: {
              relationId: 10,
              primaryKey: "inv_1",
              slotId: 2,
              slotRole: "authorship",
            },
            value: "Created by Bob",
            confId: PUBLIC_CONF_ID,
            integId: EMPTY_INTEG_ID,
          },
        ],
        pickerRowKeys: ["inv_1"],
        boundArgumentSpecs: [
          {
            argName: "amount",
            relationId: 10,
            primaryKey: "inv_1",
            slotId: 0,
          },
          {
            argName: "recipient",
            relationId: 10,
            primaryKey: "inv_1",
            slotId: 1,
          },
        ],
        // Client tries to tamper with bound args; server must ignore and recompute from TupleStore.
        clientClaimedBoundArgs: {
          amount: "999999.00",
          recipient: "did:key:z6MkAttacker",
        },
        webAuthnAssertion: {
          credentialId: "cred-1",
          challengeDigest: chrome.renderAndAttest({
            planHash: PLAN_HASH,
            surfaceId: "ApproveTransfer",
            sourceState: "confirmed",
            guardScope: "space",
            containsIframe: false,
            visualState: {
              chromeMode: "modal-dialog",
              isTopLayerDialog: true,
              isTrusted: true,
              dwellMs: 500,
              opacity: 1,
              hasAncestorTransformOrFilter: false,
              boundingRectStationary: true,
            },
            renderSeq: 1,
            renderTimeSec: 1_000,
            gestureTimeSec: 1_600,
            actorDid: ALICE,
            policyEpoch: 1,
            grantEpoch: 1,
            gestureNonce: "nonce-digest-preview",
            disclosedSlots: [
              {
                target: {
                  relationId: 10,
                  primaryKey: "inv_1",
                  slotId: 0,
                  slotRole: "disclosed",
                },
                value: "250.00",
                confId: PUBLIC_CONF_ID,
                integId: EMPTY_INTEG_ID,
              },
              {
                target: {
                  relationId: 10,
                  primaryKey: "inv_1",
                  slotId: 1,
                  slotRole: "bound-arg",
                },
                value: "did:key:z6MkVendor",
                confId: PUBLIC_CONF_ID,
                integId: EMPTY_INTEG_ID,
              },
              {
                target: {
                  relationId: 10,
                  primaryKey: "inv_1",
                  slotId: 2,
                  slotRole: "authorship",
                },
                value: "Created by Bob",
                confId: PUBLIC_CONF_ID,
                integId: EMPTY_INTEG_ID,
              },
            ],
            pickerRowKeys: ["inv_1"],
          }).disclosureDigest,
          authenticatorDataHex: "aa",
          signatureHex: "bb",
        },
      });

      // Advance headSeq by 500,000 unrelated commits on relationId 99.
      const batch = [];
      for (let i = 0; i < 500; i++) {
        const group = [];
        for (let j = 0; j < 1000; j++) {
          const idx = i * 1000 + j;
          group.push({
            eventId: `u-${idx}`,
            actorDid: ALICE,
            timeSec: 1_200,
            partition: { kind: "space" as const },
            deltas: [],
            stagedOutboxIntents: [],
          });
        }
        batch.push(group);
      }
      for (const group of batch) {
        store.commitGroup(group);
      }
      expect(store.headSeq()).toBe(500_001);

      const verifier = new TrustedSurfaceVerifier();
      const counters = createWorkCounters();
      // Warm one unrelated verify call on another nonce so JIT warmup is separate,
      // or measure direct cold/warm verification latency.
      const result = verifier.verifyGestureAtHead({
        attestation,
        store,
        commitTimeSec: 1_602,
        livePolicyEpoch: 1,
        liveGrantEpoch: 1,
        endorsedPlanHashes: new Set([PLAN_HASH]),
        securityPlane,
        requiredRole: "treasurer",
        requiredGrantIds: ["grant-pay-1"],
        foreignReceipts: [{
          spaceDid: "did:key:z6MkVendor",
          remoteSeq: 42,
          verifiedAtSec: 1_601,
        }],
        requireWebAuthnStepUp: true,
        verifyWebAuthnSignature: (assertion, digest) =>
          assertion.challengeDigest === digest &&
          assertion.signatureHex === "bb",
        counters,
      });

      expect(result.verified).toBe(true);
      expect(result.verifiedBoundArgs).toEqual({
        amount: "250.00",
        recipient: "did:key:z6MkVendor",
      });
      // Only 1 TupleStore read for inv_1 (cached across its 3 disclosed/bound slots).
      expect(counters.rowsVisited).toBe(1);
      // Warm second check with a fresh nonce to verify steady-state < 50 us.
      const warmAttestation = chrome.renderAndAttest({
        planHash: PLAN_HASH,
        surfaceId: "ApproveTransfer",
        sourceState: "confirmed",
        guardScope: "space",
        containsIframe: false,
        visualState: {
          chromeMode: "inline-action",
          isTrusted: true,
          dwellMs: 350,
          opacity: 1,
          hasAncestorTransformOrFilter: false,
          boundingRectStationary: true,
        },
        renderSeq: 1,
        renderTimeSec: 1_000,
        gestureTimeSec: 1_600,
        actorDid: ALICE,
        policyEpoch: 1,
        grantEpoch: 1,
        gestureNonce: "nonce-fast-warm",
        disclosedSlots: [{
          target: {
            relationId: 10,
            primaryKey: "inv_1",
            slotId: 0,
            slotRole: "disclosed",
          },
          value: "250.00",
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
        }],
        boundArgumentSpecs: [{
          argName: "amount",
          relationId: 10,
          primaryKey: "inv_1",
          slotId: 0,
        }],
      });
      const warmResult = verifier.verifyGestureAtHead({
        attestation: warmAttestation,
        store,
        commitTimeSec: 1_602,
        livePolicyEpoch: 1,
        liveGrantEpoch: 1,
        endorsedPlanHashes: new Set([PLAN_HASH]),
      });
      expect(warmResult.verificationLatencyUs).toBeLessThan(50);

      // Replaying or rewrapping the same single-use gestureNonce throws.
      expect(() =>
        verifier.verifyGestureAtHead({
          attestation,
          store,
          commitTimeSec: 1_602,
          livePolicyEpoch: 1,
          liveGrantEpoch: 1,
          endorsedPlanHashes: new Set([PLAN_HASH]),
        })
      ).toThrow(DuplicateGestureConsumptionError);
    });

    it("throws StaleDisclosureConflictError when a disclosed slot mutates and enforces §6.4.4 freshness and epochs", () => {
      const store = new InMemoryTupleStore("did:key:z6MkTreasury");
      store.commitWave({
        eventId: "seed",
        actorDid: ALICE,
        timeSec: 1_000,
        partition: { kind: "space" },
        deltas: [{
          relationId: 10,
          weight: 1,
          tuple: makeInvoiceTuple(
            "inv_2",
            "100.00",
            "did:key:z6MkVendor",
            "Created by Bob",
            1,
          ),
        }],
        stagedOutboxIntents: [],
      });

      const chrome = new TrustedSurfaceHostChrome();
      const attestation = chrome.renderAndAttest({
        planHash: PLAN_HASH,
        surfaceId: "ApproveTransfer",
        sourceState: "confirmed",
        guardScope: "space",
        containsIframe: false,
        visualState: {
          chromeMode: "inline-action",
          isTrusted: true,
          dwellMs: 400,
          opacity: 1,
          hasAncestorTransformOrFilter: false,
          boundingRectStationary: true,
        },
        renderSeq: 1,
        gestureTimeSec: 1_010,
        actorDid: ALICE,
        policyEpoch: 1,
        grantEpoch: 1,
        gestureNonce: "nonce-stale",
        disclosedSlots: [{
          target: {
            relationId: 10,
            primaryKey: "inv_2",
            slotId: 0,
            slotRole: "disclosed",
          },
          value: "100.00",
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
        }],
      });

      const verifier = new TrustedSurfaceVerifier();

      // Epoch mismatch and > 5s freshness fail closed.
      expect(() =>
        verifier.verifyGestureAtHead({
          attestation,
          store,
          commitTimeSec: 1_012,
          livePolicyEpoch: 2,
          liveGrantEpoch: 1,
        })
      ).toThrow(TrustedSurfacePolicyError);

      expect(() =>
        verifier.verifyGestureAtHead({
          attestation,
          store,
          commitTimeSec: 1_020,
          livePolicyEpoch: 1,
          liveGrantEpoch: 1,
        })
      ).toThrow(StaleGestureFreshnessError);

      // Mutating the disclosed slot at seq=2 triggers StaleDisclosureConflictError.
      store.commitWave({
        eventId: "mutate-inv",
        actorDid: ALICE,
        timeSec: 1_011,
        partition: { kind: "space" },
        deltas: [{
          relationId: 10,
          weight: 1,
          tuple: makeInvoiceTuple(
            "inv_2",
            "900.00",
            "did:key:z6MkVendor",
            "Created by Bob",
            2,
          ),
        }],
        stagedOutboxIntents: [],
      });

      expect(() =>
        verifier.verifyGestureAtHead({
          attestation,
          store,
          commitTimeSec: 1_012,
          livePolicyEpoch: 1,
          liveGrantEpoch: 1,
        })
      ).toThrow(StaleDisclosureConflictError);
    });
  });
});
