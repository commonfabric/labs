import { expect } from "@std/expect";

import { bigintToUnpaddedBase64url } from "@commonfabric/bytes/bigint";
import { describe, it } from "@commonfabric/test-support/test";

import type { FabricInstance, FabricValue } from "@";
import { ProblematicStateError, UnknownValue } from "@/codec-common";
import { jsonFromFabricValue } from "@/codecs.ts";
import {
  BaseFabricInstance,
  DEEP_CLONE_CORE,
  DEEP_FREEZE,
  IS_DEEP_FROZEN,
  SHALLOW_UNFROZEN_CLONE,
} from "@/fabric-bases";
import { FabricError, FabricLink, FabricMap } from "@/fabric-instances";
import {
  FabricBytes,
  FabricKeyPair,
  FabricUnavailable,
  UNAVAILABLE_PENDING,
} from "@/fabric-primitives";
import {
  fabricValueOfTextWithModsForTestingOnly,
  type FixtureRequirements,
  meetsRequirementsForTestingOnly,
  probesOfForTestingOnly,
  requirementsOfForTestingOnly,
  SIZE_FLOORS_FOR_TESTING_ONLY,
  type TextWithMods,
  textWithModsOfForTestingOnly,
} from "@/for-testing-only.ts";

/** A `FabricInstance` of a class neither class table names. */
class OtherInstance extends BaseFabricInstance {
  //
  // Unreached stubs
  //
  // Probing an instance reads none of these.
  //

  [DEEP_FREEZE](_subFreeze: (value: FabricValue) => FabricValue): FabricValue {
    throw new Error("not implemented");
  }

  [IS_DEEP_FROZEN](
    _subIsDeepFrozen: (value: FabricValue) => boolean,
  ): boolean {
    throw new Error("not implemented");
  }

  [DEEP_CLONE_CORE](_frozen: boolean): FabricInstance {
    throw new Error("not implemented");
  }

  protected [SHALLOW_UNFROZEN_CLONE](): FabricInstance {
    return new OtherInstance();
  }
}

/**
 * Returns the JSON text of a record of `count` members, their keys in UTF-8
 * order.
 */
function recordBodyOf(count: number): string {
  const members = Array.from(
    { length: count },
    (_, i) => `"k${String(i).padStart(6, "0")}":${i}`,
  );
  return `{${members.join(",")}}`;
}

/** Returns the length of the unpadded base64url text of `count` bytes. */
function base64LengthOf(count: number): number {
  return Math.ceil(count * 4 / 3);
}

