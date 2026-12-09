import { expect } from "@std/expect";
import { afterEach, describe, it } from "@std/testing/bdd";

import { runTopicsSlice } from "../../src/slices/topics-slice.ts";

describe("runTopicsSlice()", () => {
  // Each case uses an isolated temporary directory cleaned up in afterEach so
  // WAL SQLite databases never leak across runs.

  const tempDirs: string[] = [];

  afterEach(async () => {
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop();
      if (dir !== undefined) {
        await Deno.remove(dir, { recursive: true });
      }
    }
  });

  it("returns verified Topics bundle metrics, RE2 mention extraction, history-invariant K=50 bounds, and all 5 server demand/pull regimes", async () => {
    const tempRoot = await Deno.makeTempDir({ prefix: "cf-test-topics-" });
    tempDirs.push(tempRoot);

    const report = await runTopicsSlice({ pairs: 5, tempRoot });

    expect(report.compiledPlanHash).toMatch(/^blake3:[0-9a-f]{64}$/);
    expect(report.wasmHandlersVerified).toBe(true);

    for (
      const scale of [report.scale100, report.scale1000, report.scale10000]
    ) {
      expect(scale.sampleExtractedMention).toMatch(/^@top\/[0-9]+$/);
      expect(scale.walRecordsPerEvent).toBe(1);
      expect(scale.virtualMountedCount).toBeLessThanOrEqual(60);
      expect(scale.createTopicComputeOnly.medianMs).toBeLessThanOrEqual(0.2);
      expect(scale.createTopicComputeOnly.p95Ms).toBeLessThanOrEqual(0.8);
      expect(scale.createTopicDurableWal.medianMs).toBeLessThanOrEqual(1.5);
      expect(scale.createTopicDurableWal.p95Ms).toBeLessThanOrEqual(4.0);
    }

    expect(report.scale10000.rowsVisitedOnWindowPull).toBe(
      report.scale100.rowsVisitedOnWindowPull,
    );

    const regimes = report.fivePullRegimes;
    expect(regimes.maintainedK50.medianMs).toBeLessThanOrEqual(0.5);
    expect(regimes.maintainedK50.p95Ms).toBeLessThanOrEqual(1.0);
    expect(regimes.cliSurvey217.medianMs).toBeLessThanOrEqual(1.5);
    expect(regimes.cliSurvey217.p95Ms).toBeLessThanOrEqual(4.0);
    expect(regimes.cliSurveyWireBytes).toBeGreaterThan(10_000);
    expect(regimes.cliSurveyWireBytes).toBeLessThan(65_536);

    expect(regimes.parkedFrontierHitRowsVisited).toBe(0);
    expect(regimes.parkedFrontierHit.medianMs).toBeLessThanOrEqual(0.02);
    expect(regimes.parkedFrontierHit.p95Ms).toBeLessThanOrEqual(0.1);

    expect(regimes.parkedCatchUp50RowsVisited).toBe(50);
    expect(regimes.parkedCatchUp50.medianMs).toBeLessThanOrEqual(1.0);
    expect(regimes.parkedCatchUp50.p95Ms).toBeLessThanOrEqual(3.0);

    expect(regimes.coldOneShotWalWrites).toBe(0);
    expect(regimes.coldRetainedZeroMat).toBe(true);
    expect(regimes.coldOneShot1000.medianMs).toBeLessThanOrEqual(5.0);
    expect(regimes.coldOneShot1000.p95Ms).toBeLessThanOrEqual(8.0);

    expect(regimes.coldZeroFdsVerified).toBe(true);
    expect(regimes.coldDiskWake.medianMs).toBeLessThanOrEqual(15);
    expect(regimes.coldDiskWake.p95Ms).toBeLessThanOrEqual(40);

    expect(report.twoHopJoinWalk.joinedRowCount).toBe(2006);
    expect(report.twoHopJoinWalk.twoHopJoin2000.medianMs).toBeLessThanOrEqual(
      1.0,
    );
    expect(report.twoHopJoinWalk.handlerWalk1184.medianMs).toBeLessThanOrEqual(
      3.0,
    );
    expect(
      report.indexedSqlControl.compiledMaintainedK50.medianMs,
    ).toBeLessThanOrEqual(0.5);
    expect(
      report.indexedSqlControl.indexedSqlJsonSchema.medianMs,
    ).toBeLessThanOrEqual(1.0);
  });

  it("enforces the CFC §8.17 Alice vs. Bob backlink truth table, >64 label-cardinality spill, 500-mention hub fan-out, and 0-viewer lease expiry", async () => {
    const tempRoot = await Deno.makeTempDir({
      prefix: "cf-test-topics-stress-",
    });
    tempDirs.push(tempRoot);

    const report = await runTopicsSlice({ pairs: 5, tempRoot });

    const truth = report.backlinkTruthTable;
    expect(truth.oracleParityOk).toBe(true);
    expect(truth.aliceUserSeq).toBeGreaterThan(0);
    expect(truth.aliceSharedUniverseCount).toBe(truth.sharedUniverseOnlyCount);
    expect(truth.bobSharedUniverseCount).toBe(truth.sharedUniverseOnlyCount);
    expect(truth.aliceFailUnionCount).toBe(4);
    expect(truth.bobFailUnionStatus).toBe("refused");
    expect(truth.bobClearedCount).toBe(3);
    expect(truth.bobSkipAuditRecord?.skippedStrataCount).toBe(1);

    const stress = report.stress;
    expect(stress.uniqueConfClassRows).toBe(200);
    expect(stress.spilledOracleParityOk).toBe(true);
    expect(stress.hubIncomingDegree).toBe(500);
    expect(stress.hubProbeRowsVisited).toBe(505);
    expect(stress.idleParkedWalWrites).toBe(0);
    expect(stress.leaseExpiryRuleExecutions).toBe(1);
  });
});
