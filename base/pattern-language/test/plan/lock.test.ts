import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { emptyPlanLock } from "./lock.ts";

describe("lock", () => {
  it("writes the bytes that the compiler writes for an empty lock", () => {
    // The compiler's lock tests compare this file with the Rust writer.
    const expected = Deno.readTextFileSync(
      new URL("./empty.plan.lock", import.meta.url),
    );

    expect(emptyPlanLock("0123456789abcdef".repeat(4))).toBe(expected);
  });
});
