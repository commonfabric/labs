/** Standard-library member fixtures and independent declaration coverage. */

import ts from "typescript";

import {
  admitted,
  expression,
  type FixtureCase,
  rejected,
  stepped,
  typed,
} from "./fixtures.ts";
import { createHarnessProgram } from "./program.ts";

type MemberExample = readonly [call: string, result: unknown, setup?: string];

const arrayReads: Readonly<Record<string, MemberExample>> = {
  length: ["", 3],
  at: ["(-1)", 2],
  slice: ["(1)", [1, 2]],
  concat: ["([4])", [3, 1, 2, 4]],
  includes: ["(2)", true],
  indexOf: ["(2)", 2],
  lastIndexOf: ["(1)", 1],
  find: ["((n) => n < 3)", 1],
  findLast: ["((n) => n < 3)", 2],
  findIndex: ["((n) => n < 3)", 1],
  findLastIndex: ["((n) => n < 3)", 2],
  some: ["((n) => n === 1)", true],
  every: ["((n) => n > 0)", true],
  filter: ["((n) => n < 3)", [1, 2]],
  map: ["((n) => n * 2)", [6, 2, 4]],
  flatMap: ["((n) => [n, -n])", [3, -3, 1, -1, 2, -2]],
  flat: ["(1)", [3, 1, 2], "const value = [[3, 1], [2]];"],
  reduce: ["((sum, n) => sum * 10 + n, 0)", 312],
  reduceRight: ["((sum, n) => sum * 10 + n, 0)", 213],
  forEach: [
    "((n) => { total += n; }); return total;",
    6,
    "const value = [3, 1, 2]; let total = 0;",
  ],
  join: ['("-")', "3-1-2"],
  toSorted: ["((a, b) => a - b)", [1, 2, 3]],
  toReversed: ["()", [2, 1, 3]],
  toSpliced: ["(1, 1, 4)", [3, 4, 2]],
  with: ["(1, 4)", [3, 4, 2]],
  entries: ["()", [[0, 3], [1, 1], [2, 2]]],
  keys: ["()", [0, 1, 2]],
  values: ["()", [3, 1, 2]],
};

const arrayWrites: Readonly<Record<string, MemberExample>> = {
  push: ["(5); return value;", [3, 1, 2, 5]],
  pop: ["(); return value;", [3, 1]],
  shift: ["(); return value;", [1, 2]],
  unshift: ["(5); return value;", [5, 3, 1, 2]],
  splice: ["(1, 1, 5); return value;", [3, 5, 2]],
  sort: ["((a, b) => a - b); return value;", [1, 2, 3]],
  reverse: ["(); return value;", [2, 1, 3]],
  fill: ["(5, 1); return value;", [3, 5, 5]],
};

const strings: Readonly<Record<string, MemberExample>> = {
  length: ["", 4],
  at: ["(-2)", "b"],
  charAt: ["(2)", "b"],
  charCodeAt: ["(2)", 98],
  codePointAt: ["(0)", 0x1f34e, 'const value = "🍎";'],
  slice: ["(1, 3)", "bb"],
  substring: ["(3, 1)", "bb"],
  indexOf: ['("b")', 1],
  lastIndexOf: ['("b")', 2],
  includes: ['("bb")', true],
  startsWith: ['("ab")', true],
  endsWith: ['("ba")', true],
  trim: ["()", "a", 'const value = " a ";'],
  trimStart: ["()", "a ", 'const value = " a ";'],
  trimEnd: ["()", " a", 'const value = " a ";'],
  toLowerCase: ["()", "aba", 'const value = "AbA";'],
  toUpperCase: ["()", "ABBA"],
  padStart: ['(5, "-")', "-abba"],
  padEnd: ['(5, "-")', "abba-"],
  repeat: ["(2)", "abbaabba"],
  concat: ['("!")', "abba!"],
  split: ['("bb")', ["a", "a"]],
  replace: ['(/a/, "x")', "xbba"],
  replaceAll: ['(/a/g, "x")', "xbbx"],
  match: ["(/a/g)", ["a", "a"]],
  matchAll: ["(/b/g)", 2],
  search: ["(/b/)", 1],
  normalize: ['("NFC")', "é", 'const value = "e\u0301";'],
};

const math: Readonly<Record<string, MemberExample>> = {
  abs: ["(-2)", 2],
  ceil: ["(1.25)", 2],
  floor: ["(1.75)", 1],
  round: ["(1.75)", 2],
  trunc: ["(-1.75)", -1],
  sign: ["(-2)", -1],
  min: ["(4, 2, 8)", 2],
  max: ["(4, 2, 8)", 8],
  sqrt: ["(9)", 3],
  pow: ["(3, 2)", 9],
  hypot: ["(3, 4)", 5],
  log: ["(1)", 0],
  log2: ["(8)", 3],
  log10: ["(100)", 2],
  exp: ["(0)", 1],
};

const maps: Readonly<Record<string, MemberExample>> = {
  get: ['("x")', 2],
  set: ['("y", 4); return value.get("y");', 4],
  has: ['("missing")', false],
  delete: ['("x"); return value.size;', 0],
  size: ["", 1],
  entries: ["()", [["x", 2]]],
  keys: ["()", ["x"]],
  values: ["()", [2]],
};

const sets: Readonly<Record<string, MemberExample>> = {
  add: ["(4); return value.has(4);", true],
  has: ["(2)", true],
  delete: ["(2); return value.size;", 0],
  size: ["", 1],
  entries: ["()", [[2, 2]]],
  keys: ["()", [2]],
  values: ["()", [2]],
};

interface LibrarySurface {
  readonly type: string;
  readonly setup?: string;
  readonly receiver?: string;
  readonly accepted?: Readonly<Record<string, MemberExample>>;
  readonly rejected?: string;
}

