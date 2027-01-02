/**
 * The repository's working-tree checks, history checks and type check.
 * Only the history suite needs a checkout with the base revision.
 */

import {
  claimsIdentity,
  commandSuite,
  type Invocation,
  type Location,
  type ReachedBy,
  type Suite,
} from "@commonfabric/ci/suite";
import { collectPathsByScope, scopesReached } from "../typecheck.ts";

/** One repository gate: what it is called, and what runs it. */
export interface Gate {
  /** The name its record carries. */
  name: string;

  /** The record kind, which is `gate` for all but formatting and linting. */
  kind: string;

  /**
   * What runs it: Deno and its arguments, written out so that
   * `check-test-shuffle` reads which subcommand each gate runs.
   */
  run: readonly string[];

  /**
   * Further arguments, for a gate that reads the base revision. `base` is
   * the revision the lane names, or nothing where it names none, which
   * leaves the gate to its own default.
   */
  args?: (context: { base: readonly string[] }) => string[];

  /**
   * The paths a change reaches this gate by, in the vocabulary
   * {@link ReachedBy} defines. A change touching one of them makes the
   * gate mandatory, ahead of everything the score chooses, and
   * `gates.test.ts` holds every gate's declaration to the two bounds
   * that vocabulary is under.
   *
   * This is not a claim about everything the gate opens. A gate whose
   * input runs to a large part of the repository names the small and
   * specific part of it, or names nothing at all and is left to the
   * score.
   *
   * Within the bounds the answer errs toward running, since a suite
   * mapping a change onto its units wrongly runs too much or too little
   * rather than reporting anything. So a gate reading a set of files
   * names the directory holding them, and a gate examining live code
   * stops at the package declaring what it examines rather than naming
   * everything that package imports.
   */
  reachedBy: ReachedBy;
}

/** The command running the task `name` of the configuration it runs in. */
function denoTask(name: string): string[] {
  return [Deno.execPath(), "task", name];
}

/** The pattern directories that hold a guest bundle. */
export const IFRAME_BUNDLE_PATTERNS: readonly string[] = [
  "patterns/examples/guest-counter/",
  "patterns/examples/guest-list/",
  "patterns/examples/learn/38-practice-room/",
  "patterns/showcase/bar-42/iframe-sound/",
  "patterns/showcase/iframe-firebreak-commons/",
  "patterns/showcase/iframe-impossible-machine/",
  "patterns/showcase/iframe-orbital-salvage-yard/",
  "patterns/showcase/iframe-ring-loops/",
  "patterns/showcase/iframe-shared-tape-lab/",
  "patterns/showcase/iframe-signal-atlas/",
  "patterns/showcase/mikas-shop/iframe-bell/",
  "patterns/showcase/mikas-shop/iframe-paper/",
  "patterns/showcase/oven-2-is-lying/iframe-surface/",
];

/** The workspace packages whose sources the guest bundles inline. */
const IFRAME_BUNDLE_PACKAGES: readonly string[] = [
  "base/bytes",
  "base/collections",
  "base/content-hash",
  "base/data-model",
  "base/iframe-sandbox",
  "base/js-values",
  "base/platform",
  "base/text",
];

