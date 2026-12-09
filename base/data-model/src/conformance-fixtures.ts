/**
 * What the language-neutral conformance fixtures have in common: how their
 * values are written and checked, the cases every concrete class contributes,
 * and the layout of a fixture file. An implementation in another language
 * reads a fixture through those.
 *
 * A value is written as its `fvj1:` text, with the mods to decoding it that
 * state what no text carries. What a decode returns is checked by probes,
 * paths into the value paired with what a reader finds at each.
 * `test/fixtures/value-probes.md` defines the paths, the mods and the probes.
 *
 * This is reached through `for-testing-only.ts` and the modules that write the
 * fixtures, and has no place in any barrel.
 */

import type { Constructor } from "@commonfabric/js-values/types";
import { utf8Compare } from "@commonfabric/text/utf8";

import type {
  FabricArray,
  FabricPlainObject,
  FabricValue,
} from "@/interface.ts";
import {
  codePointCountOf,
  ProblematicValue,
  UnknownValue,
} from "@/codec-common";
import { CODEC_META_TAGS } from "@/codec-interface/codec-meta-tags.ts";
import { CODEC_TYPE_TAGS } from "@/codec-interface/codec-type-tags.ts";
import {
  createBaseJsonRegistry,
  JsonCodecEngine,
  RECORD_KEY_LIMIT,
  SYMBOL_KEY_LIMIT,
} from "@/codec-json";
import { deepFreeze } from "@/deep-freeze.ts";
import {
  FabricError,
  type FabricInstanceClassesByName,
  FabricLink,
  FabricMap,
  FabricSet,
} from "@/fabric-instances";
import {
  FabricKeyPair,
  type FabricPrimitiveClassesByName,
  FabricUnavailable,
} from "@/fabric-primitives";
import { FABRIC_PRIMITIVE_CODEC_TYPE_TAGS } from "@/fabric-primitives/interface.ts";
import { isFabricArray, isFabricPlainObject } from "@/types";
import { createDefaultJsonRegistry, jsonFromFabricValue } from "./codecs.ts";
import { codecClasses as instanceClasses } from "./fabric-instances/impl.ts";
import { codecClasses as primitiveClasses } from "./fabric-primitives/impl.ts";

//
// Types
//

/** JSON, as a fixture holds it, so that any language can read it. */
export type FixtureJson =
  | null
  | boolean
  | number
  | string
  | readonly FixtureJson[]
  | { readonly [key: string]: FixtureJson };

/**
 * A string as a fixture writes it: the string itself, or its UTF-16 code
 * units where it holds a lone surrogate.
 */
export type FixtureString = string | { readonly utf16: readonly number[] };

/**
 * One step of a path: an array index, or a record key or an instance's field.
 */
export type PathStep = number | FixtureString;

/** A path into a value, from its root. The empty path is the root itself. */
export type ValuePath = readonly PathStep[];

/** A change made to a decoded value, putting there what no text carries. */
export type ValuePatch = {
  /** Where the change is made, at a `null` of the decoded text. */
  readonly at: ValuePath;

  /**
   * What is put there: the array, record or instance at the path `cycle`,
   * which closes a cycle; a symbol of no registry key, under its description,
   * `null` being none; a symbol registered under a key longer than the `fvj1:`
   * format allows; or a record holding `null` under a key longer than the
   * format allows.
   */
  readonly put:
    | { readonly cycle: ValuePath }
    | { readonly unregisteredSymbol: FixtureString | null }
    | { readonly registeredSymbol: FixtureString }
    | { readonly recordWithKey: FixtureString };
};

/**
 * What a probe's special form says of the node at its path: an array's length,
 * a record's count of keys, a run of holes in an array and its length, or the
 * tag of an instance, or of an unknown value.
 */
export type ProbeForm =
  | { readonly array: number }
  | { readonly record: number }
  | { readonly holes: number }
  | { readonly instance: string }
  | { readonly unknown: string };

/**
 * One probe: a path into a value, and what a reader finds there, the `fvj1:`
 * text of a leaf, or a special form, in the vocabulary
 * `test/fixtures/value-probes.md` defines.
 */
export type ValueProbe = readonly [ValuePath, string | ProbeForm];

/** A value written as an `fvj1:` text, and the mods to decoding it. */
export type TextWithMods = {
  /** The text, `fvj1:` prefix and all. */
  readonly text: string;

  /** Wire tags to decode as though no codec claimed them. */
  readonly unclaimed?: readonly string[];

  /** Changes made to what decoding returns. */
  readonly patches?: readonly ValuePatch[];
};

/**
 * A measure of a value's size by which `3-json-encoding.md` section 12 has an
 * implementation state a guarantee: the longest array, the largest record, the
 * longest string, the longest byte sequence, the longest registered symbol's
 * key, the longest record key, the depth, and the largest bigint.
 */
export type SizeMeasure =
  | "arrayLength"
  | "propertyCount"
  | "stringLength"
  | "bytesLength"
  | "symbolKeyLength"
  | "recordKeyLength"
  | "depth"
  | "bigintBytes";

/**
 * What a reader must support to read a fixture entry (a reader that does not
 * skips the entry): by each measure the guarantee it must state at least,
 * given only where that is past the measure's floor.
 */
export type FixtureRequirements = {
  readonly [Measure in SizeMeasure]?: number;
};

/** Makers of examples of each class in one of the class tables. */
export type ExampleMakers<ClassesByName> = {
  readonly [Name in keyof ClassesByName]: readonly (() => FabricValue)[];
};

/**
 * What a class's examples need beyond their makers: the spec section, or a
 * note saying why the class's examples are not cases.
 */
export type ClassCaseNotes =
  | { readonly section: string }
  | { readonly excluded: string };

/** A case made from one class example: its name, its section, and its maker. */
export type ClassCase = {
  readonly name: string;
  readonly section: string;
  readonly make: () => FabricValue;
};

//
// Cases
//

/** Why the classes whose codecs are stubs have no cases. */
export const STUB_CODEC_EXCLUSION = "Its codec is a stub, pending general " +
  "`FabricInstance` support (1-fabric-values.md sections 1.4.3 and 1.4.4).";

/**
 * Returns one case for each maker in `makers`, named for its class and its
 * place among that class's makers.
 */
export function classCasesOf<Name extends string>(
  makers: { readonly [N in Name]: readonly (() => FabricValue)[] },
  notes: { readonly [N in Name]: ClassCaseNotes },
): ClassCase[] {
  const cases: ClassCase[] = [];
  for (const name in notes) {
    const classNotes = notes[name];
    if ("excluded" in classNotes) continue;
    makers[name].forEach((make, index) => {
      cases.push({
        name: `${name}, example ${index + 1}`,
        section: classNotes.section,
        make,
      });
    });
  }
  return cases;
}

/**
 * Returns an array of length `length` holding `entries`, each an index and the
 * value there, and a hole at every other index.
 */
export function sparseArrayOf(
  length: number,
  entries: readonly (readonly [number, FabricValue])[],
): FabricValue[] {
  const result: FabricValue[] = new Array(length);
  for (const [index, value] of entries) {
    result[index] = value;
  }
  return result;
}