const surfaces: Readonly<Record<string, LibrarySurface>> = {
  Array: {
    type: "number[]",
    setup: "const value = [3, 1, 2];",
    accepted: { ...arrayReads, ...arrayWrites },
    rejected:
      "[Symbol.iterator] [Symbol.unscopables] copyWithin toLocaleString toString",
  },
  ReadonlyArray: {
    type: "readonly number[]",
    setup: "const value: readonly number[] = [3, 1, 2];",
    accepted: {
      ...arrayReads,
      flat: [
        "(1)",
        [3, 1, 2],
        "const value: readonly (readonly number[])[] = [[3, 1], [2]];",
      ],
      forEach: [
        "((n) => { total += n; }); return total;",
        6,
        "const value: readonly number[] = [3, 1, 2]; let total = 0;",
      ],
    },
    rejected: "[Symbol.iterator] [Symbol.unscopables] toLocaleString toString",
  },
  ArrayConstructor: {
    type: "typeof Array",
    receiver: "Array",
    accepted: { from: ["([3, 1], (n) => n + 1)", [4, 2]] },
    rejected: "[Symbol.species] isArray of prototype",
  },
  String: {
    type: "string",
    setup: 'const value = "abba";',
    accepted: strings,
    rejected:
      "[Symbol.iterator] anchor big blink bold fixed fontcolor fontsize italics link localeCompare small strike sub substr sup toLocaleLowerCase toLocaleUpperCase toString trimLeft trimRight valueOf",
  },
  StringConstructor: {
    type: "typeof String",
    receiver: "String",
    rejected: "fromCharCode fromCodePoint prototype raw",
  },
  Number: {
    type: "number",
    setup: "const value = 10.5;",
    accepted: {
      toFixed: ["(2)", "10.50"],
      toString: ["(2)", "1010.1"] as const,
    },
    rejected: "toExponential toLocaleString toPrecision valueOf",
  },
  NumberConstructor: {
    type: "typeof Number",
    receiver: "Number",
    accepted: {
      isFinite: ["(4)", true],
      isInteger: ["(2.5)", false],
      isNaN: ["(0 / 0)", true],
      isSafeInteger: ["(2 ** 53)", false],
      parseFloat: ['("10.25")', 10.25],
      parseInt: ['("ff", 16)', 255],
    },
    rejected:
      "EPSILON MAX_SAFE_INTEGER MAX_VALUE MIN_SAFE_INTEGER MIN_VALUE NEGATIVE_INFINITY NaN POSITIVE_INFINITY prototype",
  },
  BigInt: {
    type: "bigint",
    rejected: "[Symbol.toStringTag] toLocaleString toString valueOf",
  },
  BigIntConstructor: {
    type: "typeof BigInt",
    receiver: "BigInt",
    accepted: { asIntN: ["(64, 9223372036854775807n)", 9223372036854775807n] },
    rejected: "asUintN prototype",
  },
  Boolean: { type: "boolean", rejected: "valueOf" },
  BooleanConstructor: {
    type: "typeof Boolean",
    receiver: "Boolean",
    rejected: "prototype",
  },
  Math: {
    type: "typeof Math",
    receiver: "Math",
    accepted: math,
    rejected:
      "E LN10 LN2 LOG10E LOG2E PI SQRT1_2 SQRT2 [Symbol.toStringTag] acos acosh asin asinh atan atan2 atanh cbrt clz32 cos cosh expm1 fround imul log1p random sin sinh tan tanh",
  },
  Object: {
    type: "Object",
    rejected:
      "constructor hasOwnProperty isPrototypeOf propertyIsEnumerable toLocaleString toString valueOf",
  },
  ObjectConstructor: {
    type: "typeof Object",
    receiver: "Object",
    accepted: {
      assign: ["({ n: 2 }, { n: 4 })", { n: 4 }],
      entries: ["({ n: 2 })", [["n", 2]]],
      keys: ["({ n: 2 })", ["n"]],
      values: ["({ n: 2 })", [2]],
    },
    rejected:
      "create defineProperties defineProperty freeze fromEntries getOwnPropertyDescriptor getOwnPropertyDescriptors getOwnPropertyNames getOwnPropertySymbols getPrototypeOf hasOwn is isExtensible isFrozen isSealed preventExtensions prototype seal setPrototypeOf",
  },
  RegExp: {
    type: "RegExp",
    setup: "const value = /a(b)/u;",
    accepted: {
      exec: [
        '("xab"); return [found?.[0], found?.[1]];',
        ["ab", "b"],
        "const value = /a(b)/u; const found =",
      ],
      test: ['("xba")', false],
    },
    rejected:
      "[Symbol.matchAll] [Symbol.match] [Symbol.replace] [Symbol.search] [Symbol.split] compile dotAll flags global hasIndices ignoreCase lastIndex multiline source sticky unicode",
  },
  RegExpConstructor: {
    type: "typeof RegExp",
    receiver: "RegExp",
    rejected:
      "$& $' $+ $1 $2 $3 $4 $5 $6 $7 $8 $9 $_ $` [Symbol.species] input lastMatch lastParen leftContext prototype rightContext",
  },
  Map: {
    type: "Map<string, number>",
    setup: 'const value = new Map<string, number>(); value.set("x", 2);',
    accepted: maps,
    rejected: "[Symbol.iterator] [Symbol.toStringTag] clear forEach",
  },
  MapConstructor: {
    type: "typeof Map",
    receiver: "Map",
    rejected: "[Symbol.species] prototype",
  },
  ReadonlyMap: {
    type: "ReadonlyMap<string, number>",
    rejected: "[Symbol.iterator] entries forEach get has keys size values",
  },
  Set: {
    type: "Set<number>",
    setup: "const value = new Set<number>([2]);",
    accepted: sets,
    rejected: "[Symbol.iterator] [Symbol.toStringTag] clear forEach",
  },
  SetConstructor: {
    type: "typeof Set",
    receiver: "Set",
    rejected: "[Symbol.species] prototype",
  },
  ReadonlySet: {
    type: "ReadonlySet<number>",
    rejected: "[Symbol.iterator] entries forEach has keys size values",
  },
  JSON: {
    type: "typeof JSON",
    receiver: "JSON",
    accepted: {
      parse: [
        "('{\"n\":2}'); return decoded.n;",
        2,
        "const decoded: { n: number } =",
      ],
      stringify: ["({ n: 2 })", '{"n":2}'],
    },
    rejected: "[Symbol.toStringTag]",
  },
  Uint8Array: {
    type: "Uint8Array",
    rejected:
      "BYTES_PER_ELEMENT [Symbol.iterator] [Symbol.toStringTag] at buffer byteLength byteOffset copyWithin entries every fill filter find findIndex findLast findLastIndex forEach includes indexOf join keys lastIndexOf length map reduce reduceRight reverse set slice some sort subarray toLocaleString toReversed toSorted toString valueOf values with",
  },
  Uint8ArrayConstructor: {
    type: "typeof Uint8Array",
    receiver: "Uint8Array",
    rejected: "BYTES_PER_ELEMENT from of prototype",
  },
  Date: {
    type: "Date",
    rejected:
      "[Symbol.toPrimitive] getDate getDay getFullYear getHours getMilliseconds getMinutes getMonth getSeconds getTime getTimezoneOffset getUTCDate getUTCDay getUTCFullYear getUTCHours getUTCMilliseconds getUTCMinutes getUTCMonth getUTCSeconds setDate setFullYear setHours setMilliseconds setMinutes setMonth setSeconds setTime setUTCDate setUTCFullYear setUTCHours setUTCMilliseconds setUTCMinutes setUTCMonth setUTCSeconds toDateString toISOString toJSON toLocaleDateString toLocaleString toLocaleTimeString toString toTimeString toUTCString valueOf",
  },
  DateConstructor: {
    type: "typeof Date",
    receiver: "Date",
    rejected: "UTC now parse prototype",
  },
};

