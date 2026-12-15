/**
 * The repository type check, run per package. Each owning scope's paths are
 * checked as their own `deno check` invocation, timed and recorded as that
 * scope's `typecheck`-kind test, the way cfcheck records each pattern it
 * checks; the invocations run concurrently and any failure fails the whole
 * task. tasks/check.sh owns the Deno version gate and delegates
 * here.
 *
 * Every `deno test` runs under `--no-check`, so the paths listed here are
 * the only type check a test file, and anything it loads, gets; the lanes
 * run this task as the `typecheck` suite. `UNCHECKED_TREES` records what
 * the list leaves out, and why. Removing a path removes the checking this
 * task gives it.
 */

import { expandGlob, walkSync } from "@std/fs";
import { parse as parseJsonc } from "@std/jsonc";
import * as path from "@std/path";

import {
  readDenoConfig,
  runDenoCheckWithTemporaryConfig,
} from "@commonfabric/test-support/isolated-deno";
import { FragmentWriter } from "@commonfabric/test-support/records";

import {
  packageDirOf,
  ROW_PATTERNS_DIR,
  withoutPackageParent,
} from "./package-layout.ts";
import { readWorkspaceMembers } from "./workspace-tests.ts";

// Directory paths (no glob expansion needed).
const DIRS = [
  ".claude/scripts",
  "base/async",
  "base/bytes",
  "base/collections",
  "docs",
  "runtime/agent-runner",
  "base/api",
  "runtime/cf-harness",
  "runtime/cli",
  "connectors/agents/connector",
  "connectors/agents/debug-view",
  "connectors/agents/host",
  "connectors/github/activity-view",
  "connectors/github/connector",
  "connectors/github/host",
  "base/content-hash",
  "dashboard",
  "base/data-model",
  "base/data-model-schema",
  "runtime/deno-web-test",
  "base/felt",
  "base/github-webhooks",
  "runtime/fuse",
  "runtime/generated-patterns",
  "base/home-schemas",
  "runtime/html",
  "base/identity",
  "base/iframe-sandbox",
  "runtime/integration",
  "base/js-compiler",
  "base/js-values",
  "base/json",
  "runtime/lib-shell",
  "base/llm",
  "base/logger",
  "runtime/memory",
  "runtime/navigation",
  "base/pattern-compiler",
  "base/pattern-contract",
  "base/pattern-language",
  "base/ui-handles",
  ROW_PATTERNS_DIR,
  "patterns/apps/annotation",
  "patterns/apps/annotation-manager",
  "patterns/apps/bookmarks",
  "patterns/apps/budget-tracker",
  "patterns/apps/cheeseboard",
  "patterns/apps/contacts",
  "patterns/apps/deep-research",
  "patterns/apps/image-analysis",
  "patterns/apps/self-improving-classifier",
  "patterns/apps/shopping-list",
  "patterns/apps/store-mapper",
  "patterns/apps/topics/tools",
  "patterns/apps/weekly-calendar",
  "patterns/dev/cell-link",
  "patterns/dev/default-app-ben",
  "patterns/dev/checks",
  "patterns/dev/factory-outputs/vehicles.ts",
  "patterns/dev/gideon-tests",
  "patterns/dev/nested-map-ifelse-test",
  "patterns/dev/render-test",
  "patterns/dev/self-reference-test",
  "patterns/dev/test",
  "patterns/examples/arbitrary-wish-example",
  "patterns/examples/array-in-cell-with-remove-editable",
  "patterns/examples/aside",
  "patterns/examples/cf-chart-demo",
  "patterns/examples/cf-checkbox-cell",
  "patterns/examples/cf-code-editor-cell",
  "patterns/examples/cf-picker",
  "patterns/examples/cf-render",
  "patterns/examples/cf-render-subpath",
  "patterns/examples/cf-tags",
  "patterns/examples/clock",
  "patterns/examples/compiler",
  "patterns/examples/drag-drop-demo",
  "patterns/examples/examples.test.tsx",
  "patterns/examples/fetch-json",
  "patterns/examples/fetch-program-test",
  "patterns/examples/form-demo",
  "patterns/examples/group-chat-lobby",
  "patterns/examples/group-chat-room",
  "patterns/examples/image",
  "patterns/examples/instantiate-pattern",
  "patterns/examples/link-preview",
  "patterns/examples/llm",
  "patterns/examples/map-demo",
  "patterns/examples/mobile-app-demo",
  "patterns/examples/multi-option-selection",
  "patterns/examples/nested-counter",
  "patterns/examples/nested-mentionables",
  "patterns/examples/output_schema",
  "patterns/examples/pattern-index",
  "patterns/examples/phonetic-speller",
  "patterns/examples/profile-aware-writer",
  "patterns/examples/profile-roster-live-demo",
  "patterns/examples/queue-test",
  "patterns/examples/reactive-now",
  "patterns/examples/suggestion-test",
  "patterns/examples/summary-index-tester",
  "patterns/examples/text-swapper",
  "patterns/examples/ui-variants",
  "patterns/examples/wish-note-example",
  "patterns/examples/write-and-run",
  "patterns/integration",
  "patterns/showcase/battleship",
  "patterns/showcase/dice",
  "patterns/showcase/scrabble",
  "patterns/system/agent-queue",
  "patterns/system/agent-run",
  "patterns/system/backlinks-index",
  "patterns/system/chatbot",
  "patterns/system/common-fabric",
  "patterns/system/default-app",
  "patterns/system/favorites-manager",
  "patterns/system/home",
  "patterns/system/journal",
  "patterns/system/knowledge-graph",
  "patterns/system/mentionables-inspector",
  "patterns/system/notes",
  "patterns/system/omnibox-fab",
  "patterns/system/piece-grid",
  "patterns/system/private-inbox",
  "patterns/system/profile-create",
  "patterns/system/profile-embed",
  "patterns/system/profile-face",
  "patterns/system/profile-home",
  "patterns/system/profile-picker",
  "patterns/system/quick-capture",
  "patterns/system/self",
  "patterns/system/shared-space",
  "patterns/system/space-overview",
  "patterns/system/suggestion",
  "patterns/system/suggestion-history",
  "patterns/system/summary-index",
  "patterns/system/system-patterns.test.tsx",
  "patterns/tools",
  "runtime/pattern-index",
  "runtime/piece",
  "base/platform",
  "runtime/row-client",
  "runtime/runner",
  "runtime/runtime-client",
  "base/schema-generator/src",
  "runtime/shell",
  "base/spec-model",
  "runtime/state-inspector",
  "runtime/transition",
  "base/static/scripts",
  "base/static/test",
  "base/test-support",
  "base/text",
  "runtime/toolshed",
  "base/ts-transformers/lint-plugins",
  "base/ts-transformers/src",
  "base/ts-transformers/test/diagnostics",
  "base/ts-transformers/test/reactive",
  "runtime/ui",
  "skills",
  "scripts/implementation-progress",
  "scripts/server-execution-topics",
  "tasks",
];

