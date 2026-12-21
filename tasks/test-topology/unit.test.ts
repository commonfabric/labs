import { expect } from "@std/expect";
import { SKIP_LIST_VARIABLE } from "@commonfabric/test-support/records";
import { shuffleFlag, shuffleSeed } from "@commonfabric/test-support/shuffle";
import { describe, it } from "@commonfabric/test-support/test";
import {
  coverageMembers,
  EXCLUDED_FROM_COVERAGE_GATE,
  loadUnitSuites,
} from "./unit.ts";
import type { Suite } from "@commonfabric/ci/suite";
import { packageDirOf, withoutPackageParent } from "../package-layout.ts";

/** A workspace holding the members a case describes. */
async function workspace(
  members: Record<string, {
    tasks: Record<string, unknown>;

    /**
     * The files the member holds. A record maps each file to its contents. A
     * list gives empty files, for cases that only read the list of files.
     */
    files?: readonly string[] | Record<string, string>;
  }>,
): Promise<string> {
  const root = await Deno.makeTempDir({ prefix: "unit-suite-" });
  await Deno.writeTextFile(
    `${root}/deno.jsonc`,
    JSON.stringify(
      { workspace: Object.keys(members) },
      null,
      2,
    ),
  );
  for (const [member, contents] of Object.entries(members)) {
    const dir = `${root}/${member}`;
    await Deno.mkdir(dir, { recursive: true });
    await Deno.writeTextFile(
      `${dir}/deno.json`,
      JSON.stringify({ tasks: contents.tasks }, null, 2),
    );
    const files = Array.isArray(contents.files)
      ? Object.fromEntries(contents.files.map((file) => [file, ""]))
      : contents.files ?? {};
    for (const [file, source] of Object.entries(files)) {
      const at = `${dir}/${file}`;
      await Deno.mkdir(at.slice(0, at.lastIndexOf("/")), { recursive: true });
      await Deno.writeTextFile(at, source as string);
    }
  }
  return root;
}

/** The list allowing the fixture member to run whole. */
const BAKERY_RUNS_WHOLE = new Map([
  ["./runtime/bakery", "its tests run through a runner of its own"],
]);

/** The workspace suite the lane runs. */
function workspaceUnit(suites: readonly Suite[]): Suite {
  return suites.find((suite) => suite.id === "workspace-unit")!;
}