const sequenceMembers = new Set(["entries", "keys", "values"]);

/** Turns a member observation into the typed source that exercises it. */
function admittedMember(
  surface: LibrarySurface,
  member: string,
  [call, result, setup = surface.setup ?? ""]: MemberExample,
): FixtureCase {
  const read = `${surface.receiver ?? "value"}.${member}${call}`;
  if (call.includes("; return ")) {
    return admitted(`export function probe() { ${setup} ${read} }`, result);
  }
  if (sequenceMembers.has(member) && surface.receiver === undefined) {
    return expression(`[...${read}]`, result, setup);
  }
  // `??` keeps the `null` of a text without a match (LANG-96).
  if (member === "match") {
    return expression(`[...(${read} || [])]`, result, setup);
  }
  if (member === "matchAll") {
    return expression(
      `[...${read}].length`,
      result,
      setup,
    );
  }
  return expression(read, result, setup);
}

/** Uses a direct member read so rejection does not rely on invalid arguments. */
function rejectedMember(surface: LibrarySurface, member: string): FixtureCase {
  const access = member.startsWith("[")
    ? member
    : /^[$\w]+$/u.test(member)
    ? `.${member}`
    : `[${JSON.stringify(member)}]`;
  const read = `${surface.receiver ?? "value"}${access}`;
  return rejected(`function probe(value: ${surface.type}) { return ${read}; }`);
}

/** One admitted or rejected standard-library member. */
export interface StdlibCase {
  readonly owner: string;
  readonly member: string;
  readonly test: FixtureCase;
}

const collectionMutations = {
  push: ["state.rows.push({ n: 4 });", [1, 2, 3, 4]],
  remove: ["state.rows.remove(second);", [1, 3]],
  insertBefore: ["state.rows.insertBefore({ n: 4 }, second);", [1, 4, 2, 3]],
  insertAfter: ["state.rows.insertAfter({ n: 4 }, second);", [1, 2, 4, 3]],
  moveBefore: ["state.rows.moveBefore(last, first);", [3, 1, 2]],
  moveAfter: ["state.rows.moveAfter(first, last);", [2, 3, 1]],
} as const;

/** Observes each authored collection mutation from a bound handler. */
function collectionMutation(
  [call, values]: (typeof collectionMutations)[
    keyof typeof collectionMutations
  ],
): FixtureCase {
  return stepped(
    `
      import { handler, pattern, type Collection, type PatternState } from "@commonfabric/pattern-language";
      interface Row { n: number }
      interface State { rows: Collection<Row> }
      const add = handler<number, State>((n, state) => { state.rows.push({ n }); });
      const edit = handler<void, State>((_, state) => {
        const first = state.rows.at(0), second = state.rows.at(1), last = state.rows.at(2);
        if (!first || !second || !last) return;
        ${call}
      });
      export default pattern((state: PatternState<State>) => ({
        values: state.rows.map((row) => row.n), add: add(state), edit: edit(state),
      }));
    `,
    `ada.sends(app.add, 1), ada.sends(app.add, 2), ada.sends(app.add, 3), ada.sees(app.values, [1, 2, 3]),
    ada.sends(app.edit, undefined), ada.sees(app.values, ${
      JSON.stringify(values)
    })`,
    { inputs: "{ rows: [] }" },
  );
}

/** The pinned ES2023 member matrix, including rejected members and symbol hooks. */
export const stdlibMatrix: readonly StdlibCase[] = [
  ...Object.entries(surfaces).flatMap(([owner, surface]) => [
    ...Object.entries(surface.accepted ?? {}).map(([member, example]) => ({
      owner,
      member,
      test: admittedMember(surface, member, example),
    })),
    ...(surface.rejected?.split(" ") ?? []).map((member) => ({
      owner,
      member,
      test: rejectedMember(surface, member),
    })),
  ]),
  ...Object.entries(collectionMutations).map(([member, example]) => ({
    owner: "Collection",
    member,
    test: collectionMutation(example),
  })),
];

