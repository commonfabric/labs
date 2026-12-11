/**
 * Stated needs: how a task gets something of the person's that its prompt
 * names and does not contain (CFC §13.13.19.13).
 *
 * An agent states a need in its own words: what, at what precision, in what
 * form, for what, and to where. Nothing here lists what may be needed, and no
 * need is refused for what it asks for. What code decides is the part that is
 * cheap to decide:
 *
 * - The form. A need states a schema, and a value is released only when it
 *   validates against it. A schema admits no property or item it does not
 *   name, and every string in it states a maximum length.
 * - How each part travels. A boolean, a number, a date and one of a listed
 *   set of strings are read. Any other string is held by an opaque reference.
 * - The precision. A value is reduced to the need's level where code has a
 *   rule for its form, and every released value carries evidence of who
 *   brought it to that level.
 * - The basis. A need for the task rests on a stating agent whose context
 *   holds nothing that someone else wrote, or on the consent checker's
 *   assessment.
 * - The count. A run counts at most eight needs to the task, each that comes
 *   to an outcome, a value or none.
 *
 * Which value a need names, and whether a need suits the task, are judged by
 * models; `state_need` puts those judgments around the rules here.
 */

import { encodeHex } from "@std/encoding/hex";
import type { JSONSchema } from "@commonfabric/api";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import {
  type CfcConfClause,
  clauseAlternatives,
} from "@commonfabric/runner/cfc";
import { sha256 } from "@commonfabric/content-hash";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  browserTaskAtom,
  type BrowsingTask,
  isResourceOf,
  releasedToSiteAtom,
  WEB_ACCOUNT_DATA_CLASS,
} from "../cfc-browsing.ts";
import { isHttpsSite } from "../contracts/browser-host.ts";
import {
  personRelease,
  RELEASE_DECIDED,
  type ReleaseDecided,
} from "./declassifiers.ts";
import { replaceCardNumbers } from "./card-numbers.ts";
import { type NeedPattern, parseNeedPattern } from "./need-pattern.ts";
import { isTypedDate } from "./typed-answer.ts";

/** Where a need's value goes: every site the task visits, or one site. */
export type NeedDestination = "task" | { site: string };

/**
 * A need, as its stating agent wrote it. Its schema is kept as code read it:
 * the keywords code checks, and no annotation.
 */
export type Need = {
  /** What is needed, such as "the place where the person works". */
  what: string;

  /** The precision the task needs, such as "postal code". */
  level: string;

  /** The form of the value, as JSON Schema, which code checks. */
  schema: JSONSchema;

  /** What the task uses it for. */
  why: string;
  to: NeedDestination;

  /** A reference to a value the run's starter already holds. */
  from?: string;

  /** A site whose signed-in session shows the value. */
  at?: { site: string };
};

/** The form of a need's value, as code reads its schema. */
export type NeedSchema =
  | { type: "boolean" }
  | { type: "number"; whole: boolean; minimum?: number; maximum?: number }
  | { type: "date" }
  | { type: "enum"; values: readonly string[] }
  | {
    type: "string";
    maxLength: number;
    minLength?: number;
    pattern?: NeedPattern;
  }
  | {
    type: "object";
    properties: Readonly<Record<string, NeedSchema>>;
    required: readonly string[];
  }
  | {
    type: "array";
    items: NeedSchema;
    minItems?: number;
    maxItems?: number;
  };

/** A parsed need with its schema, or why the input states none. */
export type NeedParse =
  | { need: Need; schema: NeedSchema; error?: undefined }
  | { need?: undefined; schema?: undefined; error: string };

/** A parsed schema, or why code cannot check values against the input. */
export type NeedSchemaParse =
  | { schema: NeedSchema; error?: undefined }
  | { schema?: undefined; error: string };

/** The atom type of the evidence that a value was brought to a level. */
export const GENERALIZED = "https://commonfabric.org/cfc/atom/Generalized";

/**
 * The atom type of the evidence that a need's outcome, a value or none, was
 * released to a task.
 */
export const NEED_RELEASED =
  "https://commonfabric.org/cfc/atom/browser/NeedReleased";

/** The atom type of the consent checker's assessment of a need. */
export const NEED_CONSENTED =
  "https://commonfabric.org/cfc/atom/browser/NeedConsented";

