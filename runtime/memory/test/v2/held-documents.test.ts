import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { HeldDocuments } from "../../v2/held-documents.ts";

describe("HeldDocuments", () => {
  describe("instance members", () => {
    describe("intern()", () => {
      it("returns the copy given for a key no copy is held under", () => {
        const held = new HeldDocuments<object>();
        const copy = { value: 1 };

        expect(held.intern("revision", copy)).toBe(copy);
        expect(held.size).toBe(1);
      });

      it("returns the copy already held for a key, not the one given", () => {
        const held = new HeldDocuments<object>();
        const first = { value: 1 };
        held.intern("revision", first);

        expect(held.intern("revision", { value: 1 })).toBe(first);
        expect(held.size).toBe(1);
      });

      it("holds a copy of its own for each key", () => {
        const held = new HeldDocuments<object>();
        const first = { value: 1 };
        const second = { value: 2 };
        held.intern("first", first);

        expect(held.intern("second", second)).toBe(second);
        expect(held.size).toBe(2);
      });
    });

    describe("get()", () => {
      it("returns the copy held under a key", () => {
        const held = new HeldDocuments<object>();
        const copy = { value: 1 };
        held.intern("revision", copy);

        expect(held.get("revision")).toBe(copy);
      });

      it("returns `undefined` for a key no copy is held under", () => {
        const held = new HeldDocuments<object>();
        held.intern("revision", { value: 1 });

        expect(held.get("another")).toBeUndefined();
      });
    });

    describe("clear()", () => {
      it("forgets every copy, so the next one interned under a key is held", () => {
        const held = new HeldDocuments<object>();
        const first = { value: 1 };
        const second = { value: 1 };
        held.intern("revision", first);

        held.clear();

        expect(held.size).toBe(0);
        expect(held.get("revision")).toBeUndefined();
        expect(held.intern("revision", second)).toBe(second);
      });
    });
  });
});
