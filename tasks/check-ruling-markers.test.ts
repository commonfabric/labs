import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { checkRulingMarkers } from "./check-ruling-markers.ts";

const rows = {
  built: ["LABEL-97"],
  open: ["SPACE-16"],
  ruled: ["LABEL-96"],
};

describe("checkRulingMarkers()", () => {
  it("lists each site, counting repeated markers separately from files and requirements", () => {
    const rust = "runtime/core/kernel/src/lib.rs";
    const client = "runtime/row-client/src/client.ts";
    const result = checkRulingMarkers([
      [rust, "// RULING-PENDING(LABEL-97)."],
      [client, "\r\n/** RULING-PENDING(SPACE-16) RULING-PENDING(LABEL-97) */"],
    ], rows);
    expect(result).toEqual({
      totalOccurrences: 3,
      uniqueRequirements: 2,
      fileCount: 2,
      requirements: ["LABEL-97", "SPACE-16"],
      files: [rust, client],
      sites: [
        { file: rust, line: 1, id: "LABEL-97" },
        { file: client, line: 2, id: "SPACE-16" },
        { file: client, line: 2, id: "LABEL-97" },
      ],
      errors: [],
    });
  });

  it("reports a stale marker even beside a valid one", () => {
    const result = checkRulingMarkers([
      ["a.ts", "\n// RULING-PENDING(LABEL-97) RULING-NEEDED(SPACE-16)"],
      ["b.rs", "// RULING-NEEDED"],
    ], rows);
    expect(result.errors).toEqual([
      "a.ts:2 stale RULING-NEEDED marker",
      "b.rs:1 stale RULING-NEEDED marker",
    ]);
  });

  it("rejects malformed arguments without losing later markers on the line", () => {
    for (
      const suffix of [
        "",
        "()",
        " (LABEL-97)",
        "(label-97)",
        "(LABEL-97",
        "(LABEL-97,SPACE-16)",
        "(LABEL-0)",
        "(LABEL-01)",
        "(LABEL-97)garbage",
        "(garbage)",
      ]
    ) {
      const result = checkRulingMarkers([
        ["a.rs", `\n\n// RULING-PENDING${suffix} RULING-PENDING(LABEL-97)`],
      ], rows);
      expect(result.errors).toEqual(["a.rs:3 malformed RULING-PENDING marker"]);
      expect(result.requirements).toEqual(["LABEL-97"]);
    }
  });

  it("distinguishes unknown requirements from owner rulings", () => {
    const result = checkRulingMarkers([
      ["a.tsx", "// RULING-PENDING(LABEL-97) RULING-PENDING(LABEL-999)"],
      ["b.rs", "\n// RULING-PENDING(LABEL-96)"],
    ], rows);
    expect(result.errors).toEqual([
      "a.tsx:1 unknown requirement LABEL-999",
      "b.rs:2 already ruled requirement LABEL-96",
    ]);
  });

  it("requires a marker for every built proposal even when no markers remain", () => {
    const result = checkRulingMarkers([["file.ts", ""]], rows);
    expect(result.errors).toEqual(["Missing RULING-PENDING(LABEL-97)"]);
  });
});