/** The declassifier that releases a stated need's value to one site. */
export const STATED_NEED = "stated-need";

/**
 * How many needs to its task a run counts at most, each with its outcome, a
 * value or none. The count stands in for a tally of what each audience has
 * received, and has no other reason.
 */
export const MAX_TASK_RELEASES = 8;

/**
 * What checking one value against a need's patterns may cost: each patterned
 * string's steps times its longest length, over every string the schema
 * admits. A model writes the schema, and the check runs in the harness's own
 * process, so a schema that asks for more is refused when the need is stated.
 */
export const MAX_PATTERN_WORK = 1_000_000;

/** The longest pattern code reads. */
export const MAX_PATTERN_LENGTH = 1000;

/**
 * The evidence that a value is at a need's level (CFC §13.13.19.13, BD32):
 * by a rule in code, which reduced the value its author wrote, or as the model
 * or agent that `by` names wrote it from what it read.
 */
export type Generalized = {
  type: typeof GENERALIZED;
  level: string;
  by: "code" | string;

  /** SHA-256, as hex, of what the value came from, as canonical JSON. */
  inputDigest: string;

  /** SHA-256, as hex, of the value, as canonical JSON. */
  valueDigest: string;
};

/** The consent checker's verdict that a need meets the criterion. */
export type NeedConsented = {
  type: typeof NEED_CONSENTED;
  need: Need;

  /** The consent the need was judged against. */
  intentId: string;

  /** The consent checker's run. */
  assessor: string;
};

/**
 * The evidence that a need's outcome was released to a task: the value, or
 * that there was none.
 */
export type NeedReleased = {
  type: typeof NEED_RELEASED;
  need: Need;
  browsingScope: string;

  /** The consent the run holds. */
  intentId: string;

  /**
   * `uninfluenced`, or the digest of the {@link NeedConsented} the release
   * rests on.
   */
  basis: "uninfluenced" | string;

  /**
   * SHA-256, as hex, of the value as canonical JSON, or {@link NONE_DIGEST}
   * where there was none.
   */
  valueDigest: string;
};

/** What a need's basis is, when it has one. */
export type NeedBasis = "uninfluenced" | NeedConsented;

/** A level that asks for a date's month, and one that asks for its year. */
const MONTH_LEVEL = /^(?:the\s+)?month$/i;
const YEAR_LEVEL = /^(?:the\s+)?year$/i;

/** The part of a date that `level` asks for, where code has a rule for it. */
const dateLevelOf = (level: string): "month" | "year" | undefined =>
  MONTH_LEVEL.test(level.trim())
    ? "month"
    : YEAR_LEVEL.test(level.trim())
    ? "year"
    : undefined;

/** The annotations a schema may carry, which decide nothing. */
const ANNOTATIONS: ReadonlySet<string> = new Set(["description", "title"]);

/**
 * Reads `input` as a need. Only its shape is checked: each of `what`,
 * `level` and `why` is words, `to` is `"task"` or names an `https` site, and
 * the schema is one code can check ({@link parseNeedSchema}).
 */
export const parseNeed = (input: unknown): NeedParse => {
  if (!isObjectNotArray(input)) {
    return { error: "a need is an object" };
  }
  const { what, level, why, to, from, at } = input;
  for (const [name, text] of Object.entries({ what, level, why })) {
    if (typeof text !== "string" || text.trim() === "") {
      return { error: `a need states its ${name} in words` };
    }
  }
  const siteOf = (named: unknown): string | undefined =>
    isObjectNotArray(named) && typeof named.site === "string" &&
      isHttpsSite(named.site) && Object.keys(named).length === 1
      ? named.site
      : undefined;
  const site = siteOf(to);
  if (to !== "task" && site === undefined) {
    return { error: 'a need goes to "task" or to one https site' };
  }
  if (from !== undefined && (typeof from !== "string" || from === "")) {
    return { error: "from is a reference to a value" };
  }
  const readAt = at === undefined ? undefined : siteOf(at);
  if (at !== undefined && readAt === undefined) {
    return { error: "at names one https site" };
  }
  if (from !== undefined && at !== undefined) {
    return { error: "a need gives from or at, not both" };
  }
  const parsed = parseNeedSchema(input.schema);
  if (parsed.error !== undefined) {
    return { error: `schema: ${parsed.error}` };
  }
  const part = dateLevelOf(String(level));
  if (part !== undefined && parsed.schema.type === "date") {
    // Code reduces a date to its month or year, which is no whole date, so
    // no value could be released under this schema.
    return {
      error: `schema: a date at the level of its ${part} is a string of ${
        part === "month" ? "the form YYYY-MM" : "four digits"
      }, with a maxLength and a pattern, and not a string of format date`,
    };
  }
  return {
    need: {
      what: String(what),
      level: String(level),
      schema: needJsonSchema(parsed.schema),
      why: String(why),
      to: site === undefined ? "task" : { site },
      ...(typeof from === "string" ? { from } : {}),
      ...(readAt !== undefined ? { at: { site: readAt } } : {}),
    },
    schema: parsed.schema,
  };
};