//
// The fixture file
//

/**
 * Throws if two of `cases` share a name, a fixture naming each case once.
 *
 * @throws If two cases share a name.
 */
export function assertDistinctCaseNames(
  cases: readonly { readonly name: string }[],
): void {
  const names = new Set<string>();
  for (const { name } of cases) {
    if (names.has(name)) {
      throw new Error(`Two cases are named ${name}.`);
    }
    names.add(name);
  }
}

/**
 * Returns the text of a fixture file: `about`, which says what the file is,
 * and `entries`, one per case. Each entry is one line, and every character
 * past ASCII is escaped, so that the file is unchanged by any tool that
 * normalizes text.
 */
export function fixtureTextOf(
  about: string,
  entries: readonly FixtureJson[],
): string {
  const lines = entries.map(asciiJsonOf);
  return `{\n  "about": ${asciiJsonOf(about)},\n  "cases": [\n    ` +
    `${lines.join(",\n    ")}\n  ]\n}\n`;
}

/** Returns the JSON text of `value`, with every non-ASCII code unit escaped. */
function asciiJsonOf(value: FixtureJson): string {
  return JSON.stringify(value).replace(
    /[\u007f-￿]/g,
    (unit) => `\\u${unit.charCodeAt(0).toString(16).padStart(4, "0")}`,
  );
}

//
// Requirements
//

/** Every measure, in the order the spec's table gives them. */
const SIZE_MEASURES: readonly SizeMeasure[] = [
  "arrayLength",
  "propertyCount",
  "stringLength",
  "bytesLength",
  "symbolKeyLength",
  "recordKeyLength",
  "depth",
  "bigintBytes",
];

/**
 * The floor `3-json-encoding.md` section 12 sets by each measure: the smallest
 * guarantee an implementation may state, and the size past which a fixture
 * entry states what it requires. The floors for a registered symbol's key and
 * for a record key are also the format's limits on them.
 */
export const SIZE_FLOORS: { readonly [Measure in SizeMeasure]: number } = Object
  .freeze({
    arrayLength: 2 ** 24,
    propertyCount: 2 ** 14,
    stringLength: 2 ** 24,
    bytesLength: 2 ** 24,
    symbolKeyLength: SYMBOL_KEY_LIMIT,
    recordKeyLength: RECORD_KEY_LIMIT,
    depth: 2 ** 9,
    bigintBytes: 2 ** 16,
  });

/**
 * This package's guarantee by each measure, as its README states it, no
 * figure being written `Infinity`.
 */
export const SIZE_GUARANTEES: {
  readonly [Measure in SizeMeasure]: number;
} = Object
  .freeze({
    arrayLength: 2 ** 26,
    propertyCount: Infinity,
    stringLength: 2 ** 26,
    bytesLength: 2 ** 27,
    symbolKeyLength: SYMBOL_KEY_LIMIT,
    recordKeyLength: RECORD_KEY_LIMIT,
    depth: 2 ** 9,
    bigintBytes: 2 ** 26,
  });

/**
 * The instances of the data model that this package implements as primitives,
 * each class name paired with the tag its codec writes.
 */
const INSTANCES_AS_PRIMITIVES = Object.freeze(
  {
    FabricKeyPair: CODEC_TYPE_TAGS.KeyPair,
    FabricUnavailable: CODEC_TYPE_TAGS.Unavailable,
  } as const,
);

/**
 * The tags of the primitives, whose states hold no value of their own: a
 * tagged value under one is no container, and what its state holds is
 * measured by {@link measurePrimitiveState}.
 */
const PRIMITIVE_TAGS: ReadonlySet<string> = new Set([
  CODEC_TYPE_TAGS.BigInt,
  CODEC_TYPE_TAGS.SpecialNumber,
  CODEC_TYPE_TAGS.Symbol,
  CODEC_TYPE_TAGS.Undefined,
  ...Object.values(FABRIC_PRIMITIVE_CODEC_TYPE_TAGS).filter((tag) =>
    !Object.values<string>(INSTANCES_AS_PRIMITIVES).includes(tag)
  ),
]);

/**
 * Returns what a reader must support to read the entry for `stated`: by each
 * measure the size of the value its text writes, where that is past the
 * measure's floor. Returns `undefined` where a reader need support nothing
 * beyond the floors.
 */
export function requirementsOf(
  stated: TextWithMods,
): FixtureRequirements | undefined {
  const requires: { -readonly [Measure in SizeMeasure]?: number } = {};
  const sizes = sizesOf(stated);
  for (const measure of SIZE_MEASURES) {
    if (sizes[measure] > SIZE_FLOORS[measure]) {
      requires[measure] = sizes[measure];
    }
  }
  return (Object.keys(requires).length === 0) ? undefined : requires;
}

/**
 * Indicates whether this package meets `requires`: that its guarantee by each
 * measure named is at least the size named.
 */
export function meetsRequirements(
  requires: FixtureRequirements | undefined,
): boolean {
  if (requires === undefined) {
    return true;
  }
  return SIZE_MEASURES.every((measure) =>
    (requires[measure] ?? 0) <= SIZE_GUARANTEES[measure]
  );
}

/**
 * Returns the size by each measure of the value `stated` writes, as
 * `3-json-encoding.md` section 12 measures it, read from the text: the longest
 * array, a `/hole` run counting every hole it stands for; the largest record,
 * any object in the JSON body counting; the longest string, byte sequence,
 * registered symbol's key and record key; the depth; and the size of the
 * largest bigint, a
 * `BigInt@1` value or a temporal quantity's, in bytes. Each is zero for a text
 * that is not `fvj1:` JSON.
 */
