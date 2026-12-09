/**
 * Symbols on the wire, which is possible only because the registry makes some
 * of them nameable.
 *
 * An interned symbol is fully described by its key, so encoding is writing
 * that key down and decoding is asking the registry for the same symbol back.
 * Encoding and decoding here happen in one realm, which is why the round trip
 * returns the identical instance: `Symbol.for()` reaches one registry per
 * agent, and what a codec promises across a boundary is internedness rather
 * than identity. A unique symbol has no key, and is refused because nothing
 * about it could be written down and recovered.
 *
 * The codec is generic over the encoded type, so this instantiates it at one
 * and the behavior is the same at any.
 */

import { expect } from "@std/expect";

import {
  CODEC_TYPE_TAGS,
  NULL_LIVE_ENVIRONMENT,
  SymbolCodec,
} from "@/codec-common";
import type { JsonCodecValue } from "@/codec-json/interface.ts";
import { describe, it } from "@commonfabric/test-support/test";

// An `Encoded` that cannot hold a registry key cannot be constructed at, since
// the format has to hand in the embedding and no honest one exists. This covers
// `never` as well, which no `extends` clause can exclude. Each line is its own
// differential: `@ts-expect-error` fails when the line it marks stops erroring.
// @ts-expect-error -- no `(key: string) => number` exists.
const _refusesNumber = new SymbolCodec<number>((key) => key);
// @ts-expect-error -- nor a `(key: string) => never`.
const _refusesNever = new SymbolCodec<never>((key) => key);
// A format cannot wrap the key in something its own union admits either, since
// `decode()` accepts only a string and would refuse what that emitted.
// @ts-expect-error -- an object is not `JsonCodecValue & string`.
const _refusesAWrapper = new SymbolCodec<JsonCodecValue>((key) => ({ key }));

describe("SymbolCodec", () => {
  const codec = new SymbolCodec<JsonCodecValue>((key) => key);
  const expectedTag = CODEC_TYPE_TAGS.Symbol;
  const env = NULL_LIVE_ENVIRONMENT;

  // A codec whose format allows a key of four code points, and keys on either
  // side of that. Each of the two closest holds characters outside the Basic
  // Multilingual Plane and a lone surrogate, so that its length in code units
  // is past the limit whether or not its length in code points is.
  const limited = new SymbolCodec<JsonCodecValue>((key) => key, 4);
  const keysWithin = ["", "abcd", "\u{1F600}\u{1F600}\ud800k"];
  const keysPast = ["abcde", "\u{1F600}\u{1F600}\ud800kk", "x".repeat(9)];

  describe("instance members", () => {
    describe("recognizedTypeTag", () => {
      it("is the `Symbol` wire type tag", () => {
        expect(codec.recognizedTypeTag).toBe(expectedTag);
      });
    });

    describe("canEncode()", () => {
      it("claims interned symbols, rejects unique ones", () => {
        // Unique symbols have no registry key, so the codec declines them; this
        // is what lets a default-configured environment fail loudly rather than
        // silently flatten the symbol.
        expect(codec.canEncode(Symbol("nope"))).toBe(false);
        // Registry-interned symbols are claimed.
        expect(codec.canEncode(Symbol.for("yes"))).toBe(true);
      });

      it("returns `true` for a symbol whose key is within the limit, counted in code points", () => {
        for (const key of keysWithin) {
          expect({ key, claimed: limited.canEncode(Symbol.for(key)) })
            .toEqual({ key, claimed: true });
        }
      });

      it("returns `false` for a symbol whose key is past the limit", () => {
        for (const key of keysPast) {
          expect({ key, claimed: limited.canEncode(Symbol.for(key)) })
            .toEqual({ key, claimed: false });
        }
      });

      it("returns `true` for a key of any length given no limit", () => {
        expect(codec.canEncode(Symbol.for("x".repeat(2 ** 16)))).toBe(true);
      });

      it("returns `false` for a value that is not a symbol", () => {
        expect(codec.canEncode("yes")).toBe(false);
        expect(limited.canEncode("yes")).toBe(false);
      });
    });

    describe("encode()", () => {
      it('encodes `Symbol.for("foo")` to its registry key', () => {
        expect(codec.encode(Symbol.for("foo"), env)).toBe("foo");
      });

      it('encodes `Symbol.for("")` (empty key)', () => {
        expect(codec.encode(Symbol.for(""), env)).toBe("");
      });
    });

    describe("canDecode()", () => {
      it("returns `true` for string state", () => {
        expect(codec.canDecode("some-key")).toBe(true);
      });

      it("returns `false` for state that is not a string", () => {
        expect(codec.canDecode(42)).toBe(false);
      });

      it("returns `true` for a state within the limit, counted in code points", () => {
        for (const key of keysWithin) {
          expect({ key, accepted: limited.canDecode(key) })
            .toEqual({ key, accepted: true });
        }
      });

      it("returns `false` for a state past the limit", () => {
        for (const key of keysPast) {
          expect({ key, accepted: limited.canDecode(key) })
            .toEqual({ key, accepted: false });
        }
      });

      it("returns `true` for a string of any length given no limit", () => {
        expect(codec.canDecode("x".repeat(2 ** 16))).toBe(true);
      });
    });

    describe("round trip encode-decode", () => {
      it("round-trips an interned symbol to the same registry instance", () => {
        const result = codec.decode(
          expectedTag,
          codec.encode(Symbol.for("hello"), env),
          env,
        );
        expect(typeof result).toBe("symbol");
        expect(result).toBe(Symbol.for("hello"));
      });

      it("round-trips a key with non-ASCII characters", () => {
        const key = "café-☕-\u{1F600}";
        const result = codec.decode(
          expectedTag,
          codec.encode(Symbol.for(key), env),
          env,
        );
        expect(result).toBe(Symbol.for(key));
      });
    });
  });
});
