import { expect } from "@std/expect";
import { parse as parseJsonc } from "@std/jsonc";
import { dirname, fromFileUrl } from "@std/path";
import { DOC_DEMOS } from "../check-verb-session-sync.ts";
import { namedBenchmarkFiles } from "../check-bench-workflow.ts";
import { CAUSE_ASSIGNMENT_PARTS } from "../check-cause-assignments.ts";
import { GOVERNED_SOURCE } from "../check-cfc-correspondence.ts";
import { collectGuestBundles } from "../iframe-guest-bundles.ts";
import { matchesPatternFilter } from "../pattern-files.ts";
import { repositoryFiles } from "../repository-files.ts";
import {
  parseVintagePath,
  vintageRecordName,
  VINTAGES_DIR,
} from "../pattern-vintage-layout.ts";
import {
  type Gate,
  HISTORY_GATES,
  IFRAME_BUNDLE_PATTERNS,
  loadGateSuites,
  REACHED_BY_ABSENT_PATHS,
  WORKING_TREE_GATES,
} from "./gates.ts";
import { entryNames, type Suite } from "@commonfabric/ci/suite";
import { describe, it } from "@commonfabric/test-support/test";

const gates: readonly Gate[] = [...WORKING_TREE_GATES, ...HISTORY_GATES];

/** The gates that each compare one part of the patterns' cell numbering. */
const CAUSE_ASSIGNMENT_GATES = Array.from(
  { length: CAUSE_ASSIGNMENT_PARTS },
  (_, at) => `check-cause-assignments ${at + 1} of ${CAUSE_ASSIGNMENT_PARTS}`,
);

/**
 * The most of the tree one gate may be reached by, as a divisor. A gate
 * more than one file in eight reaches is one most changes would run.
 */
const TREE_SHARE_DIVISOR = 8;

/** The most gates one file may reach. */
const GATES_PER_FILE = 4;

const root = dirname(dirname(dirname(fromFileUrl(import.meta.url))));

const suites = await loadGateSuites(root);
const byId = (id: string): Suite => suites.find((s) => s.id === id)!;
const context = { root: "/repo", outputDir: "/out", spoolDir: "/spool" };

/**
 * Every record name the vintage gate writes for the tree's own fixtures.
 *
 * The fixture set is read from git rather than from the walk the gate
 * replays with, so what the topology claims is compared against the tree
 * rather than against a second copy of that walk. What each fixture is
 * called comes from the layout module, which is where the gate takes it
 * from as well, so the two cannot disagree about the name; the record
 * name's own spelling is held by `tasks/pattern-vintage-run.test.ts`.
 */
function vintageFixtures(): Map<string, string> {
  const listed = new Deno.Command("git", {
    args: ["-C", root, "ls-files", "-z", VINTAGES_DIR],
  }).outputSync();
  const fixtures = new Map<string, string>();
  for (const file of new TextDecoder().decode(listed.stdout).split("\0")) {
    const fixture = parseVintagePath(file);
    if (fixture !== undefined) {
      fixtures.set(vintageRecordName(fixture), fixture.path);
    }
  }
  return fixtures;
}

