/** Standard-library member fixtures and independent declaration coverage. */

import ts from "typescript";

import {
  admitted,
  expression,
  type FixtureCase,
  rejected,
  rejectedByLowering,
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
    "((n) => { total.sum += n; }); return total.sum;",
    6,
    "const value = [3, 1, 2]; const total = { sum: 0 };",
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
        "((n) => { total.sum += n; }); return total.sum;",
        6,
        "const value: readonly number[] = [3, 1, 2]; const total = { sum: 0 };",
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
    accepted: { asIntN: ["(64, 2n ** 63n - 1n)", 9223372036854775807n] },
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
    accepted: { exec: ['("xab")', ["ab", "b"]], test: ['("xba")', false] },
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
    setup: 'const value = new Map<string, number>([["x", 2]]);',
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
  if (member === "exec" || member === "match") {
    return expression(`[...(${read} ?? [])]`, result, setup);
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
  return rejected(
    `function probe(value: ${surface.type}) { return ${read}; }`,
    read === "Math.random" || read === "Date.now" ? "LANG-47" : "PLAN-63",
    member.startsWith("[") ? member.slice(1, -1) : read,
  );
}

/** One admitted or rejected standard-library member. */
export interface StdlibCase {
  readonly owner: string;
  readonly member: string;
  readonly test: FixtureCase;
}

type CollectionRow = { n: number };

const collectionMutations = {
  push: ["rows.push({ n: 4 })", [1, 2, 3, 4], 4],
  remove: ["rows.remove(rows[1])", [1, 3], undefined],
  insertBefore: [
    "rows.insertBefore({ n: 4 }, rows[1])",
    [1, 4, 2, 3],
    undefined,
  ],
  insertAfter: ["rows.insertAfter({ n: 4 }, rows[1])", [1, 2, 4, 3], undefined],
  moveBefore: ["rows.moveBefore(rows[2], rows[0])", [3, 1, 2], undefined],
  moveAfter: ["rows.moveAfter(rows[0], rows[2])", [2, 3, 1], undefined],
} as const;

/** Supplies fresh rows with the collection's identity-based edits. */
function fixtureCollection(): CollectionRow[] {
  const rows = [{ n: 1 }, { n: 2 }, { n: 3 }];
  const indexOf = (row: CollectionRow) => {
    const index = rows.indexOf(row);
    if (index === -1) throw new Error("Expected a row from this collection");
    return index;
  };
  const remove = (row: CollectionRow) => {
    rows.splice(indexOf(row), 1);
  };
  const insert = (
    row: CollectionRow,
    anchor: CollectionRow,
    offset: number,
  ) => {
    rows.splice(indexOf(anchor) + offset, 0, row);
  };
  return Object.assign(rows, {
    remove,
    insertBefore: (row: CollectionRow, anchor: CollectionRow) =>
      insert(row, anchor, 0),
    insertAfter: (row: CollectionRow, anchor: CollectionRow) =>
      insert(row, anchor, 1),
    moveBefore: (row: CollectionRow, anchor: CollectionRow) => {
      remove(row);
      insert(row, anchor, 0);
    },
    moveAfter: (row: CollectionRow, anchor: CollectionRow) => {
      remove(row);
      insert(row, anchor, 1);
    },
  });
}

/** Observes each authored collection mutation from a bound handler. */
function collectionMutation(
  [call, values, length]:
    (typeof collectionMutations)[keyof typeof collectionMutations],
): FixtureCase {
  const mutation = length === undefined
    ? `${call};`
    : `state.length = ${call};`;
  return admitted(
    `
      import { handler, pattern, type Collection } from "@commonfabric/pattern-language";
      type State = { rows: Collection<{ n: number }>; length?: number };
      const edit = handler<void, State>((_, state) => {
        const rows = state.rows;
        ${mutation}
      });
      export const probe = pattern<State>((state) => ({
        values: state.rows.map((row) => row.n), length: state.length, edit: edit(state),
      }));
    `,
    { values, length },
    {
      requiredSections: ["relations", "handlers"],
      probes: [{
        name: "probe",
        inputs: () => ({ args: [{ rows: fixtureCollection() }] }),
        observe: ({ probe }, state) => {
          if (typeof probe !== "function") {
            throw new Error("Missing collection pattern");
          }
          probe(state).edit();
          const { values, length } = probe(state);
          return { values, length };
        },
      }],
    },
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
    '[Number("2.5"), BigInt("4"), String(7n), Boolean(0)]',
    [2.5, 4n, "7", false],
  ),
  "string iteration and UTF-16 indexing": expression(
    '[value.length, value[1], [...value], value < "🍎"]',
    [3, "\udf4e", ["🍎", "x"], false],
    'const value = "🍎x";',
  ),
  "code point order": expression('["𐀀" > "\ue000", ["𐀀", "\ue000"].sort()]', [
    true,
    ["\ue000", "𐀀"],
  ]),
  "map and set iteration": expression(
    "[...map, ...set]",
    [["b", 1], ["a", 2], 4, 3],
    'const map = new Map<string, number>([["b", 1], ["a", 2]]); const set = new Set<number>([4, 3]);',
  ),
  "constant RegExp construction": expression(
    'new RegExp("a", "i").test("A")',
    true,
  ),
  "dynamic RegExp construction": rejected(
    "function probe(text: string) { return new RegExp(text); }",
    "LANG-70",
    "new RegExp(text)",
  ),
  "regexp backreference": rejected(
    String.raw`function probe() { return /(a)\1/.test("aa"); }`,
    "CORE-88",
    String.raw`/(a)\1/`,
  ),
  "regexp lookbehind": rejected(
    'function probe() { return /(?<=a)b/.test("ab"); }',
    "CORE-88",
    "/(?<=a)b/",
  ),
  "bulk collection rewrites": rejected(
    `import { handler, type Collection } from "${authoring}";
    handler<void, { rows: Collection<{ n: number }> }>((_, { rows }) => { rows.reverse(); });`,
    "LANG-37",
    "rows.reverse()",
  ),
  "collection row field assignment": admitted(
    `import { handler, pattern, type Collection } from "${authoring}";
    type State = { rows: Collection<{ n: number }> };
    const edit = handler<number, State>((value, { rows }) => { rows[0].n = value; });
    export const probe = pattern<State>((state) => ({ n: state.rows[0].n, edit: edit(state) }));`,
    7,
    {
      requiredSections: ["relations", "handlers"],
      probes: [{
        name: "probe",
        inputs: () => ({ args: [{ rows: fixtureCollection() }] }),
        observe: ({ probe }, state) => {
          if (typeof probe !== "function") {
            throw new Error("Missing collection pattern");
          }
          probe(state).edit(7);
          return probe(state).n;
        },
      }],
    },
  ),
  "unknown array method": rejected(
    "function probe() { return [1, 2].missing(); }",
    "LANG-70",
    "[1, 2].missing",
  ),
  "untyped array element": rejected(
    "function probe(values: any[]) { return values.join(); }",
    "LANG-69",
    "any",
  ),
  "array length assignment": rejectedByLowering(
    "function probe() { const values = [1, 2]; values.length = 1; return values; }",
    "BinaryExpression",
    "values.length = 1",
  ),
  "number bitwise operator": rejected(
    "function probe() { return 4 & 2; }",
    "LANG-68",
    "&",
  ),
  "parseInt without radix": rejected(
    'function probe() { return Number.parseInt("10"); }',
    "LANG-68",
    'Number.parseInt("10")',
  ),
  "bigint narrowing needs 64 bits": rejected(
    "function probe() { return BigInt.asIntN(63, 4n); }",
    "LANG-67",
    "BigInt.asIntN(63, 4n)",
  ),
  "dynamic flatten depth": rejected(
    "function probe(depth: number) { return [[2]].flat(depth); }",
    "LANG-70",
    "depth",
    {},
    { offset: 50 },
  ),
  "untyped JSON boundary": rejected(
    'function probe() { return JSON.parse("2"); }',
    "LANG-21",
    'JSON.parse("2")',
  ),
  "malformed typed JSON boundary": admitted(
    `export function probe(raw: string) {
      const decoded: { count: number } = JSON.parse(raw);
      return { count: decoded.count };
    }`,
    { fault: "decode" },
    {
      probes: [{
        name: "probe",
        inputs: () => ({ args: ['{"count":"wrong"}'] }),
        observe: ({ probe }, raw) => {
          if (typeof probe !== "function") {
            throw new Error("Missing JSON probe");
          }
          try {
            return probe(raw);
          } catch (error) {
            if (error instanceof TypeError) return { fault: "decode" };
            throw error;
          }
        },
      }],
    },
  ),
  "JSON replacer": rejected(
    "function probe() { return JSON.stringify(2, []); }",
    "LANG-21",
    "JSON.stringify(2, [])",
  ),
  "stored Map": rejected(
    `import { pattern } from "${authoring}"; export default pattern<{ data: Map<string, number> }>(() => ({}));`,
    "LANG-9",
    "Map<string, number>",
  ),
  "stored Set": rejected(
    `import { pattern } from "${authoring}"; export default pattern<{ data: Set<number> }>(() => ({}));`,
    "LANG-9",
    "Set<number>",
  ),
  "escaping Map": rejected(
    `import { pattern } from "${authoring}"; export default pattern<{}>(() => ({ data: new Map<string, number>() }));`,
    "LANG-9",
    "new Map<string, number>()",
  ),
  "escaping Set": rejected(
    `import { pattern } from "${authoring}"; export default pattern<{}>(() => ({ data: new Set<number>() }));`,
    "LANG-9",
    "new Set<number>()",
  ),
  "stored bytes": admitted(
    `import { pattern } from "${authoring}"; export const probe = pattern<{ bytes: Uint8Array }, { bytes: Uint8Array }>((input) => ({ bytes: input.bytes }));`,
    { bytes: Uint8Array.of(0, 255) },
    {
      probes: [{
        name: "probe",
        inputs: () => ({ args: [{ bytes: Uint8Array.of(0, 255) }] }),
      }],
    },
  ),
  "context time": admitted(
    `import { pattern } from "${authoring}"; export const probe = pattern<{}, { day: number }>((_, context) => ({ day: context.utcDay }));`,
    { day: 12 },
    {
      probes: [{
        name: "probe",
        inputs: () => ({ args: [{}, { utcDay: 12 }] }),
      }],
    },
  ),
  "host clock": rejected(
    "function probe() { return new Date(); }",
    "LANG-47",
    "new Date()",
  ),
};