function sizesOf(
  { text, unclaimed = [] }: TextWithMods,
): { [Measure in SizeMeasure]: number } {
  const largest = {
    arrayLength: 0,
    propertyCount: 0,
    stringLength: 0,
    bytesLength: 0,
    symbolKeyLength: 0,
    recordKeyLength: 0,
    depth: 0,
    bigintBytes: 0,
  };
  const note = (measure: SizeMeasure, size: number) => {
    largest[measure] = Math.max(largest[measure], size);
  };

  let body: unknown;
  try {
    body = JSON.parse(JsonCodecEngine.unwrapEncodedValueForTesting(text, true));
  } catch {
    return largest;
  }

  // Each visit is given the count of containers enclosing what it visits.
  // `literal` is set within a `/quote`, where nothing is a tag or a hole run.
  const visit = (node: unknown, depth: number, literal: boolean): void => {
    if (typeof node === "string") {
      note("stringLength", codePointCountOf(node));
    } else if (Array.isArray(node)) {
      note("depth", depth + 1);
      let length = 0;
      for (const entry of node) {
        const holes = literal ? undefined : holeCountOf(entry);
        if (holes === undefined) {
          visit(entry, depth + 1, literal);
          length++;
        } else {
          length += holes;
        }
      }
      note("arrayLength", length);
    } else if (typeof node === "object" && node !== null) {
      const members = Object.entries(node);
      const [sole, ...others] = members;
      if (literal || sole === undefined || others.length !== 0) {
        visitRecord(members, depth, literal);
        return;
      }
      const [key, held] = sole;
      if (!key.startsWith("/")) {
        visitRecord(members, depth, literal);
      } else if (key === `/${CODEC_META_TAGS.object}`) {
        // The escaped record's keys are literal, and its values are not.
        if (typeof held === "object" && held !== null && !Array.isArray(held)) {
          visitRecord(Object.entries(held), depth, false);
        } else {
          visit(held, depth, false);
        }
      } else if (key === `/${CODEC_META_TAGS.quote}`) {
        visit(held, depth, true);
      } else if (key === `/${CODEC_META_TAGS.hole}`) {
        // A run of holes outside an array, which is malformed.
      } else if (
        PRIMITIVE_TAGS.has(key.slice(1)) && !unclaimed.includes(key.slice(1))
      ) {
        measurePrimitiveState(key.slice(1), held, note);
      } else {
        // An instance, its state enclosed by it.
        note("depth", depth + 1);
        visit(held, depth + 1, false);
      }
    }
  };
  const visitRecord = (
    members: readonly (readonly [string, unknown])[],
    depth: number,
    literal: boolean,
  ) => {
    note("depth", depth + 1);
    note("propertyCount", members.length);
    for (const [key, held] of members) {
      // A key past the format's limit is malformed rather than large, and
      // writes no key a reader could be asked to support.
      const length = codePointCountOf(key);
      if (length <= RECORD_KEY_LIMIT) {
        note("recordKeyLength", length);
      }
      visit(held, depth + 1, literal);
    }
  };

  visit(body, 0, false);
  return largest;
}

/**
 * Notes the sizes of what the state of a primitive under `tag` holds: the
 * bytes a base64url state or field writes, whether a byte sequence's or a
 * bigint's, a registered symbol's key, and a hash's algorithm tag.
 */
function measurePrimitiveState(
  tag: string,
  state: unknown,
  note: (measure: SizeMeasure, size: number) => void,
): void {
  const fieldOf = (name: string): unknown =>
    (typeof state === "object" && state !== null)
      ? Object.getOwnPropertyDescriptor(state, name)?.value
      : undefined;
  const noteBytes = (
    written: unknown,
    measure: "bytesLength" | "bigintBytes" = "bytesLength",
  ) => {
    if (typeof written === "string") {
      note(measure, Math.floor(written.replace(/=+$/, "").length * 3 / 4));
    }
  };
  const noteString = (written: unknown) => {
    if (typeof written === "string") {
      note("stringLength", codePointCountOf(written));
    }
  };

  switch (tag) {
    case CODEC_TYPE_TAGS.Bytes:
      noteBytes(state);
      break;
    case CODEC_TYPE_TAGS.Hash:
      noteString(fieldOf("tag"));
      noteBytes(fieldOf("hash"));
      break;
    case CODEC_TYPE_TAGS.Symbol:
      // A key past the format's limit is malformed rather than large, and
      // writes no key a reader could be asked to support.
      if (typeof state === "string") {
        const length = codePointCountOf(state);
        if (length <= SYMBOL_KEY_LIMIT) {
          note("symbolKeyLength", length);
        }
      }
      break;
    case CODEC_TYPE_TAGS.BigInt:
    case CODEC_TYPE_TAGS.DurationDay:
    case CODEC_TYPE_TAGS.DurationNsec:
    case CODEC_TYPE_TAGS.EpochDay:
    case CODEC_TYPE_TAGS.EpochNsec:
      noteBytes(state, "bigintBytes");
      break;
    case CODEC_TYPE_TAGS.SpecialNumber:
    case CODEC_TYPE_TAGS.Undefined:
      // A number, written as a string or not at all.
      break;
  }
}

/**
 * Returns the count of holes `entry`, an array entry, stands for, or
 * `undefined` where it is not a well-formed `/hole` run.
 */
function holeCountOf(entry: unknown): number | undefined {
  if (typeof entry !== "object" || entry === null || Array.isArray(entry)) {
    return undefined;
  }
  const [member, ...others] = Object.entries(entry);
  if (member === undefined || others.length !== 0) {
    return undefined;
  }
  const [key, count] = member;
  return (key === `/${CODEC_META_TAGS.hole}` && typeof count === "number" &&
      Number.isInteger(count) && count > 0)
    ? count
    : undefined;
}

//
// Texts and mods
//

/**
 * Returns `value` written as an `fvj1:` text and the mods to decoding it,
 * which {@link fabricValueOfTextWithMods} reads back. The text is the value's
 * canonical text, as sections 10 and 11 of `3-json-encoding.md` define it:
 * what {@link plainJsonTextOf} writes, for a value it writes a text for, and
 * otherwise this package's encoding with its record keys put in the UTF-8
 * order section 10 requires. The first of those covers a record holding a key
 * this package's encoder reserves.
 *
 * What no text carries is written as `null`, with a patch putting it there: a
 * cycle, where it closes, a symbol of no registry key, a symbol whose key is
 * longer than the format allows, and a record holding `null` under such a key.
 * An `UnknownValue` under a tag one of this
 * package's classes claims has that tag in `unclaimed`. The walk finding these
 * passes through arrays, records and the fields of instances, by the paths
 * `test/fixtures/value-probes.md` defines, so that a cycle may pass through or
 * close at an instance. Nor does a text carry how a value was built: sharing, a
 * `NaN`'s bits, bytes viewed through part of a larger buffer.
 *
 * @throws If the walk reaches an `UnknownValue` under one of the tags the
 *   format itself decides, which no codec can be left out for, so that no text
 *   and mods write it; if a cycle closes in place of a link's payload, which
 *   no text holds as `null`; if a record holds a key longer than the format
 *   allows beside another key, over anything but `null`, or as an instance's
 *   field, which no patch puts; or what this package's JSON encoder throws,
 *   refusing `value` with those replaced.
 */
export function textWithModsOf(value: FabricValue): TextWithMods {
  const patches: ValuePatch[] = [];
  const unknownTags = new Set<string>();
  const replaced = replaceUntextual(value, [], [], patches, unknownTags);
  const formatOwn = createBaseJsonRegistry();
  const unclaimed = [...unknownTags]
    .filter((tag) => {
      if (formatOwn.codecFromTag(tag) !== undefined) {
        throw new Error(
          `No text and mods write an unknown value under ${tag}, a tag the ` +
            "format itself decides.",
        );
      }
      return classesClaiming(tag).length > 0;
    })
    .sort(utf8Compare);
  return {
    text: textOf(replaced),
    ...(unclaimed.length === 0 ? {} : { unclaimed }),
    ...(patches.length === 0 ? {} : { patches }),
  };
}

/**
 * Returns the canonical `fvj1:` text of `value`, which holds nothing that no
 * text carries.
 *
 * @throws What this package's JSON encoder throws, refusing `value`.
 */
function textOf(value: FabricValue): string {
  return plainJsonTextOf(value) ??
    textInKeyOrderOf(jsonFromFabricValue(value));
}

