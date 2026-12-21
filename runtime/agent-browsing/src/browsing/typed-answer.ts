/**
 * Typed answers: the only way a browsing subagent returns anything. The main
 * agent asks a question and supplies the schema of the answer it wants, in
 * the small vocabulary below, and the subagent finishes only with a value
 * that matches it. Free text is never a typed value, so nothing a page wrote
 * reaches the main agent as words.
 */

import type { JSONSchema } from "@commonfabric/api";
import { isObjectNotArray } from "@commonfabric/js-values/types";

/** The most entries a list answer holds. */
export const MAX_TYPED_LIST_ENTRIES = 50;

/**
 * The most sites one answer holds, a URL reference, whose holder learns its
 * site, counted as one.
 */
export const MAX_TYPED_ANSWER_SITES = 50;

/** One value of a typed answer that is not a record or a list. */
export type TypedLeafSchema =
  | { type: "boolean" }
  | { type: "number" }
  | { type: "date" }
  | { type: "enum"; values: readonly string[] }
  | { type: "site" }
  | { type: "url-ref" }
  | { type: "node-ref" }
  | { type: "passage" };

/** A record of named leaves. */
export interface TypedRecordSchema {
  type: "record";
  fields: Readonly<Record<string, TypedLeafSchema>>;
}

/** The schema of a whole typed answer. */
export type TypedAnswerSchema =
  | TypedLeafSchema
  | TypedRecordSchema
  | {
    type: "list";
    items: TypedLeafSchema | TypedRecordSchema;
    maxItems: number;
  };

/** The leaf types, by name. */
const LEAF_TYPES = [
  "boolean",
  "number",
  "date",
  "enum",
  "site",
  "url-ref",
  "node-ref",
  "passage",
] as const;

/** The most characters of page text one passage holds (CFC BD34). */
export const MAX_PASSAGE_LENGTH = 500;

/** The most passages one answer holds (CFC BD34). */
export const MAX_TYPED_ANSWER_PASSAGES = 50;

/** The longest enumeration a schema may give, and its longest member. */
const MAX_ENUM_VALUES = 100;
const MAX_ENUM_VALUE_LENGTH = 200;

/** The most fields a record may name, and the longest field name. */
const MAX_RECORD_FIELDS = 32;
const MAX_FIELD_NAME_LENGTH = 64;

/** A calendar date, as `YYYY-MM-DD`. */
const DATE = /^\d{4}-\d{2}-\d{2}$/;

const FIELD_NAME = /^[A-Za-z][A-Za-z0-9_]*$/;

/** Whether `value` is a calendar date, as `YYYY-MM-DD` writes one. */
export const isTypedDate = (value: unknown): value is string => {
  if (typeof value !== "string" || !DATE.test(value)) {
    return false;
  }
  const date = new Date(`${value}T00:00:00Z`);
  return !Number.isNaN(date.getTime()) &&
    date.toISOString().startsWith(value);
};

/** A parsed schema, or why the input describes none. */
export type TypedAnswerSchemaParse =
  | { schema: TypedAnswerSchema; error?: undefined }
  | { schema?: undefined; error: string };

/**
 * Reads `input`, a schema as the main agent wrote it, into the
 * {@link TypedAnswerSchema} it describes, or explains why it describes none.
 */
export const parseTypedAnswerSchema = (
  input: unknown,
): TypedAnswerSchemaParse => {
  if (!isObjectNotArray(input)) {
    return { error: "an answer schema is an object with a type" };
  }
  if (input.type === "list") {
    if (
      Object.keys(input).some((key) =>
        !["type", "items", "maxItems"].includes(key)
      )
    ) {
      return { error: "a list takes only items and maxItems" };
    }
    const maxItems = input.maxItems === undefined
      ? MAX_TYPED_LIST_ENTRIES
      : input.maxItems;
    if (
      typeof maxItems !== "number" || !Number.isInteger(maxItems) ||
      maxItems < 1 || maxItems > MAX_TYPED_LIST_ENTRIES
    ) {
      return {
        error:
          `a list's maxItems is a whole number from 1 to ${MAX_TYPED_LIST_ENTRIES}`,
      };
    }
    const items = isObjectNotArray(input.items) && input.items.type === "record"
      ? parseRecord(input.items)
      : parseLeaf(input.items);
    return items.error !== undefined
      ? { error: `a list's items: ${items.error}` }
      : { schema: { type: "list", items: items.schema, maxItems } };
  }
  return input.type === "record" ? parseRecord(input) : parseLeaf(input);
};