/**
 * Reads `input`, JSON Schema as a stating agent wrote it, into the form code
 * validates against, or says why it cannot. Code requires two things of a
 * schema: an object names every property it admits (`additionalProperties:
 * false`) and a list gives the schema of its items, and every string states
 * a `maxLength`, unless it is a date (`format: "date"`) or one of an `enum`.
 * A keyword that code does not validate is refused by name, since a value
 * could then pass without meeting it. What the schema describes is refused
 * for nothing.
 */
export const parseNeedSchema = (input: unknown): NeedSchemaParse => {
  if (!isObjectNotArray(input)) {
    return { error: "a schema is an object with a type" };
  }
  const unknownKeyword = (known: readonly string[]): string | undefined =>
    Object.keys(input).find((key) =>
      !known.includes(key) && !ANNOTATIONS.has(key)
    );
  const refuse = (known: readonly string[]): NeedSchemaParse | undefined => {
    const keyword = unknownKeyword(known);
    return keyword === undefined
      ? undefined
      : { error: `code does not check the keyword ${keyword} here` };
  };
  const bound = (
    name: string,
    whole: boolean,
  ): { value?: number; error?: string } => {
    const value = input[name];
    if (value === undefined) return {};
    return typeof value === "number" && Number.isFinite(value) &&
        (!whole || (Number.isInteger(value) && value >= 0))
      ? { value }
      : {
        error: `${name} is a ${whole ? "whole number, 0 or more" : "number"}`,
      };
  };
  if (Array.isArray(input.enum)) {
    const values = input.enum;
    if (
      values.length === 0 ||
      !values.every((value) => typeof value === "string") ||
      (input.type !== undefined && input.type !== "string")
    ) {
      return { error: "an enum lists one or more strings" };
    }
    return refuse(["type", "enum"]) ?? {
      schema: { type: "enum", values: [...new Set<string>(values)] },
    };
  }
  switch (input.type) {
    case "boolean":
      return refuse(["type"]) ?? { schema: { type: "boolean" } };
    case "number":
    case "integer": {
      const minimum = bound("minimum", false);
      const maximum = bound("maximum", false);
      const error = minimum.error ?? maximum.error;
      if (error !== undefined) return { error };
      return refuse(["type", "minimum", "maximum"]) ?? {
        schema: {
          type: "number",
          whole: input.type === "integer",
          ...(minimum.value !== undefined ? { minimum: minimum.value } : {}),
          ...(maximum.value !== undefined ? { maximum: maximum.value } : {}),
        },
      };
    }
    case "string": {
      if (input.format === "date") {
        return refuse(["type", "format"]) ?? { schema: { type: "date" } };
      }
      const maxLength = bound("maxLength", true);
      const minLength = bound("minLength", true);
      const error = maxLength.error ?? minLength.error;
      if (error !== undefined) return { error };
      if (maxLength.value === undefined) {
        return { error: "every string states a maxLength" };
      }
      let pattern: NeedPattern | undefined;
      if (input.pattern !== undefined) {
        if (typeof input.pattern !== "string") {
          return { error: "a pattern is a string" };
        }
        if (input.pattern.length > MAX_PATTERN_LENGTH) {
          return {
            error: `a pattern is at most ${MAX_PATTERN_LENGTH} characters`,
          };
        }
        const read = parseNeedPattern(input.pattern);
        if (read.error !== undefined) return { error: read.error };
        if (read.pattern.steps * (maxLength.value + 1) > MAX_PATTERN_WORK) {
          return {
            error:
              `a pattern of ${read.pattern.steps} steps is checked against a string of at most ${
                Math.floor(MAX_PATTERN_WORK / read.pattern.steps) - 1
              } characters: state a shorter pattern or a smaller maxLength`,
          };
        }
        pattern = read.pattern;
      }
      return refuse(["type", "maxLength", "minLength", "pattern"]) ?? {
        schema: {
          type: "string",
          maxLength: maxLength.value,
          ...(minLength.value !== undefined
            ? { minLength: minLength.value }
            : {}),
          ...(pattern !== undefined ? { pattern } : {}),
        },
      };
    }
    case "object": {
      const { properties, required = [] } = input;
      if (input.additionalProperties !== false) {
        return {
          error:
            "an object admits only the properties it names: set additionalProperties to false",
        };
      }
      if (!isObjectNotArray(properties)) {
        return { error: "an object names its properties" };
      }
      const names = Object.keys(properties);
      if (
        !Array.isArray(required) ||
        !required.every((name) =>
          typeof name === "string" && names.includes(name)
        )
      ) {
        return { error: "required lists properties the object names" };
      }
      // A property may have any name, `__proto__` included, so each is made
      // the record's own, which an assignment would not do.
      const entries: [string, NeedSchema][] = [];
      for (const name of names) {
        const property = parseNeedSchema(properties[name]);
        if (property.error !== undefined) {
          return { error: `property ${name}: ${property.error}` };
        }
        entries.push([name, property.schema]);
      }
      const parsed = Object.fromEntries(entries);
      if (
        entries.reduce(
          (work, [, property]) => work + patternWork(property),
          0,
        ) >
          MAX_PATTERN_WORK
      ) {
        return {
          error:
            "the properties' strings are together too long for their patterns: state shorter patterns or smaller maxLengths",
        };
      }
      return refuse(
        ["type", "properties", "required", "additionalProperties"],
      ) ?? {
        schema: {
          type: "object",
          properties: parsed,
          required: required.map(String),
        },
      };
    }
    case "array": {
      const items = parseNeedSchema(input.items);
      if (items.error !== undefined) {
        return { error: `a list's items: ${items.error}` };
      }
      const minItems = bound("minItems", true);
      const maxItems = bound("maxItems", true);
      const error = minItems.error ?? maxItems.error;
      if (error !== undefined) return { error };
      const each = patternWork(items.schema);
      if (each > 0 && maxItems.value === undefined) {
        return {
          error: "a list whose strings have a pattern states a maxItems",
        };
      }
      if (each * (maxItems.value ?? 0) > MAX_PATTERN_WORK) {
        return {
          error:
            `a list whose items are checked against these patterns holds at most ${
              Math.floor(MAX_PATTERN_WORK / each)
            } items: state a smaller maxItems`,
        };
      }
      return refuse(["type", "items", "minItems", "maxItems"]) ?? {
        schema: {
          type: "array",
          items: items.schema,
          ...(minItems.value !== undefined ? { minItems: minItems.value } : {}),
          ...(maxItems.value !== undefined ? { maxItems: maxItems.value } : {}),
        },
      };
    }
    default:
      return {
        error:
          "a schema's type is boolean, number, integer, string, object or array, or it gives an enum",
      };
  }
};

