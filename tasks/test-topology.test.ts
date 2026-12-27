import { expect } from "@std/expect";
import { parse as parseJsonc } from "@std/jsonc";
import * as path from "@std/path";
import { claimsFor } from "@commonfabric/ci/topology";
import { loadTopology } from "./test-topology.ts";
import {
  parseSkipList,
  SKIP_LIST_VARIABLE,
} from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";
import { LABS } from "./ci-repository.ts";
import { census } from "@commonfabric/ci/selection/census";
import { deriveDials } from "@commonfabric/ci/selection/policy";
import { commandsWrittenIn } from "./check-test-shuffle.ts";
import { collectMeasuredSetDebt } from "@commonfabric/ci/coverage-metrics";
import { DENO_TEST_FILE } from "./test-topology/deno-task.ts";
import { checkSuiteIds } from "@commonfabric/ci/check-topology";

const root = path.dirname(path.dirname(path.fromFileUrl(import.meta.url)));
const suites = await loadTopology(root);

/** One of the topology's suites, by its identifier. */
const suiteNamed = (id: string) => suites.find((suite) => suite.id === id)!;

/**
 * The suites a lane runs. A suite of verdicts builds no command, since
 * choosing one of its units runs the units it judges instead.
 */
const laneSuites = suites.filter((suite) => suite.judges === undefined);

/** The Deno subcommands a suite's runner is allowed to be. */
const SUBCOMMANDS = new Set(["task", "test", "run", "check", "fmt", "lint"]);

/** The task names the manifest in a directory defines, if it has one. */
async function tasksOf(dir: string): Promise<Set<string>> {
  for (const name of ["deno.json", "deno.jsonc"]) {
    const text = await Deno.readTextFile(path.join(dir, name)).catch(
      () => undefined,
    );
    if (text === undefined) continue;
    const manifest = parseJsonc(text) as { tasks?: Record<string, unknown> };
    return new Set(Object.keys(manifest.tasks ?? {}));
  }
  return new Set();
}

