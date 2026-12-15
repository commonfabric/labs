/** Checks the frame boundary against conjunctive guest delivery labels. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { guestCanWrite } from "./guest.ts";

describe("Guest delivery", () => {
  it("requires every clause and allows narrower alternatives and earlier expiry", () => {
    const observed = [["alice", "bob"], "team", { expires: 9 }];
    expect(
      guestCanWrite(observed, { requires: ["alice", "team", { expires: 8 }] }),
    ).toBe(true);
    for (
      const requires of [
        ["alice", { expires: 9 }],
        [["alice", "eve"], "team", { expires: 9 }],
        ["bob", "team", { expires: 10 }],
        [[], "team", { expires: 9 }],
      ]
    ) {
      expect(guestCanWrite(observed, { requires })).toBe(false);
    }
  });

  it("cannot supply a destination integrity witness", () => {
    expect(
      guestCanWrite([], { requires: [], requiresIntegrity: ["AuthoredBy"] }),
    ).toBe(false);
  });
});