/**
 * Helper for {@link parseNeedSchema}, which gives what checking one value of
 * `schema` against its patterns costs at most: each patterned string's steps
 * times its longest length, summed over an object's properties and multiplied
 * by a list's most items.
 */
const patternWork = (schema: NeedSchema): number => {
  switch (schema.type) {
    case "string":
      return (schema.pattern?.steps ?? 0) * (schema.maxLength + 1);
    case "object":
      return Object.values(schema.properties).reduce(
        (work, property) => work + patternWork(property),
        0,
      );
    case "array":
      return patternWork(schema.items) * (schema.maxItems ?? 0);
    default:
      return 0;
  }
};

/** `schema` as JSON Schema, with only what code checks. */
export const needJsonSchema = (schema: NeedSchema): JSONSchema => {
  switch (schema.type) {
    case "boolean":
      return { type: "boolean" };
    case "number":
      return {
        type: schema.whole ? "integer" : "number",
        ...(schema.minimum !== undefined ? { minimum: schema.minimum } : {}),
        ...(schema.maximum !== undefined ? { maximum: schema.maximum } : {}),
      };
    case "date":
      return { type: "string", format: "date" };
    case "enum":
      return { type: "string", enum: [...schema.values] };
    case "string":
      return {
        type: "string",
        maxLength: schema.maxLength,
        ...(schema.minLength !== undefined
          ? { minLength: schema.minLength }
          : {}),
        ...(schema.pattern !== undefined
          ? { pattern: schema.pattern.source }
          : {}),
      };
    case "object":
      return {
        type: "object",
        properties: Object.fromEntries(
          Object.entries(schema.properties).map(([name, property]) => [
            name,
            needJsonSchema(property),
          ]),
        ),
        required: [...schema.required],
        additionalProperties: false,
      };
    case "array":
      return {
        type: "array",
        items: needJsonSchema(schema.items),
        ...(schema.minItems !== undefined ? { minItems: schema.minItems } : {}),
        ...(schema.maxItems !== undefined ? { maxItems: schema.maxItems } : {}),
      };
  }
};

