/** Generates the compiled-row operation library's reference vectors. */

import { isObjectNotArray } from "@commonfabric/js-values/types";
import { nearest, searchText, toVector } from "@commonfabric/pattern-language";
import { tokenizeForTestingOnly } from "@commonfabric/pattern-language/for-testing-only";
import { utf8Compare } from "@commonfabric/text/utf8";
import * as uses from "../workloads/tests/dates/uses.ts";

const directory = new URL("./vectors/", import.meta.url);

type Case = { operation: string; inputs: unknown; output: unknown };
type Family = Record<string, Case[]>;
const vectors: Family = {};

function add(
  family: string,
  operation: string,
  inputs: unknown,
  evaluate: () => unknown,
): void {
  (vectors[family] ??= []).push({ operation, inputs, output: evaluate() });
}

function fault(evaluate: () => unknown, expected: string): unknown {
  try {
    evaluate();
  } catch (error) {
    if (!(error instanceof Error) || error.name !== expected) throw error;
    return { fault: error.name };
  }
  throw new Error(`Expected a ${expected} fault while generating a vector`);
}

function operators(
  family: string,
  inputs: readonly unknown[],
  operations: Record<string, () => unknown>,
): void {
  for (const [name, operation] of Object.entries(operations)) {
    add(family, name, inputs, operation);
  }
}

const stringSamples = ["", "A𝄞\ud800Z", "\u00a0 Café\u0301  ", "ßΣσK"];
for (const value of stringSamples) {
  for (const index of [-2, 0, 1, 2, 3, 8]) {
    operators("string", [value, index], {
      index: () => value[index],
      at: () => value.at(index),
      charAt: () => value.charAt(index),
      charCodeAt: () => value.charCodeAt(index),
      codePointAt: () => value.codePointAt(index),
    });
    operators("string", [value, index, 3], {
      slice: () => value.slice(index, 3),
      substring: () => value.substring(index, 3),
    });
  }
  const suffix = "a";
  operators("string", [value], {
    length: () => value.length,
    trim: () => value.trim(),
    trimStart: () => value.trimStart(),
    trimEnd: () => value.trimEnd(),
    toLowerCase: () => value.toLowerCase(),
    toUpperCase: () => value.toUpperCase(),
    "code-point iteration": () => [...value],
  });
  operators("string", [value, suffix], {
    indexOf: () => value.indexOf(suffix),
    lastIndexOf: () => value.lastIndexOf(suffix),
    includes: () => value.includes(suffix),
    startsWith: () => value.startsWith(suffix),
    endsWith: () => value.endsWith(suffix),
    concat: () => value.concat(suffix),
    "+": () => value + suffix,
    "template literal": () => `${value}${suffix}`,
    split: () => value.split(suffix),
  });
  operators("string", [value, 9, "🔆"], {
    padStart: () => value.padStart(9, "🔆"),
    padEnd: () => value.padEnd(9, "🔆"),
  });
  add("string", "replace", [value, "a", "X"], () => value.replace("a", "X"));
  add(
    "string",
    "replaceAll",
    [value, "a", "X"],
    () => value.replaceAll("a", "X"),
  );
  add("string", "repeat", [value, 2], () => value.repeat(2));
  add("string", "normalize", [value, "NFD"], () => value.normalize("NFD"));
}
add(
  "string",
  "repeat",
  ["a", -1],
  () => fault(() => "a".repeat(-1), "RangeError"),
);
for (
  const pair of [
    ["\ue000", "𝄞"],
    ["\uffff", "𐀀"],
    ["\udfff", "\ue000"],
    ["\ud800", "\ufffd"],
    ["a", "a"],
    [
      "ac",
      "ab",
    ],
  ]
) {
  const [left, right] = pair;
  operators("string", pair, {
    compare: () => Math.sign(utf8Compare(left, right)),
    "<": () => utf8Compare(left, right) < 0,
    ">": () => utf8Compare(left, right) > 0,
    sort: () => [...pair].sort(utf8Compare),
  });
}

for (const form of ["NFC", "NFD", "NFKC", "NFKD"] as const) {
  const value = "ÅA\u0315\u0300\ud800ﬃ𝄞";
  add("string", "normalize", [value, form], () => value.normalize(form));
}
add(
  "string",
  "sort",
  ["𝄞", "\uffff", "\ud800", "\ue000", "\udfff", "", "a", "a\u0000"],
  () =>
    ["𝄞", "\uffff", "\ud800", "\ue000", "\udfff", "", "a", "a\u0000"]
      .sort(utf8Compare),
);

for (
  const [source, flags, input] of [
    ["^(?<letter>[a-z])(.?)$", "iu", "A𝄞"],
    ["[a-z]+?", "g", "one TWO"],
    ["^.$", "msu", "a\n𝄞\nb"],
    ["\\bcat\\b", "", "scatter cat"],
    ["(ab|a)b", "", "ab"],
    ["^x", "", "ax"],
    ["[\\w\\d]{2,4}?", "giu", "K3 abcd"],
    ["[\\S]\\s+\\x78", "", "f x"],
    ["\\uD834\\uDD1E|\\u{1F600}", "gu", "x𝄞😀"],
    ["[\\p{ASCII_Hex_Digit}\\P{ASCII}]+", "gu", "xAß𝄞!"],
    ["(?:)", "gu", "𝄞"],
    ["(?:ab){1,2}?", "g", "abab"],
    ["((a)|(b))+", "g", "ab"],
    ["a", "", "a\ud800bc"],
  ]
) {
  const expression = () => new RegExp(source, flags);
  const matches = (match: RegExpMatchArray | null) =>
    match && {
      match: [...match],
      index: match.index,
      // The library leaves this out, since its caller has the text.
      input: undefined,
      groups: match.groups,
    };
  operators("regexp", [source, flags, input], {
    test: () => expression().test(input),
    exec: () => matches(expression().exec(input)),
    match: () => {
      const match = input.match(expression());
      return flags.includes("g") ? match : matches(match);
    },
    search: () => input.search(expression()),
    split: () => input.split(expression()),
  });
  add(
    "regexp",
    "replace",
    [source, flags, input, "<$&>"],
    () => input.replace(expression(), "<$&>"),
  );
  if (flags.includes("g")) {
    add(
      "regexp",
      "replaceAll",
      [source, flags, input, "<$&>"],
      () => input.replaceAll(expression(), "<$&>"),
    );
    add(
      "regexp",
      "matchAll",
      [source, flags, input],
      () => [...input.matchAll(expression())].map(matches),
    );
  }
}