// These are the owner families of the Pattern Language standard-library
// table. Their merged declarations come from the harness's pinned ES library.
const standardLibraryTypes = [
  "Array<number>",
  "ArrayConstructor",
  "ReadonlyArray<number>",
  "String",
  "StringConstructor",
  "Number",
  "NumberConstructor",
  "BigInt",
  "BigIntConstructor",
  "Boolean",
  "BooleanConstructor",
  "Math",
  "Object",
  "ObjectConstructor",
  "RegExp",
  "RegExpConstructor",
  "Map<string, number>",
  "MapConstructor",
  "ReadonlyMap<string, number>",
  "Set<number>",
  "SetConstructor",
  "ReadonlySet<number>",
  "JSON",
  "Uint8Array",
  "Uint8ArrayConstructor",
  "Date",
  "DateConstructor",
  "Collection<{ n: number }>",
];

/** Reads each member of the pinned library or the authored Collection type. */
export function declaredStdlibMembers(): ReadonlySet<string> {
  const source =
    'import type { Collection } from "@commonfabric/pattern-language";\n' +
    standardLibraryTypes.map((type) =>
      `type ${type.split("<")[0]}Surface = ${type};`
    ).join("\n");
  const program = createHarnessProgram(source);
  const file = program.getSourceFile("/fixture.tsx")!;
  const checker = program.getTypeChecker();
  const members = new Set<string>();
  for (const statement of file.statements) {
    if (!ts.isTypeAliasDeclaration(statement)) continue;
    const owner = statement.name.text.replace(/Surface$/u, "");
    const type = checker.getTypeFromTypeNode(statement.type);
    const properties = checker.getPropertiesOfType(type);
    if (properties.length === 0) {
      throw new Error(`No standard-library declarations resolved for ${owner}`);
    }
    for (const symbol of properties) {
      // Inherited array members are counted under Array. Collection
      // contributes its own mutations, including its overload of push.
      if (
        owner === "Collection" &&
        !symbol.declarations?.some((node) =>
          node.getSourceFile().fileName === "/authoring.ts"
        )
      ) continue;
      const declaration = symbol.declarations?.[0];
      const name = declaration && ts.getNameOfDeclaration(declaration);
      const member = name && ts.isComputedPropertyName(name)
        ? name.getText()
        : symbol.name;
      members.add(`${owner}.${member}`);
    }
  }
  return members;
}

const authoring = "@commonfabric/pattern-language";

