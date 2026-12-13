import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/abi/vectors/messages.json" with {
  type: "json",
};
import { decodeResolution, encodeResolution } from "./mod.ts";

describe("Address resolution", () => {
  for (
    const v of [...vectors.resolution.accepted, ...vectors.resolution.skipped]
  ) {
    const name = "canonical" in v ? "skips extensions in " : "round trips ";
    it(name + v.name, () => {
      const message = decodeResolution(Uint8Array.fromHex(v.hex));
      const tagged = { ...message, session: 42 };
      expect(decodeResolution(encodeResolution(tagged))).toEqual(tagged);
      const value = message.kind === "resolve"
        ? message
        : { ...message, seq: String(message.seq) };
      expect(value).toEqual(v.value);
      expect(encodeResolution(message).toHex()).toEqual(
        "canonical" in v ? v.canonical : v.hex,
      );
    });
  }
  for (const v of vectors.resolution.refused) {
    it("refuses " + v.name, () => {
      expect(() => decodeResolution(Uint8Array.fromHex(v.hex))).toThrow();
    });
  }
});