for (
  const [source, input, limit] of [
    [",", "a,b,c", 0],
    [",", "a,b,c", 1],
    ["(,)(b)", "a,bc", 2],
    [",", "a,b,c", 10],
    [",", "a,b,c", undefined],
    [",", "a,b,c", 2.9],
    [",", "a,b,c", 2 ** 32 + 1],
    [",", "a,b,c", NaN],
  ] as const
) {
  add(
    "regexp",
    "split",
    [source, "", input, limit],
    () => input.split(new RegExp(source), limit),
  );
}

const callbackSource = "𝄞a";
add(
  "string",
  "replace callback",
  [callbackSource, "a"],
  () => callbackSource.replace("a", (match, index) => `$${index}:${match}`),
);
add(
  "regexp",
  "replacement callback",
  ["(?<digit>[0-9])", "g", "𝄞2_3"],
  () =>
    "𝄞2_3".replace(
      /(?<digit>[0-9])/g,
      (_match, digit, index) => `$${index}:${digit}`,
    ),
);

const negativeZero = -0;
for (
  const n of [
    -0,
    +0,
    NaN,
    -Infinity,
    Infinity,
    -1.5,
    Number.MIN_VALUE,
    Number.MAX_SAFE_INTEGER,
    Number.MAX_SAFE_INTEGER + 1,
  ]
) {
  operators("number", [n], {
    "Number(x)": () => Number(n),
    isFinite: () => Number.isFinite(n),
    isInteger: () => Number.isInteger(n),
    isNaN: () => Number.isNaN(n),
    isSafeInteger: () => Number.isSafeInteger(n),
    String: () => String(n),
    unaryMinus: () => -n,
  });
  operators("number", [n, -0], {
    "+": () => n + -0,
    "-": () => n - -0,
    "*": () => n * -0,
    "/": () => n / -0,
    "%": () => n % -0,
    "<": () => n < negativeZero,
    ">": () => n > negativeZero,
    "<=": () => n <= negativeZero,
    ">=": () => n >= negativeZero,
    "===": () => n === negativeZero,
    "!==": () => n !== negativeZero,
  });
  add("number", "toFixed", [n, 3], () => n.toFixed(3));
  add("number", "toString", [n], () => n.toString());
  operators("math", [n], {
    abs: () => Math.abs(n),
    ceil: () => Math.ceil(n),
    floor: () => Math.floor(n),
    round: () => Math.round(n),
    trunc: () => Math.trunc(n),
    sign: () => Math.sign(n),
    sqrt: () => Math.sqrt(n),
  });
  operators("math", [n, -0], {
    min: () => Math.min(n, -0),
    max: () => Math.max(n, -0),
  });
}
for (
  const [value, radix] of [
    [127, 16],
    [1.25, 3],
    [2 ** 60, 3],
    [0.1, 7],
    [0.5, 6],
    [Number.MIN_VALUE, 3],
    [Number.MAX_VALUE, 36],
  ]
) {
  add("number", "toString", [value, radix], () => value.toString(radix));
}
for (
  const input of ["", " -0 ", "12.3e1tail", "0x20", "n/a", "9007199254740993"]
) {
  add("number", "Number(x)", [input], () => Number(input));
  add("number", "parseFloat", [input], () => Number.parseFloat(input));
  add("number", "parseInt", [input, 16], () => Number.parseInt(input, 16));
}

for (const value of [false, true, undefined, 2n ** 60n] as const) {
  add("number", "Number(scalar)", [value], () => Number(value));
}

const zero = 0;
const one = 1;
operators("math", [zero], {
  exp: () => Math.exp(zero),
});
operators("math", [one], {
  log: () => Math.log(one),
  log2: () => Math.log2(one),
  log10: () => Math.log10(one),
});
add("math", "pow", [NaN, zero], () => Math.pow(NaN, zero));
add("math", "hypot", [Infinity, NaN], () => Math.hypot(Infinity, NaN));
add("number", "**", [NaN, zero], () => NaN ** zero);

