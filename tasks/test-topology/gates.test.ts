import { expect } from "@std/expect";
import { parse as parseJsonc } from "@std/jsonc";
import { dirname, fromFileUrl, relative } from "@std/path";
import { namedBenchmarkFiles } from "../check-bench-workflow.ts";
import { GOVERNED_SOURCE } from "../check-cfc-correspondence.ts";
import { checkShape } from "../check-docs-history-index.ts";
import { collectBundles } from "../check-iframe-bundles.ts";
import { normalizePatternPath } from "../pattern-files.ts";
import { repositoryFiles } from "../repository-files.ts";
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
    // A `**` segment stands for any run of directories, so every
    // package's integration tree reaches the gate reading them.
    expect(reached("runtime/navigation/integration/example.ts")).toEqual([
      "check-no-waitfor",
    ]);
    expect(reached("base/static/assets/types/dom.d.ts")).toEqual([]);
    expect(reached("runtime/core/cf/src/main.rs")).toEqual([
      "check-command-docs",
      "check-completion-slots",
      "check-host-boundary",
      "check-ruling-markers",
    ]);
    // The historical tree is taken back out of the two gates reading
    // `docs/`, since neither compiles nor reads a document in it.
    expect(reached("docs/history/INDEX.md")).toEqual([
      "check-docs-history-index",
    ]);
    expect(reached("docs/history/plans/bakery/README.md")).toEqual([
      "check-docs-history-index",
    ]);
    expect(reached("docs/history/plans/bakery/trace.json")).toEqual([]);
    // The pin reaches the gates that check it, and the gate rebuilding the
    // guest bundles, since the bundler is Deno's and the bundles inline
    // locked modules.
    expect(reached("mise.toml")).toEqual([
      "check-deno-pins",
      "check-deno-tls",
      "check-iframe-bundles",
    ]);
    // The root configuration grants the TLS check its permissions.
    expect(reached("deno.jsonc")).toContain("check-deno-tls");
    expect(reached("deno.lock")).toEqual([
      "check-iframe-bundles",
      "check-single-copy-deps",
    ]);
    // The data model's codec is inlined into every guest bundle, and a
    // guest's own modules into its bundle.
    expect(reached("base/data-model/src/codec-json/JsonCodecEngine.ts"))
      .toEqual(["check-iframe-bundles"]);
    expect(reached("base/iframe-sandbox/deno.jsonc"))
      .toEqual(["check-iframe-bundles"]);
    expect(reached("base/pattern-language/deno.jsonc"))
      .toContain("check-iframe-bundles");
    expect(reached("patterns/showcase/guest-actions.mts"))
      .toContain("check-iframe-bundles");
    expect(reached("base/pattern-language/guest/connect.ts"))
      .toContain("check-iframe-bundles");
    expect(reached("runtime/core/kernel/src/decisions/mod.rs"))
      .toContain("check-cfc-correspondence");
    expect(reached("runtime/client/src/render/mod.ts"))
      .toContain("check-cfc-correspondence");
    expect(reached("runtime/core/cf/src/main.rs"))
      .not.toContain("check-cfc-correspondence");
    // An ordinary source file reaches no gate. What runs for it is what
    // the score chose, which is what keeps this feature a fraction of a
    // lane rather than the bulk of one.
    expect(reached("runtime/navigation/src/view.ts")).toEqual([]);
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

  it("checks every file the history index links directly", async () => {
    const text = await Deno.readTextFile(root + "/docs/history/INDEX.md");
    const { entries } = checkShape(text);
    const gate = gates.find((gate) =>
      gate.name === "check-docs-history-index"
    )!;
    for (const { targets } of entries) {
      for (const target of targets) {
        if (target.endsWith("/")) continue;
        const path = "docs/history/" + target;
        expect(gate.reachedBy.some((entry) => entryNames(entry, path)), path)
          .toBe(true);
      }
    }
  });

  it("is reached by every pattern holding a guest bundle", async () => {
    // The list in the declaration is a second copy of what the tree holds,
    // so a bundle added in a directory it does not name fails here rather
    // than leaving that pattern's modules to reach the gate by nothing.
    const holding = (await collectBundles(`${root}/patterns`))
      .map(({ bundle }) =>
        `${normalizePatternPath(relative(root, dirname(bundle)))}/`
      );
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
    // Two gates hold their inputs as constants, and the declarations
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
    for (const file of namedBenchmarkFiles()) {
      found.push(reachedBy("check-bench-workflow", file));
      declared.push(`check-bench-workflow runs for ${file}`);
    }
    const governed = (await repositoryFiles(root))
      .filter((file) => GOVERNED_SOURCE.some((pattern) => pattern.test(file)));
    expect(governed).toContain(
      "runtime/core/kernel/src/decisions/mod.rs",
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
    const [invocation] = await byId("repo-history-gates").command(
      [{ unit: "check-test-aliases", skip: [] }],
      context,
    );
    expect(invocation!.command.at(-1)).toBe("check-test-aliases");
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
      [{ unit: "navigation", skip: [] }, { unit: "client", skip: [] }],
      context,
    );
    expect(invocation!.command).toContain("--scope=navigation");
    expect(invocation!.command).toContain("--scope=client");
    expect(invocation!.command).not.toContain("--scope=shell");
  });

  it("maps a changed path to the groups whose check opens it", () => {
    const typecheck = byId("typecheck");
    // Nothing imports a test, so its own group is the only one it reaches.
    expect(
      typecheck.unitsForChange!(
        new Set(["runtime/navigation/test/view.test.ts"]),
      ),
    ).toEqual(["navigation"]);
    // A module other packages import reaches their groups too, and no
    // group it imports from.
    const shared = typecheck.unitsForChange!(
      new Set(["runtime/navigation/src/index.ts"]),
    );
    expect(shared).toContain("navigation");
    expect(shared).toContain("ui");
    expect(shared).not.toContain("js-values");
    const protocol = typecheck.unitsForChange!(
      new Set(["runtime/client/src/protocol/mod.ts"]),
    );
    expect(protocol).toContain("client");
    expect(protocol).toContain("shell");
    expect(protocol).not.toContain("navigation");
    // A path no group checks makes nothing mandatory, rather than making
    // every group mandatory or throwing.
    expect(typecheck.unitsForChange!(new Set(["README.md"]))).toEqual([]);
  });

  it("declines a type-check record whose name is another gate's", () => {
    // Both record under the `typecheck` kind, so within one scope only
    // the name separates them.
    expect(
      byId("typecheck").locate({
        test: { k: "typecheck", s: "navigation", n: "cfcheck a/b.tsx" },
      }),
    ).toBeUndefined();
  });

  it("builds no command for units it does not hold", async () => {
    expect(
      await byId("typecheck").command([{ unit: "nowhere", skip: [] }], context),
    ).toEqual([]);
    // A gate suite is a command suite, which refuses a unit it does not
    // hold rather than leaving it unrun.
    await expect(
      byId("repo-gates").command([{ unit: "nowhere", skip: [] }], context),
    ).rejects.toThrow("holds no unit nowhere");
  });
});
