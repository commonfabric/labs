/**
 * What `runTests()` makes of a pattern test file none of whose steps ran, or
 * whose run throws: what it prints, what it counts, and the outcome it records.
 * Recording is turned on through the process's environment, so the file runs
 * alone.
 */

import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { resolve } from "@std/path";
import { recordsSpooledBy } from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";
import { runTests, type TestRunnerOptions } from "../lib/test-runner.ts";
import { withEnv } from "./utils.ts";

const FIXTURES = resolve(import.meta.dirname!, "fixtures/no-steps");

const NONE =
  "  ✗ ran no steps: either `[TESTS]` holds none to run, or the setup that builds it failed";
const ALL_SKIPPED = "  ⊘ ran no steps: every one is marked `skip`";

/**
 * Runs the named fixtures in one run, and returns its counts, what it printed,
 * and the outcome it recorded for each.
 */
async function run(names: string[], options: TestRunnerOptions = {}) {
  const output: string[] = [];
  let counts = { passed: 0, failed: 0, skipped: 0 };
  const records = await recordsSpooledBy(async () => {
    using _log = stub(console, "log", (...args: unknown[]) => {
      output.push(args.map(String).join(" "));
    });
    const { passed, failed, skipped } = await runTests(
      names.map((name) => resolve(FIXTURES, name)),
      { ...options, recordResults: true },
    );
    counts = { passed, failed, skipped };
  }, FIXTURES);
  const outcomes = Object.fromEntries(
    records.map(({ test, outcome }) => [test.n, outcome]),
  );
  return { counts, output, outcomes };
}

describe("test-runner", () => {
  describe("a file with no steps", () => {
    for (
      const name of [
        "plain-tests-key.test.tsx",
        "markers-only.test.tsx",
        "multi-user-plain-tests-key.test.tsx",
      ]
    ) {
      it(`fails ${name}, and says that no step ran`, async () => {
        const { counts, output, outcomes } = await run([name]);
        expect(counts).toEqual({ passed: 0, failed: 1, skipped: 0 });
        expect(output).toContain(NONE);
        expect(outcomes).toEqual({ [name]: "fail" });
      });
    }

    it("fails a file that declares steps but whose setup is denied, beside the denial", async () => {
      const name = "setup-denied.test.tsx";
      const { counts, output, outcomes } = await run([name]);
      expect(counts).toEqual({ passed: 0, failed: 2, skipped: 0 });
      expect(output).toContain(NONE);
      expect(output).toContain("  ✗ 1 console warning(s) during test:");
      expect(outcomes).toEqual({ [name]: "fail" });
    });

    it("fails ahead of a file whose steps ran, which passes", async () => {
      // A seed that runs the failing file first, so that the passing one is
      // judged with a failure already counted.
      await withEnv("CF_TEST_SHUFFLE_SEED", "2", async () => {
        const names = [
          "plain-tests-key.test.tsx",
          "multi-user-one-acts.test.tsx",
        ];
        const { counts, output, outcomes } = await run(names);
        expect(output.filter((line) => names.includes(line.trim())))
          .toEqual(names.map((name) => `\n${name}`));
        expect(counts).toEqual({ passed: 1, failed: 1, skipped: 0 });
        expect(output.filter((line) => line === NONE)).toHaveLength(1);
        expect(outcomes).toEqual({
          "plain-tests-key.test.tsx": "fail",
          "multi-user-one-acts.test.tsx": "pass",
        });
      });
    });
  });

  describe("a file whose every step is marked `skip`", () => {
    for (
      const name of [
        "all-skipped.test.tsx",
        "multi-user-all-skipped.test.tsx",
      ]
    ) {
      it(`does not fail ${name}, and says that every step is skipped`, async () => {
        const { counts, output, outcomes } = await run([name]);
        expect(counts).toEqual({ passed: 0, failed: 0, skipped: 1 });
        expect(output).toContain(ALL_SKIPPED);
        expect(output).not.toContain(NONE);
        expect(outcomes).toEqual({ [name]: "pass" });
      });
    }
  });

  it("passes a file one of whose steps ran beside a skipped one", async () => {
    const name = "some-skipped.test.tsx";
    const { counts, output, outcomes } = await run([name]);
    expect(counts).toEqual({ passed: 0, failed: 0, skipped: 1 });
    expect(output).not.toContain(NONE);
    expect(output).not.toContain(ALL_SKIPPED);
    expect(outcomes).toEqual({ [name]: "pass" });
  });

  it("records a file whose run throws as a failure", async () => {
    // The runner refuses this pairing of options before it runs anything.
    await withEnv("EXPERIMENTAL_SERVER_EXECUTION", "true", async () => {
      const name = "some-skipped.test.tsx";
      const { counts, output, outcomes } = await run([name], {
        cfcEnforcementMode: "disabled",
      });
      expect(counts).toEqual({ passed: 0, failed: 1, skipped: 0 });
      expect(output.join("\n")).toContain(
        "refuses `--cfc-enforcement-mode disabled`",
      );
      expect(outcomes).toEqual({ [name]: "fail" });
    });
  });
});