const signedMinimum = -(2n ** 63n);
const signedMaximum = 2n ** 63n - 1n;
function bounded(value: bigint): bigint {
  if (value < signedMinimum || value > signedMaximum) throw new RangeError();
  return value;
}
for (
  const [a, b] of [[signedMinimum, -1n], [signedMaximum, 1n], [-7n, 3n], [
    1n,
    0n,
  ]]
) {
  const binary: Record<string, () => bigint> = {
    "+": () => bounded(a + b),
    "-": () => bounded(a - b),
    "*": () => bounded(a * b),
    "/": () => bounded(a / b),
    "%": () => bounded(a % b),
  };
  const expectedFaults = a === signedMinimum
    ? ["+", "*", "/"]
    : a === signedMaximum
    ? ["+"]
    : b === 0n
    ? ["/", "%"]
    : [];
  for (const [name, evaluate] of Object.entries(binary)) {
    add(
      "bigint",
      name,
      [a, b],
      () =>
        expectedFaults.includes(name)
          ? fault(evaluate, "RangeError")
          : evaluate(),
    );
  }
  operators("bigint", [a, b], {
    "<": () => a < b,
    ">": () => a > b,
    "<=": () => a <= b,
    ">=": () => a >= b,
    "===": () => a === b,
    "!==": () => a !== b,
  });
  add("bigint", "asIntN", [64, a], () => BigInt.asIntN(64, a));
  add("bigint", "String", [a], () => String(a));
}
for (const value of ["-9223372036854775808", "9223372036854775808", "1.5"]) {
  add("bigint", "BigInt(x)", [value], () => {
    const evaluate = () => bounded(BigInt(value));
    if (value === "1.5") return fault(evaluate, "SyntaxError");
    if (value === "9223372036854775808") return fault(evaluate, "RangeError");
    return evaluate();
  });
}

for (
  const [value, expectedFault] of [
    [-0, false],
    [-(2 ** 63), false],
    [2 ** 63, true],
    [1.5, true],
    [NaN, true],
  ] as const
) {
  add("bigint", "BigInt(number)", [value], () => {
    if (!expectedFault) return bounded(BigInt(value));
    return fault(() => bounded(BigInt(value)), "RangeError");
  });
}
for (const [left, right] of [[2n, 62n], [-2n, 63n], [-7n, -2n]] as const) {
  for (
    const [op, evaluate] of [
      ["**", () => bounded(left ** right)],
      ["<<", () => bounded(left << right)],
      [">>", () => bounded(left >> right)],
    ] as const
  ) {
    add(
      "bigint",
      op,
      [left, right],
      () =>
        (op === "**" && right < 0n) || (op === "<<" && right >= 62n)
          ? fault(evaluate, "RangeError")
          : evaluate(),
    );
  }
}

for (const value of [false, true, 2n ** 60n] as const) {
  add("bigint", "BigInt(scalar)", [value], () => BigInt(value));
}

for (const left of [undefined, null, false, true, 0, "", 2, "x"]) {
  const right = "fallback";
  operators("boolean", [left], {
    "!": () => !left,
    Boolean: () => Boolean(left),
  });
  operators("boolean", [left, right], {
    "&&": () => left && right,
    "||": () => left || right,
    "??": () => left ?? right,
  });
}

const array = [3, 1, 1, 2];
operators("array", [array, 1], {
  index: () => array[1],
  at: () => array.at(1),
  includes: () => array.includes(1),
  indexOf: () => array.indexOf(1),
  lastIndexOf: () => array.lastIndexOf(1),
});
operators("array", [array], {
  literal: () => [3, 1, 1, 2],
  length: () => array.length,
  entries: () => [...array.entries()],
  keys: () => [...array.keys()],
  values: () => [...array.values()],
  spread: () => [...array],
  destructure: () => {
    const [head, ...tail] = array;
    return { head, tail };
  },
  "for of": () => {
    let sum = 0;
    for (const value of array) sum += value;
    return sum;
  },
  reverse: () => [...array].reverse(),
  toReversed: () => array.toReversed(),
  pop: () => {
    const copy = [...array];
    return { result: copy.pop(), array: copy };
  },
  shift: () => {
    const copy = [...array];
    return { result: copy.shift(), array: copy };
  },
});
operators("array", [array, "even"], {
  find: () => array.find((n) => n % 2 === 0),
  findIndex: () => array.findIndex((n) => n % 2 === 0),
  findLast: () => array.findLast((n) => n % 2 === 0),
  findLastIndex: () => array.findLastIndex((n) => n % 2 === 0),
  some: () => array.some((n) => n % 2 === 0),
  every: () => array.every((n) => n % 2 === 0),
  filter: () => array.filter((n) => n % 2 === 0),
});
operators("array", [array, "ascending numbers"], {
  sort: () => [...array].sort((a, b) => a - b),
  toSorted: () => array.toSorted((a, b) => a - b),
});
operators("array", [array, "times two"], {
  map: () => array.map((n) => n * 2),
  "Array.from": () => Array.from(array, (n) => n * 2),
});
const emptyNumbers: number[] = [];
operators("array", [emptyNumbers, "sum", 0], {
  reduce: () => emptyNumbers.reduce((a, n) => a + n, 0),
  reduceRight: () => emptyNumbers.reduceRight((a, n) => a + n, 0),
});
operators("array", [array, "sum", 0], {
  reduce: () => array.reduce((a, n) => a + n, 0),
  reduceRight: () => array.reduceRight((a, n) => a + n, 0),
  forEach: () => {
    let sum = 0;
    array.forEach((n) => sum += n);
    return sum;
  },
});
operators("array", [array, 1, 2], {
  slice: () => array.slice(1, 2),
  splice: () => {
    const copy = [...array];
    return { result: copy.splice(1, 2), array: copy };
  },
  toSpliced: () => array.toSpliced(1, 2),
  with: () => array.with(1, 2),
});
operators("array", [array, 5], {
  concat: () => array.concat(5),
  push: () => {
    const copy = [...array];
    return { result: copy.push(5), array: copy };
  },
  unshift: () => {
    const copy = [...array];
    return { result: copy.unshift(5), array: copy };
  },
  fill: () => [...array].fill(5),
});
add(
  "array",
  "flatMap",
  [array, "duplicate"],
  () => array.flatMap((n) => [n, n]),
);
add("array", "flat", [[1, [2, [3]]], 2], () => [1, [2, [3]]].flat(2));
add("array", "join", [array, "|"], () => array.join("|"));

