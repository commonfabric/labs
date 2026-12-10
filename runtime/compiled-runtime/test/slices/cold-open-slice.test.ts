import { afterEach, describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";

import { runColdOpenSlice } from "../../benchmarks/cold-open-slice.ts";
import {
  MAX_FIRST_SCREEN_WIRE_BYTES,
  MAX_MODE_B_SHIM_BYTES,
  MAX_MODE_C_COMPOSER_SHIM_BYTES,
} from "../../src/ui/mod.ts";

describe("cold-open-slice", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0, tempDirs.length)) {
      Deno.removeSync(dir, { recursive: true });
    }
  });

  describe("runColdOpenSlice()", () => {
    it("returns invariant work counters across N = 100 and N = 10,000, < 64 KiB wire payloads, 1-RTT delivery, and passing first-time Home and TrustedSurface gates", async () => {
      // Allocate an explicit temp root so afterEach cleans all SQLite artifacts.

      const tempRoot = Deno.makeTempDirSync({ prefix: "cf-test-slice-c-" });
      tempDirs.push(tempRoot);

      const report = await runColdOpenSlice({ pairs: 5, tempRoot });

      expect(report.pairs).toBe(5);
      expect(report.rttMs).toBe(50);
      expect(report.wasmModuleByteLength).toBeLessThan(131_072);
      expect(report.modeComparisons).toHaveLength(12);
      expect(report.scaleInvarianceChecks).toHaveLength(6);

      for (const check of report.scaleInvarianceChecks) {
        expect(check.invariant).toBe(true);
        expect(check.rowsVisitedAt10000).toBe(check.rowsVisitedAt100);
      }

      for (const entry of report.modeComparisons) {
        expect(entry.clientRoundTripCount).toBe(1);
        expect(entry.wireBytes).toBeLessThanOrEqual(
          MAX_FIRST_SCREEN_WIRE_BYTES,
        );
        expect(entry.medianMs).toBeGreaterThanOrEqual(50);
        expect(entry.p95Ms).toBeGreaterThanOrEqual(entry.medianMs);

        if (entry.surface === "FabriChatRoom") {
          expect(entry.visibleRowCount).toBe(50);
          expect(entry.companionRowCount).toBe(5);
        } else {
          expect(entry.visibleRowCount).toBe(8);
          expect(entry.companionRowCount).toBe(13);
        }

        if (entry.mode === "mode-b") {
          expect(entry.shimBytes).toBeLessThan(MAX_MODE_B_SHIM_BYTES);
        }
        if (entry.mode === "mode-c") {
          expect(entry.shimBytes).toBeLessThan(MAX_MODE_C_COMPOSER_SHIM_BYTES);
          expect(entry.domSlotMutations).toBe(0);
          expect(entry.headFlushAtMs).toBe(25);
          if (entry.surface === "FabriChatRoom") {
            expect(entry.blockedSlotCount).toBe(1);
          }
        }
      }

      expect(report.firstTimeHomeCreation.walCommitsCount).toBe(3);
      expect(report.firstTimeHomeCreation.walRecordsWritten).toBe(3);
      expect(report.firstTimeHomeCreation.clientRoundTripCount).toBe(1);
      expect(report.firstTimeHomeCreation.wireBytes).toBeLessThanOrEqual(
        MAX_FIRST_SCREEN_WIRE_BYTES,
      );
      expect(report.firstTimeHomeCreation.onboardingIntentQueued).toBe(true);
      expect(report.firstTimeHomeCreation.spaceDidsCreated).toHaveLength(3);
      expect(report.firstTimeHomeCreation.medianMs).toBeLessThanOrEqual(500);
      expect(report.firstTimeHomeCreation.p95Ms).toBeLessThanOrEqual(1_000);

      expect(report.trustedDisclosureApproval.historicalMessageCount).toBe(
        10_000,
      );
      expect(report.trustedDisclosureApproval.clientRoundTripCount).toBe(1);
      expect(report.trustedDisclosureApproval.walRecordsWritten)
        .toBeGreaterThanOrEqual(1);
      expect(report.trustedDisclosureApproval.tamperedArgsIgnored).toBe(true);
      expect(report.trustedDisclosureApproval.receiptFreshVerified).toBe(true);
      expect(report.trustedDisclosureApproval.grantCommitted).toBe(true);
      expect(report.trustedDisclosureApproval.verifyGestureMedianUs)
        .toBeLessThan(250);
    });

    it("throws a RangeError when pairs is less than 5", async () => {
      // Rejecting under-sampled runs enforces the >= 5 interleaved trials rule.

      await expect(runColdOpenSlice({ pairs: 3 })).rejects.toThrow(RangeError);
    });
  });
});
