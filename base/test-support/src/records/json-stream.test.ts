import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { DECODED_AT_ONCE, jsonChunks, parseJsonStream } from "./json-stream.ts";

/** `text` in UTF-8, as a stream of chunks of `size` bytes. */
function streamOf(text: string, size = 1): ReadableStream<Uint8Array> {
  const bytes = new TextEncoder().encode(text);
  return ReadableStream.from((function* () {
    for (let at = 0; at < bytes.length; at += size) {
      yield bytes.subarray(at, at + size);
    }
  })());
}

/** Documents whose lines are awkward to tell apart. */
const DOCUMENTS = [
  "0",
  "null",
  '"a string, {with [every \\" \\\\\\\\ mark] in} it, \\u2028 and é𝄞"',
  // A byte order mark inside a name, which no reader may take out.
  '{"a\ufeffb":["\ufeff","\ufeff\ufeff"],"\ufeff":1}',
  "[]",
  " { } ",
  "[[],[[]],[{}],{}]",
  '[1,[2,[3,[4,5],6],7],8,{"a":[{"b":{"c":[9,10]}},11]},12]',
  ' {\n "a" : [ 1 , 2 ] ,\t"b" : { "c" : { } , "d" : null } ,\r\n "" : "" } \n',
  '{"a\\"b":{"c\\\\":[1,2,3],"d":4},"a\\u0062":{"e":5}}',
  '{"1":{"b":1,"c":2},"0":{"d":3,"e":4},"z":5}',
  // Of two members with one key, the later is kept whole and the earlier is
  // not.
  '{"a":{"x":1,"y":2},"b":0,"a":{"y":3,"z":4},"a2":[1,2]}',
  '{"__proto__":{"a":1,"b":2},"c":{"__proto__":3,"d":4}}',
  // A string that ends in an escaped backslash, and space around a comma that
  // follows a container.
  '[ ["\\\\" ,1] ,[2,"\\\\\\""]\n , {"a\\\\" : 3 , "b" : 4} ] ',
  '{"constructor":{"prototype":[1,2]},"toString":{"a":1,"b":2}}',
];

/** Texts that are not JSON, each by a fault a part of it could hide. */
const DAMAGED = [
  "",
  " ",
  ",",
  "1 2",
  "1,2",
  "[1,2]3",
  "[1,2],3",
  "[1,2],",
  "[1,2]]",
  "[1,2",
  "[1,2,",
  "[1,2,]",
  "[1,,2]",
  "[,1,2]",
  "[[ ,1],2]",
  '{"a":{,"b":1},"c":2}',
  "[[1,2] [3,4]]",
  "[[1,2],[3,4]5]",
  "[[1,2,3},4]",
  '{"a":1,"b":2]',
  '{"a":[1,2}',
  '{"a":1,"b":2',
  '{"a":1,"b":2,}',
  '{"a":1,"b"}',
  '{"a":1,"b":}',
  '{"a":1,2,"b":3}',
  '{"a":{"b":1,"c":2}"d":3}',
  '["a","b]',
  "[1,2,nul]",
  "\ufeff[1,2]",
  // Space that JSON does not allow.
  "[1,2\u00a0,3]",
  "[1,2,\u00a03]",
  '{"a":[1\u00a0],"b":2}',
  '["a","\\x"]',
];

/** The text `jsonChunks()` writes for `value`. */
const written = (value: unknown) => [...jsonChunks(value)].join("");