/**
 * Helper for {@link textWithModsOf}, which returns `value` with what no text
 * carries replaced by `null`, adding to `patches` one putting each back, and
 * to `unknownTags` the tag of each `UnknownValue` reached. `path` leads to
 * `value`, and `enclosing` holds the arrays, records and instances along it,
 * outermost first. Each array, record and instance is copied, so that `value`
 * itself is left as it is.
 */
function replaceUntextual(
  value: FabricValue,
  path: ValuePath,
  enclosing: readonly FabricValue[],
  patches: ValuePatch[],
  unknownTags: Set<string>,
): FabricValue {
  if (typeof value === "symbol") {
    const key = Symbol.keyFor(value);
    if (key === undefined) {
      const { description } = value;
      patches.push({
        at: path,
        put: {
          unregisteredSymbol: (description === undefined)
            ? null
            : fixtureStringOf(description),
        },
      });
      return null;
    } else if (codePointCountOf(key) > SYMBOL_KEY_LIMIT) {
      patches.push({
        at: path,
        put: { registeredSymbol: fixtureStringOf(key) },
      });
      return null;
    }
  } else if (value instanceof UnknownValue) {
    unknownTags.add(value.wireTypeTag);
  }

  const closes = enclosing.indexOf(value);
  if (closes >= 0) {
    patches.push({ at: path, put: { cycle: path.slice(0, closes) } });
    return null;
  }

  const inner = [...enclosing, value];
  const replaceAt = (step: PathStep, held: FabricValue) =>
    replaceUntextual(held, [...path, step], inner, patches, unknownTags);
  if (isFabricArray(value)) {
    const result: FabricValue[] = new Array(value.length);
    for (let index = 0; index < value.length; index++) {
      if (index in value) {
        result[index] = replaceAt(index, value[index]);
      }
    }
    return result;
  } else if (isFabricPlainObject(value)) {
    const keys = Object.keys(value);
    const overlong = keys.find((key) =>
      codePointCountOf(key) > RECORD_KEY_LIMIT
    );
    if (overlong !== undefined) {
      // A patch puts the record where the text holds `null`, which an
      // instance's field, such as an error's extras or a link's payload,
      // cannot be.
      const holder = enclosing.at(-1);
      const isField = holder !== undefined && !isFabricArray(holder) &&
        !isFabricPlainObject(holder);
      if (keys.length !== 1 || value[overlong] !== null || isField) {
        throw new Error(
          "No text and mods write a record holding a key longer than the " +
            "format allows beside another key, over anything but `null`, " +
            "or as an instance's field.",
        );
      }
      patches.push({
        at: path,
        put: { recordWithKey: fixtureStringOf(overlong) },
      });
      return null;
    }
    const result = {};
    for (const key of keys.sort(utf8Compare)) {
      defineOwn(result, key, replaceAt(fixtureStringOf(key), value[key]));
    }
    return result;
  }

  const instance = fieldedInstanceOf(value);
  if (instance === undefined) {
    return value;
  }
  return instance.madeOf(
    new Map(
      instance.fields.map(([field, held]) => [field, replaceAt(field, held)]),
    ),
  );
}

/**
 * Returns the `fvj1:` text the spec gives `value`, when `value` is plain JSON
 * that needs no encoding: `null`, a boolean, a finite number other than
 * negative zero, a string, or an array or record of these, holding no hole and
 * no key starting with `/`. Returns `undefined` for anything else.
 *
 * This writes the text without the codec, its numbers and strings by
 * `JSON.stringify()`, whose rules section 11 adopts, and the value's own keys
 * sorted with `utf8Compare()`, the canonical comparator section 10 names, so
 * that the codec's text is held to a computation from the case rather than to
 * the codec's output or to text typed by hand.
 */
export function plainJsonTextOf(value: FabricValue): string | undefined {
  return isPlainJson(value)
    ? JsonCodecEngine.wrapEncodedValueForTesting(jsonBodyOf(value), true)
    : undefined;
}

/**
 * Returns `text`, an `fvj1:` text this package's encoder wrote, with every
 * record's keys put in UTF-8 order.
 */
function textInKeyOrderOf(text: string): string {
  return JsonCodecEngine.wrapEncodedValueForTesting(
    jsonBodyOf(
      JSON.parse(JsonCodecEngine.unwrapEncodedValueForTesting(text, true)),
    ),
    true,
  );
}

/**
 * Helper for {@link plainJsonTextOf}, which indicates whether `value` is plain
 * JSON needing no encoding, as that function describes it.
 */
function isPlainJson(value: FabricValue): boolean {
  if (isFabricArray(value)) {
    for (let index = 0; index < value.length; index++) {
      if (!(index in value) || !isPlainJson(value[index])) return false;
    }
    return true;
  } else if (isFabricPlainObject(value)) {
    return Object.keys(value).every((key) =>
      !key.startsWith("/") && isPlainJson(value[key])
    );
  }
  return value === null || typeof value === "boolean" ||
    typeof value === "string" ||
    (typeof value === "number" && Number.isFinite(value) &&
      !Object.is(value, -0));
}

/**
 * Helper for {@link plainJsonTextOf} and {@link textInKeyOrderOf}, which
 * writes `value`, JSON with no hole, alone, with record keys in UTF-8 order.
 */
function jsonBodyOf(value: FabricValue): string {
  if (isFabricArray(value)) {
    return `[${value.map(jsonBodyOf).join(",")}]`;
  } else if (isFabricPlainObject(value)) {
    const members = Object.keys(value).sort(utf8Compare)
      .map((key) => `${JSON.stringify(key)}:${jsonBodyOf(value[key])}`);
    return `{${members.join(",")}}`;
  }
  return JSON.stringify(value);
}

/**
 * Returns the value `stated` writes: its text decoded by this package's JSON
 * codec, as though no codec claimed the tags in `unclaimed`, with `patches`
 * made to the result, which is then deep-frozen. The inverse of
 * {@link textWithModsOf}, up to what no text carries.
 *
 * `unclaimed` is in UTF-8 order, naming each tag once. Each patch's path leads
 * through arrays, records and the fields of instances of the decoded text to a
 * `null`, and is followed before any patch is made, so that no path runs into
 * what a patch put. A cycle's path is a proper prefix of the path it is put at,
 * and leads to an array, a record or an instance.
 *
 * A patch is made in place where the value lets it be: in an array or a record,
 * in an error's `cause`, and among its extras. A link holds its payload frozen,
 * and an unknown or problematic value its state for good, so a patch there
 * replaces the instance with a new one, made in the place the old one held. The
 * patches that do that are made first, so that the others, which may put one of
 * those instances where a cycle closes, find it already made. Every patch is
 * then checked to hold once all are made, so that a value the patches cannot
 * build, such as a link whose payload holds the link itself, is refused.
 *
 * @throws What the codec throws, refusing the text; if a tag in `unclaimed` is
 *   out of order, named twice, or claimed by no class this package registers
 *   beyond the four the format itself decides; or if a patch breaks the rules
 *   above, two share a path, or a patch fails to hold once all are made.
 */
