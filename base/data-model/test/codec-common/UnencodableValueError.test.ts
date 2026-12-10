import { expect } from "@std/expect";

import { assertAcyclicFabricValue, type FabricValue } from "@";
import { CodecRegistry, UnencodableValueError } from "@/codec-common";
import { JsonCodecEngine } from "@/codec-json";
import { JSON_FORMAT } from "@/codec-json/interface.ts";
import { newDefaultJsonCodecEngine } from "@/codecs.ts";
import { FabricError } from "@/fabric-instances";
import { FabricKeyPair } from "@/fabric-primitives";
import { describe, it } from "@commonfabric/test-support/test";

/**
 * Returns what `fn` throws, having checked that it is an
 * `UnencodableValueError`.
 */
function refusalOf(fn: () => unknown): UnencodableValueError {
  let thrown: unknown = undefined;
  try {
    fn();
  } catch (e) {
    thrown = e;
  }

  expect(thrown).toBeInstanceOf(UnencodableValueError);
  return thrown as UnencodableValueError;
}

describe("UnencodableValueError", () => {
  describe("constructor()", () => {
    it("builds an `Error` with the given kind and message, named for its class", () => {
      const e = new UnencodableValueError("cycle", "boom");

      expect(e).toBeInstanceOf(Error);
      expect(e.name).toBe("UnencodableValueError");
      expect(e.kind).toBe("cycle");
      expect(e.message).toBe("boom");
    });

    it("exposes no own enumerable property but `name`", () => {
      expect(Object.keys(new UnencodableValueError("no-codec", "boom")))
        .toEqual(["name"]);
    });
  });

  describe("refusals", () => {
    // Each case drives one refusal through a public entry point, and pins the
    // message as well as the kind, since logs and other tests match on it.

    it("is thrown, of kind `cycle`, encoding a value that contains itself", () => {
      const cyclic: FabricValue[] = [];
      cyclic.push(cyclic);
      const e = refusalOf(() => newDefaultJsonCodecEngine().encode(cyclic));

      expect(e.name).toBe("UnencodableValueError");
      expect(e.kind).toBe("cycle");
      expect(e.message).toBe("Circular reference detected during encoding");
    });

    it("is thrown, of kind `cycle`, by `assertAcyclicFabricValue()` given a value that contains itself", () => {
      const cyclic: Record<string, FabricValue> = {};
      cyclic.self = cyclic;
      const e = refusalOf(() => assertAcyclicFabricValue(cyclic));

      expect(e.name).toBe("UnencodableValueError");
      expect(e.kind).toBe("cycle");
      expect(e.message).toBe("Cannot encode a cyclic Fabric value");
    });

    it("is thrown, of kind `no-codec`, encoding an instance of a class the registry lacks", () => {
      const engine = new JsonCodecEngine({
        registry: new CodecRegistry(JSON_FORMAT),
      });
      const e = refusalOf(() =>
        engine.encode(FabricError.fromNativeError(new Error("boom")))
      );

      expect(e.name).toBe("UnencodableValueError");
      expect(e.kind).toBe("no-codec");
      expect(e.message).toBe(
        "No codec registered for `FabricSpecialObject` subclass `FabricError`.",
      );
    });

    it("is thrown, of kind `no-codec`, encoding a unique symbol", () => {
      const e = refusalOf(() =>
        newDefaultJsonCodecEngine().encode(Symbol("nope"))
      );

      expect(e.name).toBe("UnencodableValueError");
      expect(e.kind).toBe("no-codec");
      expect(e.message).toBe(
        'Cannot encode symbol `Symbol("nope")`: no applicable codec.',
      );
    });

    it("is thrown, of kind `no-codec`, encoding a registered symbol whose key is past the limit", () => {
      const e = refusalOf(() =>
        newDefaultJsonCodecEngine().encode([Symbol.for("s".repeat(1025))])
      );

      expect(e.name).toBe("UnencodableValueError");
      expect(e.kind).toBe("no-codec");
      expect(e.message).toBe(
        `Cannot encode symbol \`@${"s".repeat(46)}...\`: no applicable codec.`,
      );
    });

    it("is thrown, of kind `reserved-record-key`, encoding a record with a key this runtime reserves", () => {
      const value = Object.defineProperty({ a: 1 }, "constructor", {
        value: "payload",
        enumerable: true,
        configurable: true,
        writable: true,
      });
      const e = refusalOf(() => newDefaultJsonCodecEngine().encode(value));

      expect(e.name).toBe("UnencodableValueError");
      expect(e.kind).toBe("reserved-record-key");
      expect(e.message).toBe(
        "Cannot encode an object with a key this runtime reserves: " +
          "`constructor`",
      );
    });

    it("is thrown, of kind `record-key-too-long`, encoding a record whose key is past the limit", () => {
      const e = refusalOf(() =>
        newDefaultJsonCodecEngine().encode({ ["k".repeat(1025)]: 1 })
      );

      expect(e.name).toBe("UnencodableValueError");
      expect(e.kind).toBe("record-key-too-long");
      expect(e.message).toBe(
        "Cannot encode a record key of 1025 code points, past the limit of " +
          `1024: \`"${"k".repeat(46)}...\``,
      );
    });

    it("is thrown, of kind `unwritable-state`, encoding a key pair that holds handles", async () => {
      const pair = await crypto.subtle.generateKey("Ed25519", false, [
        "sign",
        "verify",
      ]);
      const e = refusalOf(() =>
        newDefaultJsonCodecEngine().encode([new FabricKeyPair(pair)])
      );

      expect(e.name).toBe("UnencodableValueError");
      expect(e.kind).toBe("unwritable-state");
      expect(e.message).toBe(
        "Cannot encode a key pair that holds handles: a `CryptoKey` has no " +
          "JSON representation.",
      );
    });
  });
});