add("array", "Array.from", ["𝄞\ud800x"], () => Array.from("𝄞\ud800x"));
add(
  "array",
  "sort default",
  [[3, 11, undefined, 2, -0]],
  () =>
    [3, 11, undefined, 2, -0].sort((left, right) =>
      utf8Compare(String(left), String(right))
    ),
);
add("array", "indexOf", [array, 1, -2], () => array.indexOf(1, -2));
add(
  "array",
  "lastIndexOf",
  [array, 1, undefined],
  () => array.lastIndexOf(1, undefined),
);
add("array", "slice", [array, -2], () => array.slice(-2));
add("array", "splice", [array, 2], () => {
  const copy = [...array];
  return { result: copy.splice(2), array: copy };
});
add(
  "array",
  "join",
  [[undefined, -0, [1, undefined]]],
  () => [undefined, -0, [1, undefined]].join(),
);
for (
  const [values, index, outOfRange] of [
    [array, array.length, true],
    [array, -1, false],
    [array, -array.length - 1, true],
    [[], 0, true],
  ] as const
) {
  const items: readonly number[] = values;
  operators("array", [values, index], {
    index: () => items[index],
    at: () => items.at(index),
  });
  add(
    "array",
    "with",
    [values, index, 5],
    () =>
      outOfRange
        ? fault(() => items.with(index, 5), "RangeError")
        : items.with(index, 5),
  );
}
for (
  const [values, needle, start] of [
    [[NaN, -0], NaN, 0],
    [[NaN, -0], 0, -1],
    [array, 1, array.length],
    [[], undefined, 0],
  ] as const
) {
  const haystack: readonly (number | undefined)[] = values;
  operators("array", [values, needle, start], {
    includes: () => haystack.includes(needle, start),
    indexOf: () => haystack.indexOf(needle, start),
    lastIndexOf: () => haystack.lastIndexOf(needle, start),
  });
}

// Use distinct row identities and existing anchors. Durable admission and
// duplicate-occurrence behavior are outside the JavaScript reference.
const initialRows = [{ id: "a", value: 10 }, { id: "b", value: 20 }, {
  id: "c",
  value: 30,
}];
const newRow = { id: "d", value: 40 };
const [firstRow, , lastRow] = initialRows;
function rowPosition(rows: typeof initialRows, row: typeof newRow): number {
  const index = rows.indexOf(row);
  if (index < 0) throw new Error("Vector fixture is missing its anchor");
  return index;
}

add("collection", "push", ["id", initialRows, newRow], () => {
  const rows = [...initialRows];
  rows.push(newRow);
  return rows;
});
add("collection", "remove", ["id", initialRows, firstRow.id], () => {
  const rows = [...initialRows];
  rows.splice(rowPosition(rows, firstRow), 1);
  return rows;
});
for (const [suffix, offset] of [["Before", 0], ["After", 1]] as const) {
  add(
    "collection",
    `insert${suffix}`,
    ["id", initialRows, newRow, lastRow.id],
    () => {
      const rows = [...initialRows];
      rows.splice(rowPosition(rows, lastRow) + offset, 0, newRow);
      return rows;
    },
  );
  add(
    "collection",
    `move${suffix}`,
    ["id", initialRows, firstRow.id, lastRow.id],
    () => {
      const rows = [...initialRows];
      rows.splice(rowPosition(rows, firstRow), 1);
      rows.splice(rowPosition(rows, lastRow) + offset, 0, firstRow);
      return rows;
    },
  );
}
add(
  "collection",
  "assign field",
  ["id", initialRows, firstRow.id, "value", 11],
  () => {
    const rows = initialRows.map((row) => ({ ...row }));
    rows[0].value = 11;
    return rows;
  },
);
const keyedRows = [{ key: "one", id: "same" }, { key: "two", id: "same" }];
add(
  "collection",
  "assign field",
  ["key", keyedRows, "two", "id", "new"],
  () => keyedRows.map((row) => row.key === "two" ? { ...row, id: "new" } : row),
);
add("collection", "push", ["key", [], keyedRows[0]], () => [keyedRows[0]]);

const record = { b: 2, a: 1 };
const ordered = (fields: Record<string, unknown>) => ({
  record: Object.entries(fields),
});
operators("record", [ordered(record)], {
  literal: () => ({ b: 2, a: 1 }),
  spread: () => ({ ...record }),
  "Object.keys": () => Object.keys(record),
  "Object.values": () => Object.values(record),
  "Object.entries": () => Object.entries(record),
});
add("record", "read", [ordered(record), "a"], () => record.a);
add("record", "destructure", [ordered(record), "a"], () => {
  const { a, ...rest } = record;
  return { value: a, rest };
});
add(
  "record",
  "Object.assign",
  [ordered(record), ordered({ a: 3 })],
  () => Object.assign({ ...record }, { a: 3 }),
);
add(
  "record",
  "Object.assign",
  [ordered(record), null, ordered({ a: 3 }), undefined],
  () => Object.assign({ ...record }, null, { a: 3 }, undefined),
);

const entries = [["b", 2], ["a", 1]] as const;
operators("map", [entries, "a"], {
  get: () => new Map(entries).get("a"),
  has: () => new Map(entries).has("a"),
  delete: () => {
    const map = new Map(entries);
    return { result: map.delete("a"), entries: [...map] };
  },
});
add("map", "set", [entries, "c", 3], () => [
  ...new Map<string, number>(entries).set("c", 3),
]);
operators("map", [entries], {
  size: () => new Map(entries).size,
  iteration: () => [...new Map(entries)],
});
const values = [2, 1, 2];
operators("set", [values], {
  size: () => new Set(values).size,
  iteration: () => [...new Set(values)],
});
operators("set", [values, 1], {
  has: () => new Set(values).has(1),
  delete: () => {
    const set = new Set(values);
    return { result: set.delete(1), values: [...set] };
  },
});
add("set", "add", [values, 3], () => [...new Set(values).add(3)]);