describe("the workspace unit suites", () => {
  it("makes a file a unit where the member's task takes a subset", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test --allow-read test/*.test.ts" },
        files: ["test/glaze.test.ts", "test/proof.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).toEqual([
      "runtime/bakery/test/glaze.test.ts",
      "runtime/bakery/test/proof.test.ts",
    ]);
  });

  it("leaves plan fixtures and packaged shell tests to the native workflow", async () => {
    const root = await workspace({
      "./base/pattern-language": {
        tasks: { test: "deno test" },
        files: [
          "parity/harness.test.ts",
          "parity/parity.test.ts",
          "test/harness/plain-eval.test.ts",
          "test/harness/plan-codec.test.ts",
          "test/harness/topics.test.ts",
        ],
      },
      "./runtime/shell": {
        tasks: { test: "deno test test/*.test.ts" },
        files: [
          "test/row-assets.test.ts",
          "test/row-entry.test.ts",
          "test/row-shell-browser.test.ts",
          "test/navigation.test.ts",
        ],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).toEqual([
      "base/pattern-language/parity/harness.test.ts",
      "runtime/shell/test/navigation.test.ts",
    ]);
  });

  it("makes the member one unit where its task cannot", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno run --allow-read test/run-tests.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root, BAKERY_RUNS_WHOLE));
    expect(suite.units).toEqual(["runtime/bakery"]);
  });

  it("gives a browser half a unit of its own", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: { dependencies: ["deno-test", "browser-test"] },
          "deno-test": "deno test --allow-read test/*.test.ts",
          "browser-test": "deno run -A ../deno-web-test/cli.ts oven.test.ts",
        },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).toEqual([
      "runtime/bakery/test/glaze.test.ts",
      "runtime/bakery#browser-test",
    ]);
  });

  it("leaves a member that says it has no tests out entirely", async () => {
    const root = await workspace({
      "./runtime/bakery": { tasks: { test: "echo 'No tests defined.'" } },
    });
    expect(workspaceUnit(await loadUnitSuites(root)).units).toEqual([]);
  });

  it("leaves frozen Cell packages out of unit tests and coverage", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
      "./base/api": {
        tasks: { test: "deno test --no-check test/cell.test.ts" },
        files: ["test/cell.test.ts"],
      },
    });
    try {
      const suites = await loadUnitSuites(root);
      expect(suites.flatMap((suite) => suite.units)).toEqual([
        "runtime/bakery/test/glaze.test.ts",
      ]);
      expect((await coverageMembers(root)).map((member) => member.name))
        .toEqual(["runtime/bakery"]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("locates a record by the file its producer recorded", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(
      suite.locate({
        test: { k: "unit", s: "bakery", n: "glaze > sets" },
        file: "runtime/bakery/test/glaze.test.ts",
      }),
    ).toEqual({ level: "unit", unit: "runtime/bakery/test/glaze.test.ts" });
  });

  it("declines a record carrying a variant it does not run", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(
      suite.locate({
        test: {
          k: "unit",
          s: "bakery",
          n: "glaze > sets",
          v: "server-execution",
        },
        file: "runtime/bakery/test/glaze.test.ts",
      }),
    ).toBeUndefined();
  });

  it("declines a record whose file the tree no longer holds", async () => {
    // An identity whose file moved is unknown, and an unknown identity
    // runs; placing it on a unit that no longer exists would not.
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(
      suite.locate({
        test: { k: "unit", s: "bakery", n: "icing > sets" },
        file: "runtime/bakery/test/icing.test.ts",
      }),
    ).toBeUndefined();
  });

  it("hands the run's seed to every `deno test` it builds", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    const [invocation] = await suite.command(
      [{ unit: "runtime/bakery/test/glaze.test.ts", skip: [] }],
      { root, outputDir: "/out", spoolDir: "/spool" },
    );
    expect(invocation!.command).toContain(shuffleFlag(shuffleSeed()));
  });

  it("runs the chosen files with the member's own flags", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "ENV=test deno test --no-check test/*.test.ts" },
        files: ["test/glaze.test.ts", "test/proof.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    const outputDir = await Deno.makeTempDir({ prefix: "unit-out-" });
    const [invocation] = await suite.command(
      [{ unit: "runtime/bakery/test/glaze.test.ts", skip: [] }],
      { root, outputDir, spoolDir: "/spool" },
    );
    expect(invocation!.command).toContain("--no-check");
    expect(invocation!.command).toContain("test/glaze.test.ts");
    expect(invocation!.command).not.toContain("test/proof.test.ts");
    expect(invocation!.env?.ENV).toBe("test");
    expect(invocation!.results).toEqual({ kind: "unit", scope: "bakery" });
  });

  it("names a skip list only where something inside a unit is skipped", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    const outputDir = await Deno.makeTempDir({ prefix: "unit-out-" });
    const [whole] = await suite.command(
      [{ unit: "runtime/bakery/test/glaze.test.ts", skip: [] }],
      { root, outputDir, spoolDir: "/spool" },
    );
    expect(whole!.env?.[SKIP_LIST_VARIABLE]).toBeUndefined();
    expect(whole!.command.filter((word) => word.startsWith("--allow-read")))
      .toEqual([]);

    const [partial] = await suite.command(
      [{
        unit: "runtime/bakery/test/glaze.test.ts",
        skip: ["glaze > sets overnight"],
      }],
      { root, outputDir, spoolDir: "/spool" },
    );
    const listPath = partial!.env?.[SKIP_LIST_VARIABLE];
    expect(listPath).toBeDefined();
    expect(JSON.parse(await Deno.readTextFile(listPath!))).toEqual({
      "runtime/bakery/test/glaze.test.ts": ["glaze > sets overnight"],
    });
    expect(partial!.command).toContain(`--allow-read=${listPath}`);
  });
});

describe("running a member that cannot be handed a subset", () => {
  it("runs the member's own task, and registers nothing as ignored", async () => {
    // The skip list the test module reads is keyed by the file that registered each
    // test. This unit is the member's own directory, which is not such a file,
    // so the lane writes no skip list for it.

    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno run --allow-read test/run-tests.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root, BAKERY_RUNS_WHOLE));
    const outputDir = await Deno.makeTempDir({ prefix: "unit-out-" });
    const [invocation] = await suite.command(
      [{ unit: "runtime/bakery", skip: ["glaze > sets overnight"] }],
      { root, outputDir, spoolDir: "/spool" },
    );
    expect(invocation!.command).toEqual([Deno.execPath(), "task", "test"]);
    expect(invocation!.env?.[SKIP_LIST_VARIABLE]).toBeUndefined();
    expect(suite.whole).toContain("runtime/bakery");
  });

  it("enumerates a member whose task runs the batch runner", async () => {
    // The runner walks a directory and runs the files it finds there. A lane
    // takes that directory and runs the files it chose, so the member is read
    // a file at a time like any other.

    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: "deno run --allow-read " +
            "../../tasks/run-test-batches.ts . " +
            "-- --no-check -A",
        },
        files: ["test/glaze.test.ts", "test/proof.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).toEqual([
      "runtime/bakery/test/glaze.test.ts",
      "runtime/bakery/test/proof.test.ts",
    ]);
    expect(suite.whole).toEqual([]);
  });

  it("runs the files the runner sets apart in a `deno test` each", async () => {
    // A serial file cannot run beside another test file in one process, and an
    // all-access file needs every permission. A lane that selects some of each
    // runs them apart, as the runner does, each with a skip list of its own.

    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: "deno run --allow-read " +
            "../../tasks/run-test-batches.ts . " +
            "--serial='**/*.serial.test.ts' --all-access=test/oven.test.ts " +
            "-- --no-check --parallel --allow-read",
        },
        files: [
          "test/glaze.test.ts",
          "test/oven.test.ts",
          "test/proof.serial.test.ts",
        ],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.whole).toEqual([]);
    const outputDir = await Deno.makeTempDir({ prefix: "unit-out-" });
    const invocations = await suite.command(
      [
        { unit: "runtime/bakery/test/proof.serial.test.ts", skip: ["rises"] },
        { unit: "runtime/bakery/test/oven.test.ts", skip: [] },
        { unit: "runtime/bakery/test/glaze.test.ts", skip: [] },
      ],
      { root, outputDir, spoolDir: "/spool" },
    );
    const files = invocations.map((invocation) =>
      invocation.command.filter((word) => word.endsWith(".test.ts"))
    );
    expect(files).toEqual([
      ["test/glaze.test.ts"],
      ["test/oven.test.ts"],
      ["test/proof.serial.test.ts"],
    ]);
    const [plain, allAccess, serial] = invocations;
    expect(plain!.command).toContain("--parallel");
    expect(plain!.command).toContain("--allow-read");
    expect(allAccess!.command).toContain("--allow-all");
    expect(allAccess!.command).not.toContain("--allow-read");
    expect(serial!.command).not.toContain("--parallel");
    expect(serial!.command).toContain("--allow-read");
    expect(invocations.map((invocation) => invocation.results)).toEqual(
      Array(3).fill({ kind: "unit", scope: "bakery" }),
    );
    expect(plain!.env?.[SKIP_LIST_VARIABLE]).toBeUndefined();
    expect(
      JSON.parse(await Deno.readTextFile(serial!.env![SKIP_LIST_VARIABLE]!)),
    ).toEqual({ "runtime/bakery/test/proof.serial.test.ts": ["rises"] });
  });

  it("refuses a member whose serial glob names no file", async () => {
    // Such a glob is a file renamed from under the task, which would
    // otherwise run beside the rest under `--parallel`.

    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: "deno run --allow-read " +
            "../../tasks/run-test-batches.ts . " +
            "--serial=test/proof.serial.test.ts -- --no-check --parallel",
        },
        files: ["test/glaze.test.ts", "test/proof.test.ts"],
      },
    });
    await expect(loadUnitSuites(root)).rejects.toThrow(
      "No test file in `./runtime/bakery` matches " +
        "`test/proof.serial.test.ts`.",
    );
  });

  it("builds one `deno test` where the files all need the same flags", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: "deno run --allow-read " +
            "../../tasks/run-test-batches.ts . " +
            "--serial='**/*.serial.test.ts' -- --no-check --parallel",
        },
        files: ["test/glaze.test.ts", "test/proof.serial.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    const invocations = await suite.command(
      [{ unit: "runtime/bakery/test/glaze.test.ts", skip: [] }],
      { root, outputDir: "/out", spoolDir: "/spool" },
    );
    expect(invocations).toHaveLength(1);
    expect(invocations[0]!.command).toContain("--parallel");
  });

  it("declares a browser half whole, since its runner takes no list", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: { dependencies: ["deno-test", "browser-test"] },
          "deno-test": "deno test --allow-read test/*.test.ts",
          "browser-test": "deno run -A ../deno-web-test/cli.ts oven.test.ts",
        },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.whole).toEqual(["runtime/bakery#browser-test"]);
  });

  it("accounts for the files the browser half's task names", async () => {
    // A member that splits its halves by a name keeps the browser files
    // out of the `deno test` run, and the browser half is one unit
    // whatever it holds. Without saying so, those files would be test
    // files no suite claims, and the drift guard would fail on them.

    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: { dependencies: ["deno-test", "browser-test"] },
          "deno-test": "deno test --allow-read --ignore='**/*.browser.test.ts'",
          "browser-test":
            "deno run -A ../deno-web-test/cli.ts **/*.browser.test.ts",
        },
        files: ["test/glaze.test.ts", "test/oven.browser.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).toContain("runtime/bakery/test/glaze.test.ts");
    expect(suite.units).not.toContain(
      "runtime/bakery/test/oven.browser.test.ts",
    );
    expect(suite.sources).toEqual([
      "runtime/bakery/test/oven.browser.test.ts",
    ]);
  });

  it("returns the files its browser half runs, and none for a file unit", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: { dependencies: ["deno-test", "browser-test"] },
          "deno-test": "deno test --allow-read --ignore='**/*.browser.test.ts'",
          "browser-test":
            "deno run -A ../deno-web-test/cli.ts **/*.browser.test.ts",
        },
        files: ["test/glaze.test.ts", "test/oven.browser.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.sourcesOf?.("runtime/bakery#browser-test")).toEqual([
      "runtime/bakery/test/oven.browser.test.ts",
    ]);
    expect(suite.sourcesOf?.("runtime/bakery/test/glaze.test.ts")).toEqual(
      [],
    );
  });

  it("returns the test files of a member that runs whole, and none of a member nested in it", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno run -A test/run-tests.ts" },
        files: ["test/glaze.test.ts", "test/run-tests.ts", "src/glaze.ts"],
      },
      "./runtime/bakery/oven": {
        tasks: { test: "deno test test/*.test.ts" },
        files: ["test/heat.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root, BAKERY_RUNS_WHOLE));
    expect(suite.sourcesOf?.("runtime/bakery")).toEqual([
      "runtime/bakery/test/glaze.test.ts",
    ]);
    expect(suite.sourcesOf?.("runtime/bakery/oven/test/heat.test.ts"))
      .toEqual([]);
  });

  it("leaves out a file neither half of a split member runs", async () => {
    // A task naming its own paths passes over everything outside them,
    // and what it passes over is not what the browser half runs, so a
    // file outside both halves' paths is claimed by neither.

    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: { dependencies: ["deno-test", "browser-test"] },
          "deno-test":
            "deno test --allow-read --ignore='**/*.browser.test.ts' test",
          "browser-test":
            "deno run -A ../deno-web-test/cli.ts **/*.browser.test.ts",
        },
        files: [
          "test/glaze.test.ts",
          "test/oven.browser.test.ts",
          "integration/proof.test.ts",
        ],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).not.toContain(
      "runtime/bakery/integration/proof.test.ts",
    );
    expect(suite.sources).toEqual([
      "runtime/bakery/test/oven.browser.test.ts",
    ]);
  });

  it("throws for a browser half whose task names no files it can read", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: { dependencies: ["deno-test", "browser-test"] },
          "deno-test": "deno test --allow-read --ignore='**/*.browser.test.ts'",
          "browser-test": "deno run -A ../deno-web-test/cli.ts",
        },
        files: ["test/glaze.test.ts", "test/oven.browser.test.ts"],
      },
    });
    await expect(loadUnitSuites(root)).rejects.toThrow(
      "`./runtime/bakery`'s `browser-test` task names no files the " +
        "topology can read.",
    );
  });

  it("leaves out a file the Deno-only half ignores for another suite", async () => {
    // Another suite runs `integration/`, so the ignore that keeps it out
    // of the `deno test` run does not make it the browser half's.

    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: { dependencies: ["deno-test", "browser-test"] },
          "deno-test": "deno test --allow-read --ignore='integration' " +
            "--ignore='**/*.browser.test.ts' .",
          "browser-test":
            "deno run -A ../deno-web-test/cli.ts **/*.browser.test.ts",
        },
        files: [
          "test/glaze.test.ts",
          "test/oven.browser.test.ts",
          "integration/proof.test.ts",
        ],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).toEqual([
      "runtime/bakery/test/glaze.test.ts",
      "runtime/bakery#browser-test",
    ]);
    expect(suite.sources).toEqual([
      "runtime/bakery/test/oven.browser.test.ts",
    ]);
  });

  it("runs the browser half through the task that owns it", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: { dependencies: ["deno-test", "browser-test"] },
          "deno-test": "deno test --allow-read test/*.test.ts",
          "browser-test": "deno run -A ../deno-web-test/cli.ts oven.test.ts",
        },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    const outputDir = await Deno.makeTempDir({ prefix: "unit-out-" });
    const made = await suite.command(
      [
        { unit: "runtime/bakery#browser-test", skip: [] },
        { unit: "runtime/bakery/test/glaze.test.ts", skip: [] },
      ],
      { root, outputDir, coverageDir: "/cov", spoolDir: "/spool" },
    );
    expect(made.length).toBe(2);
    expect(made.some((i) => i.command.includes("browser-test"))).toBe(true);
    // Each member's profiles go somewhere of their own, which is what
    // keeps one measured set's number out of another's.
    expect(made[0]!.env?.DENO_COVERAGE_DIR).toBe("/cov/runtime__bakery");
  });

  it("locates a browser record on the half that produced it", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          test: { dependencies: ["deno-test", "browser-test"] },
          "deno-test": "deno test test/glaze.test.ts",
          "browser-test": "deno run -A ../deno-web-test/cli.ts oven.test.ts",
        },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(
      suite.locate({ test: { k: "browser", s: "bakery", n: "oven > heats" } }),
    ).toEqual({ level: "unit", unit: "runtime/bakery#browser-test" });
  });

  it("gives a member with only a browser half no whole-member unit", async () => {
    // There is no Deno-only task for a `deno task test` to run, so a
    // whole-member unit would dispatch a task that does not exist.
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          "browser-test": "deno run -A ../deno-web-test/cli.ts a.test.ts",
        },
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).toEqual(["runtime/bakery#browser-test"]);
  });

  it("returns no source for a unit no member holds", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno run -A test/run-tests.ts" },
        files: ["test/glaze.test.ts", "test/run-tests.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root, BAKERY_RUNS_WHOLE));
    expect(suite.sourcesOf?.("runtime/bakery")).toEqual([
      "runtime/bakery/test/glaze.test.ts",
    ]);
    expect(suite.sourcesOf?.("runtime/elsewhere")).toEqual([]);
  });

  it("builds nothing for a unit no member holds", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(
      await suite.command([{ unit: "runtime/elsewhere", skip: [] }], {
        root,
        outputDir: "/out",
        spoolDir: "/spool",
      }),
    ).toEqual([]);
  });
});