/** The gates that read nothing but the working tree. */
export const WORKING_TREE_GATES: readonly Gate[] = [
  {
    name: "deno-fmt",
    kind: "format",
    run: [Deno.execPath(), "fmt", "--check"],
    // Reads every file the root configuration does not exclude.
    reachedBy: [],
  },
  {
    name: "deno-lint",
    kind: "lint",
    run: [Deno.execPath(), "lint"],
    // The same, over the extensions the linter opens.
    reachedBy: [],
  },
  {
    name: "check-test-topology",
    kind: "gate",
    run: denoTask("check-test-topology"),
    // Reads every file the repository holds for anything that looks
    // like a test, and holds the topology to what it finds. A set stated
    // here would name every directory holding code and come to all but
    // a change that touches none of it.
    reachedBy: [],
  },
  {
    name: "check-skill-facts",
    kind: "gate",
    run: denoTask("check-skill-facts"),
    // Holds every path a skill, an `AGENTS.md`, a rule or a hook script
    // cites to resolving against the tree, so a file moved or removed
    // anywhere can fail it.
    reachedBy: [],
  },
  {
    name: "check-address-examples",
    kind: "gate",
    run: denoTask("check-address-examples"),
    // Reads every Markdown document and the comments of every TypeScript
    // file, so a comment added anywhere can fail it.
    reachedBy: [],
  },
  {
    name: "check-ruling-markers",
    kind: "gate",
    run: denoTask("check-ruling-markers"),
    reachedBy: [
      // The native workflow scans all roots on every pull request. Select
      // the source trees and tests carrying rulings here as well.
      "tasks/check-ruling-markers.ts",
      "base/identity/src/",
      "runtime/core/*/src/",
      "runtime/core/harness/*/src/",
      "runtime/core/cf/tests/",
      "runtime/core/verify/tests/",
      "runtime/client/src/",
      "runtime/lib-shell/src/row/",
      "runtime/shell/src/row/",
      "base/pattern-language/src/",
      "base/pattern-language/survey/",
      "base/pattern-language/test/",
    ],
  },
  {
    name: "check-host-boundary",
    kind: "gate",
    run: denoTask("check-host-boundary"),
    reachedBy: [
      "tasks/check-host-boundary.ts",
      "runtime/core/*/src/",
      "runtime/client/src/",
      "runtime/lib-shell/src/row/",
      "runtime/shell/src/row/",
    ],
  },
  {
    name: "check-cfc-correspondence",
    kind: "gate",
    run: denoTask("check-cfc-correspondence"),
    // The CFC sources whose citations and kernel headers it reads, the
    // snapshot and the header parser, the other files
    // the CFC rule governs, which its `SPEC-PENDING` scan reads, the task
    // holding the exemptions, and the two modules it reads the tree and
    // the snapshot's shape through.
    reachedBy: [
      "runtime/core/harness/*/src/",
      "runtime/core/harness/*/tests/",
      "runtime/core/kernel/src/",
      "runtime/core/server/src/",
      "runtime/core/compiler/src/",
      "runtime/core/verify/src/",
      "runtime/core/store/src/labels/",
      "runtime/core/reference/",
      "runtime/core/exec/",
      "runtime/core/abi/",
      "runtime/agent-browsing/src/",
      "runtime/client/src/",
      "base/pattern-language/test/",
      "tasks/cfc-spec-header.ts",
      "tasks/cfc-spec-snapshot.ts",
      "tasks/check-cfc-correspondence.ts",
      "tasks/spec-snapshot.json",
      "tasks/repository-files.ts",
    ],
  },
  {
    name: "check-docs",
    kind: "gate",
    run: denoTask("check-docs"),
    // The documents holding the blocks, and the import map they
    // compile through. The historical tree is walked past: those blocks
    // reflect the API of their era. A block also compiles against this
    // repository's own modules, which is most of the packages and so
    // stays with the score.
    reachedBy: ["deno.jsonc", "docs/", "!docs/history/"],
  },
  {
    name: "check-bench-workflow",
    kind: "gate",
    run: denoTask("check-bench-workflow"),
    // The workflow holding the `deno bench` list, the module holding the
    // names, and each file named. `gates.test.ts` compares the last of
    // those against the names themselves, so a name added here without a
    // declaration fails there.
    reachedBy: [
      ".github/workflows/benchmarks.yml",
      "dashboard/bench-report.ts",
      "dashboard/machine-calibration.bench.ts",
      "base/collections/src/cache.bench.ts",
      "base/js-values/test/deep-equal.bench.ts",
      "tasks/check-bench-workflow.ts",
    ],
  },
  {
    name: "check-docs-history-index",
    kind: "gate",
    run: denoTask("check-docs-history-index"),
    // The index covers every Markdown document and names individual
    // measurement files in the performance directory.
    reachedBy: [
      "docs/history/**/*.md",
      "docs/history/development/performance/*",
      "tasks/check-docs-history-index.ts",
    ],
  },
  {
    name: "check-no-waitfor",
    kind: "gate",
    run: denoTask("check-no-waitfor"),
    // Every `integration` directory, which holds those of the packages, less
    // the package declaring the polling helper, which is out of the check's
    // scope.
    reachedBy: [
      "**/integration/",
      "!runtime/integration/",
      "tasks/check-no-waitfor.ts",
    ],
  },
  {
    name: "check-conflict-markers",
    kind: "gate",
    run: denoTask("check-conflict-markers"),
    // Reads every tracked file: a marker left behind is a mistake
    // wherever it lands.
    reachedBy: [],
  },
  {
    name: "check-test-shuffle",
    kind: "gate",
    run: denoTask("check-test-shuffle"),
    // Reads every manifest, workflow and shell script in the tree, and
    // the `deno` commands TypeScript sources write as array literals.
    reachedBy: [],
  },
  {
    name: "check-control-characters",
    kind: "gate",
    run: denoTask("check-control-characters"),
    // The same, over every tracked file the extension list does not
    // call binary.
    reachedBy: [],
  },
  {
    name: "check-iframe-bundles",
    kind: "gate",
    run: denoTask("check-iframe-bundles"),
    // What a guest bundle inlines: the patterns holding one, the
    // module of another pattern one of them imports, the sources of the
    // workspace packages the bundles draw on, and the lockfile pinning
    // the rest. The manifests decide what each import resolves to, and
    // the bundler is Deno's own, so the pin on Deno's version reaches the
    // gate too. `gates.test.ts` holds the patterns listed here to the
    // directories holding a bundle.
    reachedBy: [
      ...IFRAME_BUNDLE_PATTERNS,
      "patterns/showcase/guest-actions.mts",
      "base/pattern-language/deno.jsonc",
      "base/pattern-language/guest/",
      ...IFRAME_BUNDLE_PACKAGES.flatMap((member) => [
        `${member}/deno.jsonc`,
        `${member}/src/`,
      ]),
      "deno.jsonc",
      "deno.lock",
      "mise.toml",
      "tasks/check-iframe-bundles.ts",
      "tasks/iframe-guest-bundles.ts",
      "tasks/pattern-files.ts",
    ],
  },
  {
    name: "check-unused-deps",
    kind: "gate",
    run: denoTask("check-unused-deps"),
    // Reads every tracked code file, since the import that justifies a
    // declared dependency can sit in any of them.
    reachedBy: [],
  },
  {
    name: "check-deno-pins",
    kind: "gate",
    run: denoTask("check-deno-pins"),
    reachedBy: [
      ".github/actions/deno-setup/action.yml",
      "dashboard/Dockerfile",
      "mise.toml",
      "tasks/check-deno-pins.ts",
      "tasks/check.sh",
    ],
  },
  {
    name: "check-deno-tls",
    kind: "gate",
    run: denoTask("check-deno-tls"),
    // CI installs the Deno that mise.toml pins, so the gate checks the pin.
    // deno.jsonc grants the task its permissions.
    reachedBy: [
      ".github/actions/deno-setup/action.yml",
      "deno.jsonc",
      "mise.toml",
      "tasks/check-deno-tls.ts",
    ],
  },
  {
    name: "check-action-pins",
    kind: "gate",
    run: denoTask("check-action-pins"),
    reachedBy: [".github/", "tasks/check-action-pins.ts"],
  },
  {
    name: "check-single-copy-deps",
    kind: "gate",
    run: denoTask("check-single-copy-deps"),
    reachedBy: ["deno.lock", "tasks/check-single-copy-deps.ts"],
  },
  {
    name: "check-package-cycles",
    kind: "gate",
    run: denoTask("check-package-cycles"),
    // Reads every production module of every package for its imports,
    // which is most of the repository, and no smaller part of it
    // decides the verdict.
    reachedBy: [],
  },
  {
    name: "check-dependency-direction",
    kind: "gate",
    run: denoTask("check-dependency-direction"),
    // Reads the same imports `check-package-cycles` reads, and every
    // production pattern module besides.
    reachedBy: [],
  },
  {
    name: "check-key-creation",
    kind: "gate",
    run: denoTask("check-key-creation"),
    // Reads every tracked production source file, since a key can be made
    // in any of them.
    reachedBy: [],
  },
  {
    name: "check-completion-slots",
    kind: "gate",
    run: denoTask("check-completion-slots"),
    reachedBy: ["runtime/core/cf/"],
  },
  {
    name: "check-command-docs",
    kind: "gate",
    run: denoTask("check-command-docs"),
    reachedBy: ["runtime/core/cf/", "docs/development/cf.md"],
  },
];