// Paths reached by pattern rather than named outright.
const GLOBS = [
  "connectors/*.ts",
  "scripts/*.ts",
  "base/static/*.ts",
  "patterns/*.ts",
  // Iframe guests and the contracts they are written against compile as
  // ordinary browser modules, and `isPatternSource()` excludes them for
  // exactly that reason, so this task is what checks them. The patterns that
  // host them remain under the classic JSX environment owned by
  // `deno task cfcheck`. The depth is open because a guest sits wherever the
  // pattern that hosts it puts it; the `iframe-` prefix is not, because that
  // is the condition under which the exclusion applies. A file of the same
  // name elsewhere is a pattern source cfcheck compiles, and checking it here
  // as well would put one file through two incompatible JSX environments.
  "patterns/*/iframe-*/**/guest.ts",
  "patterns/*/iframe-*/**/guest.tsx",
  "patterns/*/iframe-*/**/contract.ts",
  // The tests of the pattern tree's plain modules. A `.test.ts` runs under
  // `deno test --no-check`, and a `.browser.test.ts` reaches its browser
  // through `deno bundle`, which transpiles rather than type-checks, so this
  // task is the only thing that opens either.
  "patterns/**/*.test.ts",
  // `deno check` takes no exclusion, so a tree holding a `test/fixtures`
  // subtree it must not open is reached by glob rather than as one directory
  // entry: per tree, a pattern for the test files at any depth and another
  // for the helper modules beside them at the top level. A subtree holding no
  // fixtures needs none of that and is named in `DIRS` above, which is where
  // the transformer's `test/diagnostics` and `test/reactive` sit;
  // `UNCHECKED_TREES` records the fixtures these patterns leave behind.
  "base/ts-transformers/test/*.ts",
  "base/ts-transformers/test/**/*.test.ts",
  "base/schema-generator/test/*.ts",
  "base/schema-generator/test/**/*.test.ts",
];