/** A value that validated, rebuilt from what its schema names. */
export type NeedValueCheck =
  | { value: unknown; error?: undefined }
  | { value?: undefined; error: string };

/**
 * Validates `candidate` against `schema`, and returns the value rebuilt from
 * the parts the schema names, or says where it does not match. Only the
 * rebuilt value is ever released, so nothing of a candidate that the schema
 * does not name goes anywhere.
 */
export const validateNeedValue = (
  schema: NeedSchema,
  candidate: unknown,
  where = "the value",
): NeedValueCheck => {
  switch (schema.type) {
    case "boolean":
      return typeof candidate === "boolean"
        ? { value: candidate }
        : { error: `${where} is true or false` };
    case "number":
      return typeof candidate === "number" && Number.isFinite(candidate) &&
          (!schema.whole || Number.isInteger(candidate)) &&
          (schema.minimum === undefined || candidate >= schema.minimum) &&
          (schema.maximum === undefined || candidate <= schema.maximum)
        ? { value: candidate }
        : { error: `${where} must be a number the schema admits` };
    case "date":
      return isTypedDate(candidate)
        ? { value: candidate }
        : { error: `${where} is a calendar date as YYYY-MM-DD` };
    case "enum":
      return typeof candidate === "string" && schema.values.includes(candidate)
        ? { value: candidate }
        : { error: `${where} must be one of the schema's enum` };
    case "string": {
      if (typeof candidate !== "string") {
        return { error: `${where} is a string` };
      }
      // A length is counted in code points, as JSON Schema counts it.
      const length = [...candidate].length;
      return length <= schema.maxLength &&
          length >= (schema.minLength ?? 0) &&
          (schema.pattern === undefined || schema.pattern.test(candidate))
        ? { value: candidate }
        : {
          error:
            `${where} must be a string of the length and pattern the schema gives`,
        };
    }
    case "object": {
      if (!isObjectNotArray(candidate)) {
        return { error: `${where} is an object` };
      }
      const names = Object.keys(schema.properties);
      const extra = Object.keys(candidate).find((name) =>
        !names.includes(name)
      );
      if (extra !== undefined) {
        return { error: `${where} has no property ${extra}` };
      }
      const entries: [string, unknown][] = [];
      for (const name of names) {
        if (!Object.hasOwn(candidate, name)) {
          if (schema.required.includes(name)) {
            return { error: `${where} needs its property ${name}` };
          }
          continue;
        }
        const property = validateNeedValue(
          schema.properties[name],
          candidate[name],
          `${where}'s property ${name}`,
        );
        if (property.error !== undefined) return property;
        entries.push([name, property.value]);
      }
      return { value: Object.fromEntries(entries) };
    }
    case "array": {
      if (
        !Array.isArray(candidate) ||
        candidate.length < (schema.minItems ?? 0) ||
        (schema.maxItems !== undefined && candidate.length > schema.maxItems)
      ) {
        return {
          error: `${where} must be a list of the length the schema gives`,
        };
      }
      const value: unknown[] = [];
      for (const [index, entry] of candidate.entries()) {
        const item = validateNeedValue(
          schema.items,
          entry,
          `${where}'s entry ${index}`,
        );
        if (item.error !== undefined) return item;
        value.push(item.value);
      }
      return { value };
    }
  }
};