describe("parseJsonStream()", () => {
  it("reads a document on one line and one `jsonChunks()` wrote, however they are divided", async () => {
    for (const document of DOCUMENTS) {
      const value = JSON.parse(document);
      for (const text of [JSON.stringify(value), written(value)]) {
        for (const size of [1, 2, 3, 7, 1000]) {
          const read = await parseJsonStream(streamOf(text, size));
          // As text, so that the order of an object's members counts.
          expect(JSON.stringify(read)).toBe(JSON.stringify(value));
        }
      }
    }
  });

  it("sets no prototype from a member named `__proto__`", async () => {
    const read = await parseJsonStream(
      streamOf(written(JSON.parse('{"a":1,"__proto__":{"b":2},"d":4}'))),
    );
    expect(Object.getPrototypeOf(read)).toBe(Object.prototype);
    expect(Object.keys(Object(read))).toEqual(["a", "__proto__", "d"]);
  });

  it("gives nothing for a line that is not JSON", async () => {
    for (const text of DAMAGED) {
      expect(() => JSON.parse(text)).toThrow(SyntaxError);
      expect(await parseJsonStream(streamOf(text, 5))).toBeUndefined();
    }
  });

  it("gives nothing for lines that are JSON alone and not together", async () => {
    const after = new Uint8Array([0xc3]);
    expect(await parseJsonStream(streamOf("1\n]\n"))).toBeUndefined();
    expect(await parseJsonStream(streamOf("[\n1\n}\n"))).toBeUndefined();
    expect(
      await parseJsonStream(
        new Blob([new TextEncoder().encode("[1]\n"), after]).stream(),
      ),
    ).toBeUndefined();
  });

  it("gives nothing for no bytes, and for no stream", async () => {
    expect(await parseJsonStream(streamOf(""))).toBeUndefined();
    expect(await parseJsonStream(null)).toBeUndefined();
  });

  it("gives nothing for a document that ends before its end", async () => {
    const text = written(JSON.parse(DOCUMENTS.at(-1)!));
    // Without the line end that follows it, the document is still whole.
    for (let end = 0; end < text.length - 1; end++) {
      expect(await parseJsonStream(streamOf(text.slice(0, end), 5)))
        .toBeUndefined();
    }
  });

  it("gives nothing for a document with a line out of place, unless that is JSON too", async () => {
    const lines = written(JSON.parse(DOCUMENTS.at(-1)!)).split("\n");
    const value = (text: string) => {
      try {
        return JSON.stringify(JSON.parse(text));
      } catch {
        return undefined;
      }
    };
    let refused = 0;
    for (let at = 0; at < lines.length - 1; at++) {
      const line = lines[at]!;
      for (
        const instead of [
          [],
          [line, line],
          [`${line},`],
          [line.replace(/,$/, "")],
          [`${line}]`],
          ["", line],
          [lines[at + 1]!, line],
          [line.replace(/[[{]$/, "")],
          [`1,${line}`],
          ["1,", line],
        ]
      ) {
        const text = lines.toSpliced(at, 1, ...instead).join("\n");
        const read = JSON.stringify(await parseJsonStream(streamOf(text, 50)));
        if (read === undefined) refused++;
        else expect(read).toBe(value(text));
      }
    }
    expect(refused).toBeGreaterThan(5 * lines.length);
  });

  it("passes on a failure of the stream, which is not a fault in the text", async () => {
    const failing = ReadableStream.from((function* () {
      yield new TextEncoder().encode("[1,2,");
      throw new TypeError("the connection was lost");
    })());
    await expect(parseJsonStream(failing)).rejects.toThrow(
      new TypeError("the connection was lost"),
    );
  });

  it("reads a chunk longer than it decodes at once, whatever falls where it divides it", async () => {
    const encoder = new TextEncoder();
    // Characters of one to four bytes, a mark that a decoder may drop, and the
    // end of a line, each placed across the first point where the chunk is
    // divided, at each of nine offsets.
    for (const across of ["é", "𝄞", "\ufeff", "\u2028", '",\n"']) {
      for (let shift = -4; shift <= 4; shift++) {
        const start = encoder.encode('[\n"');
        const before = DECODED_AT_ONCE + shift - start.length - 1;
        const text = `[\n"${"x".repeat(before)}${across}y",\n"last"\n]\n`;
        const read = await parseJsonStream(
          ReadableStream.from([encoder.encode(text)]),
        );
        expect(JSON.stringify(read)).toBe(JSON.stringify(JSON.parse(text)));
      }
    }
  });

  it("reads a document longer than the longest string, in parts or as one chunk", async () => {
    // Each member replaces the one before it, so the value stays small. The
    // members are not the size the reader decodes at once.
    const encoder = new TextEncoder();
    const value = "x".repeat(DECODED_AT_ONCE + 7);
    const parts = [
      encoder.encode('{\n"first":1,\n'),
      ...new Array(520).fill(encoder.encode(`"a":"${value}",\n`)),
      encoder.encode('"last":2\n}\n'),
    ];
    // As the parts, and as one chunk holding all of them, which is how a file
    // read whole arrives.
    const whole = new Uint8Array(
      parts.reduce((sum, part) => sum + part.length, 0),
    );
    parts.reduce((at, part) => (whole.set(part, at), at + part.length), 0);
    for (const chunks of [parts, [whole]]) {
      const read = await parseJsonStream(ReadableStream.from(chunks));
      expect(read).toEqual({ first: 1, a: value, last: 2 });
    }
  });
});

describe("jsonChunks()", () => {
  /** Arrays and objects at more depths than are written apart. */
  const large = {
    list: Array.from({ length: 5000 }, (_, at) => [at, { name: `é"${at}` }]),
    empty: {},
    none: [],
    byName: Object.fromEntries(
      Array.from({ length: 5000 }, (_, at) => [`key "${at}"`, {
        at,
        counts: Array.from({ length: at % 7 }, () => [0]),
        absent: undefined,
      }]),
    ),
    last: null,
  };

  it("writes a document `JSON.parse()` reads", () => {
    for (
      const value of [
        ...DOCUMENTS.map((text) => JSON.parse(text)),
        large,
        { ...large, absent: undefined },
      ]
    ) {
      expect(JSON.stringify(JSON.parse(written(value))))
        .toBe(JSON.stringify(value));
    }
  });

  it("holds no more than a small part of the document at once, on any line", () => {
    const chunks = [...jsonChunks(large)];
    const most = JSON.stringify(large).length / 2;
    expect(chunks.filter((chunk) => chunk.length >= most)).toEqual([]);
    expect(written(large).split("\n").filter((line) => line.length > 60))
      .toEqual([]);
  });
});
