import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type { Ctx } from "../types.ts";
import { placeholder } from "./placeholder.ts";

describe("placeholder", () => {
  it("returns a gray view pointing at how to add a tile", async () => {
    const ctx: Ctx = {
      runs: () => Promise.reject(new Error("not read")),
      runsFor: () => Promise.reject(new Error("not read")),
      env: () => undefined,
    };
    expect(await placeholder.collect(ctx)).toEqual({
      status: "unknown",
      value: "—",
      sub: "see dashboard/README.md",
    });
  });
});
