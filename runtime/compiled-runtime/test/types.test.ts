import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { createWorkCounters } from "@commonfabric/compiled-runtime";
import {
  createWorkCountersForTestingOnly,
} from "@commonfabric/compiled-runtime/for-testing-only";

describe("types", () => {
  describe("createWorkCounters()", () => {
    it("returns a zero-initialized work-counter accumulator", () => {
      const counters = createWorkCounters();
      expect(counters).toEqual({
        rowsVisited: 0,
        indexSeeks: 0,
        cfcChecks: 0,
        walRecordsWritten: 0,
        walBytesWritten: 0,
        domSlotMutations: 0,
        clientRoundTripCount: 0,
        interServerRoundTripCount: 0,
      });
    });

    it("returns independent counter instances across calls", () => {
      const a = createWorkCounters();
      const b = createWorkCountersForTestingOnly();
      a.rowsVisited = 7;
      expect(b.rowsVisited).toBe(0);
    });
  });
});