/**
 * Entries of a gate's `reachedBy` that name a path the tree never holds,
 * because the path's presence is what the gate fails on. A change that adds
 * such a path has to reach the gate, and nothing else about the entry can
 * be checked against the tree.
 */
export const REACHED_BY_ABSENT_PATHS: ReadonlySet<string> = new Set([
  // TODO(danfuzz): Remove this entry, and its line in
  // `check-test-aliases`'s `reachedBy`, once the branches cut while the
  // aliases were this single file can all be expected to have merged
  // `main` — a couple of weeks after 2026-09-18.
  "tasks/test-identity-aliases.jsonl",
]);

/** Gates that read the merge base with the revision the lane names. */
export const HISTORY_GATES: readonly Gate[] = [
  {
    name: "check-test-aliases",
    kind: "gate",
    run: denoTask("check-test-aliases"),
    args: ({ base }) => [...base],
    // The alias files, and the module holding the line format the task
    // parses and the graph rules it applies; the task itself is a
    // `git show` wrapper around those. The `.jsonl` file beside the
    // directory is one the gate fails on sight, so a change adding it has
    // to reach the gate; `REACHED_BY_ABSENT_PATHS` records it as absent.
    reachedBy: [
      "base/test-support/",
      "tasks/check-test-aliases.ts",
      "tasks/repository-files.ts",
      "tasks/test-identity-aliases/",
      "tasks/test-identity-aliases.jsonl",
    ],
  },
];

