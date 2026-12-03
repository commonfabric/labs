/**
 * Unit tests for resolveSchema — basic resolution behavior.
 * Note: Robin's #3118 removed the filterAsCell parameter from resolveSchema,
 * so these tests only cover the single-argument form.
 */

import { expect } from "@std/expect";

import {
  internSchema,
  internSchemaAsTaggedHashString,
  isInternedSchema,
  isNontrivialSchema,
  toDeepFrozenSchema,
} from "@commonfabric/data-model-schema";
import { describe, it } from "@commonfabric/test-support/test";

import type { JSONSchema, JSONSchemaObj } from "../src/builder/types.ts";
import { resolveSchema, resolveSchemaForValue } from "../src/schema.ts";
import { decomposeSchema } from "../src/schema-decompose.ts";

/** Narrow a JSONSchema | undefined to JSONSchemaObj or fail the test. */
function expectNontrivial(
  schema: JSONSchema | undefined,
): JSONSchemaObj {
  if (!isNontrivialSchema(schema)) {
    throw new Error("expected a nontrivial schema object");
  }
  return schema;
}

describe("resolveSchema", () => {
  describe("basic behavior", () => {
    it("returns undefined for undefined", () => {
      expect(resolveSchema(undefined)).toBe(undefined);
    });

    it("returns an interned empty object for `{}`", () => {
      // `{}` constrains nothing, and it is still a schema that was given.
      const got = resolveSchema({});
      expect(got).toEqual({});
      expect(isInternedSchema(got as JSONSchemaObj)).toBe(true);
    });

    it("returns `true` for the boolean schema `true`", () => {
      expect(resolveSchema(true)).toBe(true);
    });

    it("returns `false` for the boolean schema `false`", () => {
      expect(resolveSchema(false)).toBe(false);
    });

    it("returns undefined for a stored schema that is neither a boolean nor an object", () => {
      // A schema read back from storage arrives as JSON, so nothing typed
      // keeps a number out.
      expect(resolveSchema(JSON.parse("5"))).toBe(undefined);
    });

    it("returns the boolean a `$ref` resolves to from a bare ref site", () => {
      // A local ref carries its `$defs` beside it, and those siblings merge
      // into the target, so a boolean arrives as one only with nothing at the
      // ref site to merge — which is what an external ref is. The local
      // spelling is pinned in schema-view.test.ts against a read.
      const local = resolveSchema({
        $ref: "#/$defs/Nothing",
        $defs: { Nothing: false },
      });
      expect(local).toEqual({ not: true, $defs: { Nothing: false } });
    });

    it("returns an equal-but-frozen schema for a non-trivial schema", () => {
      const schema: JSONSchema = { type: "string" };
      const got = resolveSchema(schema);
      expect(got).toEqual(schema);
      expect(Object.isFrozen(got)).toBe(true);
    });

    it("preserves asCell in returned schema", () => {
      const schema: JSONSchema = { type: "string", asCell: ["cell"] };
      const result = expectNontrivial(resolveSchema(schema));
      expect(result.asCell).toEqual(["cell"]);
    });

    it("preserves asCell stream in returned schema", () => {
      const schema: JSONSchema = { type: "string", asCell: ["stream"] };
      const result = expectNontrivial(resolveSchema(schema));
      expect(result.asCell).toEqual(["stream"]);
    });
  });

  describe("canonical intern contract", () => {
    // `resolveSchema` returns the canonical interned reference for its
    // input's structural content. These tests pin down what that means at
    // the edges.
    //
    // Markers use `${...}TestAt${Date.now()}-${Math.random()}` titles to
    // guarantee the input is not already in the intern cache from a prior
    // test run or module load — any static marker string could collide
    // with a previously-interned entry and silently invalidate a
    // "not yet interned" precondition.

    it("returns a deep-frozen interned schema for a non-trivial input", () => {
      // Pins the primitive contract: the returned schema passes
      // `isInternedSchema`. All the other tests in this describe block
      // verify downstream canonicalization behavior; this one confirms
      // the direct invariant that `resolveSchema` interns its output.
      const got = resolveSchema({
        type: "string",
        title: `resolveSchemaInternedTestAt${Date.now()}-${Math.random()}`,
      });
      expect(got).not.toBe(undefined);
      expect(isInternedSchema(got!)).toBe(true);
    });

    it("returns an equal result for a deep-frozen-but-not-interned input", () => {
      const schema: JSONSchema = toDeepFrozenSchema({
        type: "string",
        title: `resolveSchemaEqualTestAt${Date.now()}-${Math.random()}`,
      });
      const got = resolveSchema(schema);
      expect(got).toEqual(schema);
      expect(Object.isFrozen(got)).toBe(true);
    });

    it("returns the canonical interned reference when the input is content-equal to an already-interned schema", () => {
      const marker =
        `resolveSchemaCanonicalTestAt${Date.now()}-${Math.random()}`;
      // Intern a schema first, establishing the canonical reference.
      const canonical = internSchema({ type: "string", title: marker });
      // Build a *different* (but content-equal) deep-frozen reference.
      const lookalike: JSONSchema = toDeepFrozenSchema({
        type: "string",
        title: marker,
      });
      // `resolveSchema` must return the canonical reference, not the
      // caller's lookalike.
      const got = resolveSchema(lookalike);
      expect(got).toBe(canonical);
      expect(got === lookalike).toBe(false);
    });

    it("preserves the caller's reference when the input is already the canonical interned instance", () => {
      // An input that is itself the canonical instance short-circuits
      // through `internSchema`'s WeakMap and comes back unchanged.
      const canonical = internSchema({
        type: "string",
        title: `resolveSchemaPreserveTestAt${Date.now()}-${Math.random()}`,
      });
      expect(resolveSchema(canonical)).toBe(canonical);
    });

    it("canonicalizes compound schemas across calls", () => {
      const marker =
        `resolveSchemaCompoundTestAt${Date.now()}-${Math.random()}`;
      // Two content-equal non-interned inputs produce the same reference
      // on their respective `resolveSchema` calls, because both are
      // canonicalized through the intern cache.
      const first = resolveSchema({
        type: "object",
        title: marker,
        properties: { name: { type: "string" } },
      });
      const second = resolveSchema({
        type: "object",
        title: marker,
        properties: { name: { type: "string" } },
      });
      expect(first).toBe(second);
    });
  });

  describe("resolveSchemaForValue", () => {
    it("does not select literal false compound branches", () => {
      const schema: JSONSchema = {
        anyOf: [
          false,
          {
            type: "string",
            ifc: { integrity: ["string-branch"] },
          },
        ],
      };

      const narrowed = expectNontrivial(resolveSchemaForValue(schema, "ok"));

      expect(narrowed.anyOf).toBe(undefined);
      expect(narrowed.type).toBe("string");
      expect(narrowed.ifc).toEqual({ integrity: ["string-branch"] });
    });

    it("selects a whole-number `const` branch for the `bigint` of that value", () => {
      // The schema generator writes a bigint literal type as a number
      // member, so a union over bigint literals is told apart by number
      // members, and a stored bigint selects the member of its value.
      const schema: JSONSchema = {
        anyOf: [
          { type: "integer", const: 1, ifc: { integrity: ["one"] } },
          { type: "integer", const: 2, ifc: { integrity: ["two"] } },
        ],
      };

      const narrowed = expectNontrivial(resolveSchemaForValue(schema, 2n));
      expect(narrowed.ifc).toEqual({ integrity: ["two"] });
    });

    it("selects the `enum` branch holding the `bigint`'s value", () => {
      const schema: JSONSchema = {
        anyOf: [
          { type: "integer", enum: [1, 2], ifc: { integrity: ["low"] } },
          { type: "integer", enum: [3, 4], ifc: { integrity: ["high"] } },
        ],
      };

      const narrowed = expectNontrivial(resolveSchemaForValue(schema, 2n));
      expect(narrowed.ifc).toEqual({ integrity: ["low"] });
    });

    it("narrows tuple (prefixItems) branches by slot values", () => {
      // CT-1895: a prefixItems-only branch matched ANY array (the matcher
      // fell through to true), so the wrong union branch could be selected
      // for tuple values.
      const schema: JSONSchema = {
        anyOf: [
          {
            type: "array",
            prefixItems: [{ const: "point" }, { type: "number" }],
            ifc: { integrity: ["point-branch"] },
          },
          {
            type: "array",
            prefixItems: [{ const: "label" }, { type: "string" }],
            ifc: { integrity: ["label-branch"] },
          },
        ],
      };

      const narrowed = expectNontrivial(
        resolveSchemaForValue(schema, ["label", "x"]),
      );

      expect(narrowed.anyOf).toBe(undefined);
      expect(narrowed.ifc).toEqual({ integrity: ["label-branch"] });
    });

    it("a closed tuple (items: false) does not match arrays with extras", () => {
      // PR #4969 review: boolean `items` was skipped, so a closed-tuple
      // branch matched arrays with extra elements and could win the union.
      const schema: JSONSchema = {
        anyOf: [
          {
            type: "array",
            prefixItems: [{ const: "cmd" }],
            items: false,
            ifc: { integrity: ["closed-tuple-branch"] },
          },
          {
            type: "array",
            ifc: { integrity: ["open-array-branch"] },
          },
        ],
      };

      const narrowed = expectNontrivial(
        resolveSchemaForValue(schema, ["cmd", "extra"]),
      );
      expect(narrowed.ifc).toEqual({ integrity: ["open-array-branch"] });
    });

    it("matches items only past the tuple slots", () => {
      const schema: JSONSchema = {
        anyOf: [
          {
            type: "array",
            // Slot 0 is a string the rest schema would reject; items must
            // only constrain the elements past the tuple arity.
            prefixItems: [{ type: "string" }],
            items: { type: "number" },
            ifc: { integrity: ["tuple-branch"] },
          },
          { type: "string" },
        ],
      };

      const narrowed = expectNontrivial(
        resolveSchemaForValue(schema, ["cmd", 1, 2]),
      );

      expect(narrowed.ifc).toEqual({ integrity: ["tuple-branch"] });
    });

    it("narrows union branches with nested refs to parent defs", () => {
      const schema: JSONSchema = {
        anyOf: [
          {
            type: "object",
            properties: {
              payload: { $ref: "#/$defs/MessageAlice" },
            },
            required: ["payload"],
          },
          {
            type: "object",
            properties: {
              payload: { $ref: "#/$defs/MessageBob" },
            },
            required: ["payload"],
          },
        ],
        $defs: {
          MessageAlice: {
            type: "object",
            properties: {
              author: {
                type: "string",
                enum: ["alice"],
              },
            },
            required: ["author"],
            ifc: {
              integrity: [{ kind: "authored-by", subject: "alice" }],
            },
          },
          MessageBob: {
            type: "object",
            properties: {
              author: {
                type: "string",
                enum: ["bob"],
              },
            },
            required: ["author"],
            ifc: {
              integrity: [{ kind: "authored-by", subject: "bob" }],
            },
          },
        },
      };

      const narrowed = expectNontrivial(
        resolveSchemaForValue(schema, { payload: { author: "alice" } }),
      );

      expect(narrowed.anyOf).toBe(undefined);
      expect(narrowed.properties?.payload).toMatchObject({
        ifc: {
          integrity: [{ kind: "authored-by", subject: "alice" }],
        },
      });
    });

    describe("given a schema that states `$defs`", () => {
      const definitions = {
        Profile: { type: "object", properties: { name: { type: "string" } } },
        File: { type: "object", properties: { path: { type: "string" } } },
      } as const;
      const schema: JSONSchema = {
        type: "object",
        properties: {
          author: { $ref: "#/$defs/Profile", description: "Who sent it." },
          files: { type: "array", items: { $ref: "#/$defs/File" } },
          sentAt: { type: "number" },
        },
        $defs: definitions,
      };
      const value = { author: { name: "alice" }, files: [], sentAt: 1 };

      it("returns a property whose reference it resolved without a copy of the map", () => {
        const narrowed = expectNontrivial(resolveSchemaForValue(schema, value));

        expect(narrowed.properties?.author).toEqual({
          type: "object",
          properties: { name: { type: "string" } },
          description: "Who sent it.",
        });
      });

      it("returns a property that keeps a reference below it as the schema states it", () => {
        const narrowed = expectNontrivial(resolveSchemaForValue(schema, value));

        expect(narrowed.properties?.files).toEqual({
          type: "array",
          items: { $ref: "#/$defs/File" },
        });
      });

      it("returns the map at the root", () => {
        const narrowed = expectNontrivial(resolveSchemaForValue(schema, value));

        expect(narrowed.$defs).toEqual(definitions);
      });

      it("returns a property that states the same map without it", () => {
        // Interning returns one object for equal content, and
        // `resolveSchemaForValue()` interns its root, so each form states a
        // description of its own to keep the two apart.
        const stating = (description: string): JSONSchemaObj => ({
          type: "object",
          description,
          properties: {
            files: {
              type: "array",
              items: { $ref: "#/$defs/File" },
              $defs: definitions,
            },
          },
          $defs: definitions,
        });
        const sharing = stating("shares the map");
        const copying: JSONSchemaObj = JSON.parse(
          JSON.stringify(stating("copies the map")),
        );
        const mapOfFiles = (schema: JSONSchemaObj) =>
          expectNontrivial(schema.properties?.files).$defs;
        const stated = { type: "array", items: { $ref: "#/$defs/File" } };
        const withoutDescription = (schema: JSONSchemaObj): JSONSchemaObj => {
          const { description: _description, ...rest } = schema;
          return rest;
        };
        const internedSharing = internSchema(sharing);
        const internedCopying = internSchema(copying);
        expect(mapOfFiles(internedSharing)).toBe(internedSharing.$defs);
        expect(mapOfFiles(internedCopying)).not.toBe(internedCopying.$defs);

        const shared = expectNontrivial(
          resolveSchemaForValue(sharing, { files: [] }),
        );
        const copied = expectNontrivial(
          resolveSchemaForValue(copying, { files: [] }),
        );

        expect(shared.properties?.files).toEqual(stated);
        expect(copied.properties?.files).toEqual(stated);
        expect(() => decomposeSchema(shared)).not.toThrow();
        expect(() => decomposeSchema(copied)).not.toThrow();
        expect(internSchemaAsTaggedHashString(withoutDescription(shared)))
          .toBe(internSchemaAsTaggedHashString(withoutDescription(copied)));
      });

      it("returns a property that states another map without it", () => {
        const withOwnMap: JSONSchema = {
          type: "object",
          properties: {
            sentAt: {
              type: "number",
              $defs: { Unused: { type: "string" } },
            },
            files: {
              type: "array",
              items: { $ref: "#/$defs/File" },
              $defs: { Other: { type: "string" } },
            },
          },
          $defs: definitions,
        };

        const narrowed = expectNontrivial(
          resolveSchemaForValue(withOwnMap, { sentAt: 1, files: [] }),
        );

        expect(narrowed.properties?.sentAt).toEqual({ type: "number" });
        expect(narrowed.properties?.files).toEqual({
          type: "array",
          items: { $ref: "#/$defs/File" },
        });
      });
    });

    it("returns a property without its `$defs` where the schema states none", () => {
      const files = {
        type: "array",
        items: { $ref: "#/$defs/File" },
        $defs: { File: { type: "object" } },
      } as const;
      const schema: JSONSchema = { type: "object", properties: { files } };

      const narrowed = expectNontrivial(
        resolveSchemaForValue(schema, { files: [] }),
      );

      expect(narrowed.properties?.files).toEqual({
        type: "array",
        items: { $ref: "#/$defs/File" },
      });
      expect(narrowed.$defs).toBeUndefined();
    });

    it("selects the one `oneOf` branch the value matches", () => {
      const schema: JSONSchema = {
        oneOf: [{ type: "string" }, { type: "number" }],
      };

      expect(resolveSchemaForValue(schema, 5)).toEqual({ type: "number" });
      expect(resolveSchemaForValue(schema, true)).toEqual(schema);
    });

    it("selects a `true` branch as `true`", () => {
      const schema: JSONSchema = { anyOf: [true, { type: "string" }] };

      expect(resolveSchemaForValue(schema, 5)).toBe(true);
      expect(resolveSchemaForValue(schema, "x")).toEqual(schema);
    });

    it("matches a branch whose property is a `oneOf` only when exactly one of its branches matches", () => {
      const withProperty = (property: JSONSchema): JSONSchema => ({
        anyOf: [
          { type: "object", properties: { k: property } },
          { type: "object", properties: { k: { type: "boolean" } } },
        ],
      });
      const exactlyOne = withProperty({
        oneOf: [{ type: "string" }, { type: "number" }],
      });
      const both = withProperty({
        oneOf: [{ type: "number" }, { type: "integer" }],
      });

      expect(resolveSchemaForValue(exactlyOne, { k: 1 })).toEqual({
        type: "object",
        properties: { k: { type: "number" } },
      });
      expect(resolveSchemaForValue(both, { k: 1 })).toEqual(both);
    });

    it("matches a branch whose property is `true` whatever the property holds", () => {
      const schema: JSONSchema = {
        anyOf: [
          { type: "object", properties: { k: true } },
          { type: "object", properties: { k: { type: "string" } } },
        ],
      };

      expect(resolveSchemaForValue(schema, { k: 1 })).toEqual({
        type: "object",
        properties: { k: true },
      });
      expect(resolveSchemaForValue(schema, { k: "x" })).toEqual(schema);
    });
  });
});
