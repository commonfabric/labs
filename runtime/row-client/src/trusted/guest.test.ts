/** Checks the frame boundary against conjunctive guest delivery labels. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { browserWasm, unitOnly } from "../../integration/browser.ts";
import { bindWasmCore } from "../worker/wasm.ts";
import { guestCanWrite } from "./guest.ts";

describe("Guest delivery", () => {
  it("rejects malformed labels before calling the core", () => {
    const core = {
      guestCanWrite(): never {
        throw new Error("Invalid label reached Wasm");
      },
    };
    expect(guestCanWrite(core, [[]], { requires: [] })).toBe(false);
    expect(guestCanWrite(core, [], { requires: [{ expires: -1 }] })).toBe(
      false,
    );
  });

  it(
    "requires every clause and allows narrower alternatives and earlier expiry",
    { ignore: unitOnly },
    async () => {
      const { instance } = await WebAssembly.instantiate(await browserWasm());
      const core = bindWasmCore(instance.exports);
      const observed = [["alice", "bob"], "team", { expires: 9 }];
      expect(
        guestCanWrite(core, observed, {
          requires: ["alice", "team", { expires: 8 }],
        }),
      ).toBe(true);
      for (
        const requires of [
          ["alice", { expires: 9 }],
          [["alice", "eve"], "team", { expires: 9 }],
          ["bob", "team", { expires: 10 }],
          [[], "team", { expires: 9 }],
        ]
      ) {
        expect(guestCanWrite(core, observed, { requires })).toBe(false);
      }
      expect(
        guestCanWrite(core, [], {
          requires: [],
          requiresIntegrity: ["AuthoredBy"],
        }),
      ).toBe(false);
    },
  );
});