export function fabricValueOfTextWithMods(
  { text, unclaimed = [], patches = [] }: TextWithMods,
): FabricValue {
  const decoded = mutableEngineUnclaiming(unclaimed).decode(text);

  const patched = new Set<string>();
  const planned = patches.map(({ at, put }) => {
    const keys = at.map(stepKeyOf);
    const patchedKey = JSON.stringify(keys);
    if (patched.has(patchedKey)) {
      throw new Error(`Two patches at ${JSON.stringify(at)}`);
    }
    patched.add(patchedKey);

    const { holders, leaf } = followPath(decoded, keys);
    if (leaf !== null) {
      throw new Error(`No \`null\` to patch at ${JSON.stringify(at)}`);
    }
    const target = patchTargetOf(put, keys);
    if (target !== undefined) {
      containerAt(decoded, target);
    }
    return { at, keys, put, target, replaces: replacesHolder(holders, keys) };
  });

  let result = decoded;
  const ordered = [
    ...planned.filter(({ replaces }) => replaces),
    ...planned.filter(({ replaces }) => !replaces),
  ];
  for (const { keys, put, target } of ordered) {
    const { holders } = followPath(result, keys);
    const value = (target === undefined)
      ? untextualOf(put)
      : containerAt(result, target);
    result = putAt(result, holders, keys, keys.length - 1, value);
  }

  for (const { at, keys, put, target } of planned) {
    const { leaf } = followPath(result, keys);
    const holds = (target === undefined)
      ? isUntextual(leaf, put)
      : (leaf === containerAt(result, target));
    if (!holds) {
      throw new Error(
        `The patch at ${JSON.stringify(at)} does not hold once all are made.`,
      );
    }
  }
  return deepFreeze(result);
}

/**
 * Returns a JSON codec engine whose decodes are left mutable, over this
 * package's classes but those {@link classesClaiming} returns for a tag in
 * `unclaimed`.
 *
 * @throws If `unclaimed` is out of UTF-8 order, names a tag twice, or names
 *   one that no such class claims.
 */
function mutableEngineUnclaiming(
  unclaimed: readonly string[],
): JsonCodecEngine {
  unclaimed.forEach((tag, index) => {
    if (index > 0 && utf8Compare(unclaimed[index - 1]!, tag) >= 0) {
      throw new Error(
        `\`unclaimed\` not in order, each tag once: ${
          JSON.stringify(unclaimed)
        }`,
      );
    }
  });

  const leftOut = new Set<Constructor>();
  for (const tag of unclaimed) {
    const claiming = classesClaiming(tag);
    if (claiming.length === 0) {
      throw new Error(`No class to leave out claims ${tag}`);
    }
    for (const cls of claiming) leftOut.add(cls);
  }
  const kept = (cls: Constructor) => !leftOut.has(cls);
  const registry = createBaseJsonRegistry().extend(
    primitiveClasses().filter(kept),
    instanceClasses().filter(kept),
  );
  return new JsonCodecEngine({ registry, mutable: true });
}

/**
 * Returns the classes of this package's two rosters whose codecs claim `tag`
 * beyond what `createBaseJsonRegistry()` claims, that registry holding the
 * tags the format itself decides. Those are the classes a decode can leave
 * out, so that a value under `tag` decodes as an `UnknownValue`.
 */
function classesClaiming(tag: string): Constructor[] {
  const base = createBaseJsonRegistry();
  return [...primitiveClasses(), ...instanceClasses()].filter((cls) =>
    base.extend(cls).codecFromTag(tag) !== base.codecFromTag(tag)
  );
}

/**
 * Returns the property key a path step names: an array index as a number,
 * and a record key as a string.
 *
 * @throws If `step` is neither a number nor a fixture string.
 */
function stepKeyOf(step: FixtureJson): number | string {
  return (typeof step === "number") ? step : stringOf(step);
}

/**
 * The extras of an error, as a path steps through them: `["extras", key]`
 * reaches the extra under `key`.
 */
class ErrorExtras {
  /** The error whose extras these are. */
  readonly error: FabricError;

  /** Constructs an instance standing for the extras of `error`. */
  constructor(error: FabricError) {
    this.error = error;
  }
}

/** What a path step reaches: a value, or the extras of an error. */
type PathLeaf = FabricValue | ErrorExtras;

/**
 * What a path step is taken from: an array, a record, the extras of an error,
 * or an instance with fields.
 */
type PathHolder =
  | FabricArray
  | FabricPlainObject
  | ErrorExtras
  | FieldedInstance;

/**
 * Returns what following the property keys `keys` from `root` reaches: what
 * each step was taken from, outermost first, and what the last step reaches.
 * A number steps into an array. A string steps into a record under that key,
 * or into an instance under the name of one of its fields, as
 * `test/fixtures/value-probes.md` gives them, an error's `extras` being
 * stepped through to the extra under the key that follows.
 *
 * @throws If a step names nothing what it is taken from holds, or is taken
 *   from anything else.
 */
function followPath(
  root: FabricValue,
  keys: readonly (number | string)[],
): { readonly holders: readonly PathHolder[]; readonly leaf: PathLeaf } {
  const holders: PathHolder[] = [];
  let leaf: PathLeaf = root;
  for (const key of keys) {
    const next = stepFrom(leaf, key);
    if (next === undefined) {
      throw new Error(
        `No path ${JSON.stringify(keys)} through arrays, records and ` +
          "instances",
      );
    }
    holders.push(next.holder);
    leaf = next.held;
  }
  return { holders, leaf };
}

/**
 * Helper for {@link followPath}, which returns what the step `key` from `from`
 * reaches, and `from` as the holder the step is taken from, or `undefined` if
 * the step reaches nothing.
 */
function stepFrom(
  from: PathLeaf,
  key: number | string,
): { readonly holder: PathHolder; readonly held: PathLeaf } | undefined {
  if (from instanceof ErrorExtras) {
    return (typeof key === "string" && from.error.hasExtra(key))
      ? { holder: from, held: from.error.getExtra(key) }
      : undefined;
  } else if (typeof key === "number") {
    return (isFabricArray(from) && Object.hasOwn(from, key))
      ? { holder: from, held: from[key] }
      : undefined;
  } else if (isFabricPlainObject(from)) {
    return Object.hasOwn(from, key)
      ? { holder: from, held: from[key] }
      : undefined;
  }

  const instance = fieldedInstanceOf(from);
  const field = instance?.fields.find(([name]) => name === key);
  if (instance === undefined || field === undefined) {
    return undefined;
  }
  return {
    holder: instance,
    held: (from instanceof FabricError && key === "extras")
      ? new ErrorExtras(from)
      : field[1],
  };
}

/**
 * Returns the path a patch's `put` names as where a cycle closes, or
 * `undefined` for a `put` that puts something else.
 *
 * @throws If `put` is not a patch's `put`, or a cycle's path is not a proper
 *   prefix of `keys`, the path the patch is put at.
 */
