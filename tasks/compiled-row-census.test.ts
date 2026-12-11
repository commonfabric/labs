import { test } from "@commonfabric/test-support/test";
import { assertEquals, assertThrows } from "@std/assert";
import { measure } from "./compiled-row-census.ts";

test("row census counts nested pattern bodies and excludes type signatures", () => {
  const dir = "row-patterns/samples";
  const path = dir + "/route-board-captured.ts";
  const report = measure([path], [dir]);
  assertEquals(report.directories, [dir]);
  // Three handlers, three patterns, two providers, two filters, one row projection.
  assertEquals(report.modules[0], {
    path,
    checkerAcceptedModule: true,
    bodies: 11,
    bodiesWithDiagnostics: 0,
    diagnosticCounts: {},
    reportedConstructs: {},
  });
  assertThrows(() => measure([], [dir]), Error, "at least one source module");
});