describe("the test topology", () => {
  it("names each suite once", () => {
    const ids = suites.map((suite) => suite.id);
    expect(ids.length).toBe(new Set(ids).size);
  });

  it("keeps frozen Cell suites and gates out of the lanes", () => {
    const retired = [
      "runner-unit",
      "generated-patterns",
      "deployed-topology",
      "pattern-compat",
      "pattern-vintage",
      "check-cause-assignments",
      "check-baselines-append-only",
      "check-pattern-tiers",
      "check-local-program",
      "check-cfc-types",
      "check-commonfabric-types",
      "check-withheld-globals",
    ];
    const names = [
      ...suites.map((suite) => suite.id),
      ...suiteNamed("repo-gates").units,
      ...suiteNamed("repo-history-gates").units,
    ];
    expect(names.filter((name) => retired.includes(name.split(" ")[0]!)))
      .toEqual([]);
  });

  it("names a task every manifest it runs in defines", async () => {
    // `deno fmt` and `deno lint` are subcommands rather than tasks of this
    // repository, and a command asking for one as a task prints the list
    // of tasks that do exist and exits one. A lane reports that the way it
    // reports any failed unit, by exiting one itself, with no failing test
    // under it to say what broke. So every task a suite runs is held to
    // being one Deno can find: defined where the command runs, or in the
    // root manifest, which is where Deno looks next.

    const outputDir = await Deno.makeTempDir({ prefix: "topology-commands-" });
    const rootTasks = await tasksOf(root);
    const missing: string[] = [];
    const named: string[] = [];
    for (const suite of laneSuites) {
      const requests = suite.units.map((unit) => ({ unit, skip: [] }));
      for (
        const invocation of await suite.command(requests, {
          root,
          outputDir,
          spoolDir: "/spool",
          baseRef: "origin/main",
        })
      ) {
        // A suite whose runner is a script of its own runs no Deno
        // subcommand and names no task.
        if (invocation.command[0] !== Deno.execPath()) continue;
        const run = invocation.command.slice(1);
        if (!SUBCOMMANDS.has(run[0]!)) {
          missing.push(`${suite.id}: ${run[0]} is no subcommand of Deno`);
          continue;
        }
        if (run[0] !== "task") continue;
        named.push(run[1]!);
        const where = invocation.cwd ?? root;
        const local = await tasksOf(where);
        if (!local.has(run[1]!) && !rootTasks.has(run[1]!)) {
          missing.push(`${suite.id}: no task named ${run[1]} in ${where}`);
        }
      }
    }
    await Deno.remove(outputDir, { recursive: true });
    expect(missing).toEqual([]);

    // A run that read nothing satisfies the check above, and so does one
    // that stopped at the recorder instead of reaching what the recorder
    // was handed. Every gate whose name begins `check-`, the runtime's
    // among them, runs the task its first word names, once for each part
    // where it is split into parts, so the two counts agree only where each
    // of them was reached and read past the recorder.
    const gates = ["repo-gates", "repo-history-gates", "cargo-checks"]
      .flatMap((id) => suiteNamed(id).units)
      .filter((unit) => unit.startsWith("check-"))
      .map((unit) => unit.split(" ")[0]!);
    expect(named.filter((task) => task.startsWith("check-")).toSorted())
      .toEqual(gates.toSorted());
  });

  it("gives every suite something to run", () => {
    for (const suite of suites) {
      expect([suite.id, suite.units.length > 0]).toEqual([suite.id, true]);
    }
  });

  it("gives every unit a lane may subset a file the skip list keys on", async () => {
    // A lane running part of a unit registers the rest as ignored. The
    // test module looks each ignored name up under the repository-relative
    // file that registered the test. A unit that is not
    // such a file therefore cannot be handed a subset, and has to be listed in
    // `whole`. An unlisted unit of that kind would get a skip list that matches
    // nothing, and its lane would run every test while being charged for one.

    const wrong: string[] = [];
    for (const suite of suites) {
      const whole = new Set(suite.whole);
      for (const unit of suite.units) {
        if (whole.has(unit)) continue;
        // The Rust test driver keys a target's skip list on its root file.
        if (!DENO_TEST_FILE.test(unit) && !unit.endsWith(".rs")) {
          wrong.push(`${suite.id}: ${unit} is not a test file`);
          continue;
        }
        const holds = await Deno.stat(path.join(root, unit))
          .then((entry) => entry.isFile)
          .catch(() => false);
        if (!holds) wrong.push(`${suite.id}: ${unit} is not in the tree`);
      }
    }
    expect(wrong).toEqual([]);
  });

  it("names only its own units as the ones that run whole", () => {
    const stray: string[] = [];
    for (const suite of suites) {
      const units = new Set(suite.units);
      for (const unit of suite.whole) {
        if (!units.has(unit)) stray.push(`${suite.id}: ${unit}`);
      }
    }
    expect(stray).toEqual([]);
  });

  it("writes no skip list for a unit it declares whole", async () => {
    // This is the reverse of the check above. A suite that lists a unit in
    // `whole` and still writes a skip list for it has a runner that can take a
    // subset. Listing such a unit in `whole` makes the packer place it whole
    // for no reason.

    const outputDir = await Deno.makeTempDir({ prefix: "topology-whole-" });
    const spoolDir = `${outputDir}/spool`;
    const written: string[] = [];
    for (const suite of laneSuites) {
      if (suite.whole.length === 0) continue;
      const requests = suite.whole.map((unit) => ({
        unit,
        skip: ["a name no unit holds"],
      }));
      for (
        const invocation of await suite.command(requests, {
          root,
          outputDir,
          spoolDir,
        })
      ) {
        const named = invocation.env?.[SKIP_LIST_VARIABLE];
        if (named === undefined) continue;
        const list = parseSkipList(await Deno.readTextFile(named)) ?? {};
        for (const unit of Object.keys(list)) {
          written.push(`${suite.id}: ${unit}`);
        }
      }
    }
    await Deno.remove(outputDir, { recursive: true });
    expect(written).toEqual([]);
  });

  it("claims a recorded identity for exactly one suite", () => {
    // Every name here is one some suite claims, which is what the count
    // being one says. A name nothing claims satisfies "at most one" as
    // well, so a list holding one says nothing about the topology.

    const records = [
      { test: { k: "format", s: "repo", n: "deno-fmt" } },
      { test: { k: "gate", s: "repo", n: "check-deno-pins" } },
      { test: { k: "gate", s: "repo", n: "check-test-aliases" } },
      { test: { k: "gate", s: "repo", n: "check-host-boundary" } },
      { test: { k: "gate", s: "repo", n: "check-ruling-markers" } },
      { test: { k: "typecheck", s: "client", n: "deno-check" } },
    ];
    for (const record of records) {
      const claims = claimsFor(suites, record);
      expect([record.test.n, claims.length]).toEqual([record.test.n, 1]);
    }
  });
});