/**
 * The JSON Schema of the `answer` tool's `value` for `schema`, which tells
 * the model what to write. What the harness accepts is decided by
 * {@link checkTypedAnswer}, not by this.
 */
export const typedAnswerJsonSchema = (schema: TypedAnswerSchema): JSONSchema =>
  schema.type === "list"
    ? {
      type: "array",
      maxItems: schema.maxItems,
      items: schema.items.type === "record"
        ? recordJsonSchema(schema.items)
        : leafJsonSchema(schema.items),
    }
    : schema.type === "record"
    ? recordJsonSchema(schema)
    : leafJsonSchema(schema);

/**
 * How {@link checkTypedAnswer} settles the leaves that name something of a
 * session: each returns what the answer carries in place of what the agent
 * wrote, or `undefined` when what it wrote names nothing the agent may name.
 */
export interface TypedAnswerResolvers {
  /** A site the agent saw reported by the browser host. */
  site(site: string): boolean;

  /** A URL reference (`urlRef`) a `get url` result gave the agent. */
  urlRef(written: string): string | undefined;

  /** A ref of an element of the agent's own session. */
  nodeRef(written: string): Promise<string | undefined>;

  /**
   * A run of text the agent selected from its session's page, which becomes
   * a passage reference, or `undefined` when the agent has no page to have
   * selected it from.
   */
  passage(text: string): string | undefined;
}

/** A checked answer, or why the value does not match. */
export type TypedAnswerCheck =
  | { value: unknown; error?: undefined }
  | { value?: undefined; error: string };

/**
 * Checks `value` against `schema`, and returns it with every reference leaf
 * replaced by what `resolve` gives for it, or says where it does not match.
 * Nothing is resolved unless every leaf has the type its schema names, so a
 * malformed answer settles nothing.
 */
export const checkTypedAnswer = async (
  schema: TypedAnswerSchema,
  value: unknown,
  resolve: TypedAnswerResolvers,
): Promise<TypedAnswerCheck> => {
  const read = readAnswer(schema, value);
  if (typeof read === "string") {
    return { error: read };
  }
  if (
    leavesOf(read).filter(({ leaf }) =>
      leaf.type === "site" || leaf.type === "url-ref"
    ).length > MAX_TYPED_ANSWER_SITES
  ) {
    return {
      error:
        `the answer holds at most ${MAX_TYPED_ANSWER_SITES} sites and URL references`,
    };
  }
  if (
    leavesOf(read).filter(({ leaf }) => leaf.type === "passage").length >
      MAX_TYPED_ANSWER_PASSAGES
  ) {
    return {
      error: `the answer holds at most ${MAX_TYPED_ANSWER_PASSAGES} passages`,
    };
  }
  const resolveRecord = async (
    fields: readonly [string, ReadLeaf][],
  ): Promise<TypedAnswerCheck> => {
    const resolved: Record<string, unknown> = {};
    for (const [name, field] of fields) {
      const leaf = await resolveLeaf(field, resolve);
      if (leaf.error !== undefined) {
        return leaf;
      }
      resolved[name] = leaf.value;
    }
    return { value: resolved };
  };
  if ("entries" in read) {
    const resolved: unknown[] = [];
    for (const entry of read.entries) {
      const item = "fields" in entry
        ? await resolveRecord(entry.fields)
        : await resolveLeaf(entry, resolve);
      if (item.error !== undefined) {
        return item;
      }
      resolved.push(item.value);
    }
    return { value: resolved };
  }
  return "fields" in read
    ? await resolveRecord(read.fields)
    : await resolveLeaf(read, resolve);
};

/** One leaf of an answer, with the value its type admits. */
interface ReadLeaf {
  leaf: TypedLeafSchema;
  written: string | number | boolean;
  where: string;
}

/** A record of an answer, read. */
interface ReadRecord {
  fields: readonly [string, ReadLeaf][];
}

/** A whole answer, read. */
type ReadAnswer = ReadLeaf | ReadRecord | {
  entries: readonly (ReadLeaf | ReadRecord)[];
};

/**
 * Helper for {@link checkTypedAnswer}, which reads `value` as `schema`
 * describes it, or says where it does not match.
 */