// A duplicate key replaces its value in place. Iteration exposes positive
// zero even when the first key was negative zero.
const numericKeys = [-0, NaN, 0, NaN];
const keyed = numericKeys.map((key, index) => [key, index] as const);
add("map", "iteration", [keyed], () => [...new Map(keyed)]);
add("set", "iteration", [numericKeys], () => [...new Set(numericKeys)]);
for (const key of [0, NaN]) {
  add("map", "get", [keyed, key], () => new Map(keyed).get(key));
  add("set", "has", [numericKeys, key], () => new Set(numericKeys).has(key));
}

add(
  "json",
  "parse number array",
  ["[0,-0,1e2]"],
  () => JSON.parse("[0,-0,1e2]"),
);
add(
  "json",
  "parse number array",
  ["[1,]"],
  () => fault(() => JSON.parse("[1,]"), "SyntaxError"),
);
add("json", "stringify", [ordered(record)], () => JSON.stringify(record));
add(
  "json",
  "stringify",
  [["\ud800", "𝄞", -0]],
  () => JSON.stringify(["\ud800", "𝄞", -0]),
);

for (
  const [source, recordType] of [
    ['{"n":-0,"nested":[true,null,{"s":"\\ud800"}],"n":2}', true],
    ['["\\ud800","𝄞",-0,1e400]', false],
    ['{"n": 1}', false],
    ["[01]", false],
    [" \t\r\n[ ] ", false],
    ["\u00a0[]", false],
    ["\ufeff[]", false],
    ['["\\"\\\\\\/\\b\\f\\n\\r\\t\\u0041\\ud834\\udd1e"]', false],
    ['["\\x41"]', false],
    ['["\\u00g0"]', false],
    ['["\n"]', false],
    ['["\u2028\u007f"]', false],
    ["['a']", false],
    ["[0.1,1E+2,1e-7,123456789012345678901234567890]", false],
    ["[1.]", false],
    ["[.5]", false],
    ["[+1]", false],
    ["[1e]", false],
    ["[-]", false],
    ["[NaN]", false],
    ["[nul]", false],
    ["[1 2]", false],
    ["[1,,2]", false],
    ["[1]]", false],
    ["[[1]", false],
    ["[] // end", false],
    ['{"b":1,"a":2,"10":3,"9":4,"b":5}', true],
    ['{"":0,"__proto__":1,"constructor":2}', true],
    ['{"a":1,}', true],
    ['{"a" 1}', true],
    ["{a:1}", true],
    ['{"a":1', true],
    ["", true],
  ] as const
) {
  add("json", "parse typed", [source, recordType], () => {
    try {
      const value = JSON.parse(source);
      const matches = recordType
        ? isObjectNotArray(value)
        : Array.isArray(value);
      return matches ? value : { fault: "SyntaxError" };
    } catch (error) {
      if (!(error instanceof SyntaxError)) throw error;
      return { fault: "SyntaxError" };
    }
  });
}
const inner = { "é": [], c: undefined };
const outer = { b: inner, 2: {}, 1: "x", a: undefined };
for (
  const [input, value] of [
    ...[
      '"\\/\b\f\n\r\t\u0000\u001f\u007f\u2028\udfff',
      [NaN, Infinity, 1e21, 1e-7, undefined, null, true],
    ].map((value) => [value, value]),
    [
      ordered({ ...outer, b: ordered(inner), 2: ordered({}) }),
      outer,
    ],
  ]
) {
  add("json", "stringify", [input], () => JSON.stringify(value));
}

for (
  const value of [
    "Straße ﬃ",
    "Café cafe\u0301",
    "漢あカ กข ກຂ កខ ကခ",
    "x𐐀\ud800y\udc00z 𝄞",
    "",
    "\u0301A",
    "\u0130σΣς",
    "й и\u0306",
    "किताब กุ้ข",
    "ب\u0651\u064e ש\u05c1\u05b8",
    "🧪ש\u0592\u0596\u0591\ud800",
    "ก๑๒ข 漢〇二",
    "α\u0345\u0301",
  ]
) {
  add("search", "tokenize", [value], () => tokenizeForTestingOnly(value));
}
const rows = [
  { id: "a", fields: ["Café", "tea"] },
  { id: "b", fields: ["cafe\u0301", "tea"] },
  { id: "c", fields: ["tea", "teapot"] },
  { id: "d", fields: ["", ""] },
];
for (
  const [query, options, documents = rows] of [
    ["", {}],
    ["c", { prefix: true }],
    ['"café"*', {}],
    ["tea cafe", { match: "any", weights: [1, 3] }],
    ["cafe tea", { match: "all" }],
    ["tea tea", { prefix: true }, [...rows, {
      id: "e",
      fields: ["teapot", ""],
    }]],
    [
      "ب\u064e\u0651",
      {},
      [
        { id: "a", fields: ["🧪ب\u0651\u064e", ""] },
        { id: "b", fields: ["ب", ""] },
      ],
    ],
  ] as const
) {
  add(
    "search",
    "searchText",
    [documents, query, options],
    () =>
      searchText<{ id: string; fields: readonly string[] }>(documents, query, {
        fields: (row) => row.fields,
        ...options,
      })
        .map(({ row, score, spans }) => ({ row: row.id, score, spans })),
  );
}
const keys = [
  [0, 0],
  [1 + 2 ** -27, 0],
  [1, 0],
  [0, 1],
  [-1, 0],
  [1, 2, 3],
  undefined,
  [1e-25, 1e-24],
];
for (
  const [metric, target] of [
    ["cosine", [1, 0]],
    ["cosine", [0, 0]],
    ["euclidean", [0, 0]],
    ["euclidean", undefined],
  ] as const
) {
  const vectors = keys.map((row) => row && toVector(row));
  add(
    "search",
    "nearest",
    [keys, target, { metric }],
    () =>
      nearest(
        vectors.map((key, row) => ({ key, row })),
        (row) => row.key,
        target && toVector(target),
        { metric },
      )
        .map(({ row, distance }) => ({ row: row.row, distance })),
  );
}
const laneTarget = Array.from(
  { length: 19 },
  (_, index) => index % 3 === 0 ? 1e15 : 1 + index / 2 ** 24,
);
const laneKeys = [
  laneTarget,
  laneTarget.toReversed(),
  laneTarget.map((component, index) =>
    index % 2 === 0 ? -component : component
  ),
];
for (const metric of ["cosine", "euclidean"] as const) {
  add(
    "search",
    "nearest",
    [laneKeys, laneTarget, { metric }],
    () =>
      nearest(
        laneKeys.map((components, row) => ({ row, key: toVector(components) })),
        (row) => row.key,
        toVector(laneTarget),
        { metric },
      )
        .map(({ row, distance }) => ({ row: row.row, distance })),
  );
}
for (const input of [[NaN], [Infinity], [1e39], [-0, 1 + 2 ** -27]]) {
  add("search", "toVector", [input], () => {
    if (input.some((number) => !Number.isFinite(Math.fround(number)))) {
      return fault(() => toVector(input), "RangeError");
    }
    toVector(input);
    return input.map(Math.fround);
  });
}