function patchTargetOf(
  put: FixtureJson,
  keys: readonly (number | string)[],
): (number | string)[] | undefined {
  const [kind, payload] = soleEntryOf(put);
  switch (kind) {
    case "cycle": {
      const cycleKeys = listOf(payload).map(stepKeyOf);
      if (
        !(cycleKeys.length < keys.length &&
          cycleKeys.every((key, index) => key === keys[index]))
      ) {
        throw new Error(
          `Not a proper prefix of the path a cycle is put at: ` +
            JSON.stringify(payload),
        );
      }
      return cycleKeys;
    }
    case "unregisteredSymbol": {
      return undefined;
    }
    case "registeredSymbol": {
      const key = stringOf(payload);
      if (codePointCountOf(key) <= SYMBOL_KEY_LIMIT) {
        throw new Error(
          `A registered symbol's key that the format carries: ` +
            JSON.stringify(payload),
        );
      }
      return undefined;
    }
    case "recordWithKey": {
      const key = stringOf(payload);
      if (codePointCountOf(key) <= RECORD_KEY_LIMIT) {
        throw new Error(
          `A record key that the format carries: ${JSON.stringify(payload)}`,
        );
      }
      return undefined;
    }
  }
  throw new Error(`Not a patch kind: ${kind}`);
}

/**
 * Returns what `put`, which puts no cycle, puts: a symbol, or a record holding
 * `null` under a key the format does not carry.
 */
function untextualOf(put: FixtureJson): FabricValue {
  const [kind, payload] = soleEntryOf(put);
  if (kind === "recordWithKey") {
    const record = {};
    defineOwn(record, stringOf(payload), null);
    return record;
  }
  return symbolOf(put);
}

/**
 * Indicates whether `leaf` is what `put`, which puts no cycle, stands for, as
 * {@link untextualOf} makes it.
 */
function isUntextual(leaf: PathLeaf, put: FixtureJson): boolean {
  const [kind, payload] = soleEntryOf(put);
  if (kind === "recordWithKey") {
    const key = stringOf(payload);
    return !(leaf instanceof ErrorExtras) && isFabricPlainObject(leaf) &&
      Object.keys(leaf).length === 1 && Object.hasOwn(leaf, key) &&
      leaf[key] === null;
  }
  return isSameSymbol(leaf, symbolOf(put));
}

/**
 * Returns the symbol that `put` puts: one of no registry key, or one
 * registered under a key the format does not carry.
 */
function symbolOf(put: FixtureJson): symbol {
  const [kind, payload] = soleEntryOf(put);
  if (kind === "registeredSymbol") {
    return Symbol.for(stringOf(payload));
  }
  return (payload === null) ? Symbol() : Symbol(stringOf(payload));
}

/**
 * Indicates whether `leaf` is the symbol `expected` stands for: the same
 * registered symbol, or a symbol of no registry key under the same
 * description.
 */
function isSameSymbol(leaf: PathLeaf, expected: symbol): boolean {
  if (Symbol.keyFor(expected) !== undefined) {
    return leaf === expected;
  }
  return typeof leaf === "symbol" && Symbol.keyFor(leaf) === undefined &&
    leaf.description === expected.description;
}

/**
 * Returns the array, record or instance at the path `keys` from `root`.
 *
 * @throws If the path reaches nothing, or something else.
 */
function containerAt(
  root: FabricValue,
  keys: readonly (number | string)[],
): FabricValue {
  const { leaf } = followPath(root, keys);
  if (
    !(leaf instanceof ErrorExtras) &&
    (isFabricArray(leaf) || isFabricPlainObject(leaf) ||
      fieldedInstanceOf(leaf) !== undefined)
  ) {
    return leaf;
  }
  throw new Error(
    `No array, record or instance at ${JSON.stringify(keys)} for a cycle to ` +
      "close at",
  );
}

/**
 * Indicates whether putting a value at the end of a path, which steps from
 * `holders` by `keys`, replaces what the last step was taken from: a link
 * whose payload it is put in, or an instance other than an error.
 */
function replacesHolder(
  holders: readonly PathHolder[],
  keys: readonly (number | string)[],
): boolean {
  const last = holders.length - 1;
  const holder = holders[last];
  return isInLinkPayload(holders, keys, last) ||
    (holder instanceof FieldedInstance &&
      !(holder.value instanceof FabricError));
}

/**
 * Indicates whether the step `keys[index]` from `holders[index]`, `holders`
 * being what each step of `keys` is taken from, is taken from the payload of a
 * link.
 */
function isInLinkPayload(
  holders: readonly PathHolder[],
  keys: readonly (number | string)[],
  index: number,
): boolean {
  const outer = holders[index - 1];
  return outer instanceof FieldedInstance &&
    outer.value instanceof FabricLink &&
    keys[index - 1] === "payload";
}

/**
 * Returns `root` with `value` put where the step `keys[index]` from
 * `holders[index]` leads, `holders` being what each step of `keys` is taken
 * from. That is done in place where the holder lets it be, and otherwise by
 * putting a new holder, made with `value` in it, where the old one was, and
 * so on outward. `index` being `-1` puts `value` in place of `root`.
 */
function putAt(
  root: FabricValue,
  holders: readonly PathHolder[],
  keys: readonly (number | string)[],
  index: number,
  value: FabricValue,
): FabricValue {
  if (index < 0) {
    return value;
  }

  const holder = holders[index]!;
  const key = keys[index]!;
  if (holder instanceof ErrorExtras) {
    holder.error.setExtra(String(key), value);
    return root;
  } else if (holder instanceof FieldedInstance) {
    if (holder.value instanceof FabricError) {
      // The step is into the error's `cause`: its extras are stepped through
      // above, and its other fields hold strings, which the codec never
      // decodes to the `null` a patch is put at.
      holder.value.cause = value;
      return root;
    }
    const fields = new Map(holder.fields);
    fields.set(String(key), value);
    return putAt(root, holders, keys, index - 1, holder.madeOf(fields));
  } else if (
    isInLinkPayload(holders, keys, index) && isFabricPlainObject(holder)
  ) {
    // A link holds its payload frozen, so the link is made again, with a
    // copy of the payload holding `value`. The copy stands in for the old
    // payload wherever that held itself, and is frozen so that the link keeps
    // the copy rather than a copy of it.
    const payload = {};
    const copied = (held: FabricValue) => (held === holder) ? payload : held;
    for (const payloadKey of Object.keys(holder)) {
      defineOwn(payload, payloadKey, copied(holder[payloadKey]));
    }
    defineOwn(payload, key, copied(value));
    Object.freeze(payload);
    return putAt(root, holders, keys, index - 2, new FabricLink(payload));
  }

  defineOwn(holder, key, value);
  return root;
}

/**
 * Defines `key` on `target` as an ordinary property holding `value`, so that
 * a key such as `__proto__` is an own property rather than a write to the
 * prototype.
 */
function defineOwn(target: object, key: PropertyKey, value: unknown): void {
  Object.defineProperty(target, key, {
    value,
    writable: true,
    enumerable: true,
    configurable: true,
  });
}

//
// Probes
//