/**
 * `value`, which validated against `schema`, as its stating agent holds it:
 * each closed form as it is, and each other string replaced by the token
 * `mint` gives for it, an opaque reference. A value released to one site is
 * held `blind`, every closed form by reference too, since the agent enters it
 * there without reading it.
 */
export const heldNeedValue = (
  schema: NeedSchema,
  value: unknown,
  mint: (text: string) => string,
  blind = false,
): unknown => {
  switch (schema.type) {
    case "string":
      return mint(String(value));
    case "object": {
      const record = isObjectNotArray(value) ? value : {};
      return Object.fromEntries(
        Object.keys(schema.properties).filter((name) =>
          Object.hasOwn(record, name)
        ).map((name) => [
          name,
          heldNeedValue(schema.properties[name], record[name], mint, blind),
        ]),
      );
    }
    case "array":
      return (Array.isArray(value) ? value : []).map((entry) =>
        heldNeedValue(schema.items, entry, mint, blind)
      );
    default:
      return blind ? mint(String(value)) : value;
  }
};

/** Whether a value of `schema` holds a string that travels by reference. */
export const needSchemaHoldsString = (schema: NeedSchema): boolean =>
  schema.type === "string" ||
  (schema.type === "object" &&
    Object.values(schema.properties).some(needSchemaHoldsString)) ||
  (schema.type === "array" && needSchemaHoldsString(schema.items));

/**
 * `candidate` at the need's `level`, with the evidence of that
 * (CFC §13.13.19.13, BD32). Where code has a rule for the candidate's form
 * and the level, code reduces it: a calendar date to its month or its year.
 * The rules are a way to reduce, and no list of what may be released. Any
 * other candidate is kept as `author`, the model or agent that supplied it,
 * wrote it, and the evidence names that author with `source`, what it wrote
 * the value from.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/125
export const generalizeToLevel = (
  candidate: unknown,
  level: string,
  author: string,
  source: unknown,
): { value: unknown; evidence: Generalized } => {
  const part = isTypedDate(candidate) ? dateLevelOf(level) : undefined;
  const reduced = isTypedDate(candidate) && part !== undefined
    ? candidate.slice(0, part === "month" ? 7 : 4)
    : undefined;
  const value = reduced ?? candidate;
  return {
    value,
    evidence: {
      type: GENERALIZED,
      level,
      by: reduced === undefined ? author : "code",
      inputDigest: digestOfValue(reduced === undefined ? source : candidate),
      valueDigest: digestOfValue(value),
    },
  };
};

/**
 * The basis a need has from its stating agent's context alone, labeled `pc`:
 * `uninfluenced` when no clause of it holds a caveat, so that nothing someone
 * else wrote had a part in the need, its wording or its schema. Otherwise the
 * consent checker's assessment is the only basis.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/125
export const needBasisOf = (
  pc: readonly CfcConfClause[],
): "uninfluenced" | undefined => holdsCaveat(pc) ? undefined : "uninfluenced";

/** The consent checker's assessment of `need`, by the run `assessor`. */
export const needConsented = (
  need: Need,
  intentId: string,
  assessor: string,
): NeedConsented => ({ type: NEED_CONSENTED, need, intentId, assessor });

/** What a release to the task decides from. */
export interface TaskRelease {
  need: Need;

  /** The value at the need's level, and the evidence of that. */
  value: unknown;
  generalized: Generalized;

  /** The label of what the value came from. */
  confidentiality: readonly CfcConfClause[];
  task: BrowsingTask;

  /** The consent the run holds. */
  intentId: string;
  basis: NeedBasis | undefined;

  /** How many needs to the task the run counted before this one. */
  counted: number;
}