/** Runs a conversion that throws for text or bytes that it cannot convert. */
function converted(evaluate: () => unknown): unknown {
  try {
    return evaluate();
  } catch (error) {
    if (error instanceof SyntaxError || error instanceof TypeError) {
      return { fault: error.name };
    }
    throw error;
  }
}

let seed = 1;
/** Picks up to twelve entries of a list, the same ones in every run. */
function pick<T>(from: readonly T[]): T[] {
  const next = () => (seed = seed * 48271 % 2147483647);
  return Array.from({ length: next() % 13 }, () => from[next() % from.length]);
}

const base64Samples = [
  "Zm9vYmFy",
  "-_8=",
  "+/8=",
  "\u00a0AA=",
  "\u0141A==",
  "AAAA\r\n\fAA",
  "AA= =",
  "AA\t==",
  "AA==\u000b",
];
const hexSamples = ["", "00fF", "0", "0g", "00 ff", "\uff100"];
const utf8Samples = [
  [0xef, 0xbb, 0xbf],
  [0xef, 0xbb, 0xbf, 0xef, 0xbb, 0xbf],
  // The first and the last character of each length, and those beside the
  // surrogates.
  ...[
    "\x7f",
    "\x80\u07ff",
    "\u0800\uffff",
    "\ud7ff\ue000",
    "\u{10000}\u{10ffff}",
  ]
    .map((text) => [...new TextEncoder().encode(text)]),
];
for (let index = 0; index < 32; index++) {
  base64Samples.push(pick([..."AB9/+-_===== \t\n!"]).join(""));
  base64Samples.push(pick([..."Aaz09"]).join("") + "=".repeat(index % 4));
  hexSamples.push(pick([..."09afAF09afAFg "]).join(""));
  // Lead bytes, continuations and bytes that never occur in UTF-8.
  utf8Samples.push(pick([
    ...[0x41, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xbf, 0xbb, 0xc0],
    ...[0xc2, 0xdf, 0xe0, 0xe2, 0xed, 0xef, 0xf0, 0xf1, 0xf4, 0xf5, 0xff],
  ]));
}
for (const text of base64Samples) {
  for (const url of [false, true]) {
    const alphabet = url ? "base64url" : "base64";
    add(
      "bytes",
      "fromBase64",
      [text, url],
      () => converted(() => Uint8Array.fromBase64(text, { alphabet })),
    );
  }
}
for (const text of hexSamples) {
  add(
    "bytes",
    "fromHex",
    [text],
    () => converted(() => Uint8Array.fromHex(text)),
  );
}
// The hash pads its last block of 64 bytes, which also holds the length.
const hashSamples = [0, 55, 56, 63, 64, 65, 1_000].map((length) =>
  new Uint8Array(length).fill(length)
);
for (
  const bytes of [
    ...utf8Samples.map((sample) => Uint8Array.from(sample)),
    ...hashSamples,
  ]
) {
  // The vectors check the hash against an implementation of its own.
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  add("bytes", "sha256", [bytes], () => hash);
}
for (const sample of utf8Samples) {
  const bytes = Uint8Array.from(sample);
  add("bytes", "toHex", [bytes], () => bytes.toHex());
  for (const url of [false, true]) {
    const alphabet = url ? "base64url" : "base64";
    for (const omitPadding of [false, true]) {
      add(
        "bytes",
        "toBase64",
        [bytes, url, omitPadding],
        () => bytes.toBase64({ alphabet, omitPadding }),
      );
    }
  }
  for (const fatal of [false, true]) {
    for (const ignoreBOM of [false, true]) {
      add(
        "bytes",
        "decode",
        [bytes, fatal, ignoreBOM],
        () =>
          converted(() =>
            new TextDecoder("utf-8", { fatal, ignoreBOM }).decode(bytes)
          ),
      );
    }
  }
}
for (const text of [...stringSamples, "\udc00\ud83d", "\ufeffA"]) {
  add("bytes", "encode", [text], () => new TextEncoder().encode(text));
}

