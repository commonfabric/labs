/**
 * Who the pattern runner records for.
 *
 * `runTests` is both the body of `cf test` and a library the tests in this
 * package drive over fixture files. A record names a test of this repository,
 * so only the first of those two callers asks for one; a fixture run by a test
 * is that test's data.
 */

import { expect } from "@std/expect";
import { join, resolve } from "@std/path";
import {
  recordsSpooledBy,
  type TestRecord,
} from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";
import {
  createTestCommand,
  test as testCommand,
} from "../commands/test-command.ts";
import { runTests } from "../lib/test-runner.ts";

const ROOT = resolve(import.meta.dirname!, "../../..");
const FIXTURES = resolve(import.meta.dirname!, "fixtures/data-files");
const FIXTURE = join(FIXTURES, "single.test.tsx");
const DATA_FILE = join(FIXTURES, "data", "cities.json");

const PASSING_PATTERN = `import { assert, pattern, TESTS } from "commonfabric";

export default pattern(() => ({
  [TESTS]: [{ assertion: assert(() => true) }],
}));
`;

async function runTestCommand(
  command: ReturnType<typeof createTestCommand>,
): Promise<void> {
  const previousLog = console.log;
  console.log = () => {};
  try {
    await command.parse([
      FIXTURE,
      "--root",
      FIXTURES,
      "--datafile",
      DATA_FILE,
    ]);
  } finally {
    console.log = previousLog;
  }
}

async function runRootTestCommand(): Promise<void> {
  // deno-lint-ignore cf-imports/no-inline-module-import -- The query creates an independent command instance.
  const { main } = await import(
    "../commands/main.ts?test-runner-records"
  );
  const previousLog = console.log;
  console.log = () => {};
  try {
    await main.parse([
      "test",
      FIXTURE,
      "--root",
      FIXTURES,
      "--datafile",
      DATA_FILE,
    ]);
  } finally {
    console.log = previousLog;
  }
}

describe("pattern test recording", () => {
  it("spools nothing for a caller that did not ask for records", async () => {
    const spooled = await recordsSpooledBy(
      () => runTests(FIXTURE, { root: FIXTURES, dataFilePaths: [DATA_FILE] }),
    );
    expect(spooled).toEqual([]);
  });

  it("spools nothing for an in-process command", async () => {
    const spooled = await recordsSpooledBy(() => runTestCommand(testCommand));
    expect(spooled).toEqual([]);
  });

  it("spools one record per file for the top-level command", async () => {
    const spooled = await recordsSpooledBy(runRootTestCommand, ROOT);
    expect(spooled).toHaveLength(1);
    expect(spooled[0].test.k).toBe("pattern");
    expect(spooled[0].test.s).toBe("patterns");
    expect(spooled[0].test.n).toBe(
      "runtime/cli/test/fixtures/data-files/single.test.tsx",
    );
    expect(spooled[0].outcome).toBe("pass");
  });

  describe("a file outside the checkout the runner was loaded from", () => {
    // A repository that vendors this one runs its own pattern tests through
    // this runner, so the file is named by the root the run gives, not by
    // where the runner's code lies or by any `.git` above either.
    const outside = async (
      root: (dir: string) => string | undefined,
    ): Promise<{ passed: number; spooled: TestRecord[] }> => {
      const dir = await Deno.realPath(
        await Deno.makeTempDir({ prefix: "test_runner_records_" }),
      );
      try {
        await Deno.mkdir(join(dir, "tests"));
        const file = join(dir, "tests", "outside.test.tsx");
        await Deno.writeTextFile(file, PASSING_PATTERN);
        let passed = 0;
        const spooled = await recordsSpooledBy(async () => {
          ({ passed } = await runTests(file, { recordResults: true }));
        }, root(dir));
        return { passed, spooled };
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    };

    it("spools the file relative to the root it is given", async () => {
      const { passed, spooled } = await outside((dir) => dir);
      expect(passed).toBe(1);
      expect(spooled.map((record) => record.test.n)).toEqual([
        "tests/outside.test.tsx",
      ]);
    });

    it("refuses to run where it is to record and is given no root", async () => {
      await expect(outside(() => undefined)).rejects.toThrow(
        "recording or skipping tests needs CF_TEST_ROOT",
      );
    });

    it("refuses to run where the root it is given does not hold the file", async () => {
      await expect(outside(() => ROOT)).rejects.toThrow(
        /the test file .*outside\.test\.tsx is not inside /,
      );
    });
  });
});