/**
 * R-need (CFC §13.13.19.13): the release of a need's value to the task, or
 * `undefined` when it is not released. The value's label gains the task's
 * `browser-task` beside the person in each clause that names them, and keeps
 * every caveat; the evidence holds the need, its basis and the value's
 * digest. All of these must hold: the need goes to the task and names no
 * `at`, it has a basis, the run counted fewer than
 * {@link MAX_TASK_RELEASES} needs to the task before it, the value validates
 * against the schema, holds no payment card number (CFC §13.13.19.15) and is
 * the one its `Generalized` evidence is bound to, it was not read in a
 * signed-in session, and every clause of its label is the person's to add to.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/125
export const releaseNeedToTask = (
  release: TaskRelease,
):
  | {
    value: unknown;
    confidentiality: CfcConfClause[];
    integrity: [NeedReleased, Generalized, ...NeedConsented[]];
  }
  | undefined => {
  const { need, task, basis, generalized, counted } = release;
  if (
    need.to !== "task" || isElsewhere(need) || basis === undefined ||
    !Number.isInteger(counted) || counted < 0 ||
    counted >= MAX_TASK_RELEASES || readInSession(release.confidentiality)
  ) {
    return undefined;
  }
  // An assessment is a basis only for the need it judged, under the consent
  // it judged it against.
  if (
    basis !== "uninfluenced" &&
    (basis.intentId !== release.intentId ||
      digestOfValue(basis.need) !== digestOfValue(need))
  ) {
    return undefined;
  }
  // The schema is the need's own, read again here, so that no other schema
  // can stand in for it.
  const schema = parseNeedSchema(need.schema).schema;
  const checked = schema === undefined
    ? { error: "no schema" }
    : validateNeedValue(schema, release.value);
  if (
    checked.error !== undefined ||
    digestOfValue(withoutCardNumbers(checked.value)) !==
      digestOfValue(checked.value)
  ) {
    return undefined;
  }
  const valueDigest = digestOfValue(checked.value);
  if (
    generalized.valueDigest !== valueDigest || generalized.level !== need.level
  ) {
    return undefined;
  }
  const confidentiality = personRelease(
    release.confidentiality,
    task.person,
    browserTaskAtom(task),
  );
  if (confidentiality === undefined) {
    return undefined;
  }
  const [released, ...consented] = needReleased(
    need,
    task,
    release.intentId,
    basis,
    valueDigest,
  );
  return {
    value: checked.value,
    confidentiality,
    integrity: [released, generalized, ...consented],
  };
};

/**
 * The evidence of a need's outcome released to the task: `NeedReleased`, bound
 * to `valueDigest`, the digest of the value or {@link NONE_DIGEST}, beside the
 * assessment that is its basis where it has one.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
export const needReleased = (
  need: Need,
  task: BrowsingTask,
  intentId: string,
  basis: NeedBasis,
  valueDigest: string,
): [NeedReleased, ...NeedConsented[]] => [
  {
    type: NEED_RELEASED,
    need,
    browsingScope: task.browsingScope,
    intentId,
    basis: basis === "uninfluenced" ? basis : digestOfValue(basis),
    valueDigest,
  },
  ...(basis === "uninfluenced" ? [] : [basis]),
];

/**
 * The evidence of a need's outcome released to one site: `ReleaseDecided` by
 * the `stated-need` declassifier, bound to `valueDigest`, the digest of the
 * value or {@link NONE_DIGEST}.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
export const needDecided = (
  site: string,
  intentId: string,
  valueDigest: string,
): ReleaseDecided => ({
  type: RELEASE_DECIDED,
  declassifier: STATED_NEED,
  site,
  valueDigest,
  intentId,
});

/**
 * Whether `confidentiality` labels a value read in a signed-in session, which
 * a clause marks by holding a site's account data beside the person. Only a
 * need that names the site releases such a value (CFC §13.13.19.8, BD36).
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
const readInSession = (confidentiality: readonly CfcConfClause[]): boolean =>
  confidentiality.some((clause) =>
    clauseAlternatives(clause).some((atom) =>
      isResourceOf(atom, WEB_ACCOUNT_DATA_CLASS)
    )
  );

/**
 * `value` with each payment card number in its strings replaced by words that
 * say one was there, as everything R-need releases to the task is
 * (CFC §13.13.19.15).
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/126
export const withoutCardNumbers = (value: unknown): unknown =>
  typeof value === "string"
    ? replaceCardNumbers(value, () => CARD_NUMBER_REMOVED)
    : Array.isArray(value)
    ? value.map(withoutCardNumbers)
    : isObjectNotArray(value)
    ? Object.fromEntries(
      Object.entries(value).map(([key, entry]) => [
        key,
        withoutCardNumbers(entry),
      ]),
    )
    : value;

/** What stands in a released string for a payment card number. */
export const CARD_NUMBER_REMOVED = "[a card number was here]";

