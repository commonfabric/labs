import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  checkTypedAnswer,
  isTypedDate,
  parseTypedAnswerSchema,
  typedAnswerJsonSchema,
  type TypedAnswerResolvers,
  type TypedAnswerSchema,
  typedAnswerSchemaHas,
} from "../../src/browsing/typed-answer.ts";

/** Resolvers that know one site, one URL reference, and one element. */
const resolvers: TypedAnswerResolvers = {
  site: (site) => site === "https://shop.example",
  urlRef: (written) => written === "url-1" ? written : undefined,
  nodeRef: (written) =>
    Promise.resolve(written === "@e3" ? "node-1" : undefined),
  passage: (text) => `passage-of-${text}`,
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
      expect(
        parseTypedAnswerSchema({
          type: "list",
          items: { type: "boolean" },
          maxItem: 1,
        }).error,
      ).toContain("maxItems");
      expect(parseTypedAnswerSchema({ type: "enum", values: [] }).error)
        .toContain("enum");
    });

    it("returns an error for a schema or a list's items that is not an object", () => {
      expect(parseTypedAnswerSchema("boolean").error).toBe(
        "an answer schema is an object with a type",
      );
      expect(
        parseTypedAnswerSchema({ type: "list", items: "number" }).error,
      ).toBe("a list's items: a value's schema is an object with a type");
      expect(
        schemaOf({ type: "list", items: { type: "number" }, maxItems: 3 }),
      ).toEqual({ type: "list", items: { type: "number" }, maxItems: 3 });
    });

    it("returns an error for a record with no fields, more than 32, or another property", () => {
      const fields = (count: number) =>
        Object.fromEntries(
          Array.from({ length: count }, (_, index) => [
            `f${index}`,
            { type: "boolean" },
          ]),
        );

      expect(parseTypedAnswerSchema({ type: "record", fields: {} }).error)
        .toBe("a record names 1 to 32 fields");
      expect(
        parseTypedAnswerSchema({ type: "record", fields: fields(33) }).error,
      ).toBe("a record names 1 to 32 fields");
      expect(
        parseTypedAnswerSchema({
          type: "record",
          fields: fields(1),
          note: "extra",
        }).error,
      ).toBe("a record takes only its fields, an object of values");
      expect(parseTypedAnswerSchema({ type: "record", fields: [] }).error)
        .toBe("a record takes only its fields, an object of values");
      expect(schemaOf({ type: "record", fields: fields(32) })).toEqual({
        type: "record",
        fields: fields(32),
      });
    });

    it("returns an error for a field name that starts with no letter or is longer than 64", () => {
      const parse = (name: string) =>
        parseTypedAnswerSchema({
          type: "record",
          fields: { [name]: { type: "number" } },
        });

      expect(parse("1st").error).toContain("a field name is a letter");
      expect(parse("a".repeat(65)).error).toContain(
        "a field name is a letter",
      );
      expect(parse("a".repeat(64)).error).toBeUndefined();
      expect(parse("first_2").error).toBeUndefined();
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
        page: "url-1",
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

    it("returns an error for a list answer that is not a list or holds more than maxItems entries", async () => {
      const schema = schemaOf({
        type: "list",
        items: { type: "number" },
        maxItems: 2,
      });

      expect((await checkTypedAnswer(schema, 3, resolvers)).error).toBe(
        "the answer is a list",
      );
      expect((await checkTypedAnswer(schema, [1, 2, 3], resolvers)).error)
        .toBe("the answer holds at most 2 entries");
      expect(await checkTypedAnswer(schema, [1, 2], resolvers)).toEqual({
        value: [1, 2],
      });
    });

    it("returns an error for a record answer that is not a record or lacks a field", async () => {
      const schema = schemaOf({
        type: "record",
        fields: { ok: { type: "boolean" } },
      });

      expect((await checkTypedAnswer(schema, [true], resolvers)).error).toBe(
        "the answer is a record",
      );
      expect((await checkTypedAnswer(schema, {}, resolvers)).error).toBe(
        "the answer needs its field ok",
      );
      expect(await checkTypedAnswer(schema, { ok: true }, resolvers)).toEqual({
        value: { ok: true },
      });
    });

    it("returns an error for a record lacking a field named constructor, which every object inherits", async () => {
      const schema = schemaOf({
        type: "record",
        fields: { constructor: { type: "boolean" } },
      });

      expect((await checkTypedAnswer(schema, {}, resolvers)).error).toBe(
        "the answer needs its field constructor",
      );
      expect(
        await checkTypedAnswer(schema, { constructor: true }, resolvers),
      ).toEqual({ value: { constructor: true } });
    });

    it("returns the error of the first reference in a record or a list that names nothing the agent was given", async () => {
      const record = schemaOf({
        type: "record",
        fields: { page: { type: "url-ref" }, n: { type: "number" } },
      });
      const list = schemaOf({ type: "list", items: { type: "url-ref" } });

      expect(
        (await checkTypedAnswer(record, { page: "url-2", n: 1 }, resolvers))
          .error,
      ).toContain("the answer's field page is no URL reference");
      expect(
        await checkTypedAnswer(record, { page: "url-1", n: 1 }, resolvers),
      ).toEqual({ value: { page: "url-1", n: 1 } });
      expect(
        (await checkTypedAnswer(list, ["url-1", "url-2"], resolvers)).error,
      ).toContain("the answer's entry 1 is no URL reference");
      expect(await checkTypedAnswer(list, ["url-1", "url-1"], resolvers))
        .toEqual({ value: ["url-1", "url-1"] });
    });

    it("returns an error for a site, a URL reference, or an element the agent was not given", async () => {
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
          "https://shop.example/item/7",
          resolvers,
        )).error,
      ).toContain("no URL reference (urlRef) a get url result gave you");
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

  describe("passages", () => {
    it("returns a reference for each passage the agent selected, and refuses one longer than 500 characters or one no page showed the agent", async () => {
      const schema = schemaOf({
        type: "record",
        fields: { name: { type: "passage" }, km: { type: "number" } },
      });

      const checked = await checkTypedAnswer(
        schema,
        { name: "Dr. Lee, 1 Main St", km: 2 },
        resolvers,
      );
      const long = await checkTypedAnswer(
        { type: "passage" },
        "x".repeat(501),
        resolvers,
      );
      const pageless = await checkTypedAnswer(
        { type: "passage" },
        "Dr. Lee",
        { ...resolvers, passage: () => undefined },
      );

      expect(checked.value).toEqual({
        name: "passage-of-Dr. Lee, 1 Main St",
        km: 2,
      });
      expect(long.error).toContain("at most 500 characters");
      expect(pageless.error).toContain("copied exactly from what a page");
    });

    it("refuses an answer of more than fifty passages", async () => {
      const schema = schemaOf({
        type: "list",
        maxItems: 50,
        items: {
          type: "record",
          fields: { a: { type: "passage" }, b: { type: "passage" } },
        },
      });
      const entry = { a: "x", b: "y" };

      const fifty = await checkTypedAnswer(
        schema,
        Array.from({ length: 25 }, () => entry),
        resolvers,
      );
      const more = await checkTypedAnswer(
        schema,
        Array.from({ length: 26 }, () => entry),
        resolvers,
      );

      expect(fifty.error).toBeUndefined();
      expect(more.error).toContain("at most 50 passages");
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
          page: "url-1",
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

    it("returns an array of at most maxItems for a list, of records or of leaves", () => {
      expect(
        typedAnswerJsonSchema({
          type: "list",
          items: { type: "record", fields: { n: { type: "number" } } },
          maxItems: 3,
        }),
      ).toEqual({
        type: "array",
        maxItems: 3,
        items: {
          type: "object",
          properties: { n: { type: "number" } },
          required: ["n"],
          additionalProperties: false,
        },
      });
      expect(
        typedAnswerJsonSchema({
          type: "list",
          items: { type: "number" },
          maxItems: 50,
        }),
      ).toEqual({ type: "array", maxItems: 50, items: { type: "number" } });
    });

    it("returns a string for a date, an enumeration, a site, and an element ref", () => {
      expect(typedAnswerJsonSchema({ type: "date" })).toEqual({
        type: "string",
        description: "A calendar date as YYYY-MM-DD.",
      });
      expect(typedAnswerJsonSchema({ type: "enum", values: ["S", "M"] }))
        .toEqual({ type: "string", enum: ["S", "M"] });
      expect(typedAnswerJsonSchema({ type: "site" })).toEqual({
        type: "string",
        description:
          "A site exactly as a result's page reported it, such as https://example.com.",
      });
      expect(typedAnswerJsonSchema({ type: "node-ref" })).toEqual({
        type: "string",
        description:
          "A ref of an element of your session's current page, from your latest snapshot, such as @e12.",
      });
    });

    it("returns a string described as a URL reference from get url, not an address, for a url-ref", () => {
      const described = typedAnswerJsonSchema({ type: "url-ref" });

      expect(described).toEqual({
        type: "string",
        description:
          "A URL reference (urlRef) exactly as a get url result gave it to you.",
      });
      expect(JSON.stringify(described)).not.toContain("address");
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