describe("conformance-fixtures", () => {
  describe("probesOfForTestingOnly()", () => {
    it("returns a special form for each container before the probes of what it holds, with record keys in UTF-8 order", () => {
      const record = Object.fromEntries([["b", [true]], ["\ud800", null], [
        "a",
        1n,
      ]]);
      expect(probesOfForTestingOnly(record)).toEqual([
        [[], { record: 3 }],
        [["a"], 'fvj1:{"/BigInt@1":"AQ"}'],
        [["b"], { array: 1 }],
        [["b", 0], "fvj1:true"],
        [[{ utf16: [0xd800] }], "fvj1:null"],
      ]);
    });

    it("returns the canonical text of each leaf, written on its own", () => {
      expect(
        probesOfForTestingOnly([
          "a\ud800",
          -0,
          undefined,
          Symbol.for("s"),
          new FabricBytes(new Uint8Array([1])),
        ]),
      ).toEqual([
        [[], { array: 5 }],
        [[0], 'fvj1:"a\\ud800"'],
        [[1], 'fvj1:{"/SpecialNumber@1":"-0"}'],
        [[2], 'fvj1:{"/Undefined@1":null}'],
        [[3], 'fvj1:{"/Symbol@1":"s"}'],
        [[4], 'fvj1:{"/Bytes@1":"AQ"}'],
      ]);
    });

    it("returns a hole run for each maximal run of holes, at its first index", () => {
      const array: FabricValue[] = [1];
      array[3] = 2;
      array.length = 5;
      expect(probesOfForTestingOnly(array)).toEqual([
        [[], { array: 5 }],
        [[0], "fvj1:1"],
        [[1], { holes: 2 }],
        [[3], "fvj1:2"],
        [[4], { holes: 1 }],
      ]);
    });

    it("returns the probes of an instance's fields, by the paths of the value rather than of the wire", () => {
      expect(
        probesOfForTestingOnly(
          new FabricLink({ id: "x", path: ["a"] }),
        ),
      ).toEqual([
        [[], { instance: "Link@1" }],
        [["payload"], { record: 2 }],
        [["payload", "id"], 'fvj1:"x"'],
        [["payload", "path"], { array: 1 }],
        [["payload", "path", 0], 'fvj1:"a"'],
      ]);
    });

    it("returns an error's extras even when there are none, and no probe for an absent stack or cause", () => {
      const error = new FabricError({
        type: "TypeError",
        name: "TypeError",
        message: "m",
        stack: undefined,
        cause: undefined,
      });
      expect(probesOfForTestingOnly(error)).toEqual([
        [[], { instance: "Error@1" }],
        [["type"], 'fvj1:"TypeError"'],
        [["name"], 'fvj1:"TypeError"'],
        [["message"], 'fvj1:"m"'],
        [["extras"], { record: 0 }],
      ]);
    });

    it("returns an error's stack, cause and extras where it has them", () => {
      const error = new FabricError({
        type: "Error",
        name: "Custom",
        message: "m",
        stack: "s",
        cause: null,
        extras: { code: 7 },
      });
      expect(probesOfForTestingOnly(error)).toEqual([
        [[], { instance: "Error@1" }],
        [["type"], 'fvj1:"Error"'],
        [["name"], 'fvj1:"Custom"'],
        [["message"], 'fvj1:"m"'],
        [["stack"], 'fvj1:"s"'],
        [["cause"], "fvj1:null"],
        [["extras"], { record: 1 }],
        [["extras", "code"], "fvj1:7"],
      ]);
    });

    it("returns an unknown value's tag and the probes of its state", () => {
      expect(probesOfForTestingOnly(new UnknownValue("Future@2", [1])))
        .toEqual([
          [[], { unknown: "Future@2" }],
          [["state"], { array: 1 }],
          [["state", 0], "fvj1:1"],
        ]);
    });

    it("returns a key pair's algorithm and its two keys, each a byte sequence", () => {
      const pair = new FabricKeyPair(
        "Ed25519",
        new Uint8Array([1, 2]),
        new Uint8Array([3, 4]),
      );
      expect(probesOfForTestingOnly(pair)).toEqual([
        [[], { instance: "KeyPair@1" }],
        [["algorithm"], 'fvj1:"Ed25519"'],
        [["publicKey"], 'fvj1:{"/Bytes@1":"AQI"}'],
        [["privateKey"], 'fvj1:{"/Bytes@1":"AwQ"}'],
      ]);
    });

    it("returns an unavailable value's reason, and its kind and message only where its state has them", () => {
      expect(probesOfForTestingOnly(UNAVAILABLE_PENDING)).toEqual([
        [[], { instance: "Unavailable@1" }],
        [["reason"], 'fvj1:"pending"'],
      ]);
      expect(probesOfForTestingOnly(new FabricUnavailable("error", "network")))
        .toEqual([
          [[], { instance: "Unavailable@1" }],
          [["reason"], 'fvj1:"error"'],
          [["errorKind"], 'fvj1:"network"'],
        ]);
      expect(
        probesOfForTestingOnly(
          new FabricUnavailable("error", "general", "boom"),
        ),
      ).toEqual([
        [[], { instance: "Unavailable@1" }],
        [["reason"], 'fvj1:"error"'],
        [["errorKind"], 'fvj1:"general"'],
        [["message"], 'fvj1:"boom"'],
      ]);
    });

    it("returns no probe at or under the path of a patch, and the special forms of the containers along it", () => {
      const record: { self?: FabricValue; s?: FabricValue; n?: FabricValue } = {
        s: [Symbol("s")],
        n: 1,
      };
      record.self = record;
      expect(
        probesOfForTestingOnly(record, [
          { at: ["s", 0], put: { unregisteredSymbol: "s" } },
          { at: ["self"], put: { cycle: [] } },
        ]),
      ).toEqual([
        [[], { record: 3 }],
        [["n"], "fvj1:1"],
        [["s"], { array: 1 }],
      ]);
    });

    it("throws given a cycle no patch closes", () => {
      const record: { self?: FabricValue } = {};
      record.self = record;
      expect(() => probesOfForTestingOnly(record))
        .toThrow('No probe for a cycle at ["self"]');
    });

    it("throws given a symbol of no registry key that no patch puts", () => {
      expect(() => probesOfForTestingOnly([Symbol("s")]))
        .toThrow("No probe for a symbol of no registry key at [0]");
    });

    it("throws given a map, whose codec is a stub", () => {
      expect(() => probesOfForTestingOnly(new FabricMap(new Map())))
        .toThrow("No fields for a map.");
    });

    it("throws given a key pair holding `CryptoKey` handles, which has no text", async () => {
      const pair = await crypto.subtle.generateKey("Ed25519", false, [
        "sign",
        "verify",
      ]);
      expect(() => probesOfForTestingOnly([new FabricKeyPair(pair)]))
        .toThrow("Cannot encode a key pair that holds handles");
    });

    it("throws given an instance of a class no table names", () => {
      expect(() => probesOfForTestingOnly([new OtherInstance()])).toThrow(
        "No codec registered",
      );
    });

    it("throws given an instance of a subclass of a class a table names, which no codec writes", () => {
      const state = {
        type: "Error",
        name: "Error",
        message: "m",
        stack: undefined,
        cause: undefined,
      };
      class SubError extends FabricError {}
      expect(probesOfForTestingOnly(new FabricError(state))[0])
        .toEqual([[], { instance: "Error@1" }]);
      expect(() => probesOfForTestingOnly([new SubError(state)])).toThrow(
        "No codec in this package writes the instance under a tag.",
      );
    });
  });

  describe("textWithModsOfForTestingOnly()", () => {
    it("returns the text with record keys in UTF-8 order, keys that read as integers among them", () => {
      expect(textWithModsOfForTestingOnly({ "2": 2, "10": 10, a: [1n] }))
        .toEqual({ text: 'fvj1:{"10":10,"2":2,"a":[{"/BigInt@1":"AQ"}]}' });
    });

    it("returns the text of a record holding a key the encoder reserves", () => {
      expect(textWithModsOfForTestingOnly(JSON.parse('{"__proto__":1}')))
        .toEqual({ text: 'fvj1:{"__proto__":1}' });
    });

    it("returns a patch at each place a cycle closes, naming the container it closes at", () => {
      const inner: { x?: FabricValue } = {};
      inner.x = [inner];
      expect(textWithModsOfForTestingOnly({ a: inner })).toEqual({
        text: 'fvj1:{"a":{"x":[null]}}',
        patches: [{ at: ["a", "x", 0], put: { cycle: ["a"] } }],
      });
    });

    it("returns a patch at each unregistered symbol, under its description", () => {
      expect(textWithModsOfForTestingOnly([Symbol(), { "\ud800": Symbol("") }]))
        .toEqual({
          text: 'fvj1:[null,{"\\ud800":null}]',
          patches: [
            { at: [0], put: { unregisteredSymbol: null } },
            {
              at: [1, { utf16: [0xd800] }],
              put: { unregisteredSymbol: "" },
            },
          ],
        });
    });

    it("returns a patch at each registered symbol whose key is past the format's limit, under its key in UTF-16 code units, and no patch at the limit", () => {
      // Each key holds characters outside the Basic Multilingual Plane and a
      // lone surrogate, so that its code units and its code points differ in
      // number and the key is written as code units.
      const limit = SIZE_FLOORS_FOR_TESTING_ONLY.symbolKeyLength;
      const atLimit = "\u{1F600}".repeat(limit - 2) + "\ud800k";
      const pastLimit = `${atLimit}k`;
      const mods = textWithModsOfForTestingOnly([
        Symbol.for(atLimit),
        Symbol.for(pastLimit),
      ]);

      expect(mods.patches).toEqual([
        {
          at: [1],
          put: {
            registeredSymbol: {
              utf16: Array.from(
                { length: pastLimit.length },
                (_, i) => pastLimit.charCodeAt(i),
              ),
            },
          },
        },
      ]);
      expect(mods.text).toBe(
        `fvj1:[{"/Symbol@1":${JSON.stringify(atLimit)}},null]`,
      );
    });

    it("returns a patch at each record holding `null` under a key past the format's limit, under its key, and no patch at the limit", () => {
      // Each key holds characters outside the Basic Multilingual Plane and a
      // lone surrogate, so that its code units and its code points differ in
      // number and the key is written as code units.
      const limit = SIZE_FLOORS_FOR_TESTING_ONLY.recordKeyLength;
      const atLimit = "\u{1F600}".repeat(limit - 2) + "\ud800k";
      const pastLimit = `${atLimit}k`;
      const mods = textWithModsOfForTestingOnly([
        { [atLimit]: null },
        { a: { [pastLimit]: null } },
      ]);

      expect(mods.patches).toEqual([
        {
          at: [1, "a"],
          put: {
            recordWithKey: {
              utf16: Array.from(
                { length: pastLimit.length },
                (_, i) => pastLimit.charCodeAt(i),
              ),
            },
          },
        },
      ]);
      expect(mods.text).toBe(
        `fvj1:[{${JSON.stringify(atLimit)}:null},{"a":null}]`,
      );
    });

    it("throws given a record holding a key past the format's limit beside another key, over anything but `null`, or as an instance's field", () => {
      const pastLimit = "x".repeat(
        SIZE_FLOORS_FOR_TESTING_ONLY.recordKeyLength + 1,
      );
      const values: readonly FabricValue[] = [
        { [pastLimit]: null, a: null },
        { [pastLimit]: 1 },
        new FabricError({
          type: "Error",
          message: "m",
          stack: undefined,
          cause: undefined,
          extras: { [pastLimit]: null },
        }),
        new FabricLink({ [pastLimit]: null }),
      ];
      for (const value of values) {
        expect(() => textWithModsOfForTestingOnly(value)).toThrow(
          "No text and mods write a record holding a key longer than the " +
            "format allows",
        );
      }
    });

    it("returns a patch whose path steps through the fields of an instance a cycle runs through", () => {
      const record: { link?: FabricValue } = {};
      record.link = new FabricLink({ record });
      expect(textWithModsOfForTestingOnly(record)).toEqual({
        text: 'fvj1:{"link":{"/Link@1":{"record":null}}}',
        patches: [{ at: ["link", "payload", "record"], put: { cycle: [] } }],
      });
    });

    it("returns a patch naming a link's payload where a cycle closes at it", () => {
      const payload: { self?: FabricValue } = {};
      payload.self = payload;
      expect(
        textWithModsOfForTestingOnly(new FabricLink(Object.freeze(payload))),
      )
        .toEqual({
          text: 'fvj1:{"/Link@1":{"self":null}}',
          patches: [{ at: ["payload", "self"], put: { cycle: ["payload"] } }],
        });
    });

    it("throws given a cycle that closes in place of a link's payload, which no text holds as `null`", () => {
      const inner: { link?: FabricValue } = {};
      const payload = Object.freeze({ inner });
      const link = new FabricLink(payload);
      inner.link = link;
      expect(() => textWithModsOfForTestingOnly(payload)).toThrow(
        "Field `payload` not a record",
      );
      expect(textWithModsOfForTestingOnly(link)).toEqual({
        text: 'fvj1:{"/Link@1":{"inner":{"link":null}}}',
        patches: [{ at: ["payload", "inner", "link"], put: { cycle: [] } }],
      });
    });

    it("throws given a map, whose codec is a stub", () => {
      expect(() => textWithModsOfForTestingOnly([new FabricMap(new Map())]))
        .toThrow("No fields for a map. Its codec is a stub");
    });

    it("returns a patch naming an instance where a cycle closes at it", () => {
      const state: { self?: FabricValue } = {};
      const unknown = new UnknownValue("Future@1", state);
      state.self = unknown;
      expect(textWithModsOfForTestingOnly(unknown)).toEqual({
        text: 'fvj1:{"/Future@1":{"self":null}}',
        patches: [{ at: ["state", "self"], put: { cycle: [] } }],
      });
    });

    it("returns patches at an error's cause and among its extras", () => {
      const error = new FabricError({
        type: "Error",
        name: "Error",
        message: "m",
        stack: undefined,
        cause: undefined,
      });
      error.cause = error;
      error.setExtra("x", [Symbol("s")]);
      expect(textWithModsOfForTestingOnly(error)).toEqual({
        text: 'fvj1:{"/Error@1":{"cause":null,"message":"m","name":null,' +
          '"type":"Error","x":[null]}}',
        patches: [
          { at: ["cause"], put: { cycle: [] } },
          { at: ["extras", "x", 0], put: { unregisteredSymbol: "s" } },
        ],
      });
    });

    it("leaves the instances of the value it is given as they are", () => {
      const error = new FabricError({
        type: "Error",
        name: "Error",
        message: "m",
        stack: undefined,
        cause: undefined,
      });
      error.cause = error;
      const state: { self?: FabricValue } = {};
      state.self = state;
      const unknown = new UnknownValue("Future@1", state);
      textWithModsOfForTestingOnly([error, unknown]);
      expect(error.cause).toBe(error);
      expect(unknown.state).toBe(state);
      expect(state.self).toBe(state);
    });

    it("throws given an unknown value under a tag the format itself decides", () => {
      for (
        const tag of ["BigInt@1", "SpecialNumber@1", "Symbol@1", "Undefined@1"]
      ) {
        expect(() =>
          textWithModsOfForTestingOnly([new UnknownValue(tag, null)])
        ).toThrow(
          `No text and mods write an unknown value under ${tag}, a tag the format itself decides.`,
        );
      }
    });

    it("returns as unclaimed the tag of each unknown value that a codec claims, and no other", () => {
      expect(
        textWithModsOfForTestingOnly([
          new UnknownValue("Link@1", { id: "x" }),
          new UnknownValue("Bytes@1", "AQ"),
          new UnknownValue("Example@1", null),
          new UnknownValue("Link@1", { id: "y" }),
        ]).unclaimed,
      ).toEqual(["Bytes@1", "Link@1"]);
    });

    describe("for a value whose text the encoder writes", () => {
      // A value that is not plain JSON has its text from this package's
      // encoder, with only its record keys put in UTF-8 order.

      it("returns the encoder's text unchanged where its keys are already in order", () => {
        const values: FabricValue[] = [
          { a: 1n, b: [undefined, Symbol.for("s")] },
          new FabricError({
            type: "TypeError",
            name: "Custom",
            message: "m",
            stack: undefined,
            cause: -0,
            extras: { code: 7 },
          }),
          new FabricLink({ id: "x", path: ["p"] }),
          new UnknownValue("Example@1", { a: [NaN] }),
        ];
        for (const value of values) {
          expect(textWithModsOfForTestingOnly(value))
            .toEqual({ text: jsonFromFabricValue(value) });
        }
      });

      it("returns the encoder's text with nothing changed but the order of its keys", () => {
        const value = {
          "2": 2n,
          "10": [{ "b": 1n, "a": 2 }],
          a: new FabricError({
            type: "Error",
            name: "Error",
            message: "m",
            stack: undefined,
            cause: undefined,
            extras: { "2": "two", "10": "ten" },
          }),
        };
        const encoded = jsonFromFabricValue(value);
        const { text } = textWithModsOfForTestingOnly(value);
        expect(text).toBe(
          'fvj1:{"10":[{"a":2,"b":{"/BigInt@1":"AQ"}}],"2":{"/BigInt@1":"Ag"},' +
            '"a":{"/Error@1":{"10":"ten","2":"two","message":"m",' +
            '"name":null,"type":"Error"}}}',
        );
        expect(text).not.toBe(encoded);
        expect(JSON.parse(text.slice("fvj1:".length)))
          .toEqual(JSON.parse(encoded.slice("fvj1:".length)));
      });
    });
  });

  describe("fabricValueOfTextWithModsForTestingOnly()", () => {
    it("returns the value its text decodes to, deep-frozen", () => {
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: 'fvj1:{"a":[{"/Bytes@1":"AQ"}]}',
      }) as { a: FabricValue[] };
      expect(value.a[0]).toBeInstanceOf(FabricBytes);
      expect(Object.isFrozen(value)).toBe(true);
      expect(Object.isFrozen(value.a)).toBe(true);
    });

    it("returns an unknown value for each value under an unclaimed tag, and a decoded one under any other", () => {
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: 'fvj1:[{"/Link@1":{"id":"x"}},{"/Bytes@1":"AQ"}]',
        unclaimed: ["Link@1"],
      }) as FabricValue[];
      expect(value[0]).toBeInstanceOf(UnknownValue);
      expect((value[0] as UnknownValue).wireTypeTag).toBe("Link@1");
      expect(value[1]).toBeInstanceOf(FabricBytes);
    });

    it("returns the container a cycle patch names, at the place it is put", () => {
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: 'fvj1:{"a":{"x":[null]}}',
        patches: [{ at: ["a", "x", 0], put: { cycle: ["a"] } }],
      }) as { a: { x: FabricValue[] } };
      expect(value.a.x[0]).toBe(value.a);
      expect(Object.isFrozen(value.a)).toBe(true);
    });

    it("returns an unregistered symbol under its description where a patch puts one", () => {
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: "fvj1:null",
        patches: [{ at: [], put: { unregisteredSymbol: "local" } }],
      });
      expect(typeof value).toBe("symbol");
      expect(Symbol.keyFor(value as symbol)).toBeUndefined();
      expect((value as symbol).description).toBe("local");
    });

    it("returns the registered symbol where a patch puts one under its key", () => {
      const key = "x".repeat(SIZE_FLOORS_FOR_TESTING_ONLY.symbolKeyLength + 1);
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: "fvj1:[null]",
        patches: [{ at: [0], put: { registeredSymbol: key } }],
      });
      expect(value).toEqual([Symbol.for(key)]);
      expect((value as symbol[])[0]).toBe(Symbol.for(key));
    });

    it("returns a record holding `null` under the key a patch puts one under", () => {
      const key = "x".repeat(SIZE_FLOORS_FOR_TESTING_ONLY.recordKeyLength + 1);
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: 'fvj1:{"a":null}',
        patches: [{ at: ["a"], put: { recordWithKey: key } }],
      }) as { a: Record<string, FabricValue> };

      expect(Object.keys(value.a)).toEqual([key]);
      expect(value.a[key]).toBe(null);
      expect(Object.isFrozen(value.a)).toBe(true);
    });

    it("returns a link made again with the payload a patch puts, where the decoded one was", () => {
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: 'fvj1:{"link":{"/Link@1":{"record":null}}}',
        patches: [{ at: ["link", "payload", "record"], put: { cycle: [] } }],
      }) as { link: FabricLink };
      expect(value.link).toBeInstanceOf(FabricLink);
      expect(value.link.payload.record).toBe(value);
      expect(Object.isFrozen(value)).toBe(true);
    });

    it("returns a link whose payload holds itself where cycle patches name the payload", () => {
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: 'fvj1:{"/Link@1":{"a":null,"b":null}}',
        patches: [
          { at: ["payload", "a"], put: { cycle: ["payload"] } },
          { at: ["payload", "b"], put: { cycle: ["payload"] } },
        ],
      }) as FabricLink;
      expect(value.payload.a).toBe(value.payload);
      expect(value.payload.b).toBe(value.payload);
      expect(Object.isFrozen(value)).toBe(true);
    });

    it("returns an unknown value made again with the state a patch puts", () => {
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: 'fvj1:{"u":{"/Future@1":null}}',
        patches: [{ at: ["u", "state"], put: { cycle: [] } }],
      }) as { u: UnknownValue };
      expect(value.u).toBeInstanceOf(UnknownValue);
      expect(value.u.wireTypeTag).toBe("Future@1");
      expect(value.u.state).toBe(value);
    });

    it("returns the instance a cycle patch names, at a place inside its state", () => {
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: 'fvj1:{"/Future@1":{"self":null}}',
        patches: [{ at: ["state", "self"], put: { cycle: [] } }],
      }) as UnknownValue;
      expect((value.state as { self: FabricValue }).self).toBe(value);
      expect(Object.isFrozen(value)).toBe(true);
    });

    it("returns an error holding what patches put in its cause and among its extras", () => {
      const value = fabricValueOfTextWithModsForTestingOnly({
        text: 'fvj1:{"/Error@1":{"cause":null,"message":"m","name":null,' +
          '"type":"Error","x":[null]}}',
        patches: [
          { at: ["cause"], put: { cycle: [] } },
          { at: ["extras", "x", 0], put: { cycle: [] } },
        ],
      }) as FabricError;
      expect(value.cause).toBe(value);
      expect((value.getExtra("x") as FabricValue[])[0]).toBe(value);
    });

    it("returns a value equal to the one written, for each kind of mod", () => {
      const record: { self?: FabricValue; u?: FabricValue } = {
        u: [new UnknownValue("Link@1", { id: "x" }), Symbol("s")],
      };
      record.self = record;
      const read = fabricValueOfTextWithModsForTestingOnly(
        textWithModsOfForTestingOnly(record),
      ) as { self: FabricValue; u: [UnknownValue, symbol] };
      expect(read.self).toBe(read);
      expect(read.u[0]).toBeInstanceOf(UnknownValue);
      expect(read.u[0].wireTypeTag).toBe("Link@1");
      expect(read.u[0].state).toEqual({ id: "x" });
      expect(Symbol.keyFor(read.u[1])).toBeUndefined();
      expect(read.u[1].description).toBe("s");
    });

    it("throws what the codec throws refusing the text", () => {
      expect(() =>
        fabricValueOfTextWithModsForTestingOnly({
          text: 'fvj1:{"__proto__":1}',
        })
      ).toThrow(ProblematicStateError);
    });

    it("throws given mods that break the rules", () => {
      const cases: ReadonlyArray<readonly [TextWithMods, string]> = [
        [
          { text: "fvj1:1", unclaimed: ["Link@1", "Bytes@1"] },
          "`unclaimed` not in order, each tag once",
        ],
        [
          { text: "fvj1:1", unclaimed: ["Link@1", "Link@1"] },
          "`unclaimed` not in order, each tag once",
        ],
        [
          { text: "fvj1:1", unclaimed: ["BigInt@1"] },
          "No class to leave out claims BigInt@1",
        ],
        [
          { text: "fvj1:1", unclaimed: ["Example@1"] },
          "No class to leave out claims Example@1",
        ],
        [
          {
            text: "fvj1:[1]",
            patches: [{ at: [0], put: { unregisteredSymbol: null } }],
          },
          "No `null` to patch at [0]",
        ],
        [
          {
            text: "fvj1:[null]",
            patches: [{ at: [1], put: { unregisteredSymbol: null } }],
          },
          "No path [1] through arrays, records and instances",
        ],
        [
          {
            text: 'fvj1:{"0":null}',
            patches: [{ at: [0], put: { unregisteredSymbol: null } }],
          },
          "No path [0] through arrays, records and instances",
        ],
        [
          {
            text: 'fvj1:[{"/hole":1},null]',
            patches: [{ at: [0], put: { unregisteredSymbol: null } }],
          },
          "No path [0] through arrays, records and instances",
        ],
        [
          {
            text: 'fvj1:{"/Link@1":{"a":null}}',
            patches: [{ at: ["a"], put: { unregisteredSymbol: null } }],
          },
          'No path ["a"] through arrays, records and instances',
        ],
        [
          {
            text: "fvj1:[null]",
            patches: [{ at: ["payload"], put: { unregisteredSymbol: null } }],
          },
          'No path ["payload"] through arrays, records and instances',
        ],
        [
          {
            text: 'fvj1:{"/Bytes@1":"AQ"}',
            patches: [{ at: ["payload"], put: { unregisteredSymbol: null } }],
          },
          'No path ["payload"] through arrays, records and instances',
        ],
        [
          {
            text: 'fvj1:{"/Future@1":{"x":null}}',
            patches: [{
              at: ["payload", "x"],
              put: { unregisteredSymbol: null },
            }],
          },
          'No path ["payload","x"] through arrays, records and instances',
        ],
        [
          {
            text:
              'fvj1:{"/Error@1":{"message":"m","name":null,"type":"Error",' +
              '"x":{"y":null}}}',
            patches: [{ at: ["extras", "x", "y"], put: { cycle: ["extras"] } }],
          },
          'No array, record or instance at ["extras"] for a cycle to close at',
        ],
        [
          {
            text: 'fvj1:{"/Link@1":{"a":null}}',
            patches: [{ at: ["payload", "a"], put: { cycle: [] } }],
          },
          'The patch at ["payload","a"] does not hold once all are made',
        ],
        [
          {
            text: "fvj1:[null]",
            patches: [
              { at: [0], put: { unregisteredSymbol: null } },
              { at: [0], put: { unregisteredSymbol: "again" } },
            ],
          },
          "Two patches at [0]",
        ],
        [
          {
            text: "fvj1:[null]",
            patches: [{ at: [0], put: { cycle: [0] } }],
          },
          "Not a proper prefix of the path a cycle is put at: [0]",
        ],
        [
          {
            text: 'fvj1:{"a":[null]}',
            patches: [{ at: ["a", 0], put: { cycle: ["b"] } }],
          },
          'Not a proper prefix of the path a cycle is put at: ["b"]',
        ],
        [
          { text: "fvj1:null", patches: [{ at: [], put: { cycle: [] } }] },
          "Not a proper prefix of the path a cycle is put at: []",
        ],
        [
          {
            text:
              'fvj1:{"/Error@1":{"message":"m","name":null,"type":"Error"}}',
            patches: [{ at: ["message"], put: { unregisteredSymbol: null } }],
          },
          'No `null` to patch at ["message"]',
        ],
        [
          {
            text: "fvj1:null",
            patches: [{ at: [], put: { registeredSymbol: "k" } }],
          },
          'A registered symbol\'s key that the format carries: "k"',
        ],
        [
          {
            text: "fvj1:null",
            patches: [{ at: [], put: { recordWithKey: "k" } }],
          },
          'A record key that the format carries: "k"',
        ],
      ];
      for (const [stated, message] of cases) {
        expect(() => fabricValueOfTextWithModsForTestingOnly(stated))
          .toThrow(message);
      }
    });

    describe("given a text and mods read from a fixture", () => {
      // A fixture is JSON, so what it holds is parsed rather than typed, and
      // may be anything JSON can write.

      /** Returns the value the text and mods written as JSON `json` write. */
      function valueOfJson(json: string): FabricValue {
        return fabricValueOfTextWithModsForTestingOnly(JSON.parse(json));
      }

      it("returns the value written, path steps in UTF-16 code units among them", () => {
        const value = valueOfJson(
          '{"text":"fvj1:{\\"a\\":null}","patches":[{"at":[{"utf16":[97]}],' +
            '"put":{"unregisteredSymbol":{"utf16":[115]}}}]}',
        );
        expect(value).toEqual({ a: expect.any(Symbol) });
        const { a } = value as { a: symbol };
        expect(a.description).toBe("s");
        expect(Symbol.keyFor(a)).toBeUndefined();
      });

      it("throws given a patch or a path step that is not as a fixture writes one", () => {
        const cases: ReadonlyArray<readonly [string, string]> = [
          ['{"bogus":1}', "Not a patch kind: bogus"],
          ["[]", "Not an object: []"],
          ["{}", "Not a single-key object: {}"],
          [
            '{"cycle":[],"unregisteredSymbol":null}',
            'Not a single-key object: {"cycle":[],"unregisteredSymbol":null}',
          ],
          ['{"cycle":"a"}', 'Not a list: "a"'],
        ];
        for (const [put, message] of cases) {
          expect(() =>
            valueOfJson(
              `{"text":"fvj1:[null]","patches":[{"at":[0],"put":${put}}]}`,
            )
          ).toThrow(message);
        }

        const steps: ReadonlyArray<readonly [string, string]> = [
          ["true", "Not an object: true"],
          ['{"utf8":[97]}', 'Not a fixture string: {"utf8":[97]}'],
          ['{"utf16":[65536]}', "Not a code unit: 65536"],
          ['{"utf16":[0.5]}', "Not a code unit: 0.5"],
        ];
        for (const [step, message] of steps) {
          expect(() =>
            valueOfJson(
              `{"text":"fvj1:[null]","patches":[{"at":[${step}],` +
                '"put":{"unregisteredSymbol":null}}]}',
            )
          ).toThrow(message);
        }
      });
    });

    it("throws given a patch that runs into what another patch puts", () => {
      // Every path is followed through the decoded text before any patch is
      // made, so the second patch finds the `null` the first replaces.

      expect(() =>
        fabricValueOfTextWithModsForTestingOnly({
          text: 'fvj1:{"a":null}',
          patches: [
            { at: ["a"], put: { cycle: [] } },
            { at: ["a", "a"], put: { unregisteredSymbol: null } },
          ],
        })
      ).toThrow('No path ["a","a"] through arrays, records and instances');
    });
  });

  describe("requirementsOfForTestingOnly()", () => {
    const floors = SIZE_FLOORS_FOR_TESTING_ONLY;

    /** Returns what a reader must support to read `text` with `unclaimed`. */
    function requirementsOfText(
      text: string,
      unclaimed?: readonly string[],
    ): FixtureRequirements | undefined {
      return requirementsOfForTestingOnly({
        text,
        ...(unclaimed === undefined ? {} : { unclaimed }),
      });
    }

    /**
     * Returns the greatest and the least bigint whose minimal two's-complement
     * representation is `count` bytes.
     */
    function bigintsOfBytes(count: number): readonly [bigint, bigint] {
      const bound = 1n << BigInt(count * 8 - 1);
      return [bound - 1n, -bound];
    }

    /** Returns `inner` written inside `count` nested arrays. */
    function nestedIn(count: number, inner: string): string {
      return "[".repeat(count) + inner + "]".repeat(count);
    }

    it("returns `undefined` for a text whose value is at the floor by every measure", () => {
      const texts = [
        `fvj1:[{"/hole":${floors.arrayLength}}]`,
        `fvj1:${recordBodyOf(floors.propertyCount)}`,
        `fvj1:"${"x".repeat(floors.stringLength)}"`,
        `fvj1:{"/Bytes@1":"${"A".repeat(base64LengthOf(floors.bytesLength))}"}`,
        `fvj1:{"/Symbol@1":"${"x".repeat(floors.symbolKeyLength)}"}`,
        `fvj1:{"${"x".repeat(floors.recordKeyLength)}":1}`,
        `fvj1:${nestedIn(floors.depth, "1")}`,
        ...bigintsOfBytes(floors.bigintBytes).map((value) =>
          `fvj1:{"/BigInt@1":"${bigintToUnpaddedBase64url(value)}"}`
        ),
      ];
      for (const text of texts) {
        expect(requirementsOfText(text)).toBeUndefined();
      }
    });

    it("returns the length of the longest array past the floor, counting each hole a run stands for", () => {
      const text = `fvj1:[[1,{"/hole":${floors.arrayLength}}],[1]]`;

      expect(requirementsOfText(text)).toEqual({
        arrayLength: floors.arrayLength + 1,
      });
    });

    it("returns the member count of the largest record past the floor, wherever it is", () => {
      const text = `fvj1:[{"a":1},${recordBodyOf(floors.propertyCount + 1)}]`;

      expect(requirementsOfText(text)).toEqual({
        propertyCount: floors.propertyCount + 1,
      });
    });

    it("returns the member count of a type's state as a record's", () => {
      const text = `fvj1:{"/Error@1":${
        recordBodyOf(floors.propertyCount + 1)
      }}`;

      expect(requirementsOfText(text)).toEqual({
        propertyCount: floors.propertyCount + 1,
      });
    });

    it("returns the length of the longest string past the floor, in code points, a lone surrogate counting as one", () => {
      // One code point past the floor, and two code units past it.
      const value = "x".repeat(floors.stringLength - 1) +
        "\\ud800\\ud83d\\ude00";

      expect(requirementsOfText(`fvj1:"${value}"`)).toEqual({
        stringLength: floors.stringLength + 1,
      });
    });

    it("returns the length of a string in a type's state", () => {
      const long = "x".repeat(floors.stringLength + 1);
      const text =
        `fvj1:{"/Error@1":{"message":"${long}","name":null,"type":"Error"}}`;

      expect(requirementsOfText(text)).toEqual({
        stringLength: floors.stringLength + 1,
      });
    });

    it("returns `undefined` for a record key past its floor, which is also its limit, wherever the record is", () => {
      // A key past the format's limit is no string a reader is asked to
      // support, however long it is.
      const keys = [
        `"${"x".repeat(floors.recordKeyLength + 1)}"`,
        `"${"x".repeat(floors.stringLength + 1)}"`,
      ];
      for (const key of keys) {
        const texts = [
          `fvj1:{${key}:1}`,
          `fvj1:{"/quote":{"/a":[{${key}:1}]}}`,
          `fvj1:{"/Error@1":{${key}:1,"message":"m","name":null,` +
          `"type":"Error"}}`,
        ];
        for (const text of texts) {
          expect({ text, requires: requirementsOfText(text) })
            .toEqual({ text, requires: undefined });
        }
      }
    });

    it("returns the length of the longest byte sequence past the floor, in bytes rather than characters", () => {
      const state = "A".repeat(base64LengthOf(floors.bytesLength + 1));
      const texts = [
        `fvj1:{"/Bytes@1":"${state}"}`,
        `fvj1:{"/Hash@1":{"hash":"${state}","tag":"fid1"}}`,
        `fvj1:{"/KeyPair@1":{"algorithm":"Ed25519",` +
        `"privateKey":{"/Bytes@1":"${state}"},"publicKey":{"/Bytes@1":"AA"}}}`,
      ];
      for (const text of texts) {
        expect(requirementsOfText(text)).toEqual({
          bytesLength: floors.bytesLength + 1,
        });
      }
    });

    it("returns `undefined` for a registered symbol's key past its floor, which is also its limit", () => {
      const key = "x".repeat(floors.symbolKeyLength + 1);

      expect(requirementsOfText(`fvj1:{"/Symbol@1":"${key}"}`))
        .toBeUndefined();
    });

    it("returns the size of the largest bigint past the floor, in bytes of its minimal two's complement", () => {
      // Each of the two is one byte past the floor, and the greatest and least
      // bigints at the floor are not past it.
      const [greatest, least] = bigintsOfBytes(floors.bigintBytes);
      for (const value of [greatest + 1n, least - 1n]) {
        const text = `fvj1:[{"/BigInt@1":"AQ"},` +
          `{"/BigInt@1":"${bigintToUnpaddedBase64url(value)}"}]`;

        expect(requirementsOfText(text)).toEqual({
          bigintBytes: floors.bigintBytes + 1,
        });
      }
    });

    it("returns the size of a temporal quantity's bigint as a bigint's", () => {
      const state = bigintToUnpaddedBase64url(
        1n << BigInt(floors.bigintBytes * 8),
      );
      const tags = [
        "EpochNsec@1",
        "EpochDay@1",
        "DurationNsec@1",
        "DurationDay@1",
      ];
      for (const tag of tags) {
        expect(requirementsOfText(`fvj1:{"/${tag}":"${state}"}`)).toEqual({
          bigintBytes: floors.bigintBytes + 1,
        });
      }
    });

    it("returns the depth past the floor, an instance and its state counting as two", () => {
      // Each error is an instance and its state record.
      let text = "1";
      for (let i = 0; i < floors.depth / 2 + 1; i++) {
        text = `{"/Error@1":{"cause":${text},"message":"m","name":null,` +
          '"type":"Error"}}';
      }

      expect(requirementsOfText(`fvj1:${text}`)).toEqual({
        depth: floors.depth + 2,
      });
    });

    it("counts no depth for an escape wrapper or a primitive's state", () => {
      const texts = [
        `fvj1:{"/quote":${nestedIn(floors.depth, "1")}}`,
        `fvj1:{"/object":{"a":${nestedIn(floors.depth - 1, "1")}}}`,
        `fvj1:${nestedIn(floors.depth, '{"/Hash@1":{"hash":"AA","tag":"t"}}')}`,
      ];
      for (const text of texts) {
        expect(requirementsOfText(text)).toBeUndefined();
      }
    });

    it("counts a key pair and an unavailable value each as an instance and its state, two deep", () => {
      const values = [
        '{"/KeyPair@1":{"algorithm":"Ed25519",' +
        '"privateKey":{"/Bytes@1":"AA"},"publicKey":{"/Bytes@1":"AA"}}}',
        '{"/Unavailable@1":{"reason":"pending"}}',
      ];
      for (const value of values) {
        expect(requirementsOfText(`fvj1:${nestedIn(floors.depth - 2, value)}`))
          .toBeUndefined();
        expect(requirementsOfText(`fvj1:${nestedIn(floors.depth - 1, value)}`))
          .toEqual({ depth: floors.depth + 1 });
      }
    });

    it("counts a tag-shaped key under an escape as a record key, the values under `/object` being decoded and those under `/quote` not", () => {
      // Under each escape the sole key reads like a tag; were it taken for
      // one, the record and its key would go uncounted.
      const long = "x".repeat(floors.stringLength + 1);
      const deep = nestedIn(floors.depth, '{"/Bytes@1":"AA"}');

      expect(
        requirementsOfText(`fvj1:{"/object":{"/Symbol@1":"${long}"}}`),
      ).toEqual({ stringLength: floors.stringLength + 1 });
      expect(
        requirementsOfText(`fvj1:{"/quote":{"/Symbol@1":"${long}"}}`),
      ).toEqual({ stringLength: floors.stringLength + 1 });

      // A tagged value under `/object` is a primitive, adding no depth, and
      // one under `/quote` is a record holding a string.
      expect(requirementsOfText(`fvj1:{"/object":{"/k":${deep}}}`)).toEqual({
        depth: floors.depth + 1,
      });
      expect(requirementsOfText(`fvj1:{"/quote":{"/k":${deep}}}`)).toEqual({
        depth: floors.depth + 2,
      });
    });

    it("counts a primitive's tag left unclaimed as an instance", () => {
      const text = `fvj1:${nestedIn(floors.depth, '{"/Bytes@1":"AA"}')}`;

      expect(requirementsOfText(text, ["Bytes@1"])).toEqual({
        depth: floors.depth + 1,
      });
    });

    it("counts a malformed hole run as no element", () => {
      const text = `fvj1:[{"/hole":${floors.arrayLength + 1.5}}]`;

      expect(requirementsOfText(text)).toBeUndefined();
    });

    it("returns `undefined` for a text that is not `fvj1:` JSON", () => {
      expect(requirementsOfText("fvj1:[")).toBeUndefined();
      expect(requirementsOfText("[1]")).toBeUndefined();
    });
  });

  describe("meetsRequirementsForTestingOnly()", () => {
    it("returns `true` for no requirements, or ones within this package's guarantees", () => {
      expect(meetsRequirementsForTestingOnly(undefined)).toBe(true);
      expect(
        meetsRequirementsForTestingOnly({
          arrayLength: 2 ** 26,
          propertyCount: 2 ** 30,
          stringLength: 2 ** 26,
          bytesLength: 2 ** 27,
          symbolKeyLength: 2 ** 10,
          recordKeyLength: 2 ** 10,
          depth: 2 ** 9,
          bigintBytes: 2 ** 26,
        }),
      ).toBe(true);
    });

    it("returns `false` for a size past any of this package's guarantees", () => {
      const pastEach: readonly FixtureRequirements[] = [
        { arrayLength: 2 ** 26 + 1 },
        { stringLength: 2 ** 26 + 1 },
        { bytesLength: 2 ** 27 + 1 },
        { symbolKeyLength: 2 ** 10 + 1 },
        { recordKeyLength: 2 ** 10 + 1 },
        { depth: 2 ** 9 + 1 },
        { bigintBytes: 2 ** 26 + 1 },
      ];
      for (const requires of pastEach) {
        expect({ requires, met: meetsRequirementsForTestingOnly(requires) })
          .toEqual({ requires, met: false });
      }
    });
  });
});