describe("what the unit suites decline to claim", () => {
  it("declines a record from a scope no member covers", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(
      suite.locate({ test: { k: "unit", s: "elsewhere", n: "bakes" } }),
    ).toBeUndefined();
  });

  it("declines a record from a member with no Deno-only half", async () => {
    // Its unit-kind records would have nowhere to go: the member runs
    // only a browser half, and that half records under `browser`.
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          "browser-test": "deno run -A ../deno-web-test/cli.ts a.test.ts",
        },
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(
      suite.locate({ test: { k: "unit", s: "bakery", n: "bakes" } }),
    ).toBeUndefined();
    expect(
      suite.locate({ test: { k: "browser", s: "bakery", n: "bakes" } }),
    ).toEqual({ level: "unit", unit: "runtime/bakery#browser-test" });
  });
});

describe("the measured sets a unit suite declares", () => {
  it("gives a member one set over its own files", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/*.test.ts" },
        files: ["test/glaze.test.ts", "test/proof.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.measured).toEqual([{
      member: "runtime/bakery",
      reachedBy: ["runtime/bakery/"],
      units: [
        "runtime/bakery/test/glaze.test.ts",
        "runtime/bakery/test/proof.test.ts",
      ],
    }]);
  });

  it("gives a member whose task runs whole a set over that one unit", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno run -A test/run-tests.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root, BAKERY_RUNS_WHOLE));
    expect(suite.measured?.[0]?.units).toEqual(["runtime/bakery"]);
  });

  it("covers a member added to the workspace with no other edit", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
      "./runtime/cellar": {
        tasks: { test: "deno test test/rack.test.ts" },
        files: ["test/rack.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.measured?.map((set) => set.member))
      .toEqual(["runtime/bakery", "runtime/cellar"]);
  });

  it("covers a member at whatever depth it sits", async () => {
    const root = await workspace({
      "./runtime/connectors/github": {
        tasks: { test: "deno test test/issue.test.ts" },
        files: ["test/issue.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.measured?.[0]?.member).toBe("runtime/connectors/github");
  });

  it("leaves a nested member's tree out of the outer member's reach", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/shape.test.ts" },
        files: ["test/shape.test.ts"],
      },
      "./runtime/bakery/cellar": {
        tasks: { test: "deno test test/rack.test.ts" },
        files: ["test/rack.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    const outer = suite.measured?.find((set) =>
      set.member === "runtime/bakery"
    );
    expect(outer?.reachedBy).toEqual([
      "runtime/bakery/",
      "!runtime/bakery/cellar/",
    ]);
  });

  it("leaves a member on the exclusion list without a set", async () => {
    const excluded = [...EXCLUDED_FROM_COVERAGE_GATE.keys()]
      .find((member) => !withoutPackageParent(member).includes("/"))!;
    const root = await workspace({
      [`./${excluded}`]: {
        tasks: { test: "deno test test/one.test.ts" },
        files: ["test/one.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.measured).toBeUndefined();
  });

  it("leaves a member outside every package without a set", async () => {
    const root = await workspace({
      "./tools/bakery": {
        tasks: { test: "deno test test/one.test.ts" },
        files: ["test/one.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.measured).toBeUndefined();
  });

  it("measures a member's Deno-only half and never its browser unit", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          "deno-test": "deno test test/glaze.test.ts",
          "browser-test": "deno run -A ../deno-web-test/cli.ts oven.test.ts",
          test: "deno task deno-test && deno task browser-test",
        },
        files: ["test/glaze.test.ts", "oven.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).toContain("runtime/bakery#browser-test");
    expect(suite.measured?.[0]?.units)
      .toEqual(["runtime/bakery/test/glaze.test.ts"]);
  });

  it("leaves a member with only a browser half without a set", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          "browser-test": "deno run -A ../deno-web-test/cli.ts oven.test.ts",
        },
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.measured).toBeUndefined();
  });
});

describe("where a unit suite writes its coverage profiles", () => {
  it("names a directory for the member, under the batch's directory", async () => {
    const root = await workspace({
      "./runtime/connectors/github": {
        tasks: { test: "deno test test/issue.test.ts" },
        files: ["test/issue.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    const [invocation] = await suite.command(
      [{ unit: "runtime/connectors/github/test/issue.test.ts", skip: [] }],
      {
        root,
        outputDir: "/out",
        spoolDir: "/spool",
        coverageDir: "/cov",
      },
    );
    expect(invocation?.env?.DENO_COVERAGE_DIR)
      .toBe("/cov/runtime__connectors__github");
  });

  it("writes nothing for a member the run is not measuring", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    const [invocation] = await suite.command(
      [{ unit: "runtime/bakery/test/glaze.test.ts", skip: [] }],
      {
        root,
        outputDir: "/out",
        spoolDir: "/spool",
        coverageDir: "/cov",
        measuredMembers: new Set(["runtime/cellar"]),
      },
    );
    expect(invocation?.env?.DENO_COVERAGE_DIR).toBeUndefined();
  });

  it("keeps the browser half out of the member's measured directory", async () => {
    // The browser unit is not one of the set's units, so what it reached
    // must not move the set's number: a lane that happened to select it
    // would otherwise measure something a lane that did not would miss.
    const root = await workspace({
      "./runtime/bakery": {
        tasks: {
          "deno-test": "deno test test/glaze.test.ts",
          "browser-test": "deno run -A ../deno-web-test/cli.ts oven.test.ts",
          test: "deno task deno-test && deno task browser-test",
        },
        files: ["test/glaze.test.ts", "oven.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    const made = await suite.command(
      [
        { unit: "runtime/bakery/test/glaze.test.ts", skip: [] },
        { unit: "runtime/bakery#browser-test", skip: [] },
      ],
      { root, outputDir: "/out", spoolDir: "/spool", coverageDir: "/cov" },
    );
    const browser = made.find((one) => one.command.includes("browser-test"))!;
    const deno = made.find((one) => !one.command.includes("browser-test"))!;
    expect(deno.env?.DENO_COVERAGE_DIR).toBe("/cov/runtime__bakery");
    expect(browser.env?.DENO_COVERAGE_DIR).toBeUndefined();
  });

  it("writes nothing at all where the batch is not being measured", async () => {
    const root = await workspace({
      "./runtime/bakery": {
        tasks: { test: "deno test test/glaze.test.ts" },
        files: ["test/glaze.test.ts"],
      },
    });
    const suite = workspaceUnit(await loadUnitSuites(root));
    const [invocation] = await suite.command(
      [{ unit: "runtime/bakery/test/glaze.test.ts", skip: [] }],
      { root, outputDir: "/out", spoolDir: "/spool" },
    );
    expect(invocation?.env?.DENO_COVERAGE_DIR).toBeUndefined();
  });
});

describe("a member whose tests a lane cannot hand a file list", () => {
  /** A member whose Deno-only half is the task given. */
  function bakery(denoTest: string) {
    return {
      "./runtime/bakery": {
        tasks: {
          test: "deno run -A ../../tasks/run-member-tests.ts deno-test",
          "deno-test": denoTest,
        },
        files: ["test/glaze.test.ts", "test/proof.test.ts"],
      },
    };
  }

  /** What loading throws for the fixture member when it is not listed. */
  const UNLISTED = "A lane cannot hand `./runtime/bakery`'s tests a file " +
    "list, so it would run the member whole";

  it("throws for one naming its own import map, where nothing records it", async () => {
    // Run whole, the member's tests would run in a lane that reads no
    // results for them, so they would pass there and record nothing.

    const root = await workspace(
      bakery("deno test -A --import-map ./test-map.json ."),
    );
    await expect(loadUnitSuites(root)).rejects.toThrow(UNLISTED);
  });

  it("throws for one joining commands, where nothing records it", async () => {
    const root = await workspace(bakery("(deno test -A .) && deno check ."));
    await expect(loadUnitSuites(root)).rejects.toThrow(UNLISTED);
  });

  it("throws for a runner of the member's own, where nothing records it", async () => {
    // What the runner starts is out of the lane's sight, so whether it
    // records anything is for the entry's reason to answer.

    const root = await workspace(bakery("deno run -A test/run-tests.ts"));
    await expect(loadUnitSuites(root)).rejects.toThrow(UNLISTED);
  });

  it("reads the same tests a file at a time without the import map", async () => {
    const root = await workspace(bakery("deno test -A ."));
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).toEqual([
      "runtime/bakery/test/glaze.test.ts",
      "runtime/bakery/test/proof.test.ts",
    ]);
    expect(suite.whole).toEqual([]);
  });

  it("gives no unit to one whose task reaches no test file", async () => {
    // Its task is one a lane can hand a file list, so nothing about it runs
    // whole. A unit for it would run the task with nothing reading its
    // results.

    const root = await workspace(bakery("deno test -A test/missing.test.ts"));
    const suite = workspaceUnit(await loadUnitSuites(root));
    expect(suite.units).toEqual([]);
    expect(suite.whole).toEqual([]);
    expect(suite.measured).toBeUndefined();
  });

  it("runs one whole where the list allows it", async () => {
    const root = await workspace(
      bakery("deno test -A --import-map ./test-map.json ."),
    );
    const suite = workspaceUnit(
      await loadUnitSuites(root, BAKERY_RUNS_WHOLE),
    );
    expect(suite.units).toEqual(["runtime/bakery"]);
    expect(suite.whole).toEqual(["runtime/bakery"]);
  });

  it("throws for a listed member whose tests a lane can read", async () => {
    const root = await workspace(bakery("deno test -A ."));
    await expect(loadUnitSuites(root, BAKERY_RUNS_WHOLE)).rejects.toThrow(
      "`./runtime/bakery` is listed in `RUNS_WHOLE`, and a lane can hand " +
        "its tests a file list.",
    );
  });

  it("throws for a listed member the workspace does not hold", async () => {
    const root = await workspace(bakery("deno test -A ."));
    await expect(
      loadUnitSuites(
        root,
        new Map([["./runtime/pantry", "its tests need the map"]]),
      ),
    ).rejects.toThrow(
      "`RUNS_WHOLE` lists members the workspace does not hold: " +
        "`./runtime/pantry`.",
    );
  });
});

