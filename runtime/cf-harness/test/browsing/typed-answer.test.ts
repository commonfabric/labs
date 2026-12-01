import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import {
  checkTypedAnswer,
  isTypedDate,
  parseTypedAnswerSchema,
  typedAnswerJsonSchema,
  type TypedAnswerResolvers,
  type TypedAnswerSchema,
  typedAnswerSchemaHas,
} from "../../src/browsing/typed-answer.ts";

/** Resolvers that know one site, one address, and one element. */
const resolvers: TypedAnswerResolvers = {
  site: (site) => site === "https://shop.example",
  urlRef: (written) =>
    written === "https://shop.example/item/7" ? "url-1" : undefined,
  nodeRef: (written) =>
    Promise.resolve(written === "@e3" ? "node-1" : undefined),
};

const schemaOf = (input: unknown): TypedAnswerSchema => {
  const parsed = parseTypedAnswerSchema(input);
  if (parsed.error !== undefined) {
    throw new Error(parsed.error);
  }
  return parsed.schema;
};

describe("typed-answer", () => {
  describe("parseTypedAnswerSchema()", () => {
    it("returns each leaf type, a record of leaves, and a list of records", () => {
      expect(schemaOf({ type: "boolean" })).toEqual({ type: "boolean" });
      expect(schemaOf({ type: "enum", values: ["a", "b"] })).toEqual({
        type: "enum",
        values: ["a", "b"],
      });
      expect(
        schemaOf({
          type: "list",
          items: { type: "record", fields: { price: { type: "number" } } },
        }),
      ).toEqual({
        type: "list",
        maxItems: 50,
        items: { type: "record", fields: { price: { type: "number" } } },
      });
    });

    it("returns an error for free text, a nested record, and a list longer than 50", () => {
      expect(parseTypedAnswerSchema({ type: "string" }).error).toContain(
        "a value's type is one of",
      );
      expect(
        parseTypedAnswerSchema({
          type: "record",
          fields: { inner: { type: "record", fields: {} } },
        }).error,
      ).toContain("field inner");
      expect(
        parseTypedAnswerSchema({
          type: "list",
          items: { type: "number" },
          maxItems: 51,
        }).error,
      ).toContain("maxItems");
      expect(parseTypedAnswerSchema({ type: "enum", values: [] }).error)
        .toContain("enum");
    });
  });

  describe("checkTypedAnswer()", () => {
    it("returns a matching value, with references replaced by tokens", async () => {
      const schema = schemaOf({
        type: "record",
        fields: {
          inStock: { type: "boolean" },
          price: { type: "number" },
          shipped: { type: "date" },
          size: { type: "enum", values: ["S", "M"] },
          site: { type: "site" },
          page: { type: "url-ref" },
          buy: { type: "node-ref" },
        },
      });

      const checked = await checkTypedAnswer(schema, {
        inStock: true,
        price: 12.5,
        shipped: "2026-11-19",
        size: "M",
        site: "https://shop.example",
        page: "https://shop.example/item/7",
        buy: "@e3",
      }, resolvers);

      expect(checked).toEqual({
        value: {
          inStock: true,
          price: 12.5,
          shipped: "2026-11-19",
          size: "M",
          site: "https://shop.example",
          page: "url-1",
          buy: "node-1",
        },
      });
    });

    it("returns an error for a value of another type, a member outside the enumeration, and an extra field", async () => {
      const schema = schemaOf({
        type: "record",
        fields: { size: { type: "enum", values: ["S", "M"] } },
      });

      expect((await checkTypedAnswer(schema, { size: "XL" }, resolvers)).error)
        .toContain("one of S, M");
      expect(
        (await checkTypedAnswer(schema, { size: "S", note: "hi" }, resolvers))
          .error,
      ).toContain("has no field note");
      expect(
        (await checkTypedAnswer({ type: "number" }, "12", resolvers)).error,
      ).toContain("finite number");
    });

    it("returns an error for a site, an address, or an element the agent did not see", async () => {
      expect(
        (await checkTypedAnswer(
          { type: "site" },
          "https://evil.example",
          resolvers,
        )).error,
      ).toContain("site no page");
      expect(
        (await checkTypedAnswer(
          { type: "url-ref" },
          "https://evil.example/",
          resolvers,
        )).error,
      ).toContain("no address");
      expect(
        (await checkTypedAnswer({ type: "node-ref" }, "@e9", resolvers)).error,
      ).toContain("no element");
    });

    it("resolves nothing when another leaf of the answer is malformed", async () => {
      const resolved: string[] = [];
      const counting: TypedAnswerResolvers = {
        ...resolvers,
        nodeRef: (written) => {
          resolved.push(written);
          return Promise.resolve("node-1");
        },
      };
      const schema = schemaOf({
        type: "list",
        items: {
          type: "record",
          fields: { buy: { type: "node-ref" }, n: { type: "number" } },
        },
      });

      const checked = await checkTypedAnswer(schema, [
        { buy: "@e3", n: 1 },
        { buy: "@e4", n: "two" },
      ], counting);

      expect(checked.error).toContain("entry 1");
      expect(resolved).toEqual([]);
    });

    it("returns a list of enumeration picks as the asker's own strings, repeats and order kept", async () => {
      const checked = await checkTypedAnswer(
        {
          type: "list",
          items: { type: "enum", values: ["red", "green", "blue"] },
          maxItems: 50,
        },
        ["blue", "red", "blue"],
        resolvers,
      );

      expect(checked).toEqual({ value: ["blue", "red", "blue"] });
    });
  });

  describe("the sites of an answer", () => {
    it("number at most fifty in all, a URL reference among them", async () => {
      const schema = schemaOf({
        type: "list",
        items: {
          type: "record",
          fields: { site: { type: "site" }, page: { type: "url-ref" } },
        },
      });
      const entries = (count: number) =>
        Array.from({ length: count }, () => ({
          site: "https://shop.example",
          page: "https://shop.example/item/7",
        }));

      expect((await checkTypedAnswer(schema, entries(25), resolvers)).error)
        .toBeUndefined();
      expect((await checkTypedAnswer(schema, entries(26), resolvers)).error)
        .toContain("at most 50 sites");
    });
  });

  describe("typedAnswerJsonSchema()", () => {
    it("returns the JSON Schema of a record, naming every field as required", () => {
      expect(
        typedAnswerJsonSchema(
          schemaOf({ type: "record", fields: { ok: { type: "boolean" } } }),
        ),
      ).toEqual({
        type: "object",
        properties: { ok: { type: "boolean" } },
        required: ["ok"],
        additionalProperties: false,
      });
    });
  });

  describe("typedAnswerSchemaHas()", () => {
    it("returns true for a node-ref in a list's records, and false where there is none", () => {
      const withNode = schemaOf({
        type: "list",
        items: { type: "record", fields: { buy: { type: "node-ref" } } },
      });

      expect(typedAnswerSchemaHas(withNode, "node-ref")).toBe(true);
      expect(typedAnswerSchemaHas({ type: "boolean" }, "node-ref")).toBe(false);
    });
  });

  describe("isTypedDate()", () => {
    it("returns true for a calendar date, and false for a time, an impossible date, or words", () => {
      expect(isTypedDate("2026-11-19")).toBe(true);
      expect(isTypedDate("2024-02-29")).toBe(true);
      expect(isTypedDate("2026-11-19T08:30:00Z")).toBe(false);
      expect(isTypedDate("2026-02-30")).toBe(false);
      expect(isTypedDate("2026-13-40")).toBe(false);
      expect(isTypedDate("next Tuesday")).toBe(false);
    });
  });
});