/** Whether a repository-relative path is a test rather than a source file. */
export function isTestModule(file: string): boolean {
  return /\.test\.[cm]?[jt]sx?$/.test(file);
}

/** A tree of modules the checked paths leave out, and why. */
export interface UncheckedTree {
  /** Repository-relative directory no checked path names. */
  readonly tree: string;

  /** Why this task does not type-check it. */
  readonly because: string;

  /**
   * Which of the tree's modules this entry accounts for; all of them when
   * omitted. Two entries dividing one tree each carry one, so that no file
   * is excused by an entry whose reason is untrue of it — the reasons differ
   * where what happens to the files differs.
   */
  readonly matches?: (file: string) => boolean;
}

/**
 * Every tree the checked paths deliberately leave out.
 *
 * A list of what is checked cannot on its own distinguish a tree somebody
 * decided to leave out from one the list forgot: both are simply absent, and
 * the task reports a clean run over either. Recording the decision is what
 * tells them apart, and `typecheck.test.ts` holds the pair to being
 * exhaustive — a file anywhere in the repository that is neither checked nor
 * named by an entry here fails that test, naming the file.
 */
export const UNCHECKED_TREES: readonly UncheckedTree[] = [
  {
    tree: "patterns",
    matches: (file) => !isTestModule(file),
    because:
      "authored patterns compile under the classic-`h` JSX runtime rather " +
      "than the automatic-JSX environment this task uses, and the two " +
      "disagree on some pattern types, so `deno task cfcheck` type-checks " +
      "them instead. `typecheck.test.ts` holds this entry to excusing only " +
      "files the collector in `tasks/pattern-files.ts` hands that gate, so " +
      "a claim that coverage lives elsewhere cannot drift from where it is.",
  },
  {
    tree: "patterns",
    matches: (file) => file.endsWith(".test.tsx"),
    because: "a pattern test: a pattern driven through `action(...)` that " +
      "`cf test` compiles through the runtime harness, as a pattern is " +
      "compiled when it runs, and which fails as a test on a type error. " +
      "That compile is the behavior the test exercises rather than a check " +
      "done on the way to running it. `isPatternSource()` in " +
      "`tasks/pattern-files.ts` turns a file away on the test suffix alone, " +
      "so `deno task cfcheck` walks none of them.",
  },
  {
    tree: "base/schema-generator/test/fixtures",
    because:
      "the generator's fixture corpus: inputs the tests feed it, and the " +
      "outputs they compare against. These are data for the tests beside " +
      "them rather than modules the repository builds, and the corpus does " +
      "not compile as a unit, because inputs among them name the ambient " +
      "wrappers (Cell, Stream, Writable) the generator supplies rather than " +
      "importing them. Individual files here may well compile alone; what " +
      "earns the exemption is being corpus, not being uncompilable.",
  },
  {
    tree: "base/ts-transformers/test/fixtures",
    because: "the transformer's fixture corpus, exempt for the reason the " +
      "generator's is: inputs and expected outputs that are data for the " +
      "tests beside them, not modules the repository builds.",
  },
  {
    tree: "runtime/runner/test/fixtures/compile-cache-corpus",
    because: "the compile-cache version's corpus: frozen copies of pattern " +
      "sources that a build compiles through the runtime harness, under " +
      "the classic-`h` JSX runtime patterns compile under, to hash what the " +
      "compiler emits. They are data for that build step rather than " +
      "modules the repository builds, and they stand as they were copied " +
      "rather than as the tree now authors them.",
  },
  {
    tree: "base/static/assets/types",
    because:
      "the declaration bundles handed to the in-memory pattern compiler. " +
      "The set is the ambient environment a pattern compiles against rather " +
      "than modules this repository builds, and it does not compile beside " +
      "the tree it describes, since it redeclares what `runtime/html` " +
      "declares.",
  },
  {
    tree: "runtime/core",
    because:
      "the Rust Cargo workspace for the compiled row runtime. Its helper " +
      "scripts (`run-wasm-tests.mjs`, vector generators) run under Node or " +
      "standalone Deno outside the Deno workspace graph and are verified by " +
      "the compiled-row core test suite.",
  },
];