/** Operations whose contract depends on how a member is used. */
export const stdlibContexts: Readonly<Record<string, FixtureCase>> = {
  "primitive conversions": expression(
    '({ n: Number("2.5"), big: BigInt("4"), text: String(7n), flag: Boolean(0) })',
    { n: 2.5, big: 4n, text: "7", flag: false },
  ),
  "string iteration and UTF-16 indexing": expression(
    '({ length: value.length, characters: [...value], less: value < "🍎" })',
    { length: 3, characters: ["🍎", "x"], less: false },
    'const value = "🍎x";',
  ),
  "code point order": expression(
    '({ greater: "𐀀" > "\ue000", sorted: ["𐀀", "\ue000"].toSorted() })',
    { greater: true, sorted: ["\ue000", "𐀀"] },
  ),
  "text index and code units": expression(
    '({ second: value[1] ?? "none", tenth: value[9] ?? "none", code: value.charCodeAt(0), at: value.at(9) ?? "none" })',
    { second: "b", tenth: "none", code: 97, at: "none" },
    'const value = "ab";',
  ),
  "text characters": expression(
    "({ spread: [...value], from: Array.from(value), upper, count })",
    { spread: ["a", "🍎"], from: ["a", "🍎"], upper: ["A", "🍎"], count: 2 },
    'const value = "a🍎"; let count = 0; for (const c of value) count += c.length > 0 ? 1 : 0;' +
      " const upper = Array.from(value, (c) => c.toUpperCase());",
  ),
  "regular expression groups": admitted(
    `export function probe() {
      const date = "on 2026-12-23".match(/(\\d+)-(\\d+)(-(\\d+))?/);
      if (!date) return null;
      const [whole, year, month, , day] = date;
      return { whole, year, month, day: day ?? "", at: date.index, input: date.input, length: date.length };
    }`,
    {
      whole: "2026-12-23",
      year: "2026",
      month: "12",
      day: "23",
      at: 3,
      input: "on 2026-12-23",
      length: 5,
    },
  ),
  "a group that takes no part": expression(
    '[found?.[1] ?? "none", found?.[2] ?? "none", found?.at(0) ?? "none"]',
    ["none", "b", "b"],
    'const found = "b".match(/(a)|(b)/);',
  ),
  "named groups": expression(
    '[found?.groups?.key ?? "", found?.groups?.value ?? ""]',
    ["size", "4"],
    'const found = "size=4".match(/(?<key>[a-z]+)=(?<value>.*)/);',
  ),
  "a text without a match": expression(
    '({ none: value.match(/c/) === null, text: value.match(/c/)?.[0] ?? "none", all: (value.match(/c/g) || []).length })',
    { none: true, text: "none", all: 0 },
    'const value = "ab";',
  ),
  "groups of a match after a test": admitted(
    `export function probe() {
      const found = "b".match(/(a)?b/), other = "ab".match(/(a)?b/);
      return [
        found?.[1] ? found[1] : "none", other && other[1] ? other[1] + other[0] : "none",
        String(found && found.length ? found.length : 0), (found && found[1]) || "absent",
      ];
    }`,
    ["none", "aab", "2", "absent"],
  ),
  "the values of && and ||": admitted(
    `type V = { v: number };
    function both(n: number, t: string, b: bigint, q: V | null, r?: V) {
      const number: number = n && 7, text: string = t && "x", big: bigint = b && 3n;
      const record = q && q.v, optional = r && r.v;
      return [
        String(1 / number), text, String(big), record === null ? "null" : String(record),
        optional === undefined ? "absent" : String(optional),
        String(n || 7), t || "y", String(b || 3n), String((q || { v: 9 }).v), String((r || { v: 9 }).v),
      ];
    }
    export function probe() {
      return [
        both(0, "", 0n, null, undefined), both(NaN, "a", 2n, { v: 0 }, { v: 0 }), both(-0, "a", 0n, { v: 5 }, { v: 5 }),
      ];
    }`,
    [
      ["Infinity", "", "0", "null", "absent", "7", "y", "3", "9", "9"],
      ["NaN", "x", "3", "0", "0", "7", "a", "2", "0", "0"],
      ["-Infinity", "x", "0", "5", "5", "7", "a", "3", "5", "5"],
    ],
  ),
  "operands of a condition": admitted(
    `type V = { v: number };
    function tests(n: number, t: string, b: bigint, q: V | null, r?: V) {
      let found = "";
      if (n && t) found += "a";
      if (t && b) found += "b";
      if (b && q) found += "c";
      if (q && n) found += "d";
      if (r && r.v) found += "e";
      if (n || t || b || q || r) found += "f";
      if (!(n && q) || !(b || r)) found += "g";
      return (t && n > -5 ? "h" : "i") + found;
    }
    export function probe() {
      return [
        tests(0, "", 0n, null, undefined), tests(NaN, "", 0n, null, undefined), tests(1, "a", 2n, { v: 0 }, { v: 0 }),
        tests(NaN, "a", 0n, { v: 1 }, { v: 1 }), tests(-0, "", 5n, null, { v: 2 }),
      ];
    }`,
    ["ig", "ig", "habcdf", "iefg", "iefg"],
  ),
  "an optional chain in a condition": admitted(
    `type R = { p?: { t: string } | null; b: number };
    type Shape = { kind: "a"; x: string } | { kind: "b"; y: string } | { kind: "c"; z: string };
    function tests(r: R | null, u: Shape | null | undefined) {
      let found = "";
      if (r?.p?.t === "k") found += "a" + r.p.t + String(r.b);
      if (r?.p?.t) found += "b" + r.p.t;
      if (r?.p === null) found += "c" + String(r.b);
      if (r?.p !== undefined) found += "d" + String(r.b);
      if (u) found += "f" + u.kind;
      if (u?.kind === "a") found += "g" + u.x;
      if (u?.kind === "a" || u?.kind === "b") found += "h";
      else found += u ? "i" + u.z : "j";
      return found + (r?.p?.t === "k" ? "yes" : "no");
    }
    function inside(l: number[] | undefined, t: [string | undefined, number] | undefined) {
      let found = "";
      if (l?.length) found += "a" + String(l.length);
      if (t?.[0]) found += "b" + t[0] + String(t.length);
      if (!t?.[0] || t[1] > 1) found += "c";
      return found + String(t?.[1] ?? 0) + String(t?.length ?? 0);
    }
    export function probe() {
      const found = "b".match(/(a)?b/), none = "x".match(/(a)?b/), all = "ab".match(/(a)?b/);
      const groups = [found, none, all].map((m) => !m?.[1] ? m?.[0] ?? "none" : m[1] + m[0]);
      const rows: R[] = [{ b: 1 }, { p: { t: "k" }, b: 2 }];
      const wanted = rows.find((row) => row.b === 3);
      const given: [R | null, Shape | null][] = [
        [null, null], [{ b: 1 }, null], [{ p: null, b: 2 }, { kind: "c", z: "z" }],
        [{ p: { t: "k" }, b: 3 }, { kind: "a", x: "x" }], [{ p: { t: "" }, b: 4 }, { kind: "b", y: "y" }],
      ];
      return {
        groups, wanted: wanted?.p?.t === "k" ? "yes" : "no",
        rows: rows.map((row) => row.p?.t === "k" ? "yes" : "no"),
        tests: given.map(([r, u]) => tests(r, u)),
        lists: [inside([1, 2], ["t", 2]), inside([], ["", 5]), inside(undefined, undefined)],
      };
    }`,
    {
      groups: ["b", "none", "aab"],
      wanted: "no",
      rows: ["no", "yes"],
      tests: ["jno", "jno", "c2d2fcizno", "ak3bkd3fagxhyes", "d4fbhno"],
      lists: ["a2bt2c22", "c52", "c00"],
    },
  ),
  "a tagged union after a test for another tag": admitted(
    `type Shape = { kind: "a"; x: string } | { kind: "b"; y: string } | { kind: "c"; z: string };
    function name(u?: Shape) {
      if (u?.kind === "a" || u?.kind === "b") return "ab";
      return u ? u.z : "none";
    }
    export function probe() {
      const shapes: Shape[] = [{ kind: "a", x: "x" }, { kind: "b", y: "y" }, { kind: "c", z: "z" }];
      return [name(undefined), ...shapes.map((shape) => name(shape))].join();
    }`,
    "none,ab,ab,z",
  ),
  "a generic helper with && and ||": admitted(
    `function or<T>(a: T, b: T): T { return a || b; }
    function and<T>(a: T, b: T): T { return a && b; }
    export function probe() {
      return [or("", "x"), String(or(0, 2)), String(or(false, true)), and("", "x"), String(and(3, 2)), String(and(true, false))];
    }`,
    ["x", "2", "true", "", "2", "false"],
  ),
  "a tuple in a record": admitted(
    `type Pair = [{ kind: "a"; x: string } | { kind: "b"; y: string }, string | undefined];
    function read(t: Pair) {
      const first = t[0].kind === "a" ? t[0].x : t[0].y;
      return t[1] ? first + t[1] : first;
    }
    export function probe() {
      return [read([{ kind: "a", x: "x" }, "z"]), read([{ kind: "b", y: "y" }, undefined])];
    }`,
    ["xz", "y"],
  ),
  "every match with its groups": expression(
    '[...value.matchAll(/([a-z])(\\d)?/g)].map((m) => `${m[1]}${m[2] ?? "-"}${m.index}`)',
    ["a10", "b-2"],
    'const value = "a1b";',
  ),
  "split by a regular expression": expression(
    "[value.split(/, */), value.split(/, */, 2), value.split(/(,) */)]",
    [["a", "b", "c"], ["a", "b"], ["a", ",", "b", ",", "c"]],
    'const value = "a, b,c";',
  ),
  "a named regular expression": expression(
    '({ found: word.test("ab"), text: "ab cd".replaceAll(words, "x"), at: "ab cd".search(word) })',
    { found: true, text: "x x", at: 0 },
    "const word = /[a-z]+/; const words = /[a-z]+/g;",
  ),
  "a named regular expression with a position": rejected(
    'function probe() { const words = /a/g; return words.test("a"); }',
  ),
  "a computed group number": rejected(
    'function probe(n: number) { return "a".match(/(a)/)?.[n]; }',
  ),
  "power operator": expression("[2 ** 10, 2 ** -1]", [1024, 0.5]),
  "bigint arithmetic": expression(
    "[2n ** 40n + 3n - 1n, 7n * 5n / 2n, -7n % 4n, 1n << 3n, -16n >> 2n, -value]",
    [1099511627778n, 17n, -3n, 8n, -4n, -5n],
    "const value = 5n;",
  ),
  "numbers from text": expression(
    '({ int: Number.parseInt("12px", 10), float: Number.parseFloat("2.5em"), hex: (255).toString(16) })',
    { int: 12, float: 2.5, hex: "ff" },
  ),
  "a call without the last arguments": admitted(
    `type Note = { text: string; at?: number };
    function pad(text: string, width = 3, fill?: string): string { return text + (fill ?? "-").repeat(width); }
    const cut = (text: string, end: number = text.length, last: string | null = "!") => text.slice(0, end) + (last === null ? "?" : last);
    function note(text: string, { at = 7 }: Note = { text: "", at: 8 }, kind: "a" | "b" = "a"): string { return text + String(at) + kind; }
    function first(list: string[], other = list[0] ?? "none", twice = other + other): string { return twice; }
    export function probe() {
      const width: number | undefined = [4, undefined].find((n) => n === undefined);
      return [
        pad("a"), pad("b", 1), pad("c", undefined, "."), pad("d", 2, undefined), pad("e", width), pad(pad("f", 1), 1),
        cut("text"), cut("text", 2), cut("text", undefined, null), cut("text", 1, "."),
        note("n"), note("n", { text: "t" }), note("n", { text: "t", at: 1 }, "b"), note("n", undefined, "b"),
        first([]), first(["x"]), first(["x"], "y"), first(["x"], undefined, "z"),
      ];
    }`,
    [
      "a---",
      "b-",
      "c...",
      "d--",
      "e---",
      "f--",
      "text!",
      "te!",
      "text?",
      "t.",
      "n8a",
      "n7a",
      "n1b",
      "n8b",
      "nonenone",
      "xx",
      "yy",
      "z",
    ],
  ),
  "an argument without the optional fields": admitted(
    `type Item = { name?: string; size: number; tags?: string[] };
    type Shape = { kind: "dot"; label?: string } | { kind: "line"; from: Item; to?: Item };
    function describe({ name, size }: Item) { return (name ?? "none") + String(size); }
    function both(first: Item, second: Item | null, last?: Item) {
      return describe(first) + (second ? describe(second) : "-") + (last?.name ?? "+");
    }
    function draw(shape: Shape) {
      if (shape.kind === "dot") return "dot " + (shape.label ?? "none");
      return describe(shape.from) + (shape.to ? describe(shape.to) : "open");
    }
    function pair([left, right]: [string | undefined, Item]) { return (left ?? "-") + describe(right); }
    export function probe() {
      const bare = { size: 2 }, more = { size: 3, color: "red" };
      return [
        describe({ size: 1 }), describe(bare), describe(more), describe({ name: "a", size: 4 }),
        both(bare, null), both({ size: 1 }, bare, { size: 5 }), both(bare, { name: "b", size: 6 }, { name: "c", size: 7 }),
        draw({ kind: "dot" }), draw({ kind: "line", from: bare }), draw({ kind: "line", from: { size: 8 }, to: bare }),
        pair([undefined, { size: 9 }]), pair(["x", bare]),
        ...[bare, { size: 10 }].map(describe), ...[1, 2].map((size) => describe(size > 1 ? { size } : { name: "d", size })),
      ];
    }`,
    [
      "none1",
      "none2",
      "none3",
      "a4",
      "none2-+",
      "none1none2+",
      "none2b6c",
      "dot none",
      "none2open",
      "none8none2",
      "-none9",
      "xnone2",
      "none2",
      "none10",
      "d1",
      "none2",
    ],
  ),
  "an optional field through a choice, a list and a second function": admitted(
    `type Item = { size: number; name?: string };
    const named = (item: Item) => item.name ?? "none";
    const again = (item: { size: number }) => named(item);
    const either = (item?: Item) => { const plain = { size: 0 }; return item ?? plain; };
    const or = (item?: Item) => { const plain = { size: 0 }; return item || plain; };
    const chosen = (item: Item, first: boolean) => { const plain = { size: 0 }; return first ? item : plain; };
    function early(item: Item, first: boolean) { const plain = { size: 0 }; if (first) return item; return plain; }
    export function probe() {
      const item: Item = { size: 1, name: "a" }, plain = { size: 2 }, list = [plain, item, plain];
      const typed: Item[] = [item, plain];
      return [
        named(either(item)), named(either()), named(or(item)), named(or()),
        named(chosen(item, true)), named(chosen(item, false)), named(early(item, true)), named(early(item, false)),
        list.map(named).join(), again(item), again({ size: 3 }), again(plain),
        [undefined, item].map((one: Item = { size: 4 }) => named(one) + String(one.size)).join(),
        typed.map(({ name = "x", size }) => name + String(size)).join(),
        [plain.size > 2 ? 1 : undefined, 5].map((n = 9) => n).join(),
      ];
    }`,
    [
      "a",
      "none",
      "a",
      "none",
      "a",
      "none",
      "a",
      "none",
      "none,a,none",
      "a",
      "none",
      "none",
      "none4,a1",
      "a1,x2",
      "9,5",
    ],
  ),
  "a record keeps the fields that its type leaves out": admitted(
    `type Item = { size: number; name?: string };
    const named = (item: Item) => item.name ?? "none";
    const mark = (item: { size: number }) => ({ ...item, done: true });
    const same = (item: { size: number }) => item;
    const first = (item: Item = { size: 0 }) => named(item);
    const other = (item?: Item) => named(item ?? { size: 0 });
    const others = (item: { size: number; done?: boolean }) => { const { done, ...rest } = item; return { done, ...rest }; };
    export function probe() {
      const item: Item = { size: 1, name: "a" }, wide = { size: 2, name: "b", color: "red" };
      const copy: { size: number } = { ...item };
      const list = [{ size: 3 }, { ...item, size: 4 }];
      return [
        named(mark(item)), named(mark({ size: 5 })), named(same(item)), named(copy),
        first(wide), first([wide].find((one) => one.size > 2)), other(wide), other(),
        named(others(item)), list.map(named).join(), [item].map((one: { size: number }) => named(one)).join(),
      ];
    }`,
    ["a", "none", "a", "a", "b", "none", "b", "none", "a", "none,a", "a"],
  ),
  "the default of a field is a text": admitted(
    `const kind = (n: number, options = { mode: n > 1 ? "many" : "one" }) => options.mode;
    export function probe() { return [kind(1), kind(2), kind(2, { mode: "none" })]; }`,
    ["one", "many", "none"],
  ),
  "a call without a needed argument": rejected(
    "function pad(text: string, width = 3): string { return text.repeat(width); } export function probe() { return pad(); }",
  ),
  "nested calls of one helper": admitted(
    `function twice(n: number) { return n * 2; }
    export function probe() { return twice(twice(twice(1)) + twice(1)); }`,
    12,
  ),
  "functions that end with a change": admitted(
    `const add = (list: number[], n: number) => list.push(n);
    const note = (seen: Set<number>, n: number) => seen.add(n);
    const both = (list: number[], seen: Set<number>, n: number) => {
      note(seen, n);
      return add(list, n);
    };
    export function probe() {
      const list = [3], seen = new Set<number>();
      const length = both(list, seen, 4);
      both(list, seen, 4);
      return { length, list, seen: seen.size };
    }`,
    { length: 2, list: [3, 4, 4], seen: 1 },
  ),
  "array index": expression(
    "[value[1] ?? 0, value[5] ?? 0]",
    [4, 0],
    "const value = [3, 4]; ",
  ),
  "array index assignment": admitted(
    "export function probe() { const value = [3, 4]; value[1] = 5; return value; }",
    [3, 5],
  ),
  "two names of one array": admitted(
    `function drop(list: number[]) { list.pop(); list[0] = 5; }
    export function probe() {
      const list = [3, 1, 2], same = list, copy = [...list], held = { list, other: [list] };
      same.push(4);
      if (list.length > 3) same.sort((a, b) => b - a);
      for (const inner of held.other) inner.unshift(copy.length);
      drop(held.list);
      copy[0] = 9;
      return { list, same, copy, held: held.list, taken: list.splice(1, 1) };
    }`,
    {
      list: [5, 3, 2],
      same: [5, 3, 2],
      copy: [9, 1, 2],
      held: [5, 3, 2],
      taken: [4],
    },
  ),
  "an array of the state and one of an event": stepped(
    `
      import { type Default, handler, pattern, type PatternState } from "@commonfabric/pattern-language";
      interface State { stored: Default<number[], []>; seen: Default<number[], []> }
      const set = handler<{ list: number[] }, State>(({ list }, state) => { state.stored = list; });
      const change = handler<{ list: number[] }, State>(({ list }, state) => {
        const sent = list.slice(), stored = state.stored.slice(), kept = [...stored];
        state.stored = kept;
        sent.pop();
        stored.reverse();
        kept.push(100);
        state.seen = [...list, ...sent, ...state.stored, ...stored];
      });
      export default pattern((state: PatternState<State>) => ({
        stored: state.stored, seen: state.seen, set: set(state), change: change(state),
      }));
    `,
    "ada.sends(app.set, { list: [1, 2] }), ada.sends(app.change, { list: [7, 8] }), ada.sees(app.stored, [1, 2]), " +
      "ada.sees(app.seen, [7, 8, 7, 1, 2, 2, 1])",
  ),
  "array destructuring": expression(
    "[first ?? 0, rest.length]",
    [3, 2],
    "const value = [3, 4, 5]; const [first, ...rest] = value;",
  ),
  "spread arguments": expression(
    "Math.max(...value)",
    5,
    "const value = [3, 5, 4];",
  ),
  "record spread": expression(
    "{ ...value, n: 3 }",
    { n: 3, text: "a" },
    'const value = { n: 2, text: "a" };',
  ),
  "rest of a record": expression(
    "[String(n), rest.text]",
    ["2", "a"],
    'const value = { n: 2, text: "a" }; const { n, ...rest } = value;',
  ),
  "map and set iteration": expression(
    "({ entries: [...map], members: [...set] })",
    { entries: [["b", 1], ["a", 2]], members: [4, 3] },
    'const map = new Map<string, number>(); map.set("b", 1); map.set("a", 2); const set = new Set<number>([4, 3]);',
  ),
  "a Map made from entries": expression(
    'map.get("a") ?? 0',
    2,
    'const map = new Map<string, number>([["b", 1], ["a", 2]]);',
  ),
  "constant RegExp construction": expression(
    'new RegExp("a", "i").test("A")',
    true,
  ),
  "dynamic RegExp construction": rejected(
    "function probe(text: string) { return new RegExp(text); }",
  ),
  "regexp backreference": rejected(
    String.raw`function probe() { return /(a)\1/.test("aa"); }`,
  ),
  "regexp lookbehind": rejected(
    'function probe() { return /(?<=a)b/.test("ab"); }',
  ),
  "bulk collection rewrites": rejected(
    `import { handler, type Collection } from "${authoring}";
    handler<void, { rows: Collection<{ n: number }> }>((_, { rows }) => { rows.reverse(); });`,
  ),
  "collection row field assignment": stepped(
    `import { handler, pattern, type Collection, type PatternState } from "${authoring}";
    interface Row { n: number }
    interface State { rows: Collection<Row> }
    const add = handler<number, State>((n, state) => { state.rows.push({ n }); });
    const edit = handler<number, State>((value, state) => { const row = state.rows.at(0); if (row) row.n = value; });
    export default pattern((state: PatternState<State>) => ({ values: state.rows.map((row) => row.n), add: add(state), edit: edit(state) }));`,
    `ada.sends(app.add, 2), ada.sends(app.add, 3), ada.sends(app.edit, 7), ada.sees(app.values, [7, 3])`,
    { inputs: "{ rows: [] }" },
  ),
  "a patch of the state and of a row": stepped(
    `import { type Collection, type Default, handler, pattern, type PatternState } from "${authoring}";
    interface Row { a: string; b: string; note?: string }
    interface State { rows: Collection<Row>; edits: Default<number, 0>; last: Default<string, ""> }
    const add = handler<{ a: string; b: string }, State>((row, state) => { state.rows.push(row); });
    const swap = handler<void, State>((_, state) => {
      const row = state.rows.at(0);
      if (row) Object.assign(row, { a: row.b, b: row.a });
    });
    const edit = handler<{ a?: string; note?: string }, State>((patch, state) => {
      const row = state.rows.at(0);
      if (row) Object.assign(row, { b: "kept", ...patch });
      Object.assign(state, { edits: state.edits + 1, last: patch.note ?? "none" });
    });
    const clear = handler<void, State>((_, state) => {
      const row = state.rows.at(0);
      if (row) Object.assign(row, { note: undefined });
    });
    export default pattern((state: PatternState<State>) => ({
      rows: state.rows.map((row) => row.a + row.b + (row.note ?? "-")),
      edits: state.edits, last: state.last,
      add: add(state), swap: swap(state), edit: edit(state), clear: clear(state),
    }));`,
    `ada.sends(app.add, { a: "1", b: "2" }), ada.sends(app.swap, undefined), ada.sees(app.rows, ["21-"]),
    ada.sends(app.edit, { note: "n" }), ada.sees(app.rows, ["2keptn"]), ada.sees(app.last, "n"),
    ada.sends(app.edit, { a: "x" }), ada.sees(app.rows, ["xkeptn"]), ada.sees(app.last, "none"),
    ada.sends(app.clear, undefined), ada.sees(app.rows, ["xkept-"]), ada.sees(app.edits, 2)`,
    { inputs: "{ rows: [] }" },
  ),
  "unknown array method": rejected(
    "function probe() { return [1, 2].missing(); }",
  ),
  "untyped array element": rejected(
    "function probe(values: any[]) { return values.join(); }",
  ),
  "array length assignment": rejected(
    "function probe() { const values = [1, 2]; values.length = 1; return values; }",
  ),
  "number bitwise operator": rejected("function probe() { return 4 & 2; }"),
  "parseInt without radix": rejected(
    'function probe() { return Number.parseInt("10"); }',
  ),
  "bigint narrowing needs 64 bits": rejected(
    "function probe() { return BigInt.asIntN(63, 4n); }",
  ),
  "dynamic flatten depth": rejected(
    "function probe(depth: number) { return [[2]].flat(depth); }",
  ),
  "untyped JSON boundary": rejected(
    'function probe() { return JSON.parse("2"); }',
  ),
  "malformed typed JSON boundary": stepped(
    `import { handler, pattern, type PatternState } from "${authoring}";
    type State = { count: number };
    const decode = handler<string, State>((raw, state) => {
      const decoded: { count: number } = JSON.parse(raw);
      state.count = decoded.count;
    });
    export default pattern((state: PatternState<State>) => ({ count: state.count, decode: decode(state) }));`,
    `ada.sends(app.decode, '{"count":4}'), ada.sees(app.count, 4),
    ada.sends(app.decode, '{"count":"wrong"}').refused("handler"), ada.sees(app.count, 4)`,
    { inputs: "{ count: 1 }" },
  ),
  "JSON replacer": rejected(
    "function probe() { return JSON.stringify(2, []); }",
  ),
  "stored Map": rejected(
    `import { pattern } from "${authoring}"; export default pattern<{ data: Map<string, number> }>(() => ({}));`,
  ),
  "stored Set": rejected(
    `import { pattern } from "${authoring}"; export default pattern<{ data: Set<number> }>(() => ({}));`,
  ),
  "escaping Map": rejected(
    `import { pattern } from "${authoring}"; export default pattern<{}>(() => ({ data: new Map<string, number>() }));`,
  ),
  "escaping Set": rejected(
    `import { pattern } from "${authoring}"; export default pattern<{}>(() => ({ data: new Set<number>() }));`,
  ),
  "stored bytes": typed(
    `import { pattern } from "${authoring}"; export const probe = pattern<{ bytes: Uint8Array }, { bytes: Uint8Array }>((input) => ({ bytes: input.bytes }));`,
  ),
  "context time": stepped(
    `import { handler, pattern, type PatternState } from "${authoring}";
    type State = { day: number; time: number };
    const mark = handler<void, State>((_, state, context) => { state.day = context.utcDay; state.time = context.time; });
    export default pattern((state: PatternState<State>) => ({ whole: state.day === Math.floor(state.time / 86400), day: state.day, mark: mark(state) }));`,
    `ada.sends(app.mark, undefined), ada.sees(app.whole, true), wait({ days: 1 }), ada.sends(app.mark, undefined), ada.sees(app.whole, true)`,
    { inputs: "{ day: 0, time: 1 }" },
  ),
  "host clock": rejected("function probe() { return new Date(); }"),
};
