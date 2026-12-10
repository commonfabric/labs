import { afterEach, describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";

import { runFederationSlice } from "../../benchmarks/federation-slice.ts";

describe("federation-slice", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0, tempDirs.length)) {
      Deno.removeSync(dir, { recursive: true });
    }
  });

  describe("runFederationSlice()", () => {
    it("returns co-hosted 100-space Weaver, cross-space cascade, and 4-server 50 ms WAN federation metrics within Phase 0 Go/No-Go targets", async () => {
      // Allocate an explicit temp root so afterEach removes all SQLite WAL files.

      const tempRoot = Deno.makeTempDirSync({ prefix: "cf-test-slice-d-" });
      tempDirs.push(tempRoot);

      const report = await runFederationSlice({ pairs: 5, tempRoot });

      expect(report.pairs).toBe(5);
      expect(report.wanRttMs).toBe(50);

      // Co-hosted 2-space zero-copy foreign join.
      expect(report.coHostedForeignJoin.jsonSerializationsPerformed).toBe(0);
      expect(report.coHostedForeignJoin.jsonSchemaWalksPerformed).toBe(0);
      expect(report.coHostedForeignJoin.zeroCopyVerified).toBe(true);
      expect(report.coHostedForeignJoin.medianMs).toBeLessThanOrEqual(0.8);
      expect(report.coHostedForeignJoin.p95Ms).toBeLessThanOrEqual(1.5);

      // Co-hosted cross-space autonomous Rule cascade with §4.6.4.1 redaction.
      expect(report.crossSpaceRuleCascade.walRecordsWritten)
        .toBeGreaterThanOrEqual(2);
      expect(report.crossSpaceRuleCascade.rawUserAtomRedacted).toBe(true);
      expect(report.crossSpaceRuleCascade.referenceAtomPresent).toBe(true);
      expect(report.crossSpaceRuleCascade.medianMs).toBeLessThanOrEqual(6.0);
      expect(report.crossSpaceRuleCascade.p95Ms).toBeLessThanOrEqual(12.0);

      // Co-hosted M = 100 space Weaver fan-out vs. v2 serial baseline.
      expect(report.weaverFanOut.spaceCount).toBe(100);
      expect(report.weaverFanOut.totalClearedRows).toBe(100);
      expect(report.weaverFanOut.totalRefusedRows).toBe(100);
      expect(report.weaverFanOut.warm.medianMs).toBeLessThanOrEqual(10.0);
      expect(report.weaverFanOut.warm.p95Ms).toBeLessThanOrEqual(20.0);
      expect(report.weaverFanOut.cold.wokenColdSpaces).toBe(100);
      expect(report.weaverFanOut.cold.medianMs).toBeLessThanOrEqual(200.0);
      expect(report.weaverFanOut.cold.p95Ms).toBeLessThanOrEqual(300.0);
      expect(report.weaverFanOut.warmSpeedupOverV2).toBeGreaterThan(0.5);

      // Federated 0-WAN-RTT Maintained mirror join read.
      expect(report.maintainedZeroRttRead.interServerRoundTripCount).toBe(0);
      expect(report.maintainedZeroRttRead.witness.spaceDid).toBe(
        "did:key:z6MkFedRemoteB",
      );
      expect(report.maintainedZeroRttRead.witness.seq).toBeGreaterThanOrEqual(
        1,
      );
      expect(report.maintainedZeroRttRead.witness.mmrRootHex.length)
        .toBeGreaterThan(0);
      expect(report.maintainedZeroRttRead.medianMs).toBeLessThanOrEqual(0.5);
      expect(report.maintainedZeroRttRead.p95Ms).toBeLessThanOrEqual(1.5);

      // Federated 0.5-WAN-RTT delta push & Server 1 Rule WAL commit.
      expect(report.remoteWritePushAndRuleCommit.interServerRoundTripCount)
        .toBe(0.5);
      expect(report.remoteWritePushAndRuleCommit.simulatedNetworkMs).toBe(25);
      expect(report.remoteWritePushAndRuleCommit.walRecordsWritten)
        .toBeGreaterThanOrEqual(1);
      expect(report.remoteWritePushAndRuleCommit.medianMs).toBeLessThanOrEqual(
        30.0,
      );
      expect(report.remoteWritePushAndRuleCommit.p95Ms).toBeLessThanOrEqual(
        65.0,
      );

      // Federated 1.0-WAN-RTT parallel SubPlanProjection across 20 spaces & K = 4 remote servers.
      expect(report.subPlanPullWarm.remoteServerCount).toBe(4);
      expect(report.subPlanPullWarm.remoteSpaceCount).toBe(20);
      expect(report.subPlanPullWarm.wokenColdSpaces).toBe(0);
      expect(report.subPlanPullWarm.interServerRoundTripCount).toBe(1);
      expect(report.subPlanPullWarm.frontierUnchangedWireBytes).toBeLessThan(
        100,
      );
      expect(report.subPlanPullWarm.threeHopJoinedValues).toEqual([
        "m1",
        "Hello 4-server mesh",
        "rocket",
        "Alice (Verified)",
      ]);
      expect(report.subPlanPullWarm.medianMs).toBeLessThanOrEqual(55.0);
      expect(report.subPlanPullWarm.p95Ms).toBeLessThanOrEqual(90.0);

      expect(report.subPlanPullCold.remoteServerCount).toBe(4);
      expect(report.subPlanPullCold.remoteSpaceCount).toBe(20);
      expect(report.subPlanPullCold.wokenColdSpaces).toBe(20);
      expect(report.subPlanPullCold.interServerRoundTripCount).toBe(1);
      expect(report.subPlanPullCold.frontierUnchangedWireBytes).toBeLessThan(
        100,
      );
      expect(report.subPlanPullCold.medianMs).toBeLessThanOrEqual(70.0);
      expect(report.subPlanPullCold.p95Ms).toBeLessThanOrEqual(130.0);

      // Federated 1.0-WAN-RTT parallel VerifyReceiptFresh fenced commit.
      expect(report.fencedCommit.interServerRoundTripCount).toBe(1);
      expect(report.fencedCommit.verifiedGuardCount).toBe(2);
      expect(report.fencedCommit.walRecordsWritten).toBeGreaterThanOrEqual(1);
      expect(report.fencedCommit.medianMs).toBeLessThanOrEqual(55.0);
      expect(report.fencedCommit.p95Ms).toBeLessThanOrEqual(100.0);

      // Mid-lease revocation push purges mirror and fails closed in 0 WAN RTTs.
      expect(report.midLeaseRevocation.pushRoundTrips).toBe(0.5);
      expect(report.midLeaseRevocation.revokedLeaseCount).toBe(1);
      expect(report.midLeaseRevocation.postRevocationReadState).toBe(
        "unavailable",
      );
      expect(report.midLeaseRevocation.postRevocationReadRoundTrips).toBe(0);
    });

    it("throws a RangeError when pairs is less than 5", async () => {
      // Rejecting under-sampled runs enforces the >= 5 interleaved trials rule.

      await expect(runFederationSlice({ pairs: 4 })).rejects.toThrow(
        RangeError,
      );
    });
  });
});
