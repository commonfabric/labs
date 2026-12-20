import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { when } from "../time.ts";

describe("when()", () => {
  it("wraps pre-epoch seconds and Gregorian cycles in UTC", () => {
    expect(when(0)).toBe("Jan 01, 00:00 UTC");
    expect(when(-1)).toBe("Dec 31, 23:59 UTC");
    expect(when(-1 - 5 * 146097 * 86400)).toBe("Dec 31, 23:59 UTC");
    expect(when(-58060800)).toBe("Feb 29, 00:00 UTC");
  });
});