/**
 * Returns the probes of `value`: a special form for each array, record and
 * instance, before the probes of what it holds; a hole run for each maximal
 * run of holes in an array, at its first index; and the canonical `fvj1:`
 * text of each leaf, as {@link textWithModsOf} writes it. An array's elements
 * and hole runs come in index order, a record's keys in UTF-8 order, and an
 * instance's fields in the order `test/fixtures/value-probes.md` gives. There
 * is no probe at or under a path a patch in `patches` states, no text carrying
 * what a patch puts there.
 *
 * @throws If `value` holds a cycle or a symbol of no registry key at a path no
 *   patch names, either of which no probe states; a map or a set, whose codecs
 *   are stubs; or a leaf or an instance this package's JSON encoder refuses.
 */
export function probesOf(
  value: FabricValue,
  patches: readonly ValuePatch[] = [],
): ValueProbe[] {
  const probes: ValueProbe[] = [];
  walkProbed(value, patches, ({ path, expected }) => {
    probes.push([path, expected]);
  });
  return probes;
}

/**
 * Returns the path of each node of `value` that {@link probesOf} gives a
 * probe when given no patches, and for which `test` returns `true`, in the
 * order of the probes.
 *
 * @throws What {@link probesOf} throws.
 */
export function probedPathsOf(
  value: FabricValue,
  test: (node: FabricValue) => boolean,
): ValuePath[] {
  const paths: ValuePath[] = [];
  walkProbed(value, [], (probe) => {
    if ("node" in probe && test(probe.node)) {
      paths.push(probe.path);
    }
  });
  return paths;
}

/**
 * One probe {@link walkProbed} visits, with the node it is of, which a hole
 * run lacks.
 */
type VisitedProbe = {
  readonly path: ValuePath;
  readonly expected: string | ProbeForm;
  readonly node?: FabricValue;
};

/**
 * Helper for {@link probesOf} and {@link probedPathsOf}, which calls `visit`
 * with each probe of `value` they give, in their order.
 */
function walkProbed(
  value: FabricValue,
  patches: readonly ValuePatch[],
  visit: (probe: VisitedProbe) => void,
): void {
  const patched = new Set(
    patches.map(({ at }) => JSON.stringify(at.map(stepKeyOf))),
  );

  const walk = (
    node: FabricValue,
    path: ValuePath,
    enclosing: readonly FabricValue[],
  ): void => {
    if (patched.has(JSON.stringify(path.map(stepKeyOf)))) {
      return;
    } else if (enclosing.includes(node)) {
      throw new Error(`No probe for a cycle at ${JSON.stringify(path)}`);
    } else if (typeof node === "symbol" && Symbol.keyFor(node) === undefined) {
      throw new Error(
        `No probe for a symbol of no registry key at ${JSON.stringify(path)}`,
      );
    }

    const inner = [...enclosing, node];
    const walkAt = (step: PathStep, held: FabricValue) =>
      walk(held, [...path, step], inner);
    const instance = fieldedInstanceOf(node);
    if (isFabricArray(node)) {
      visit({ path, expected: { array: node.length }, node });
      let index = 0;
      while (index < node.length) {
        if (index in node) {
          walkAt(index, node[index]);
          index++;
          continue;
        }
        const start = index;
        while (index < node.length && !(index in node)) {
          index++;
        }
        visit({ path: [...path, start], expected: { holes: index - start } });
      }
    } else if (isFabricPlainObject(node)) {
      const keys = Object.keys(node).sort(utf8Compare);
      visit({ path, expected: { record: keys.length }, node });
      for (const key of keys) {
        walkAt(fixtureStringOf(key), node[key]);
      }
    } else if (instance !== undefined) {
      const tag = jsonTagOf(node);
      visit({
        path,
        expected: (node instanceof UnknownValue)
          ? { unknown: tag }
          : { instance: tag },
        node,
      });
      for (const [field, held] of instance.fields) {
        walkAt(field, held);
      }
    } else {
      visit({ path, expected: textOf(node), node });
    }
  };

  walk(value, [], []);
}

/** A field of an instance, as probes name it, and the value it holds. */
type InstanceField = readonly [string, FabricValue];

/** An instance with fields to probe, and how a new one like it is made. */
class FieldedInstance {
  /** The instance. */
  readonly value: FabricValue;

  /** Its fields, in the order their probes take. */
  readonly fields: readonly InstanceField[];

  /**
   * Returns a new instance like this one whose fields are `fields`, each of
   * which {@link fields} names. A field holding a string is taken from this
   * one instead, nothing that makes an instance this way changing one: a
   * patch is put only where a `null` is, and what no text carries is never a
   * string.
   */
  readonly madeOf: (fields: ReadonlyMap<string, FabricValue>) => FabricValue;

  /** Constructs an instance standing for `value` with its fields. */
  constructor(
    value: FabricValue,
    fields: readonly InstanceField[],
    madeOf: (fields: ReadonlyMap<string, FabricValue>) => FabricValue,
  ) {
    this.value = value;
    this.fields = fields;
    this.madeOf = madeOf;
  }
}

/**
 * How the fields of one class's instances are found, and how an instance is
 * made from them. `cls` is there for its type, which ties the entry to the
 * class it is keyed under in {@link INSTANCE_FIELDS}.
 */
interface InstanceFields<Class> {
  readonly cls: Class;

  /**
   * `value` with its fields, or `undefined` if it is not of this class or has
   * no fields to probe.
   */
  readonly fieldedOf: (value: FabricValue) => FieldedInstance | undefined;
}

/**
 * Returns how the fields of instances of `cls` are found, `fieldsOfInstance`
 * returning those of one instance, or `undefined` for one with no fields to
 * probe, and `madeOf` making a new one like `like` from fields.
 */
function fielded<Class extends abstract new (...args: never) => object>(
  cls: Class,
  fieldsOfInstance: (value: InstanceType<Class>) => InstanceField[] | undefined,
  madeOf: (
    like: InstanceType<Class>,
    fields: ReadonlyMap<string, FabricValue>,
  ) => InstanceType<Class>,
): InstanceFields<Class> {
  return {
    cls,
    fieldedOf: (value) => {
      if (!isInstanceOf(cls, value)) {
        return undefined;
      }
      const fields = fieldsOfInstance(value);
      return (fields === undefined)
        ? undefined
        : new FieldedInstance(value, fields, (made) => madeOf(value, made));
    },
  };
}

/**
 * Returns the fields of instances of `cls`, a class whose codec is a stub, as
 * {@link fielded} does, but finding an instance's fields throws. `noun` names
 * an instance in the message.
 */
function stubbed<Class extends abstract new (...args: never) => object>(
  cls: Class,
  noun: string,
): InstanceFields<Class> {
  return {
    cls,
    fieldedOf: (value) => {
      if (isInstanceOf(cls, value)) {
        throw new Error(`No fields for a ${noun}. ${STUB_CODEC_EXCLUSION}`);
      }
      return undefined;
    },
  };
}

/** Indicates whether `value` is an instance of `cls`. */
function isInstanceOf<Class extends abstract new (...args: never) => object>(
  cls: Class,
  value: unknown,
): value is InstanceType<Class> {
  return value instanceof cls;
}

/**
 * The classes whose values are instances in the data model, keyed the way the
 * class tables key them: every concrete instance class, and the primitive
 * classes {@link INSTANCES_AS_PRIMITIVES} names.
 */