describe("the repository's gate suites", () => {
  it("gives the base revision to the gates whose suite asks for history", async () => {
    // A lane opens what a suite needs before it runs any of it, so which
    // suite a gate sits in decides whether the lane it runs in has
    // history to read. Both lists are built over every gate of both
    // suites, so a gate that reaches for the base revision from the suite
    // that asks for no history fails this.

    const reading: string[] = [];
    const declared: string[] = [];
    for (const suite of [byId("repo-gates"), byId("repo-history-gates")]) {
      for (const unit of suite.units) {
        const [invocation] = await suite.command([{ unit, skip: [] }], {
          ...context,
          baseRef: "origin/release",
        });
        if (invocation!.command.includes("origin/release")) reading.push(unit);
        if (suite.needs.includes("git-history")) declared.push(unit);
      }
    }
    expect(reading.toSorted()).toEqual([
      "check-baselines-append-only",
      ...CAUSE_ASSIGNMENT_GATES,
      "check-test-aliases",
    ]);
    expect(declared.toSorted()).toEqual(reading.toSorted());
  });

  it("gives a token to the gates whose suite asks the GitHub API", async () => {
    // Read off what each gate's task is allowed to reach rather than off
    // a list written here, so a gate that starts asking the service a
    // question without its suite declaring the capability fails this.
    // Without the token GitHub allows sixty requests an hour from an
    // address, which a shared runner reaches on its own.
    const { tasks } = parseJsonc(
      await Deno.readTextFile(`${root}/deno.jsonc`),
    ) as { tasks: Record<string, string> };
    const asking: string[] = [];
    const undeclared: string[] = [];
    for (const suite of [byId("repo-gates"), byId("repo-history-gates")]) {
      for (const gate of [...WORKING_TREE_GATES, ...HISTORY_GATES]) {
        if (!suite.units.includes(gate.name)) continue;
        const [, verb, named] = gate.run;
        const line = verb === "task" ? tasks[named!] ?? "" : "";
        if (!line.includes("api.github.com")) continue;
        asking.push(gate.name);
        if (!suite.needs.includes("github-api")) undeclared.push(gate.name);
      }
    }
    // Both sides are read off the tree, and the relation between them is
    // what the declaration means. The list is here as well because it is
    // what says the search found anything: a probe that matched nothing
    // would leave the relation to hold over an empty set.
    expect(asking.toSorted()).toEqual(["check-action-pins"]);
    expect(undeclared).toEqual([]);
  });

  it("reaches the gates a change names, and no others", () => {
    // Built over every gate of both suites, so a declaration wider than
    // the change fails this rather than quietly running more.
    const reached = (...changed: string[]): string[] =>
      [byId("repo-gates"), byId("repo-history-gates")]
        .flatMap((suite) => [...suite.unitsForChange!(new Set(changed))])
        .toSorted();
    expect(reached("tasks/test-identity-aliases/tags.test.ts.jsonl")).toEqual([
      "check-test-aliases",
    ]);
    expect(reached("tasks/test-identity-aliases.jsonl")).toEqual([
      "check-test-aliases",
    ]);
    // One gate reads the workflow: it holds every action the workflow uses
    // to a pinned commit.
    expect(reached(".github/workflows/deno.yml")).toEqual([
      "check-action-pins",
    ]);
    // The baselines and the patterns beside them reach one gate each,
    // rather than both reaching both.
    expect(reached("patterns/baselines/system/home/home.tsx/a.json"))
      .toEqual(["check-baselines-append-only"]);
    expect(reached("patterns/system/home/home.tsx")).toEqual([
      "check-pattern-tiers",
    ]);
    // A `**` segment stands for any run of directories, so every
    // package's integration tree reaches the gate reading them.
    expect(reached("runtime/cli/integration/verb-session-demo.sh")).toEqual([
      "check-no-waitfor",
      "check-verb-session-sync",
    ]);
    expect(reached("base/static/assets/types/dom.d.ts")).toEqual([
      "check-cfc-types",
      "check-commonfabric-types",
      "check-withheld-globals",
    ]);
    // The historical tree is taken back out of the two gates reading
    // `docs/`, since neither compiles nor reads a document in it.
    expect(reached("docs/history/INDEX.md")).toEqual([
      "check-docs-history-index",
    ]);
    // The pins reach the gate rebuilding the guest bundles, since the
    // bundler is Deno's and the bundles inline locked modules.
    expect(reached("mise.toml")).toEqual([
      "check-deno-pins",
      "check-iframe-bundles",
    ]);
    expect(reached("deno.lock")).toEqual([
      "check-iframe-bundles",
      "check-single-copy-deps",
    ]);
    // The data model's codec is inlined into every guest bundle, and a
    // guest's own modules into its bundle.
    expect(reached("base/data-model/src/codec-json/JsonCodecEngine.ts"))
      .toEqual(["check-commonfabric-types", "check-iframe-bundles"]);
    expect(reached("base/iframe-sandbox/deno.jsonc"))
      .toEqual(["check-iframe-bundles"]);
    expect(reached("patterns/showcase/iframe-signal-atlas/model.ts"))
      .toEqual(["check-iframe-bundles", "check-pattern-tiers"]);
    // The compiler a pattern's numbering is built by reaches the gate
    // comparing it with the base revision's, and the patterns it builds do
    // not: an edited pattern is never compared.
    expect(
      reached("base/ts-transformers/src/transformers/opaque-roots.ts"),
    ).toEqual(CAUSE_ASSIGNMENT_GATES);
    expect(reached("runtime/runner/src/builder/pattern.ts")).toEqual(
      CAUSE_ASSIGNMENT_GATES,
    );
    expect(reached("runtime/runner/src/builtins/sqlite/query-node.ts"))
      .toEqual(CAUSE_ASSIGNMENT_GATES);
    // Every file the CFC rule governs reaches the gate scanning it, by
    // name within its directory, and a file beside them named otherwise
    // does not.
    expect(reached("runtime/runner/test/cfc-boundary.test.ts"))
      .toContain("check-cfc-correspondence");
    expect(reached("runtime/memory/v2/cfc-label-tree.ts"))
      .toContain("check-cfc-correspondence");
    expect(reached("runtime/runner/test/acl-manager.test.ts"))
      .not.toContain("check-cfc-correspondence");
    expect(reached("runtime/memory/v2/acl-heads.ts"))
      .not.toContain("check-cfc-correspondence");
    // An ordinary source file reaches no gate. What runs for it is what
    // the score chose, which is what keeps this feature a fraction of a
    // lane rather than the bulk of one.
    expect(reached("runtime/runner/src/cell.ts")).toEqual([]);
    expect(reached("elsewhere/thing.txt")).toEqual([]);
  });

  it("holds a gate to little of the tree, and a file to few gates", async () => {
    // The two bounds that keep this feature a fraction of what a lane runs. A
    // declaration wide enough to break either places its gate in every lane on
    // the strength of what it says rather than of its new real test failures,
    // which is the decision the score exists to make. Every entry is held to
    // naming something as well, so one whose directory the tree no longer has
    // fails here rather than going quiet behind a sibling entry that still
    // matches.
    const listed = await new Deno.Command("git", {
      args: ["-C", root, "ls-files", "-z"],
    }).output();
    const files = new TextDecoder().decode(listed.stdout)
      .split("\0").filter((path) => path !== "");
    const reached = (at: string): readonly string[] =>
      [byId("repo-gates"), byId("repo-history-gates")]
        .flatMap((suite) => [...suite.unitsForChange!(new Set([at]))]);
    const share = new Map<string, number>();
    // A gate split into parts is counted once, by the task its parts run,
    // since the parts together are the one gate's work.
    const taskOf = new Map(
      gates.map((gate) => [gate.name, gate.run.join(" ")]),
    );
    let crowded: { at: string; names: readonly string[]; tasks: number } = {
      at: "",
      names: [],
      tasks: 0,
    };
    for (const at of files) {
      const names = reached(at);
      const tasks = new Set(names.map((name) => taskOf.get(name))).size;
      if (tasks > crowded.tasks) crowded = { at, names, tasks };
      for (const name of names) share.set(name, (share.get(name) ?? 0) + 1);
    }
    const over: string[] = [];
    for (const gate of gates) {
      for (const entry of gate.reachedBy) {
        const at = entry.replace(/^!/, "");
        if (REACHED_BY_ABSENT_PATHS.has(entry)) continue;
        if (!files.some((path) => entryNames(at, path))) {
          over.push(`${gate.name} names ${entry}, which the tree has not`);
        }
      }
      const reaching = share.get(gate.name) ?? 0;
      if (reaching * TREE_SHARE_DIVISOR > files.length) {
        over.push(
          `${gate.name} is reached by ${reaching} of ${files.length} files`,
        );
      }
    }
    if (crowded.tasks > GATES_PER_FILE) {
      over.push(
        `${crowded.at} reaches ${crowded.tasks} gates: ` +
          crowded.names.toSorted().join(", "),
      );
    }
    expect(over).toEqual([]);
  });

  it("is reached by every iframe pattern holding a guest bundle", async () => {
    // The list in the declaration is a second copy of what the tree holds,
    // so a bundle added in a directory it does not name fails here rather
    // than leaving that pattern's modules to reach the gate by nothing.
    const holding = (await collectGuestBundles(`${root}/patterns`))
      .map(({ bundle }) => `${dirname(bundle).slice(root.length + 1)}/`);
    expect(holding.length).toBeGreaterThan(0);
    expect(holding.toSorted()).toEqual(IFRAME_BUNDLE_PATTERNS.toSorted());
  });

  it("declares nothing for the gates whose input is most of the tree", () => {
    // No small and specific part of the tree decides any of these, so
    // each is left to the score. The list is exact, so a gate added with
    // no declaration fails here rather than joining them in silence.
    const everything = gates
      .filter((gate) => gate.reachedBy.length === 0)
      .map((gate) => gate.name)
      .toSorted();
    expect(everything).toEqual([
      "check-address-examples",
      "check-conflict-markers",
      "check-control-characters",
      "check-dependency-direction",
      "check-key-creation",
      "check-local-program",
      "check-package-cycles",
      "check-skill-facts",
      "check-test-shuffle",
      "check-test-topology",
      "check-unused-deps",
      "deno-fmt",
      "deno-lint",
    ]);
  });

  it("names paths the tree holds, as the kind the entry says", async () => {
    // A renamed input leaves the gate reachable by a path nobody edits,
    // which reads as a gate nothing touches rather than as a mistake.
    const kindOf = async (entry: string): Promise<string> => {
      try {
        const info = await Deno.stat(`${root}/${entry}`);
        return info.isDirectory ? "directory" : "file";
      } catch {
        return "missing";
      }
    };
    const found: string[] = [];
    const declared: string[] = [];
    for (const gate of gates) {
      for (const entry of gate.reachedBy) {
        const at = entry.replace(/^!/, "");
        // An entry carrying a `*` names no one path, and the bounds test
        // is what holds it to reaching something.
        if (at.includes("*")) continue;
        // A path recorded as absent is declared missing, and is held to it.
        if (REACHED_BY_ABSENT_PATHS.has(entry)) {
          found.push(`${entry} ${await kindOf(at)}`);
          declared.push(`${entry} missing`);
          continue;
        }
        found.push(`${entry} ${await kindOf(at)}`);
        declared.push(`${entry} ${at.endsWith("/") ? "directory" : "file"}`);
      }
    }
    expect(found).toEqual(declared);
  });

  it("is reached by the inputs the gates that enumerate their own name", async () => {
    // Three gates hold their inputs as constants, and the declarations
    // here are a second copy of the same facts. Comparing the copies is
    // what catches a gate that grows an input its declaration does not
    // name, which the two tests above cannot see.
    const reachedBy = (name: string, at: string): string =>
      `${name} ${
        byId("repo-gates").unitsForChange!(new Set([at])).includes(name)
          ? "runs for"
          : "misses"
      } ${at}`;
    const found: string[] = [];
    const declared: string[] = [];
    for (const { doc, demo } of DOC_DEMOS) {
      for (const at of [doc, demo]) {
        found.push(reachedBy("check-verb-session-sync", at));
        declared.push(`check-verb-session-sync runs for ${at}`);
      }
    }
    for (const file of namedBenchmarkFiles()) {
      found.push(reachedBy("check-bench-workflow", file));
      declared.push(`check-bench-workflow runs for ${file}`);
    }
    const governed = (await repositoryFiles(root))
      .filter((file) => GOVERNED_SOURCE.some((pattern) => pattern.test(file)));
    expect(governed).toContain(
      "runtime/runtime-client/src/backends/host-read-gate.ts",
    );
    for (const file of governed) {
      found.push(reachedBy("check-cfc-correspondence", file));
      declared.push(`check-cfc-correspondence runs for ${file}`);
    }
    expect(found).toEqual(declared);
  });

  it("asks the lane to record a gate's exit status under the gate's identity", async () => {
    const [invocation] = await byId("repo-gates").command(
      [{ unit: "deno-lint", skip: [] }],
      context,
    );
    // The lane turns the command's exit status into a record, so the
    // gate's identity is stated with the command rather than inferred
    // from anything.
    expect(invocation!.exitStatus).toEqual({
      k: "lint",
      s: "repo",
      n: "deno-lint",
    });
    expect(invocation!.command).toEqual([Deno.execPath(), "lint"]);
    expect(invocation!.cwd).toBe("/repo");
  });

  it("runs the two Deno subcommands as subcommands", async () => {
    // `fmt` and `lint` are subcommands of Deno rather than tasks this
    // repository defines, so a command asking for either as a task
    // prints the list of tasks that do exist and exits one. The command
    // line is the whole of what decides this.

    const suite = byId("repo-gates");
    for (
      const [unit, run] of [
        ["deno-fmt", ["fmt", "--check"]],
        ["deno-lint", ["lint"]],
      ] as const
    ) {
      const [invocation] = await suite.command([{ unit, skip: [] }], context);
      expect(invocation!.command.slice(-run.length - 1)).toEqual([
        Deno.execPath(),
        ...run,
      ]);
    }
  });

  it("gives a gate that compares against a base the base to use", async () => {
    const [invocation] = await byId("repo-history-gates").command(
      [{ unit: "check-test-aliases", skip: [] }],
      { ...context, baseRef: "origin/release" },
    );
    expect(invocation!.command.at(-1)).toBe("origin/release");
  });

  it("names no base to a gate where the lane names none", async () => {
    for (const unit of ["check-baselines-append-only", "check-test-aliases"]) {
      const [invocation] = await byId("repo-history-gates").command(
        [{ unit, skip: [] }],
        context,
      );
      expect(invocation!.command.at(-1)).toBe(unit);
    }

    const [part] = await byId("repo-history-gates").command(
      [{
        unit: `check-cause-assignments 1 of ${CAUSE_ASSIGNMENT_PARTS}`,
        skip: [],
      }],
      context,
    );
    expect(part!.command.slice(-4)).toEqual([
      "task",
      "check-cause-assignments",
      "--part",
      `1/${CAUSE_ASSIGNMENT_PARTS}`,
    ]);
  });

  it("runs a gate that belongs to a package in that package", async () => {
    const [invocation] = await byId("repo-gates").command(
      [{ unit: "check-cfc-types", skip: [] }],
      context,
    );
    expect(invocation!.cwd).toBe("/repo/base/static");
  });

  it("locates a gate by the name its record carries", () => {
    // Both gate suites record under the `gate` kind and the `repo` scope,
    // so the name is what separates one's records from the other's.
    expect(
      byId("repo-gates").locate({
        test: { k: "format", s: "repo", n: "deno-fmt" },
      }),
    ).toEqual({ level: "unit", unit: "deno-fmt" });
    expect(
      byId("repo-history-gates").locate({
        test: { k: "gate", s: "repo", n: "check-test-aliases" },
      }),
    ).toEqual({ level: "unit", unit: "check-test-aliases" });
    expect(
      byId("repo-gates").locate({
        test: { k: "gate", s: "repo", n: "check-test-aliases" },
      }),
    ).toBeUndefined();
  });

  it("checks only the package groups it was asked for", async () => {
    const typecheck = byId("typecheck");
    const [invocation] = await typecheck.command(
      [{ unit: "memory", skip: [] }, { unit: "runner", skip: [] }],
      context,
    );
    expect(invocation!.command).toContain("--scope=memory");
    expect(invocation!.command).toContain("--scope=runner");
    expect(invocation!.command).not.toContain("--scope=cli");
  });

  it("maps a changed path to the groups whose check opens it", () => {
    const typecheck = byId("typecheck");
    // Nothing imports a test, so its own group is the only one it reaches.
    expect(
      typecheck.unitsForChange!(
        new Set(["runtime/memory/test/commit-telemetry.test.ts"]),
      ),
    ).toEqual(["memory"]);
    // A module other packages import reaches their groups too, and no
    // group it imports from.
    const shared = typecheck.unitsForChange!(
      new Set(["runtime/runner/src/cell.ts"]),
    );
    expect(shared).toContain("runner");
    expect(shared).toContain("shell");
    expect(shared).not.toContain("js-values");
    // A path no group checks makes nothing mandatory, rather than making
    // every group mandatory or throwing.
    expect(typecheck.unitsForChange!(new Set(["README.md"]))).toEqual([]);
  });

  it("returns a pattern's source as what its compatibility unit runs", () => {
    const compat = byId("pattern-compat");
    expect(compat.sourcesOf?.("system/fabrichat/room.tsx")).toEqual([
      "patterns/system/fabrichat/room.tsx",
    ]);
    expect(compat.sourcesOf?.("no/such-pattern.tsx")).toEqual([]);
  });

  it("maps a changed path to the patterns whose contract it can change", () => {
    const compat = byId("pattern-compat");
    const reached = (at: string) => compat.unitsForChange!(new Set([at]));
    // A pattern's own source, though its unit is a key and not that path.
    expect(reached("patterns/system/fabrichat/room.tsx")).toContain(
      "system/fabrichat/room.tsx",
    );
    // A module the pattern imports, which is not a pattern itself.
    expect(reached("patterns/system/fabrichat/room-records.tsx")).toContain(
      "system/fabrichat/room.tsx",
    );
    // One of its recorded contracts.
    expect(
      reached("patterns/baselines/system/fabrichat/room.tsx/x.json"),
    ).toEqual(["system/fabrichat/room.tsx"]);
    // The accepted breaks reach every pattern, since removing an entry
    // changes the verdict of a pattern the list no longer names.
    expect(reached("tasks/pattern-compat-accepted-breaks.ts")).toEqual(
      [...compat.units].sort(),
    );
    // A runtime module every pattern builds on is left to a lane's choice
    // rather than making every pattern mandatory, and a path the gate
    // never reads reaches nothing.
    expect(reached("runtime/runner/src/cell.ts")).toEqual([]);
    expect(reached("README.md")).toEqual([]);
  });

  it("keeps the type check and the pattern check apart by name", () => {
    // Both record under `typecheck` and the pattern check under scope
    // `repo`, so only the name separates them.
    expect(
      byId("typecheck").locate({
        test: { k: "typecheck", s: "memory", n: "deno-check" },
      }),
    ).toEqual({ level: "unit", unit: "memory" });
    const pattern = byId("cfcheck").units[0]!;
    expect(
      byId("cfcheck").locate({
        test: { k: "typecheck", s: "repo", n: `cfcheck ${pattern}` },
      }),
    ).toEqual({ level: "unit", unit: pattern });
    expect(
      byId("typecheck").locate({
        test: { k: "typecheck", s: "repo", n: `cfcheck ${pattern}` },
      }),
    ).toBeUndefined();
    // The pattern check declines a name of its own surface that is
    // neither its suite's nor one of its patterns', rather than reading
    // the tail of any name at all as a path.
    expect(
      byId("cfcheck").locate({
        test: { k: "typecheck", s: "repo", n: "deno-check" },
      }),
    ).toBeUndefined();
    expect(
      byId("cfcheck").locate({
        test: { k: "typecheck", s: "repo", n: "cfcheck no/such/pattern.tsx" },
      }),
    ).toBeUndefined();
  });

  it("restricts a pattern gate to the patterns it was given", async () => {
    // One `--only` per pattern: the flag takes a single value, so a run
    // handed a list after one flag would be rejected by the task for the
    // second value it found.
    for (const id of ["cfcheck", "pattern-compat"]) {
      const suite = byId(id);
      const [invocation] = await suite.command(
        suite.units.slice(0, 2).map((unit) => ({ unit, skip: [] })),
        context,
      );
      const command = invocation!.command;
      expect(command.filter((word) => word === "--only")).toHaveLength(2);
      for (const [index, word] of command.entries()) {
        if (word !== "--only") continue;
        expect(command[index + 1]).not.toBe("--only");
      }
    }
  });

  it("asks a pattern gate for everything without a filter", async () => {
    // A run given every unit is the task's own unfiltered run, so what a
    // person types and what a lane given everything runs are one command.
    for (const id of ["cfcheck", "pattern-compat"]) {
      const suite = byId(id);
      const [invocation] = await suite.command(
        suite.units.map((unit) => ({ unit, skip: [] })),
        context,
      );
      expect(invocation!.command).not.toContain("--only");
    }
  });

  it("records a pattern gate's invocation under the suite's name", async () => {
    // The lane turns the command's exit status into a record under the
    // identity the invocation names, so the command itself is the task
    // alone, with nothing wrapped around it.
    const kinds = {
      cfcheck: "typecheck",
      "pattern-compat": "gate",
      "pattern-vintage": "gate",
    };
    for (const [id, kind] of Object.entries(kinds)) {
      const suite = byId(id);
      const [invocation] = await suite.command(
        [{ unit: suite.units[0]!, skip: [] }],
        context,
      );
      expect(invocation!.exitStatus).toEqual({ k: kind, s: "repo", n: id });
      expect(invocation!.command.slice(1, 3)).toEqual(["task", id]);
      expect(invocation!.command).not.toContain("run-recorded");
    }
  });

  it("holds a pattern gate's own record to the suite", () => {
    // The lane records the whole invocation under the suite's name,
    // and that duration is the run's rather than any one pattern's.
    expect(
      byId("pattern-compat").locate({
        test: { k: "gate", s: "repo", n: "pattern-compat" },
      }),
    ).toEqual({ level: "suite" });
    expect(
      byId("cfcheck").locate({
        test: { k: "typecheck", s: "repo", n: "cfcheck" },
      }),
    ).toEqual({ level: "suite" });
  });

  it("selects one pattern per `--only` the task is given", () => {
    // A lane is charged for the units it asked for, so a filter the task
    // reads more widely than the topology meant would check patterns
    // nobody paid for. The task matches a filter as a substring, and what
    // makes that exact here is that a unit is a whole path.
    const units = byId("cfcheck").units;
    const widened = units.filter((unit) => {
      const hit = units.filter((file) => matchesPatternFilter(file, unit));
      return hit.length !== 1 || hit[0] !== unit;
    });
    expect(widened).toEqual([]);
  });

  it("hands each compatibility unit an `--only` selecting that unit alone", async () => {
    // The same reasoning as the type check's, over the paths the
    // compatibility gate's units stand for, which are not all files: a
    // pattern whose file is gone is a unit too.
    const suite = byId("pattern-compat");
    const terms = await Promise.all(suite.units.map(async (unit) => {
      const [invocation] = await suite.command([{ unit, skip: [] }], context);
      const command = invocation!.command;
      return command[command.indexOf("--only") + 1]!;
    }));
    const widened = terms.filter((term) =>
      terms.filter((item) => matchesPatternFilter(item, term)).length !== 1
    );
    expect(widened).toEqual([]);
  });

  it("names the pattern type check's units the way git names a file", async () => {
    // A unit that is a path needs no `unitsForChange`: the census makes
    // it mandatory from the diff naming it, so every unit has to be a
    // path git reports, in git's own spelling.
    const cfcheck = byId("cfcheck");
    expect(cfcheck.unitsForChange).toBeUndefined();
    const listed = await new Deno.Command("git", {
      args: ["-C", root, "ls-files", "-z", "connectors", "patterns"],
    }).output();
    const tracked = new Set(
      new TextDecoder().decode(listed.stdout).split("\0"),
    );
    expect(cfcheck.units.filter((unit) => !tracked.has(unit))).toEqual([]);
    expect(cfcheck.units.length).toBeGreaterThan(0);
  });

  it("gives every fixture the tree holds a unit of its own", () => {
    // The gate writes one record per fixture under the committed vintage
    // tree, named for the fixture's test key, tier and capture stamp. The
    // fixture set is read from git rather than from the enumerator the
    // gate replays with, so this compares the claim against the tree
    // rather than against the same walk twice.
    const vintage = byId("pattern-vintage");
    const fixtures = vintageFixtures();
    expect(fixtures.size).toBeGreaterThan(0);
    for (const [name, unit] of fixtures) {
      expect(
        vintage.locate({ test: { k: "gate", s: "repo", n: name } }),
      ).toEqual({ level: "unit", unit });
    }
    expect(vintage.units.toSorted()).toEqual([...fixtures.values()].toSorted());
  });

  it("gives the replay's own record to the suite rather than a unit", () => {
    // The task's own record measures the whole replay. Counting it in a unit as
    // well as the fixtures would count that work twice.
    expect(
      byId("pattern-vintage").locate({
        test: { k: "gate", s: "repo", n: "pattern-vintage" },
      }),
    ).toEqual({ level: "suite" });
  });

  it("disowns a vintage record no fixture in the tree carries", () => {
    // These name fixtures no tree holds: the gate's own tests build them
    // in a temporary directory, and the record store carries executions
    // under them. An identity a suite claims is one a published manifest
    // carries and the publisher scores on every run, and `departed` in
    // `base/ci/src/test-selection/build.ts` drops an identity from the
    // aggregate only while no suite claims it.
    const vintage = byId("pattern-vintage");
    const stamp = "2026-07-29T12-00-00.000Z";
    for (const key of ["subject", "nested", "undeclared", "crossspace"]) {
      expect(
        vintage.locate({
          test: {
            k: "gate",
            s: "repo",
            n: `pattern-vintage vintage-gate-${key}.test.tsx pinned ${stamp}`,
          },
        }),
      ).toBeUndefined();
    }
  });

  it("replays the fixtures a lane chose, and no others", async () => {
    // Each fixture's replay is independent of the others, so `--only` can
    // restrict the run to the fixtures a lane chose.
    const vintage = byId("pattern-vintage");
    const [some] = await vintage.command(
      [{ unit: vintage.units[0]!, skip: [] }],
      context,
    );
    expect(some!.command.slice(-2)).toEqual(["--only", vintage.units[0]!]);
    expect(await vintage.command([], context)).toEqual([]);
  });

  it("passes no filter where a lane asked for every fixture", async () => {
    // The task makes the checks that need every fixture replayed only when it
    // runs with no filter.
    const vintage = byId("pattern-vintage");
    const [all] = await vintage.command(
      vintage.units.map((unit) => ({ unit, skip: [] })),
      context,
    );
    expect(all!.command).not.toContain("--only");
    expect(all!.command.at(-1)).toBe("pattern-vintage");
  });

  it("declines a type-check record whose name is another gate's", () => {
    // Both record under the `typecheck` kind, so within one scope only
    // the name separates them.
    expect(
      byId("typecheck").locate({
        test: { k: "typecheck", s: "memory", n: "cfcheck a/b.tsx" },
      }),
    ).toBeUndefined();
  });

  it("builds no command for units it does not hold", async () => {
    expect(await byId("cfcheck").command([], context)).toEqual([]);
    expect(
      await byId("typecheck").command([{ unit: "nowhere", skip: [] }], context),
    ).toEqual([]);
    // A gate suite is a command suite, which refuses a unit it does not
    // hold rather than leaving it unrun.
    await expect(
      byId("repo-gates").command([{ unit: "nowhere", skip: [] }], context),
    ).rejects.toThrow("holds no unit nowhere");
    expect(
      await byId("pattern-compat").command(
        [{ unit: "nowhere", skip: [] }],
        context,
      ),
    ).toEqual([]);
  });
});