describe("type checking in a test run", () => {
  /** Whether a command starts `deno test`, itself or through the batcher. */
  const startsDenoTest = (command: string) =>
    /(^|\s)deno test(\s|$)/.test(command) ||
    command.includes("run-test-batches.ts");

  it("passes `--no-check` to every `deno test` a suite starts", async () => {
    // The `typecheck` suite checks every file a test loads, so a test
    // process checking its module graph again repeats that work in every
    // process a lane starts.
    const outputDir = await Deno.makeTempDir({ prefix: "topology-no-check-" });
    const checking: string[] = [];
    let started = 0;
    for (const suite of laneSuites) {
      const requests = suite.units.map((unit) => ({ unit, skip: [] }));
      for (
        const invocation of await suite.command(requests, {
          root,
          outputDir,
          spoolDir: "/spool",
          baseRef: "origin/main",
        })
      ) {
        const [program, subcommand] = invocation.command;
        if (program !== Deno.execPath() || subcommand !== "test") continue;
        started++;
        const flags = invocation.command.filter((word) =>
          /^--(no-)?check(=|$)/.test(word)
        );
        if (flags.join(" ") !== "--no-check") {
          checking.push(`${suite.id} in ${invocation.cwd}: ${flags}`);
        }
      }
    }
    await Deno.remove(outputDir, { recursive: true });
    expect(checking).toEqual([]);
    // Building no `deno test` at all would pass the check above.
    expect(started).toBeGreaterThan(0);
  });

  it("checks native suites independently and avoids duplicate checks in Deno lanes", async () => {
    // The native and release workflows also run without a Deno typecheck lane.
    const written = (await commandsWrittenIn(root))
      .filter(({ command }) => startsDenoTest(command));
    expect(
      written
        .filter(({ where, command }) => {
          if (
            /^\.github\/workflows\/compiled-row-(core|publish)\.yml:/.test(
              where,
            )
          ) {
            return command.includes("--no-check");
          }
          return !/(^|\s)--no-check(\s|$)/.test(command);
        })
        .map(({ where, command }) => `${where}: ${command}`),
    ).toEqual([]);
    expect(written.length).toBeGreaterThan(0);
  });
});

describe("reading the topology as a whole", () => {
  it("names no suite a lane's measurement names could misread", () => {
    expect(checkSuiteIds(suites)).toEqual([]);
  });

  it("gives every measured set a member with lines a report can name", async () => {
    // A chosen coverage gate fails where its set's reports name no line of
    // its member, which is sound only where the member has a line a
    // report could name. Coverage with no record charges every such line,
    // so a member it charges nothing has none.
    const members = await LABS.coverage.members(root);
    for (const suite of suites) {
      for (const set of suite.measured ?? []) {
        const { uncoveredLines } = await collectMeasuredSetDebt({
          rootDir: root,
          coverage: new Map(),
          member: set.member,
          members,
          sources: LABS.coverage.sources,
        });
        expect([set.member, uncoveredLines > 0]).toEqual([set.member, true]);
      }
    }
  });
});
describe("the identity a unit nothing has recorded stands on", () => {
  it("gives the whole topology as many stand-ins as it has units", () => {
    // The property the census's own tests show over a pair of suites built
    // for it, over the repository's real suites. A gate's unit is a
    // verdict rather than lane work, so it is offered as a gate and never
    // stands in.
    const seen = census(
      suites,
      undefined,
      new Set(),
      new Set(),
      deriveDials(LABS.dials),
      LABS.coverage.excluded,
    );
    const available = suites
      .filter((suite) => suite.judges === undefined)
      .reduce(
        (total, suite) =>
          total + suite.units.length -
          suite.unavailable.filter((entry) => entry.leafName === undefined)
            .length,
        0,
      );
    const gates = suites
      .filter((suite) => suite.judges !== undefined)
      .reduce((total, suite) => total + suite.units.length, 0);
    expect(gates).toBeGreaterThan(0);
    expect(seen.manifest.entries.length).toBe(available);
    expect(new Set(seen.mandatory.keys()).size).toBe(available);
    expect(seen.gates).toHaveLength(gates);
  });
});
