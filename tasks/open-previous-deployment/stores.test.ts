import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { grantRecord } from "./stores.ts";

describe("stores", () => {
  describe("grantRecord()", () => {
    it("encodes a version, a tag and a map of five fields", () => {
      const record = new TextDecoder("latin1").decode(grantRecord("did:x"));
      expect(record.slice(0, 3)).toBe("\u0001\u0000\u2026");
      expect(record).toContain("\u00a4kind\u00a4send");
      expect(record).toContain("\u00a4user\u00a5did:x");
      expect(record.endsWith("\u00a8deadline\u00c0")).toBe(true);
    });
  });
});