const readAnswer = (
  schema: TypedAnswerSchema,
  value: unknown,
): ReadAnswer | string => {
  if (schema.type === "list") {
    if (!Array.isArray(value)) {
      return "the answer is a list";
    }
    if (value.length > schema.maxItems) {
      return `the answer holds at most ${schema.maxItems} entries`;
    }
    const entries: (ReadLeaf | ReadRecord)[] = [];
    for (const [index, entry] of value.entries()) {
      const where = `the answer's entry ${index}`;
      const read = schema.items.type === "record"
        ? readRecord(schema.items, entry, where)
        : readLeaf(schema.items, entry, where);
      if (typeof read === "string") {
        return read;
      }
      entries.push(read);
    }
    return { entries };
  }
  return schema.type === "record"
    ? readRecord(schema, value, "the answer")
    : readLeaf(schema, value, "the answer");
};

/** Helper for {@link readAnswer}, which reads a record. */
const readRecord = (
  schema: TypedRecordSchema,
  value: unknown,
  where: string,
): ReadRecord | string => {
  if (!isObjectNotArray(value)) {
    return `${where} is a record`;
  }
  const names = Object.keys(schema.fields);
  const extra = Object.keys(value).find((name) => !names.includes(name));
  if (extra !== undefined) {
    return `${where} has no field ${extra}`;
  }
  const fields: [string, ReadLeaf][] = [];
  for (const name of names) {
    if (!Object.hasOwn(value, name)) {
      return `${where} needs its field ${name}`;
    }
    const read = readLeaf(
      schema.fields[name],
      value[name],
      `${where}'s field ${name}`,
    );
    if (typeof read === "string") {
      return read;
    }
    fields.push([name, read]);
  }
  return { fields };
};

/** Helper for {@link readAnswer}, which reads one leaf. */
const readLeaf = (
  leaf: TypedLeafSchema,
  value: unknown,
  where: string,
): ReadLeaf | string => {
  const read = (written: string | number | boolean): ReadLeaf => ({
    leaf,
    written,
    where,
  });
  switch (leaf.type) {
    case "boolean":
      return typeof value === "boolean"
        ? read(value)
        : `${where} is true or false`;
    case "number":
      return typeof value === "number" && Number.isFinite(value)
        ? read(value)
        : `${where} is a finite number`;
    case "date":
      return isTypedDate(value)
        ? read(value)
        : `${where} is a calendar date as YYYY-MM-DD`;
    case "enum":
      return typeof value === "string" && leaf.values.includes(value)
        ? read(value)
        : `${where} is one of ${leaf.values.join(", ")}`;
    case "site":
    case "url-ref":
    case "node-ref":
      return typeof value === "string" && value !== ""
        ? read(value)
        : `${where} is a non-empty string`;
    case "passage":
      return typeof value === "string" && value.trim() !== "" &&
          [...value].length <= MAX_PASSAGE_LENGTH
        ? read(value)
        : `${where} is text of at most ${MAX_PASSAGE_LENGTH} characters, copied from your page`;
  }
};

/**
 * Helper for {@link checkTypedAnswer}, which settles one leaf: a reference
 * becomes what `resolve` gives for it, and an enumeration member becomes the
 * asker's own string.
 */
const resolveLeaf = async (
  read: ReadLeaf,
  resolve: TypedAnswerResolvers,
): Promise<TypedAnswerCheck> => {
  const { leaf, written, where } = read;
  const text = String(written);
  switch (leaf.type) {
    case "site":
      return resolve.site(text) ? { value: text } : {
        error:
          `${where} names a site no page you were shown reported; give a site exactly as a result's page reported it`,
      };
    case "url-ref": {
      const token = resolve.urlRef(text);
      return token !== undefined ? { value: token } : {
        error:
          `${where} is no URL reference (urlRef) a get url result gave you`,
      };
    }
    case "node-ref": {
      const token = await resolve.nodeRef(text);
      return token !== undefined ? { value: token } : {
        error:
          `${where} names no element of your session's current page; take a snapshot and give one of its refs`,
      };
    }
    case "passage": {
      const token = resolve.passage(text);
      return token !== undefined ? { value: token } : {
        error:
          `${where} is a passage, text copied exactly from what a page you read showed you`,
      };
    }
    case "enum":
      return { value: leaf.values.find((member) => member === text) };
    default:
      return { value: written };
  }
};

/** Every leaf of an answer, in order. */
const leavesOf = (read: ReadAnswer): readonly ReadLeaf[] =>
  "entries" in read
    ? read.entries.flatMap((entry) =>
      "fields" in entry ? entry.fields.map(([, leaf]) => leaf) : [entry]
    )
    : "fields" in read
    ? read.fields.map(([, leaf]) => leaf)
    : [read];

