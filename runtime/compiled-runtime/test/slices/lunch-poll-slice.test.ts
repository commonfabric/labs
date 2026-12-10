import { expect } from "@std/expect";
import { afterEach, describe, it } from "@std/testing/bdd";

import { runLunchPollSlice } from "../../benchmarks/lunch-poll-slice.ts";

describe("runLunchPollSlice()", () => {
  // Each case uses an isolated temporary directory removed in afterEach so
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

  it("returns verified bundle metadata, history-invariant work counters, and passing CRUD/convergence/attribution targets across N=100 and N=10,000", async () => {
    const tempRoot = await Deno.makeTempDir({ prefix: "cf-test-lunch-" });
    tempDirs.push(tempRoot);

    const report = await runLunchPollSlice({ pairs: 5, tempRoot });

    expect(report.compiledPlanHash).toMatch(/^blake3:[0-9a-f]{64}$/);
    expect(report.wasmHandlersVerified).toBe(true);
    expect(report.walRecordsPerEvent).toBe(1);
    expect(report.rowsVisitedAt10000).toBe(report.rowsVisitedAt100);

    for (const scale of [report.scale100, report.scale10000]) {
      expect(scale.oracleParityOk).toBe(true);
      expect(scale.localFeedbackRoundTrips).toBe(0);
      expect(scale.localFeedback.medianMs).toBeLessThanOrEqual(16.7);
      expect(scale.localFeedback.p95Ms).toBeLessThanOrEqual(50);

      expect(scale.durableConfirmationRoundTrips).toBe(1);
      expect(scale.durableConfirmation.medianMs).toBeLessThanOrEqual(100);
      expect(scale.durableConfirmation.p95Ms).toBeLessThanOrEqual(200);

      expect(scale.sharedCrudRoundTrips).toBe(1);
      expect(scale.sharedCrudSecondViewer.medianMs).toBeLessThanOrEqual(100);
      expect(scale.sharedCrudSecondViewer.p95Ms).toBeLessThanOrEqual(250);

      expect(scale.threeViewerConvergence.medianMs).toBeLessThanOrEqual(150);
      expect(scale.threeViewerConvergence.p95Ms).toBeLessThanOrEqual(300);

      expect(scale.tenViewerConvergence.medianMs).toBeLessThanOrEqual(150);
      expect(scale.tenViewerConvergence.p95Ms).toBeLessThanOrEqual(300);

      expect(scale.concurrentBurst100.medianMs).toBeLessThanOrEqual(60);
      expect(scale.concurrentBurst100.p95Ms).toBeLessThanOrEqual(100);
    }

    expect(report.attribution100.rounds).toBe(5);
    expect(report.attribution10000.rounds).toBe(5);
    expect(
      report.attribution10000.armDCompiledRelational.medianMs,
    ).toBeLessThan(report.attribution10000.armALegacyJsonSchema.medianMs);
    expect(
      report.attribution10000.armDCompiledRelational.medianMs,
    ).toBeLessThan(report.attribution10000.armCUnfusedColdScan.medianMs);
  });

  it("invalidates Parked freshness frontiers on timezone midnight rollover with zero commits and passes §8.10.7 crash/outbox recovery", async () => {
    const tempRoot = await Deno.makeTempDir({ prefix: "cf-test-lunch-drill-" });
    tempDirs.push(tempRoot);

    const report = await runLunchPollSlice({ pairs: 5, tempRoot });

    expect(report.timezoneRollover.initialWarmHit).toBe(false);
    expect(report.timezoneRollover.sameBucketHit).toBe(true);
    expect(report.timezoneRollover.midnightCrossedHit).toBe(false);
    expect(report.timezoneRollover.nextBucketRepeatHit).toBe(true);
    expect(report.timezoneRollover.walRecordsWritten).toBe(0);

    expect(report.crashDrill.idempotentLogicalDeliveries).toBe(1);
    expect(report.crashDrill.idempotentOutcomeStatus).toBe("sent");
    expect(report.crashDrill.idempotentSeqStrictlyLater).toBe(true);
    expect(report.crashDrill.nonIdempotentPostFenceDeliveries).toBe(0);
    expect(report.crashDrill.nonIdempotentOutcomeStatus).toBe(
      "fenced-ambiguous",
    );
    expect(report.crashDrill.threeReplicasConverged).toBe(true);
    expect(report.crashDrill.zeroNegativeMultiplicities).toBe(true);
  });
});