// These names and instants give the same result in every release of the time
// zone database since 2023, so the vectors do not depend on the release that
// the JavaScript engine carries.
const zoneNames = [
  "UTC",
  "Europe/Zurich",
  "america/new_york",
  "US/Eastern",
  "Asia/Calcutta",
  "Etc/GMT+5",
  "+05:30",
  "-0800",
  "-00",
  "+24",
  "+1",
  "+01:3",
  "",
  "Zürich",
  "\ud800",
  "Europe",
  "W. Europe Standard Time",
];
for (const name of zoneNames) {
  add(
    "time-zone",
    "name",
    [name],
    () => orNothing(() => zoned(0, name).timeZoneId),
  );
}
const zoneInstants: [string, number[]][] = [
  ["Europe/Zurich", [
    ...around("2026-03-29T01:00Z"),
    ...around("2026-10-25T01:00Z"),
    ...around("1894-05-31T23:30:14Z"),
    Date.UTC(2400, 6),
    -8.64e15,
    8.64e15,
    8.64e15 + 1,
    NaN,
    -Infinity,
  ]],
  ["America/New_York", [Date.UTC(1955, 6), ...around("1883-11-18T17:00Z")]],
  // Winter time is the exception to the rule here.
  ["Europe/Dublin", [...around("2040-03-25T01:00Z"), Date.UTC(2040, 6)]],
  ["Australia/Lord_Howe", [Date.UTC(2040, 0), Date.UTC(2040, 6)]],
  ["America/Ojinaga", [Date.UTC(2022, 9, 31), Date.UTC(2022, 11, 1)]],
  ["Europe/Lisbon", [Date.UTC(1995, 11, 1)]],
  ["-08:00", [0]],
  ["Nowhere", [0]],
];
for (const [name, instants] of zoneInstants) {
  for (const ms of instants) {
    add(
      "time-zone",
      "offset",
      [name, ms],
      () => orNothing(() => zoned(ms, name).offsetNanoseconds / 1e9),
    );
  }
}
const localTimes: [string, string[]][] = [
  ["Europe/Zurich", [
    "2026-03-29T01:59:59.999",
    "2026-03-29T02:00",
    "2026-03-29T02:30",
    "2026-03-29T03:00",
    "2026-10-25T01:59",
    "2026-10-25T02:00",
    "2026-10-25T02:59:59.999",
    "2026-10-25T03:00",
  ]],
  // Midnight does not occur on these days.
  ["America/Sao_Paulo", ["2018-11-04T00:00"]],
  ["America/Toronto", ["1919-03-31T00:00"]],
  // The clocks skipped a whole day.
  ["Pacific/Apia", [
    "2011-12-30T00:00",
    "2011-12-30T12:00",
    "2011-12-31T00:00",
  ]],
  ["+05:30", ["1970-01-01T00:00"]],
  ["UTC", [
    "-271821-04-20T00:00",
    "+275760-09-13T00:00",
    "+275760-09-13T00:01",
  ]],
  ["Nowhere", ["1970-01-01T00:00"]],
];
for (const [name, times] of localTimes) {
  for (const time of times) {
    const plain = Temporal.PlainDateTime.from(time);
    const local = Temporal.PlainDateTime.from("1970-01-01").until(plain);
    const ms = local.total("milliseconds");
    for (const start of [false, true]) {
      if (start && !time.endsWith("T00:00")) continue;
      add(
        "time-zone",
        "instant",
        [name, ms, start],
        () =>
          orNothing(() =>
            (start
              ? plain.toPlainDate().toZonedDateTime(name)
              : plain.toZonedDateTime(name)).epochMilliseconds
          ),
      );
    }
  }
}

/** The local time at an instant in a named zone. */
function zoned(ms: number, name: string): Temporal.ZonedDateTime {
  return Temporal.Instant.fromEpochMilliseconds(ms).toZonedDateTimeISO(name);
}

/** The last millisecond before a change of the clocks, and the first after. */
function around(change: string): number[] {
  const ms = Temporal.Instant.from(change).epochMilliseconds;
  return [ms - 1, ms];
}

/** The result, or nothing where the engine refuses the input. */
function orNothing<T>(evaluate: () => T): T | undefined {
  try {
    return evaluate();
  } catch (error) {
    if (error instanceof RangeError) return undefined;
    throw error;
  }
}