/**
 * The owning scope of a checked path: the workspace member's name, or the
 * top-level directory of a path no package owns.
 */
export function scopeOfPath(checkPath: string): string {
  const dir = packageDirOf(checkPath);
  if (dir === undefined) return checkPath.split("/")[0] || "repo";
  // A connector's members sit two levels under `connectors`. A module directly
  // under it belongs to no member, and all such modules share the `connectors`
  // scope.
  const parts = checkPath.split("/");
  if (dir === "connectors" && parts.length >= 3) {
    return parts.slice(0, 3).join("/");
  }
  return withoutPackageParent(dir);
}

/** Every checked path, repository-relative, grouped by owning scope. */
export async function collectPathsByScope(
  root: string = Deno.cwd(),
): Promise<Map<string, string[]>> {
  const paths: string[] = [...DIRS];
  for (const pattern of GLOBS) {
    for await (
      const entry of expandGlob(pattern, { root, includeDirs: false })
    ) {
      const file = path.relative(path.resolve(root), entry.path);
      // A file a directory entry already names is checked through it.
      if (!DIRS.some((dir) => file.startsWith(`${dir}/`))) paths.push(file);
    }
  }
  const byScope = new Map<string, string[]>();
  for (const checkPath of paths.sort()) {
    const scope = scopeOfPath(checkPath);
    const group = byScope.get(scope);
    if (group === undefined) {
      byScope.set(scope, [checkPath]);
    } else {
      group.push(checkPath);
    }
  }
  return byScope;
}

/**
 * The extensions a checked path can put in front of the type checker.
 *
 * JavaScript earns its place here: `deno check` opens a `.js` or `.jsx` file
 * a checked path names, and type-checks the ones carrying `// @ts-check`,
 * which is a diagnostic this repository would want and would otherwise lose
 * in silence. A coverage claim stated over a narrower population than the
 * gate actually reads is the defect `typecheck.test.ts` exists to catch, so
 * the population is every module extension the checker accepts rather than
 * the ones the tree happens to hold today.
 */
export const MODULE_EXTENSIONS = [
  ".ts",
  ".tsx",
  ".mts",
  ".cts",
  ".js",
  ".jsx",
  ".mjs",
  ".cjs",
];

/** What this task reads from a manifest. */
interface Manifest {
  exclude?: string[];
  compilerOptions?: { types?: string[] };
}

/**
 * The manifest in `directory` under `root`, or nothing where it holds none.
 * `deno.json` wins where both exist, and Deno ignores the other whole.
 */
async function readManifest(
  root: string,
  directory: string,
): Promise<{ file: string; manifest: Manifest } | undefined> {
  for (const name of ["deno.json", "deno.jsonc"]) {
    const file = path.join(directory, name);
    const text = await Deno.readTextFile(path.join(root, file))
      .catch(() => undefined);
    if (text === undefined) continue;
    return { file, manifest: parseJsonc(text) as Manifest };
  }
  return undefined;
}

