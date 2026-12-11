import { expect } from "@std/expect";
import { dirname, fromFileUrl, join } from "@std/path";
import { check, checkWorkflows } from "@commonfabric/ci/check-topology";
import { loadAliases } from "@commonfabric/ci/working-tree";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import type { TestRecord } from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";
import {
  candidateSurfaces,
  LABS,
  laneRerun,
  workflowRecords,
} from "./ci-repository.ts";
import { packageDirOf } from "./package-layout.ts";
import { loadTopology } from "./test-topology.ts";

/** The repository this file belongs to, whose own tree some cases read. */
const REPOSITORY = dirname(dirname(fromFileUrl(import.meta.url)));

/** A record of a test of `kind` in `scope`. */
function record(
  kind: string,
  scope: string,
  name: string,
  file?: string,
): TestRecord {
  return {
    line: "record",
    test: { k: kind, s: scope, n: name },
    outcome: "fail",
    durationMs: 1,
    ...(file === undefined ? {} : { file }),
  };
}

/** A git repository holding empty files at the paths a case names. */
async function tree(files: readonly string[]): Promise<string> {
  const root = await Deno.makeTempDir({ prefix: "surfaces-" });
  for (const file of files) {
    const at = join(root, file);
    await Deno.mkdir(dirname(at), { recursive: true });
    await Deno.writeTextFile(at, "");
  }
  const init = await new Deno.Command("git", {
    args: ["-C", root, "init", "--quiet"],
  }).output();
  expect(init.code).toBe(0);
  return root;
}