/** Whether `schema` has a leaf of type `type` anywhere. */
export const typedAnswerSchemaHas = (
  schema: TypedAnswerSchema,
  type: TypedLeafSchema["type"],
): boolean => {
  const inRecord = (record: TypedRecordSchema) =>
    Object.values(record.fields).some((leaf) => leaf.type === type);
  if (schema.type === "list") {
    return schema.items.type === "record"
      ? inRecord(schema.items)
      : schema.items.type === type;
  }
  return schema.type === "record" ? inRecord(schema) : schema.type === type;
};

/** Helper for {@link parseTypedAnswerSchema}, which reads one leaf. */
const parseLeaf = (
  input: unknown,
):
  | { schema: TypedLeafSchema; error?: undefined }
  | { schema?: undefined; error: string } => {
  if (!isObjectNotArray(input)) {
    return { error: "a value's schema is an object with a type" };
  }
  const type = LEAF_TYPES.find((leaf) => leaf === input.type);
  if (type === undefined) {
    return {
      error: `a value's type is one of ${
        LEAF_TYPES.join(", ")
      }, or the whole answer is a record or a list`,
    };
  }
  if (type !== "enum") {
    return Object.keys(input).length === 1
      ? { schema: { type } }
      : { error: `a ${type} takes no other property` };
  }
  const values = input.values;
  if (
    !Array.isArray(values) || values.length === 0 ||
    values.length > MAX_ENUM_VALUES ||
    !values.every((value) =>
      typeof value === "string" && value !== "" &&
      value.length <= MAX_ENUM_VALUE_LENGTH
    ) ||
    new Set(values).size !== values.length
  ) {
    return {
      error:
        `an enum's values are 1 to ${MAX_ENUM_VALUES} distinct non-empty strings of at most ${MAX_ENUM_VALUE_LENGTH} characters`,
    };
  }
  return Object.keys(input).length === 2
    ? { schema: { type, values: [...values] } }
    : { error: "an enum takes only its values" };
};

/** Helper for {@link parseTypedAnswerSchema}, which reads a record. */
const parseRecord = (
  input: Record<string, unknown>,
):
  | { schema: TypedRecordSchema; error?: undefined }
  | { schema?: undefined; error: string } => {
  const fields = input.fields;
  if (!isObjectNotArray(fields) || Object.keys(input).length !== 2) {
    return { error: "a record takes only its fields, an object of values" };
  }
  const names = Object.keys(fields);
  if (names.length === 0 || names.length > MAX_RECORD_FIELDS) {
    return {
      error: `a record names 1 to ${MAX_RECORD_FIELDS} fields`,
    };
  }
  const parsed: Record<string, TypedLeafSchema> = {};
  for (const name of names) {
    if (!FIELD_NAME.test(name) || name.length > MAX_FIELD_NAME_LENGTH) {
      return {
        error:
          `a field name is a letter, then letters, digits, and underscores, at most ${MAX_FIELD_NAME_LENGTH} in all`,
      };
    }
    const leaf = parseLeaf(fields[name]);
    if (leaf.error !== undefined) {
      return { error: `field ${name}: ${leaf.error}` };
    }
    parsed[name] = leaf.schema;
  }
  return { schema: { type: "record", fields: parsed } };
};

/** Helper for {@link typedAnswerJsonSchema}, which describes one leaf. */
const leafJsonSchema = (leaf: TypedLeafSchema): JSONSchema => {
  switch (leaf.type) {
    case "boolean":
      return { type: "boolean" };
    case "number":
      return { type: "number" };
    case "date":
      return {
        type: "string",
        description: "A calendar date as YYYY-MM-DD.",
      };
    case "enum":
      return { type: "string", enum: [...leaf.values] };
    case "site":
      return {
        type: "string",
        description:
          "A site exactly as a result's page reported it, such as https://example.com.",
      };
    case "url-ref":
      return {
        type: "string",
        description:
          "A URL reference (urlRef) exactly as a get url result gave it to you.",
      };
    case "node-ref":
      return {
        type: "string",
        description:
          "A ref of an element of your session's current page, from your latest snapshot, such as @e12.",
      };
    case "passage":
      return {
        type: "string",
        maxLength: MAX_PASSAGE_LENGTH,
        description:
          "A run of text copied exactly from your session's page, such as a name and an address, which the person will be shown beside the page's site. Nobody else reads it.",
      };
  }
};

/** Helper for {@link typedAnswerJsonSchema}, which describes a record. */
const recordJsonSchema = (record: TypedRecordSchema): JSONSchema => ({
  type: "object",
  properties: Object.fromEntries(
    Object.entries(record.fields).map(([name, leaf]) => [
      name,
      leafJsonSchema(leaf),
    ]),
  ),
  required: Object.keys(record.fields),
  additionalProperties: false,
});