/** What a release to one site decides from. */
export interface SiteRelease {
  need: Need;
  value: unknown;
  generalized: Generalized;
  confidentiality: readonly CfcConfClause[];
  person: string;
  intentId: string;
}

/**
 * R-declassify for a stated need (CFC §13.13.19.13): the release of a need's
 * value to the one `https` site the need names, or `undefined` when it is not
 * released, as a value read in a signed-in session is not. The label gains
 * that site's `released-to-site`, as a hit that the `called-for` declassifier
 * releases does, and the value then reaches the site only in an assessed
 * action on a locked-down session bound to it.
 */
// SPEC-PENDING https://github.com/commonfabric/specs/pull/125
export const releaseNeedToSite = (
  release: SiteRelease,
):
  | {
    value: unknown;
    site: string;
    confidentiality: CfcConfClause[];
    integrity: [ReleaseDecided, Generalized];
  }
  | undefined => {
  const { need, generalized } = release;
  if (
    need.to === "task" || isElsewhere(need) || !isHttpsSite(need.to.site) ||
    readInSession(release.confidentiality)
  ) {
    return undefined;
  }
  const { site } = need.to;
  const schema = parseNeedSchema(need.schema).schema;
  const checked = schema === undefined
    ? { error: "no schema" }
    : validateNeedValue(schema, release.value);
  if (checked.error !== undefined) {
    return undefined;
  }
  const valueDigest = digestOfValue(checked.value);
  if (
    generalized.valueDigest !== valueDigest || generalized.level !== need.level
  ) {
    return undefined;
  }
  const confidentiality = personRelease(
    release.confidentiality,
    release.person,
    releasedToSiteAtom(release.person, site),
  );
  if (confidentiality === undefined) {
    return undefined;
  }
  return {
    value: checked.value,
    site,
    confidentiality,
    integrity: [needDecided(site, release.intentId, valueDigest), generalized],
  };
};

/**
 * Whether `need` names a site whose signed-in session shows its value (`at`).
 * Such a value is not found by a search, and goes by reference with that
 * site's account data on its label, whatever its form (BD36). That rule is not
 * built here, so neither release function releases such a need: by the rules
 * for a searched value it would be released more widely. A value the run's
 * starter holds (`from`, BD33) is released as a searched one is, with the
 * label of what the starter had read.
 */
const isElsewhere = (need: Need): boolean => need.at !== undefined;

/**
 * Helper for {@link needBasisOf}: whether `confidentiality` holds a caveat in
 * any clause, so that something someone other than the person wrote had a
 * part in what it labels.
 */
const holdsCaveat = (confidentiality: readonly CfcConfClause[]): boolean =>
  confidentiality.some((clause) => clauseAlternatives(clause).some(isCaveat));

/** Whether `atom` is a caveat, of whatever kind. */
const isCaveat = (atom: unknown): boolean =>
  isObjectNotArray(atom) && atom.type === CFC_ATOM_TYPE.Caveat;

/**
 * SHA-256, as hex, of `value` as canonical JSON: keys in order, and nothing
 * for a property that holds `undefined`.
 */
export const digestOfValue = (value: unknown): string =>
  encodeHex(sha256(new TextEncoder().encode(JSON.stringify(canonical(value)))));

/** Helper for {@link digestOfValue}, which orders the keys of every object. */
const canonical = (value: unknown): unknown =>
  Array.isArray(value)
    ? value.map(canonical)
    : isObjectNotArray(value)
    ? Object.fromEntries(
      Object.keys(value).filter((key) => value[key] !== undefined).sort().map((
        key,
      ) => [key, canonical(value[key])]),
    )
    : value instanceof RegExp
    ? value.source
    : value;

/**
 * The digest that evidence of the outcome none is bound to: that of `null`,
 * which no need's schema admits, so that no value has it.
 */
export const NONE_DIGEST = digestOfValue(null);