type InstanceClassesByName =
  & FabricInstanceClassesByName
  & Pick<FabricPrimitiveClassesByName, keyof typeof INSTANCES_AS_PRIMITIVES>;

/**
 * The fields of every class {@link InstanceClassesByName} names. Its type is
 * what holds it complete. The open-ended part of an instance is always one
 * field holding a record, so that its keys are probed as a record's are.
 */
const INSTANCE_FIELDS: {
  readonly [Name in keyof InstanceClassesByName]: InstanceFields<
    InstanceClassesByName[Name]
  >;
} = {
  FabricError: fielded(
    FabricError,
    (value) => {
      const extras = {};
      for (const [key, extra] of value.extraEntries()) {
        defineOwn(extras, key, extra);
      }
      return [
        ["type", value.type],
        ["name", value.name],
        ["message", value.message],
        ...(value.stack === undefined ? [] : [["stack", value.stack] as const]),
        ...(value.cause === undefined ? [] : [["cause", value.cause] as const]),
        ["extras", extras],
      ];
    },
    (like, fields) =>
      new FabricError({
        type: like.type,
        name: like.name,
        message: like.message,
        stack: like.stack,
        cause: fields.get("cause"),
        extras: recordField(fields, "extras"),
      }),
  ),
  FabricKeyPair: fielded(
    FabricKeyPair,
    // A pair holding handles has no state, so no fields, and is left to the
    // encoder to refuse.
    (value) => value.hasMaterial ? Object.entries(value.state) : undefined,
    // Its fields are a string and two byte sequences, which the codec never
    // decodes to `null`, so no patch replaces one and the instance they make
    // is `like` itself.
    (like) => like,
  ),
  FabricLink: fielded(
    FabricLink,
    (value) => [["payload", value.payload]],
    (_like, fields) => new FabricLink(recordField(fields, "payload")),
  ),
  FabricMap: stubbed(FabricMap, "map"),
  FabricSet: stubbed(FabricSet, "set"),
  ProblematicValue: fielded(
    ProblematicValue,
    (value) => [
      ["tag", value.wireTypeTag],
      ["state", value.state],
      ["error", value.error],
    ],
    (like, fields) =>
      new ProblematicValue(like.wireTypeTag, fields.get("state"), like.error),
  ),
  FabricUnavailable: fielded(
    FabricUnavailable,
    (value) => Object.entries(value.state),
    // Its fields are strings, which the codec never decodes to `null`, so no
    // patch replaces one and the instance they make is `like` itself. Making
    // one afresh through the constructor would drop a message equal to its
    // kind's default, which the state holds as it arrived.
    (like) => like,
  ),
  UnknownValue: fielded(
    UnknownValue,
    (value) => [["state", value.state]],
    (like, fields) => new UnknownValue(like.wireTypeTag, fields.get("state")),
  ),
};

/**
 * Returns the record `fields` holds under `name`.
 *
 * @throws If it holds anything else there.
 */
function recordField(
  fields: ReadonlyMap<string, FabricValue>,
  name: string,
): FabricPlainObject {
  const held = fields.get(name);
  if (!isFabricPlainObject(held)) {
    throw new Error(`Field \`${name}\` not a record`);
  }
  return held;
}

/**
 * Returns `value` with its fields, or `undefined` if it is not an instance
 * with fields to probe.
 */
function fieldedInstanceOf(value: FabricValue): FieldedInstance | undefined {
  for (const entry of Object.values(INSTANCE_FIELDS)) {
    const instance = entry.fieldedOf(value);
    if (instance !== undefined) {
      return instance;
    }
  }
  return undefined;
}

/**
 * Returns the wire tag this package's JSON codec writes `value` under.
 *
 * @throws If no codec in this package's registry writes `value` under a tag.
 */
function jsonTagOf(value: FabricValue): string {
  const codec = createDefaultJsonRegistry().codecFromValue(value);
  if (codec === undefined || typeof codec !== "object") {
    throw new Error(
      "No codec in this package writes the instance under a tag.",
    );
  }
  return codec.tagForValue(value);
}

//
// JSON
//

/**
 * Returns a string as a fixture writes it: the string itself when it is well
 * formed, and its UTF-16 code units when it holds a lone surrogate, which not
 * every JSON reader keeps.
 */
function fixtureStringOf(value: string): FixtureString {
  return value.isWellFormed() ? value : {
    utf16: Array.from(
      { length: value.length },
      (_, i) => value.charCodeAt(i),
    ),
  };
}

/** Returns the string a fixture's string writes. */
function stringOf(json: FixtureJson): string {
  if (typeof json === "string") {
    return json;
  }
  const [kind, units] = soleEntryOf(fieldsOf(json));
  if (kind !== "utf16") {
    throw new Error(`Not a fixture string: ${JSON.stringify(json)}`);
  }
  return listOf(units).map((unit) => {
    if (
      !(typeof unit === "number" && Number.isInteger(unit) && unit >= 0 &&
        unit <= 0xffff)
    ) {
      throw new Error(`Not a code unit: ${JSON.stringify(unit)}`);
    }
    return String.fromCharCode(unit);
  }).join("");
}

/**
 * Returns the bytes `hex` writes in lowercase hexadecimal.
 *
 * @throws If `hex` is not lowercase hexadecimal, two digits to a byte.
 */
export function bytesOfHex(hex: string): Uint8Array {
  if (!/^(?:[0-9a-f]{2})*$/.test(hex)) {
    throw new Error(`Not lowercase hexadecimal bytes: ${hex}`);
  }
  return Uint8Array.from(
    { length: hex.length / 2 },
    (_, i) => parseInt(hex.slice(i * 2, i * 2 + 2), 16),
  );
}

/** Returns `bytes` as lowercase hexadecimal. */
export function hexOf(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0"))
    .join("");
}

/** Returns `json` as a list, throwing if it is not one. */
function listOf(json: FixtureJson): readonly FixtureJson[] {
  if (!isList(json)) {
    throw new Error(`Not a list: ${JSON.stringify(json)}`);
  }
  return json;
}

/**
 * Indicates whether `json` is a list. `Array.isArray()` narrows to a
 * mutable array, which leaves a read-only one in the other branch.
 */
function isList(
  json: FixtureJson,
): json is readonly FixtureJson[] {
  return Array.isArray(json);
}

/** Returns `json` as a JSON object, throwing if it is not one. */
function fieldsOf(
  json: FixtureJson,
): { readonly [key: string]: FixtureJson } {
  if (json === null || typeof json !== "object" || isList(json)) {
    throw new Error(`Not an object: ${JSON.stringify(json)}`);
  }
  return json;
}

/** Returns the one key and value of `json`, throwing unless one. */
function soleEntryOf(
  json: FixtureJson,
): readonly [string, FixtureJson] {
  const entries = Object.entries(fieldsOf(json));
  const [entry] = entries;
  if (entry === undefined || entries.length > 1) {
    throw new Error(`Not a single-key object: ${JSON.stringify(json)}`);
  }
  return entry;
}