describe("the coverage exclusion list", () => {
  it("gives every excluded member a reason", () => {
    for (const [member, { reason }] of EXCLUDED_FROM_COVERAGE_GATE) {
      expect(packageDirOf(member)).not.toBe(undefined);
      expect(reason.length).toBeGreaterThan(0);
    }
  });

  it("gives `source` as the kind of a member on the list for what measures it", () => {
    expect(EXCLUDED_FROM_COVERAGE_GATE.get("runtime/deno-web-test")?.kind)
      .toBe(
        "source",
      );
  });

  it("gives no kind for a member not on the list", () => {
    expect(EXCLUDED_FROM_COVERAGE_GATE.get("runtime/ui")?.kind)
      .toBeUndefined();
  });
});

describe("coverageMembers()", () => {
  it("returns each member inside a package directory, sorted, owning its own directory under its own scope", async () => {
    const root = await workspace({
      "./runtime/oven": { tasks: {} },
      "./base/flour": { tasks: {} },
      "./runtime/connectors/github": { tasks: {} },
    });
    try {
      expect(await coverageMembers(root)).toEqual([
        { name: "base/flour", scope: "flour", sources: ["base/flour"] },
        {
          name: "runtime/connectors/github",
          scope: "connectors/github",
          sources: ["runtime/connectors/github"],
        },
        { name: "runtime/oven", scope: "oven", sources: ["runtime/oven"] },
      ]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("returns no member outside a package directory", async () => {
    const root = await workspace({
      "./tasks": { tasks: {} },
      "./scripts/bakery": { tasks: {} },
      "./runtime/oven": { tasks: {} },
    });
    try {
      expect((await coverageMembers(root)).map((member) => member.name))
        .toEqual(["runtime/oven"]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});