/**
 * A suite of repository gates, each one unit holding one identity, which a
 * lane records from the gate's exit status.
 */
function gateSuite(
  id: string,
  gates: readonly Gate[],
  needs: readonly string[],
): Suite {
  return commandSuite({
    id,
    needs,
    scope: "repo",
    checks: gates.map((gate) => ({
      name: gate.name,
      kind: gate.kind,
      reachedBy: gate.reachedBy,
      command: (context) => [
        ...gate.run,
        ...gate.args?.({
          base: context.baseRef === undefined ? [] : [context.baseRef],
        }) ?? [],
      ],
    })),
  });
}

/**
 * The type check, one unit per package group. The store records one
 * identity per group.
 *
 * A group's check opens every module its files import, so a change can
 * alter the verdict of a group other than its own. `unitsForChange` names
 * each group whose files import a changed file, directly or through other
 * modules, as well as the group owning it.
 */
async function typecheckSuite(root: string): Promise<Suite> {
  const byScope = await collectPathsByScope(root);
  const scopes = [...byScope.keys()].sort();
  const known = new Set(scopes);
  const recordSurfaces = scopes.map((scope) => ({ kind: "typecheck", scope }));
  const reached = await scopesReached(root, byScope);
  return {
    id: "typecheck",
    recordSurfaces,
    needs: ["deno"],
    units: scopes,
    unavailable: [],
    // One `deno check` over a group records one identity.
    whole: scopes,
    unitsForChange: reached,
    locate(record): Location | undefined {
      if (!claimsIdentity({ recordSurfaces }, record.test)) return undefined;
      if (record.test.n !== "deno-check") return undefined;
      return known.has(record.test.s)
        ? { level: "unit", unit: record.test.s }
        : undefined;
    },
    command(requests, context): Promise<Invocation[]> {
      const named = requests
        .map((request) => request.unit)
        .filter((unit) => known.has(unit));
      if (named.length === 0) return Promise.resolve([]);
      return Promise.resolve([{
        command: [
          ...denoTask("check"),
          ...named.map((scope) => `--scope=${scope}`),
        ],
        cwd: context.root,
      }]);
    },
  };
}

/** Every gate suite, read from the working tree. */
export async function loadGateSuites(root: string): Promise<Suite[]> {
  return [
    // The action-pin gate asks GitHub what each pin resolves to, and
    // sixty requests an hour is what the service allows a caller with no
    // token.
    gateSuite("repo-gates", WORKING_TREE_GATES, ["deno", "github-api"]),
    gateSuite("repo-history-gates", HISTORY_GATES, ["deno", "git-history"]),
    await typecheckSuite(root),
  ];
}