describe("ci-repository", () => {
  describe("LABS", () => {
    it("names an alias directory this tree holds, with aliases in it", async () => {
      const aliases = await loadAliases(LABS, REPOSITORY);
      expect(aliases.empty).toBe(false);
    });

    it("names the workflow file this tree defines its lanes in", async () => {
      const workflow = await Deno.readTextFile(
        join(REPOSITORY, ".github/workflows", LABS.workflow),
      );
      expect(workflow).toContain("tasks/ci.ts lane");
    });

    it("declares no surface as a fixture twice", () => {
      const paths = LABS.notTestSurfaces.map((entry) => entry.path);
      expect(new Set(paths).size).toBe(paths.length);
      expect(LABS.notTestSurfaces.every((entry) => entry.reason.length > 0))
        .toBe(true);
    });
  });

  describe("coverage members", () => {
    it("is every package in the workspace, and nothing else", async () => {
      const members = await LABS.coverage.members(REPOSITORY);
      const names = members.map((member) => member.name);
      expect(names.length).toBeGreaterThan(10);
      expect(names.every((name) => packageDirOf(name) !== undefined))
        .toBe(true);
      // The workspace file lists members with a leading "./", and the
      // coverage baselines a manifest carries do not.
      expect(names.some((name) => name.startsWith("./"))).toBe(false);
      expect(names).not.toContain("tasks");
      expect([...names].sort()).toEqual(names);
      // Each owns its own directory and records under its own scope.
      expect(members.find((member) => member.name === "base/test-support"))
        .toEqual({
          name: "base/test-support",
          scope: "test-support",
          sources: ["base/test-support"],
        });
    });

    it("names every member the exclusion list names", async () => {
      // An exclusion naming something outside the list would never be
      // printed.
      const members = new Set(
        (await LABS.coverage.members(REPOSITORY)).map((member) => member.name),
      );
      for (const excluded of LABS.coverage.excluded.keys()) {
        expect(members.has(excluded)).toBe(true);
      }
    });

    it("reads the workspace of the tree it is given", async () => {
      const root = await Deno.makeTempDir({ prefix: "members-" });
      try {
        await Deno.writeTextFile(
          join(root, "deno.jsonc"),
          '{ "workspace": ["./runtime/oven", "./tasks"] }',
        );
        expect(await LABS.coverage.members(root)).toEqual([
          { name: "runtime/oven", scope: "oven", sources: ["runtime/oven"] },
        ]);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });
  });

  describe("candidateSurfaces()", () => {
    it("finds every shape Deno takes for a test file", async () => {
      const root = await tree([
        "runtime/oven/test/bake.test.ts",
        "runtime/oven/test/glaze.test.tsx",
        "runtime/oven/test/proof_test.ts",
        "runtime/oven/test/test.ts",
        "runtime/oven/src/oven.ts",
      ]);
      try {
        expect(await candidateSurfaces(root)).toEqual([
          "runtime/oven/test/bake.test.ts",
          "runtime/oven/test/glaze.test.tsx",
          "runtime/oven/test/proof_test.ts",
          "runtime/oven/test/test.ts",
        ]);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("finds a shell script only where an integration directory holds it", async () => {
      const root = await tree([
        "runtime/cli/integration/acl.sh",
        "runtime/cli/support/release.sh",
      ]);
      try {
        expect(await candidateSurfaces(root)).toEqual([
          "runtime/cli/integration/acl.sh",
        ]);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("finds a test anywhere in the repository and nowhere it ignores", async () => {
      const root = await tree([
        ".claude/scripts/hook.test.ts",
        ".claude/worktrees/copy/runtime/oven/test/c.test.ts",
        "runtime/oven/node_modules/dep/a.test.ts",
        "runtime/oven/test/c.test.ts",
      ]);
      try {
        await Deno.writeTextFile(
          `${root}/.gitignore`,
          ".claude/worktrees/\nnode_modules/\n",
        );
        expect(await candidateSurfaces(root)).toEqual([
          ".claude/scripts/hook.test.ts",
          "runtime/oven/test/c.test.ts",
        ]);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });
  });

  describe("laneRerun()", () => {
    const members = new Map([["runner", "runtime/runner"]]);

    it("gives a rerun command for each kind of test a developer can run", () => {
      expect(laneRerun(record("unit", "runner", "a > b"), members))
        .toBe("cd runtime/runner && deno task test --filter a");
      expect(laneRerun(
        record(
          "integration",
          "shell",
          "x",
          "runtime/shell/integration/login.test.ts",
        ),
        members,
      )).toBe("deno task integration shell login");
      expect(laneRerun(
        record("pattern", "patterns", "patterns/showcase/dice/dice.test.tsx"),
        members,
      )).toBe(
        "deno task integration pattern-tests patterns/showcase/dice/dice.test.tsx",
      );
    });

    it("gives no rerun command for a test with no local command", () => {
      expect(laneRerun(record("unit", "nowhere", "a"), members))
        .toBeUndefined();
      expect(laneRerun(record("gate", "repo", "fmt"), members))
        .toBeUndefined();
      expect(laneRerun(record("integration", "cf-harness", "a"), members))
        .toBeUndefined();
    });
  });

  describe("rerunCommand()", () => {
    it("looks a unit test's member up in the workspace of the tree it is given", async () => {
      const root = await Deno.makeTempDir({ prefix: "rerun-" });
      try {
        await Deno.writeTextFile(
          join(root, "deno.jsonc"),
          '{ "workspace": ["./runtime/oven"] }',
        );
        const rerun = LABS.rerunCommand(root);
        expect(await rerun(record("unit", "oven", "bakes > a loaf")))
          .toBe("cd runtime/oven && deno task test --filter bakes");
        expect(await rerun(record("unit", "runner", "a"))).toBeUndefined();
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("gives unit tests no command where the tree declares no workspace", async () => {
      const root = await Deno.makeTempDir({ prefix: "rerun-" });
      const warn = console.warn;
      const warnings: unknown[] = [];
      console.warn = (...args: unknown[]) => warnings.push(args);
      try {
        const rerun = LABS.rerunCommand(root);
        expect(await rerun(record("unit", "oven", "a"))).toBeUndefined();
        expect(await rerun(record("unit", "oven", "b"))).toBeUndefined();
        // A test of another kind needs no workspace.
        expect(await rerun(record("pattern", "patterns", "p.test.tsx")))
          .toBe("deno task integration pattern-tests p.test.tsx");
        // The workspace is asked for once, however many unit tests fail.
        expect(warnings).toHaveLength(1);
      } finally {
        console.warn = warn;
        await Deno.remove(root, { recursive: true });
      }
    });
  });
});

describe("the workflow half of the drift guard", () => {
  it("finds no step recording by hand in this repository's workflows", async () => {
    // The lanes run every test and gate the topology declares, so the
    // workflows this repository ships record nothing of their own.
    const suites = await loadTopology(REPOSITORY);
    expect(checkWorkflows(suites, await workflowRecords(REPOSITORY))).toEqual(
      [],
    );
  });
});

describe("what the workflow half looks at", () => {
  /** A tree holding the step definitions a case names. */
  async function workflows(files: Record<string, string>): Promise<string> {
    const root = await tree([]);
    for (const [at, body] of Object.entries(files)) {
      const file = join(root, ".github", at);
      await Deno.mkdir(dirname(file), { recursive: true });
      await Deno.writeTextFile(file, body);
    }
    return root;
  }

  it("reads the identity out of a step, however the step is wrapped", async () => {
    const root = await workflows({
      "workflows/deno.yml": [
        "      - run: deno task run-recorded gate repo check-icing -- deno task x",
        "      - run: >-",
        "          deno task run-recorded lint repo deno-lint --",
        "          deno lint",
        "      - run: |",
        "          deno task run-recorded test oven bake -- \\",
        "            deno test",
      ].join("\n"),
    });
    try {
      expect((await workflowRecords(root)).map((found) => found.test)).toEqual([
        { k: "gate", s: "repo", n: "check-icing" },
        { k: "lint", s: "repo", n: "deno-lint" },
        { k: "test", s: "oven", n: "bake" },
      ]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("reads no step out of a comment naming the wrapper", async () => {
    // Both shapes a comment takes: a line of its own, and the tail of a
    // line that carries something else. Each holds a whole invocation,
    // so what keeps them out is that they are comments.
    const root = await workflows({
      "workflows/deno.yml": [
        "      # deno task run-recorded gate repo ghost -- deno task ghost",
        "      - run: deno task check # deno task run-recorded gate repo old --",
      ].join("\n"),
    });
    try {
      expect(await workflowRecords(root)).toEqual([]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("reads a step a quoted hash sits ahead of on its line", async () => {
    // A `#` the shell is handed as a character does not end the command,
    // so the step after it on that line still records and still counts.
    const root = await workflows({
      "workflows/deno.yml": [
        "      - run: |",
        '          echo "count # of things" && deno task run-recorded gate repo icing -- deno task x',
      ].join("\n"),
    });
    try {
      expect((await workflowRecords(root)).map((found) => found.test)).toEqual([
        { k: "gate", s: "repo", n: "icing" },
      ]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("reads a step a quoted hash with an escape in it sits ahead of", async () => {
    // The backslash takes the quote with it, so the quoted run has not
    // ended and the `#` inside it is still a character of the command.
    const root = await workflows({
      "workflows/deno.yml": [
        "      - run: |",
        '          echo "a \\" # b" && deno task run-recorded gate repo icing -- deno task x',
      ].join("\n"),
    });
    try {
      expect((await workflowRecords(root)).map((found) => found.test)).toEqual([
        { k: "gate", s: "repo", n: "icing" },
      ]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("reads an identity a workflow expression stands in the middle of", async () => {
    // A lane cannot be asked for an identity that is not settled until
    // the run resolves the expression, so the guard reads what is
    // written and lets no suite claim it.
    const root = await workflows({
      "workflows/deno.yml":
        "  run: deno task run-recorded unit ${{ matrix.scope }} test -- deno task test",
    });
    try {
      expect((await workflowRecords(root)).map((found) => found.test)).toEqual([
        { k: "unit", s: "${{ matrix.scope }}", n: "test" },
      ]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("reads a step whose parts are quoted rather than passing over it", async () => {
    const root = await workflows({
      "workflows/deno.yml":
        '  run: deno task run-recorded gate repo "check icing" -- deno task x',
    });
    try {
      expect((await workflowRecords(root)).map((found) => found.test.n))
        .toEqual(
          ['"check'],
        );
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("names the workflow each step is written in", async () => {
    const root = await workflows({
      "workflows/nightly.yml":
        "  run: deno task run-recorded gate repo audit -- deno task a",
      "workflows/deno.yml":
        "  run: deno task run-recorded gate repo check -- deno task b",
    });
    try {
      expect((await workflowRecords(root)).map((found) => found.where)).toEqual(
        [
          ".github/workflows/deno.yml",
          ".github/workflows/nightly.yml",
        ],
      );
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("reads a step across the line continuations that break it up", async () => {
    const root = await workflows({
      "workflows/deno.yml": [
        "      - run: |",
        "          deno task run-recorded gate \\",
        "            repo check-icing -- \\",
        "            deno task check-icing",
      ].join("\n"),
    });
    try {
      expect((await workflowRecords(root)).map((found) => found.test)).toEqual([
        { k: "gate", s: "repo", n: "check-icing" },
      ]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("reads a step a composite action runs as well as one a workflow runs", async () => {
    const root = await workflows({
      "actions/ship/action.yml":
        "  run: deno task run-recorded gate repo ship -- deno task ship",
      "workflows/deno.yml":
        "  run: deno task run-recorded gate repo check -- deno task check",
    });
    try {
      expect((await workflowRecords(root)).map((found) => found.where)).toEqual(
        [
          ".github/actions/ship/action.yml",
          ".github/workflows/deno.yml",
        ],
      );
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("reads no step out of a file that is not a step definition", async () => {
    // Only the YAML under `.github` defines steps. A document beside it
    // quoting the wrapper is prose.
    const root = await workflows({
      "workflows/README.md":
        "  run: deno task run-recorded gate repo prose -- deno task prose",
      "workflows/deno.yml":
        "  run: deno task run-recorded gate repo real -- deno task real",
    });
    try {
      expect((await workflowRecords(root)).map((found) => found.test.n))
        .toEqual(["real"]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("raises on a file ending in the middle of a recording step", async () => {
    // Three words follow the wrapper or the identity is not there to
    // read, and reading a shorter one would invent an identity.
    const root = await workflows({
      "workflows/deno.yml": "  run: deno task run-recorded gate repo",
    });
    try {
      await expect(workflowRecords(root)).rejects.toThrow(
        "ends in the middle of a recording step",
      );
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("raises on a file ending in the wrapper with no identity after it", async () => {
    const root = await workflows({
      "workflows/deno.yml": "  run: deno task run-recorded",
    });
    try {
      await expect(workflowRecords(root)).rejects.toThrow(
        "ends in the middle of a recording step",
      );
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("raises rather than reading a shorter list of definitions", async () => {
    // A directory git cannot list is not a directory that holds no steps.
    // Treating the two alike would report success over nothing at all.

    const root = await Deno.makeTempDir({ prefix: "unlisted-" });
    try {
      await Deno.mkdir(join(root, ".github"));
      await Deno.writeTextFile(
        join(root, ".github/deno.yml"),
        "  run: deno task run-recorded gate repo name",
      );
      await expect(workflowRecords(root)).rejects.toThrow(
        "not a git repository",
      );
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("finds nothing in a tree that defines no steps", async () => {
    const root = await tree([]);
    try {
      expect(await workflowRecords(root)).toEqual([]);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});

describe("running the check and saying what it found", () => {
  it("exits from the command line with the status main answers", async () => {
    // Runs the script the way `deno task check-test-topology` does, with
    // the permissions that task grants, which the calls to main() above
    // do not: they would still pass if the entry point never ran the
    // check, dropped its status, or needed a permission the task lacks.
    const run = (args: readonly string[]) =>
      runDenoCommandWithTemporaryLock({
        root: REPOSITORY,
        args: (lockPath) => [
          "run",
          "--config",
          join(REPOSITORY, "deno.jsonc"),
          "--lock",
          lockPath,
          "--allow-read",
          "--allow-env",
          "--allow-net",
          "--allow-run=git",
          "--unstable-lazy-dynamic-imports",
          join(REPOSITORY, "tasks/ci.ts"),
          "check-topology",
          ...args,
        ],
      });
    const decode = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

    const accounted = await run([]);
    expect(accounted.code).toBe(0);
    expect(decode(accounted.stdout)).toContain(
      "Topology accounts for every test surface",
    );

    const refused = await run(["--records", "a.ndjson"]);
    expect(refused.code).toBe(2);
    expect(decode(refused.stdout)).toBe("");
    expect(decode(refused.stderr)).toContain("usage:");
  });

  it("accounts for this repository's own tree", async () => {
    // The check the repository runs on itself, run the way it runs it.
    const { findings, suites } = await check({}, {
      repository: LABS,
      root: REPOSITORY,
    });
    expect(findings.filter((finding) => finding.fails)).toEqual([]);
    expect(suites).toBeGreaterThan(0);
  });
});
