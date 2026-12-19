import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { loadBinarySuites } from "./binaries.ts";

describe("release build", () => {
  it("records one build for the server and CLI", () => {
    const suites = loadBinarySuites();
    expect(suites.map((s) => s.units)).toEqual([["cf"]]);
    expect(
      suites[0].locate({
        test: { k: "gate", s: "repo", n: "build-binary cf" },
      }),
    ).toEqual({ level: "unit", unit: "cf" });
  });
});