// The same source runs in a pattern, on top of the library's three lookups.
const usedInstants: [string, string, number][] = [
  ["2026-12-23T09:00:00.120Z", "Europe/Zurich", 1],
  ["2026-03-28T01:30Z", "Europe/Zurich", 1],
  ["2026-10-24T00:30Z", "Europe/Zurich", 1],
  ["2024-02-29T12:00Z", "America/New_York", 1],
  ["2025-01-31T23:59:59.999Z", "Pacific/Auckland", 13],
  ["2026-05-31T04:00Z", "Asia/Kathmandu", 3],
  ["2011-12-30T09:59:59Z", "Pacific/Apia", 1],
  ["2018-11-04T02:59Z", "America/Sao_Paulo", 0],
  ["1970-01-01T00:00Z", "UTC", 0],
  ["1969-12-31T23:59:59.999Z", "+05:30", 2],
  ["1900-02-28T23:00Z", "Europe/Amsterdam", 1],
  ["1890-06-15T12:00Z", "America/Los_Angeles", 5],
  ["0000-02-29T00:00Z", "UTC", 1],
  ["-000044-03-15T12:00Z", "Europe/Rome", 1],
  ["+012026-07-01T00:00Z", "Europe/London", 100],
];
for (const [text, zone, count] of usedInstants) {
  const ms = Temporal.Instant.from(text).epochMilliseconds;
  for (const [name, use] of Object.entries(uses)) {
    add("temporal", name, [ms, zone, count], () => use(ms, zone, count));
  }
}
const written = [
  "2026-12-23",
  "20261223",
  "2026-02-29",
  "2026-13-01",
  "2026-1-1",
  "-000000-01-01",
  "+002026-12-23",
  "2026-12-23T10:00",
  "2026-12-23 10:00:30,5",
  "2026-12-23T10",
  "2026-12-23T1000",
  "2026-12-23T10:60",
  "2026-12-23T24:00Z",
  "2026-12-23T23:59:60Z",
  "2026-12-23T10:00Z",
  "2026-12-23t10:00z",
  "2026-12-23T10:00+01:00",
  "20261223T100000.1234+0100",
  "2026-12-23T10:00-00:44:30",
  "2026-12-23T10:00+24:00",
  "2026-12-23T10:00[Europe/Zurich]",
  "2026-12-23[europe/zurich]",
  "2026-12-23T10:00+01:00[Europe/Zurich]",
  "2026-12-23T10:00+02:00[Europe/Zurich]",
  "2026-12-23T10:00Z[Europe/Zurich]",
  "2026-10-25T02:30+01:00[Europe/Zurich]",
  "2026-10-25T02:30+02:00[!Europe/Zurich]",
  "2026-03-29T02:30[Europe/Zurich]",
  "1890-01-01T00:00+00:30[Europe/Zurich]",
  "2026-12-23T10:00[Europe/Nowhere]",
  "2026-12-23T10:00[+05:30]",
  "2026-12-23T10:00+01:00[Europe/Zurich][u-ca=iso8601]",
  "2026-12-23T10:00+01:00[Europe/Zurich][!x=1]",
  "2026-12-23T10:00Z ",
  "+275760-09-13T00:00Z",
  "+275760-09-13T00:00:00.001Z",
  "",
  "tomorrow",
];
for (const text of written) {
  const read = {
    Instant: () => Temporal.Instant.from(text),
    PlainDate: () => Temporal.PlainDate.from(text),
    PlainDateTime: () => Temporal.PlainDateTime.from(text),
    ZonedDateTime: () => Temporal.ZonedDateTime.from(text),
  };
  for (const [name, from] of Object.entries(read)) {
    // A pattern keeps milliseconds.
    add(
      "temporal",
      name,
      [text],
      () => orNothing(() => from().toString().replace(/(\.\d{3})\d+/, "$1")),
    );
  }
}

// Reads by position in texts that are longer than one block of the stored form.
// A position can fall inside a pair of surrogates or inside a joined emoji.
let state = 1;
const below = (limit: number) => {
  state = Math.imul(state, 1103515245) + 12345 >>> 0;
  return (state >>> 16) % limit;
};
const pieces = [
  "a",
  "word ",
  "\n",
  "é",
  "ñ",
  "e\u0301",
  "€",
  "日本",
  "😀",
  "👍🏽",
  "🇨🇷",
  "👩\u200d👩\u200d👧",
  "\ud83d",
  "\ude00",
];
for (const kinds of [7, 12, pieces.length, pieces.length]) {
  let value = "";
  while (value.length < 400) value += pieces[below(kinds)];
  const reads: unknown[] = [];
  for (let i = 0; i < 10; i++) {
    const at = below(value.length + 3);
    const end = at + below(12);
    const part = value.slice(at, at + 1 + below(4));
    reads.push(
      ["index", at, value[at]],
      ["at", -at, value.at(-at)],
      ["charAt", at, value.charAt(at)],
      ["charCodeAt", at, value.charCodeAt(at)],
      ["codePointAt", at, value.codePointAt(at)],
      ["slice", at, end, value.slice(at, end)],
      ["substring", end, at, value.substring(end, at)],
      ["indexOf", part, end, value.indexOf(part, end)],
      ["lastIndexOf", part, at, value.lastIndexOf(part, at)],
      ["startsWith", part, end, value.startsWith(part, end)],
      ["endsWith", part, end, value.endsWith(part, end)],
    );
  }
  add("position", "reads", [value], () => reads);
}

/** Preserve JS values JSON cannot represent on its own. */
function jsonValue(value: unknown): unknown {
  if (value === undefined) return { kind: "undefined" };
  if (value instanceof Uint8Array) return { bytes: value.toHex() };
  if (typeof value === "bigint") return { bigint: value.toString() };
  if (typeof value === "number") {
    const bytes = new DataView(new ArrayBuffer(8));
    bytes.setFloat64(0, Number.isNaN(value) ? NaN : value);
    return { f64: bytes.getBigUint64(0).toString(16).padStart(16, "0") };
  }
  if (typeof value === "string" && !value.isWellFormed()) {
    return {
      utf16: Array.from(
        { length: value.length },
        (_, i) => value.charCodeAt(i),
      ),
    };
  }
  if (Array.isArray(value)) return value.map(jsonValue);
  if (isObjectNotArray(value)) {
    return Object.fromEntries(
      Object.entries(value).map(([key, item]) => [key, jsonValue(item)]),
    );
  }
  return value;
}

const check = Deno.args[0] === "--check";
if (Deno.args.length > Number(check)) {
  throw new Error("Usage: generate-vectors.ts [--check]");
}
for (const [family, cases] of Object.entries(vectors)) {
  const location = new URL(`${family}.json`, directory);
  const data = JSON.stringify(
    { format: 1, family, cases: jsonValue(cases) },
    null,
    2,
  ) + "\n";
  if (check) {
    if (await Deno.readTextFile(location) !== data) {
      throw new Error(`Stale operation vectors: ${location.pathname}`);
    }
  } else {
    await Deno.writeTextFile(location, data);
  }
}
