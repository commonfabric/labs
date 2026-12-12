import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";
import { describe, it } from "@commonfabric/test-support/test";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  parseRecordLine,
  parseResultsLine,
  parseSkipList,
  readRegistered,
  readResults,
  type ResultsDeclaration,
  skipListOf,
  type TestRecord,
} from "@commonfabric/test-support/records";

/**
 * The fixtures a producer other than the test module checks itself against,
 * one directory per case. `docs/specs/test-records.md`, "Producers other
 * than the test module", says what each file holds.
 */
const FIXTURES = fromFileUrl(
  new URL("../fixtures/producer-contract/", import.meta.url),
);

/** What a case says its spool reads as. */
interface Expected {
  records: TestRecord[];
  listed: TestRecord[];
  failures: Record<string, string>;
  registered: Record<string, string[]>;
}

/** The text of the file `name` of the case `kind`. */
function read(kind: string, name: string): Promise<string> {
  return Deno.readTextFile(join(FIXTURES, kind, name));
}

/** `value`, which a parser read from a fixture, or a throw where it read none. */
function parsed<T>(value: T | undefined, what: string): T {
  if (value === undefined) {
    throw new Error(`the fixture's ${what} is malformed`);
  }
  return value;
}

/** The case `kind`'s declaration, which states its kind and scope. */
async function declarationOf(kind: string): Promise<ResultsDeclaration> {
  const value: unknown = JSON.parse(await read(kind, "declaration.json"));
  if (!isObjectNotArray(value)) throw new Error("a declaration is an object");
  const { kind: k, scope, qualifiedByFile } = value;
  if (typeof k !== "string" || typeof scope !== "string") {
    throw new Error("a declaration names its kind and scope");
  }
  if (qualifiedByFile !== undefined && typeof qualifiedByFile !== "boolean") {
    throw new Error("a declaration's qualifiedByFile is true or false");
  }
  return {
    kind: k,
    scope,
    ...(qualifiedByFile === undefined ? {} : { qualifiedByFile }),
  };
}

/**
 * What the case `kind` expects, each record read by the record parser and
 * the names each file registered by the skip-list parser, which reads that
 * same shape of names by file.
 */
async function expectedOf(kind: string): Promise<Expected> {
  const value: unknown = JSON.parse(await read(kind, "expected.json"));
  if (!isObjectNotArray(value)) throw new Error("expected.json is an object");
  const records = (field: string) => {
    const list = value[field];
    if (!Array.isArray(list)) throw new Error(`${field} is a list`);
    return list.map((record) =>
      parsed(parseRecordLine(JSON.stringify(record)), field)
    );
  };
  const failures: Record<string, string> = {};
  if (!isObjectNotArray(value.failures)) throw new Error("failures is a map");
  for (const [name, failure] of Object.entries(value.failures)) {
    if (typeof failure !== "string") throw new Error("a failure is a string");
    failures[name] = failure;
  }
  return {
    records: records("records"),
    listed: records("listed"),
    failures,
    registered: parsed(
      parseSkipList(JSON.stringify(value.registered)),
      "registered",
    ),
  };
}

/** The nonempty lines of the file `name` of the malformed case. */
async function malformedLines(name: string): Promise<string[]> {
  return (await read("malformed", name)).split("\n")
    .filter((line) => line.length > 0);
}

/** The fields whose values differ between two lines, each a JSON object. */
function differingFields(a: string, b: string): string[] {
  const left: unknown = JSON.parse(a);
  const right: unknown = JSON.parse(b);
  if (!isObjectNotArray(left) || !isObjectNotArray(right)) {
    throw new Error("a results line is an object");
  }
  return [...new Set([...Object.keys(left), ...Object.keys(right)])]
    .filter((field) =>
      JSON.stringify(left[field]) !== JSON.stringify(right[field])
    );
}

describe("producer-contract", () => {
  for (const kind of ["deno-describe", "load-failure", "pytest-node-ids"]) {
    describe(kind, () => {
      it("reads its spool as the records it expects", async () => {
        const declaration = await declarationOf(kind);
        const expected = await expectedOf(kind);
        const spool = join(FIXTURES, kind, "spool");
        const results = await readResults(spool, {
          place: () => declaration,
        });

        expect(results.warnings).toEqual([]);
        expect(results.records).toEqual(expected.records);
        expect(results.listed).toEqual(expected.listed);
        expect(
          Object.fromEntries(
            [...results.failures].map(([record, failure]) => [
              record.test.n,
              failure,
            ]),
          ),
        ).toEqual(expected.failures);
        expect(
          Object.fromEntries(
            [...await readRegistered(spool, declaration)].map((
              [file, names],
            ) => [file, [...names]]),
          ),
        ).toEqual(expected.registered);
      });

      it("writes the skip list a lane asking to skip what it listed would hand the runner", async () => {
        // A lane asks by identity; the runner reads its own names, which
        // the skip list holds.
        const declaration = await declarationOf(kind);
        const expected = await expectedOf(kind);
        const asked = Map.groupBy(expected.listed, (record) => record.file!);
        expect(
          skipListOf(
            [...asked].map(([unit, records]) => ({
              unit,
              skip: records.map((record) => record.test.n),
            })),
            declaration,
          ),
        ).toEqual(parseSkipList(await read(kind, "skip-list.json")));
      });
    });
  }

  it("refuses every line of the malformed case", async () => {
    const lines = await malformedLines("refused.ndjson");

    expect(lines.length > 0).toBe(true);
    expect(lines.filter((line) => parseResultsLine(line) !== undefined))
      .toEqual([]);
  });

  it("accepts the twin of each malformed line, which differs from it in one field", async () => {
    // Each refused line is refused for the one field its twin changes, so
    // no line is refused for a reason other than the one it stands for.

    const refused = await malformedLines("refused.ndjson");
    const accepted = await malformedLines("accepted.ndjson");
    expect(accepted.length).toBe(refused.length);
    expect(accepted.filter((line) => parseResultsLine(line) === undefined))
      .toEqual([]);
    for (const [at, line] of refused.entries()) {
      expect(differingFields(line, accepted[at]!), line).toHaveLength(1);
    }
  });

  it("reads the same lines unqualified where the declaration does not qualify them", async () => {
    const spool = join(FIXTURES, "pytest-node-ids", "spool");
    const results = await readResults(spool, {
      place: () => ({ kind: "unit", scope: "tools" }),
    });

    expect(results.records.map((record) => record.test.n)).toEqual([
      "TestParse::test_empty",
      "TestParse::test_nested[deep]",
    ]);
  });

  it("names a file that failed to load by its path, qualified or not", async () => {
    // The file's own group already names its file, so the one identity it
    // has is the same in either kind of suite, and a lane asking to skip it
    // hands the runner that same name.
    const spool = join(FIXTURES, "load-failure", "spool");
    const broken = "tests/tools/test_broken.py";
    for (const qualifiedByFile of [false, true]) {
      const results = await readResults(spool, {
        place: () => ({ kind: "unit", scope: "tools", qualifiedByFile }),
      });
      expect(results.records.map((record) => record.test.n)).toEqual([
        broken,
        qualifiedByFile
          ? "tests/tools/test_parse.py::test_empty"
          : "test_empty",
      ]);
      expect(
        skipListOf([{ unit: broken, skip: [broken] }], { qualifiedByFile }),
      ).toEqual({ [broken]: [broken] });
    }
  });
});
