import { expect } from "@std/expect";
import { describe, it } from "@std/testing/bdd";

import { runHeapProfileSlice } from "../../benchmarks/heap-profile-slice.ts";

describe("runHeapProfileSlice()", () => {
  it("returns zero `.wasm` linear memory growth, bounded `mat` checkpoints, and zero `Cold` pull WAL writes", async () => {
    const report = await runHeapProfileSlice({
      scales: [100, 1_000],
      multiSpaceCount: 12,
      wasmExecIterations: 500,
      burstHistoricalVotes: 1_000,
    });

    expect(report.wasmEngine.wasmBinaryBytes).toBeGreaterThan(64 * 1024);
    expect(report.wasmEngine.wasmBinaryBytes).toBeLessThan(128 * 1024);
    expect(report.wasmEngine.wasmLinearMemoryInitBytes).toBeGreaterThan(0);
    expect(report.wasmEngine.wasmLinearMemoryGrowthBytes).toBe(0);

    expect(report.perSpaceScales.map((s) => s.rowCount)).toEqual([100, 1_000]);
    const [scale100, scale1000] = report.perSpaceScales;
    expect(scale100.viewportLimit).toBe(50);
    expect(scale1000.sqliteDiskBytes).toBeGreaterThan(scale100.sqliteDiskBytes);
    // The `top_k(50)` checkpoint caps stored rows at `max(4K, 256) = 256`,
    // keeping the checkpoint well below 128 KiB even as base rows scale 10x.
    expect(scale1000.matCheckpointBytes).toBeGreaterThan(0);
    expect(scale1000.matCheckpointBytes).toBeLessThan(128 * 1024);

    expect(report.pullRegimesHeap.coldPullRowCount).toBe(1_000);
    expect(report.pullRegimesHeap.coldPullWalRecordsWritten).toBe(0);
    expect(report.pullRegimesHeap.topics217WireBytes).toBeGreaterThan(0);
    expect(report.pullRegimesHeap.topics217WireBytes).toBeLessThan(40 * 1024);

    expect(report.cfcInterningHeap.representedRowCount).toBe(10_000);
    expect(report.cfcInterningHeap.distinctConfClasses).toBe(16);
    expect(report.cfcInterningHeap.distinctIntegRecords).toBe(32);

    expect(report.lunchPollBurstHeap.historicalVotes).toBe(1_000);
    expect(report.lunchPollBurstHeap.burstVoteCount).toBe(100);
    expect(report.lunchPollBurstHeap.postBurstRssBytes).toBeGreaterThan(0);

    expect(report.multiSpacePoolHeap.spaceCount).toBe(12);
    expect(report.multiSpacePoolHeap.totalSqliteDiskBytes).toBeGreaterThan(0);
  });
});
