/** Checks the text of projected values, without a browser. */

import { expect } from "@std/expect";

import type { StructuralType } from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { outputText } from "../src/row/projected-rows.ts";

describe("outputText()", () => {
  it("shows `null` and the value of a nullable field without a case name", () => {
    const type: StructuralType = {
      kind: "union",
      fields: ["null", "string"].map((name, id) => ({
        id,
        name: String(id),
        label: "",
        optional: false,
        type: { kind: "scalar", name },
      })),
    };
    expect(outputText(type, { kind: "union", tag: 0, value: { kind: "unit" } }))
      .toBe("null");
    expect(
      outputText(type, {
        kind: "union",
        tag: 1,
        value: { kind: "text", value: "2026-01-02" },
      }),
    ).toBe("2026-01-02");
  });
});