/**
 * The paths a manifest's `exclude` keeps `deno check` from opening.
 *
 * A checked path names a directory, which covers the tree beneath it only as
 * far as the files the checker itself would reach. Deno drops these before it walks, so a module under one is opened by
 * nothing however a path above it reads. Every manifest is consulted rather
 * than the root alone, because a member declares its own and the checker
 * honors it.
 *
 * These are matched against a repository-relative path, so they filter the
 * walk's results rather than steering it: `walk()` takes a `skip`, but it
 * tests the absolute path an entry carries, which an anchored pattern from
 * `globToRegExp` never matches, and the exclusion would quietly stop firing.
 *
 * Only the top-level `exclude` counts. A `fmt`, `lint` or `test` block
 * carries one for its own subcommand, and reading such a block as though it
 * reached the type check would drop files the checker does open — the same
 * defect pointed the other way, and the worse direction, since it shrinks
 * what the gate is held to rather than widening it.
 */
export async function excludedByManifest(
  root: string,
  members: readonly string[],
): Promise<RegExp[]> {
  const patterns: RegExp[] = [];
  for (const directory of ["", ...members]) {
    const read = await readManifest(root, directory);
    for (const pattern of read?.manifest.exclude ?? []) {
      // Deno un-excludes on a bare leading `!` and on nothing else: measured
      // against 2.9.4, `!build/keep.ts` restores that file to the check while
      // `./!build/keep.ts` restores nothing and matches nothing, so the prefix
      // is not stripped before the negation is looked for. `globToRegExp`
      // reads `!` as a literal either way, which for the spelling Deno
      // negates lands on the shrinking side: the entry matches nothing, the
      // broader exclusion goes on firing, and a file the checker opens is
      // counted as excused. Refusing it fails this file instead. Read on the
      // pattern as written, which is what Deno reads.
      if (pattern.startsWith("!")) {
        throw new Error(
          `${
            path.join(directory, "deno.json(c)")
          } un-excludes ${pattern}, which ` +
            `this check cannot read; teach it the negation or the census is ` +
            `short by whatever the entry restores.`,
        );
      }
      const stripped = pattern.replace(/^\.\//, "");
      const scoped = directory === "" ? stripped : `${directory}/${stripped}`;
      patterns.push(
        path.globToRegExp(scoped.endsWith("/") ? `${scoped}**` : scoped, {
          globstar: true,
        }),
      );
    }
  }
  return patterns;
}

/** One module of the graph `deno info --json` prints. */
interface GraphModule {
  specifier: string;
  dependencies?: {
    code?: { specifier?: string };
    type?: { specifier?: string };
  }[];
  typesDependency?: { dependency?: { specifier?: string } };
}

/**
 * The local modules importing each local module, directly, as Deno resolves
 * the imports of `files` and of everything they reach: repository-relative
 * paths on both sides. Remote and `npm:` modules are left unresolved, so the
 * graph is read from the working tree alone, and a module Deno cannot parse
 * contributes no imports of its own.
 */
export function localImporters(
  root: string,
  files: readonly string[],
): Map<string, string[]> {
  const base = path.toFileUrl(`${root}/`).href;
  // The graph is read from one module importing every file. It sits outside
  // the tree, so the tree is left as it was, and it names each file by URL,
  // so it resolves nothing itself.
  const entry = Deno.makeTempFileSync({ suffix: ".ts" });
  try {
    Deno.writeTextFileSync(
      entry,
      files.map((file) => `import "${new URL(file, base).href}";\n`).join(""),
    );
    const { success, stdout, stderr } = new Deno.Command(Deno.execPath(), {
      args: ["info", "--json", "--no-remote", "--no-npm", "--no-lock", entry],
      cwd: root,
      stdout: "piped",
      stderr: "piped",
    }).outputSync();
    if (!success) {
      throw new Error(
        `deno info could not read the checked modules' imports:\n` +
          new TextDecoder().decode(stderr),
      );
    }
    const graph: { modules: GraphModule[] } = JSON.parse(
      new TextDecoder().decode(stdout),
    );
    // A query or a fragment names the same file to the type checker.
    const local = (specifier: string | undefined) =>
      specifier?.startsWith(base)
        ? specifier.slice(base.length).replace(/[?#].*$/, "")
        : undefined;
    const importers = new Map<string, string[]>();
    for (const module of graph.modules) {
      const importer = local(module.specifier);
      if (importer === undefined) continue;
      const imported = new Set([
        ...(module.dependencies ?? []).flatMap((dependency) => [
          local(dependency.code?.specifier),
          local(dependency.type?.specifier),
        ]),
        local(module.typesDependency?.dependency?.specifier),
      ]);
      for (const file of imported) {
        if (file === undefined) continue;
        const known = importers.get(file);
        if (known === undefined) importers.set(file, [importer]);
        else known.push(importer);
      }
    }
    return importers;
  } finally {
    Deno.removeSync(entry);
  }
}

/** The files that decide how every module in the tree resolves. */
const ROOT_CONFIGURATION = ["deno.json", "deno.jsonc", "deno.lock"];

/** Whether a path names a manifest, at the root or in a member. */
function isManifest(file: string): boolean {
  return /(^|\/)deno\.jsonc?$/.test(file);
}

/**
 * What a change reaches through the local modules `roots` returns and
 * everything they import, in the tree at `root`: every path the change
 * reaches against the number of steps between it and the nearest changed
 * path, or `everything` where the change touches what decides how every
 * module resolves.
 *
 * A step is an import, from a module to the module importing it. A change
 * reaches the path it touches, at no steps, and every module importing a
 * reached module, one step further out. A manifest decides how the modules
 * under it resolve, what they export, and which declaration files every
 * check of them loads, so a reached member manifest reaches every module of
 * the graph in its scope one step further out, and a declaration file it
 * names in `compilerOptions.types` reaches the manifest one step further
 * out. The root manifest and the lock file decide that for every module.
 *
 * The returned function answers from the imports as they stand in the
 * tree; the graph is read, once, the first time it is asked about a change
 * that touches something.
 */
export async function changeReach(
  root: string,
  roots: () => readonly string[],
): Promise<
  (changed: ReadonlySet<string>) => Map<string, number> | "everything"
> {
  const members = (await readWorkspaceMembers(path.join(root, "deno.jsonc")))
    .map((member) => member.replace(/^\.\//, ""));
  // Each declaration file a manifest names, against that manifest.
  const ambient = new Map<string, string>();
  for (const directory of ["", ...members]) {
    const read = await readManifest(root, directory);
    if (read === undefined) continue;
    for (const types of read.manifest.compilerOptions?.types ?? []) {
      ambient.set(path.join(directory, types), read.file);
    }
  }

  let read:
    | { importers: Map<string, string[]>; inScope: Map<string, string[]> }
    | undefined;
  const graph = () => {
    if (read !== undefined) return read;
    const importers = localImporters(root, [...roots(), ...ambient.keys()]);
    const modules = new Set(roots());
    for (const [file, importing] of importers) {
      modules.add(file);
      for (const importer of importing) modules.add(importer);
    }
    const inScope = new Map<string, string[]>();
    for (const file of modules) {
      const scope = scopeOfPath(file);
      const held = inScope.get(scope);
      if (held === undefined) inScope.set(scope, [file]);
      else held.push(file);
    }
    read = { importers, inScope };
    return read;
  };

  return (changed) => {
    const hops = new Map<string, number>();
    if (changed.size === 0) return hops;
    const { importers, inScope } = graph();
    let frontier = [...changed];
    for (let distance = 0; frontier.length > 0; distance++) {
      const next: string[] = [];
      for (const at of frontier) {
        if (hops.has(at)) continue;
        if (ROOT_CONFIGURATION.includes(at)) return "everything";
        hops.set(at, distance);
        if (isManifest(at)) {
          for (const file of inScope.get(scopeOfPath(at)) ?? []) {
            next.push(file);
          }
        }
        const naming = ambient.get(at);
        if (naming !== undefined) next.push(naming);
        for (const importer of importers.get(at) ?? []) next.push(importer);
      }
      frontier = next;
    }
    return hops;
  };
}

/**
 * How a change maps onto the scopes whose check it can alter, for the paths
 * `byScope` holds in the tree at `root`.
 *
 * A scope's check opens the files its paths name and every local module
 * those import, so a change reaches the scope when it reaches one of them,
 * as `changeReach()` reads reach. A changed path the scope owns reaches it
 * too, module or not, since a manifest the check reads or a module that was
 * deleted alters it as surely as an edit does. A change that reaches
 * everything reaches every scope.
 */
export async function scopesReached(
  root: string,
  byScope: ReadonlyMap<string, readonly string[]>,
): Promise<(changed: ReadonlySet<string>) => string[]> {
  const members = (await readWorkspaceMembers(path.join(root, "deno.jsonc")))
    .map((member) => member.replace(/^\.\//, ""));
  const excluded = await excludedByManifest(root, members);
  const everyScope = [...byScope.keys()].sort();

  let walked: Map<string, string> | undefined;
  const scopeOf = () => {
    if (walked !== undefined) return walked;
    walked = new Map<string, string>();
    for (const [scope, paths] of byScope) {
      for (const checkPath of paths) {
        const absolute = path.join(root, checkPath);
        if (Deno.statSync(absolute).isFile) {
          walked.set(checkPath, scope);
          continue;
        }
        for (
          const entry of walkSync(absolute, {
            includeDirs: false,
            exts: MODULE_EXTENSIONS,
          })
        ) {
          const file = path.relative(root, entry.path);
          if (excluded.some((pattern) => pattern.test(file))) continue;
          walked.set(file, scope);
        }
      }
    }
    return walked;
  };
  const reach = await changeReach(root, () => [...scopeOf().keys()]);

  return (changed) => {
    const reached = reach(changed);
    if (reached === "everything") return everyScope;
    const scopes = new Set<string>();
    for (const at of reached.keys()) {
      const scope = scopeOf().get(at) ??
        (changed.has(at) || isManifest(at) ? scopeOfPath(at) : undefined);
      if (scope !== undefined && byScope.has(scope)) scopes.add(scope);
    }
    return [...scopes].sort();
  };
}

interface GroupResult {
  scope: string;
  durationMs: number;
  success: boolean;
  output: string;
}

/**
 * Checks rewrites with the authoring package's JSX declarations. The root
 * config supplies the workspace graph and defaults JSX to the runner.
 */
export async function checkRowTypes(root: string, files: string[]) {
  const config = await readDenoConfig(path.join(root, "deno.jsonc"));
  const language = await readDenoConfig(
    path.join(root, "base/pattern-language/deno.jsonc"),
  );
  config.compilerOptions.jsxImportSource =
    language.compilerOptions.jsxImportSource;
  return runDenoCheckWithTemporaryConfig({
    root,
    config,
    files,
    tempConfigPrefix: "row-patterns",
  });
}

/** Runs one scope's `deno check`; a spawn failure is that group's failure. */
export async function checkGroup(
  scope: string,
  paths: string[],
  reload: boolean,
  execPath: string = Deno.execPath(),
  cwd: string = Deno.cwd(),
): Promise<GroupResult> {
  const startedAt = performance.now();
  const args = [...(reload ? ["--reload"] : []), ...paths];
  let success = false;
  let output = "";
  try {
    // The paths are collected relative to the tree they were found in,
    // so the check runs there. Without this a caller pointing at another
    // tree would collect that tree's paths and check this one's.
    const result = scope === ROW_PATTERNS_DIR
      ? await checkRowTypes(cwd, args)
      : await new Deno.Command(execPath, {
        args: ["check", ...args],
        cwd,
        env: { DENO_V8_FLAGS: "--max-old-space-size=8192" },
        stdout: "piped",
        stderr: "piped",
      }).output();
    success = result.success;
    output = new TextDecoder().decode(result.stdout) +
      new TextDecoder().decode(result.stderr);
  } catch (error) {
    output = String(error);
  }
  return {
    scope,
    durationMs: performance.now() - startedAt,
    success,
    output,
  };
}

export interface TypecheckOptions {
  list?: boolean;
  reload?: boolean;
  check?: typeof checkGroup;

  /** The tree the paths were collected from, and so the tree to check. */
  root?: string;

  /**
   * Spool one typecheck record per scope.
   *
   * The task's entry point sets this: the scopes it collected are the
   * repository's packages. A caller inside another test leaves it unset,
   * because the scopes it hands over are that test's fixtures, and a
   * fixture is data rather than a check of this repository.
   */
  recordResults?: boolean;
}

/**
 * Checks every group over a bounded worker pool, recording each scope's
 * verdict, and returns whether all of them passed.
 */
export async function runTypecheck(
  byScope: ReadonlyMap<string, string[]>,
  options: TypecheckOptions = {},
): Promise<boolean> {
  if (options.list === true) {
    // Prints every checked path with its scope, for auditing what the
    // groups cover.
    for (const [scope, paths] of byScope) {
      for (const checkPath of paths) {
        console.log(`${scope}\t${checkPath}`);
      }
    }
    return true;
  }
  const check = options.check ?? checkGroup;
  const reload = options.reload === true;
  const total = [...byScope.values()].reduce(
    (sum, group) => sum + group.length,
    0,
  );
  if (total === 0) {
    console.error("No files to check?! (Project is in an odd state.)");
    return false;
  }
  if (reload) {
    console.log("Reloading Deno dependencies before checking...");
  }
  console.log(
    `Type checking ${total} paths in ${byScope.size} package groups...`,
  );

  const recordsFragment = options.recordResults === true
    ? FragmentWriter.openForRun()
    : undefined;
  const scopes = [...byScope.keys()];
  const results: GroupResult[] = [];
  let next = 0;
  // Capped: each worker is a deno check with an 8 GB heap ceiling, and a
  // many-core workstation does not want eight of those at once.
  const workerCount = Math.min(
    4,
    Math.max(2, Math.floor(navigator.hardwareConcurrency / 2)),
    scopes.length,
  );
  const workers = Array.from({ length: workerCount }, async () => {
    while (next < scopes.length) {
      const scope = scopes[next++]!;
      const result = await check(
        scope,
        byScope.get(scope)!,
        reload,
        Deno.execPath(),
        options.root ?? Deno.cwd(),
      );
      results.push(result);
      recordsFragment?.append({
        line: "record",
        test: { k: "typecheck", s: scope, n: "deno-check" },
        outcome: result.success ? "pass" : "fail",
        durationMs: Math.round(result.durationMs),
      });
      console.log(
        `${result.success ? "ok" : "FAILED"}  ${scope} ` +
          `(${(result.durationMs / 1000).toFixed(1)}s)`,
      );
    }
  });
  await Promise.all(workers);
  recordsFragment?.close();

  const failed = results.filter((result) => !result.success);
  for (const result of failed) {
    console.error(`\nType errors in ${result.scope}:`);
    console.error(result.output.trimEnd());
  }
  if (failed.length > 0) {
    console.error(
      `\nType check failed in ${failed.length} of ${results.length} groups.`,
    );
    return false;
  }
  console.log("Type check complete.");
  return true;
}

/**
 * The scopes named on the command line, or every scope when none are.
 * A continuous-integration lane is given part of the repository to check
 * and names the groups it was given; a person running the task names
 * none and checks the whole tree.
 */
export function selectScopes(
  byScope: ReadonlyMap<string, string[]>,
  args: readonly string[],
): Map<string, string[]> {
  const named = args
    .filter((arg) => arg.startsWith("--scope="))
    .map((arg) => arg.slice("--scope=".length));
  if (named.length === 0) return new Map(byScope);
  const selected = new Map<string, string[]>();
  for (const scope of named) {
    const paths = byScope.get(scope);
    if (paths === undefined) {
      throw new Error(`no such type-check scope: ${scope}`);
    }
    selected.set(scope, paths);
  }
  return selected;
}

/**
 * Runs the check the way the command line runs it, and answers with the
 * status it would exit with rather than exiting from inside itself.
 */
export async function main(
  args: readonly string[] = Deno.args,
  root: string = Deno.cwd(),
  options: TypecheckOptions = {},
): Promise<number> {
  const passed = await runTypecheck(
    selectScopes(await collectPathsByScope(root), args),
    {
      list: args.includes("--list"),
      reload: (Deno.env.get("DENO_CHECK_RELOAD") ?? "") !== "",
      recordResults: true,
      root,
      ...options,
    },
  );
  return passed ? 0 : 1;
}

if (import.meta.main) Deno.exitCode = await main();
