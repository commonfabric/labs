import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { vectorChecks } from "./vectors.ts";

describe("conformance", () => {
  it("verifies every shared vector and both row deliveries", () => {
    expect(
      Object.fromEntries(
        Object.entries(vectorChecks).map(([k, f]) => [k, f()]),
      ),
    ).toEqual({
      messages: 124,
      addresses: 156,
      delegations: 82,
      identity: 12,
    });
  });
});
