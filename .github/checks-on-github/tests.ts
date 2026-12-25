/**
 * Runs tests of the checkout in the current folder.
 *
 *   tests.ts typescript BASE SECONDS   what the continuous integration of the
 *                                      pull request leaves out, as
 *                                      `deno task test-gap` finds it, without
 *                                      the Rust tests
 *   tests.ts rust BASE PART/PARTS      one part of all Rust test programs of
 *                                      the crates that the change edits and of
 *                                      the crates that use them, without the
 *                                      crates in the variable LEAVE_OUT
 *   tests.ts again BASE FILE           the failed tests that an earlier call
 *                                      wrote to FILE, on the checkout of BASE
 *   tests.ts files BASE FILE,...       every test in these test files
 *   tests.ts servers BASE NAME,...     every test in the test files that call a
 *                                      function with one of these names, which
 *                                      start a real server
 *
 * With `--dry-run` it names the tests and does not run them.
 */

const root = Deno.cwd();
const load = (path: string) => import(`file://${root}/${path}`);
const gaps = await load("tasks/test-gap.ts");
const { LABS } = await load("tasks/ci-repository.ts");
const { changeReach } = await load("tasks/typecheck.ts");
const lanes = await load("base/ci/src/ci-lane.ts");
const { census, pricedForRun } = await load(
  "base/ci/src/test-selection/census.ts",
);
const { deriveDials } = await load("base/ci/src/test-selection/policy.ts");
const { fetchManifest } = await load("base/ci/src/test-selection/store.ts");
const { printSummary } = await load("base/ci/src/test-summary.ts");
const { takeGithubToken } = await load("base/ci/src/ci-capabilities.ts");
const { pinShuffleSeed } = await load("base/test-support/src/shuffle.ts");

pinShuffleSeed();
const githubToken = takeGithubToken();
const [kind, base, detail, dryRun] = Deno.args;
if (
  !["typescript", "rust", "again", "files", "servers"].includes(kind!) ||
  !base || !detail
) {
  throw new Error("tests.ts typescript|rust|again|files|servers BASE DETAIL");
}
const budget = kind === "typescript" ? Number(detail) : Infinity;

// These steps are those of `main` in tasks/test-gap.ts.
const changed: Set<string> = await gaps.localChanges(root, base);
const suites = await LABS.topology(root);
const fetched = await lanes.resolveManifest({ root }, {
  repository: LABS,
  manifest: ({ at }: { at?: string }) =>
    fetchManifest({ at, store: LABS.store }),
});
if (fetched.unreachable) throw new Error(`No manifest: ${fetched.absent}`);
const landed = await lanes.landedFiles(root, base, fetched.manifest?.commit);
const dials = deriveDials(LABS.dials);
const { excluded } = LABS.coverage;
const ci = lanes.joinedPlan(suites, LABS.capabilities, {
  manifest: fetched.manifest,
  changed,
  landed,
  full: false,
  dials,
  excluded,
});
const read = census(suites, fetched.manifest, changed, landed, dials, excluded);
const manifest = pricedForRun(read, suites, () => false).manifest;
const sources: Map<string, string[]> = gaps.unitSources(root, suites);
const reach = await changeReach(root, () => gaps.sourceModules(sources));
const near: Map<string, number> = gaps.unitsReached(
  changed,
  reach(changed),
  sources,
);

const minutes = (seconds: number) => `${Math.round(seconds / 60)} minutes`;
interface Entry {
  suite: string;
  unit: string;
  test: unknown;
  cost: number;
}
const entries: Entry[] = manifest.entries;
const keyOf = (it: Entry) => `${it.suite}\t${it.unit}`;
const nameOf = (test: unknown) => JSON.stringify(test);
const failedBefore = new Set<string>(
  kind === "again" ? JSON.parse(await Deno.readTextFile(detail)) : [],
);
const files = kind === "files"
  ? detail.split(",")
  : kind === "servers"
  ? await callingFiles(detail)
  : [];
if (kind === "servers") {
  console.log(`Files that call ${detail}:\n${files.join("\n")}`);
}
const crates = kind === "rust" ? await usedCrates() : [];
const reached: Map<string, number> = kind === "typescript"
  ? new Map([...near].filter(([key]) => !key.startsWith("cargo\t")))
  : new Map(
    entries.filter((it) =>
      kind === "again"
        ? failedBefore.has(nameOf(it.test))
        : kind === "files" || kind === "servers"
        ? files.some((file) => file.endsWith(it.unit))
        : it.suite === "cargo" && crates.some((dir) => it.unit.startsWith(dir))
    ).map((it) => [keyOf(it), 0]),
  );

const gap = gaps.gapOf({
  manifest,
  suites,
  // All Rust programs run, also those that the pull request's CI runs.
  ci: kind === "typescript" ? ci : { lanes: [] },
  reached,
  budgetSeconds: budget,
  registry: LABS.capabilities,
  lacking: dryRun
    ? new Map()
    : await gaps.machineLacks(LABS.capabilities, root),
});
if (kind === "rust") {
  gap.chosen = partOf(gap.chosen);
} else if (kind === "again") {
  for (const unit of gap.chosen as Unit[]) {
    unit.selections = unit.selections.filter(({ entry }) =>
      failedBefore.has(nameOf(entry.test))
    );
  }
}
console.log(gaps.describeGap(gap, changed.size, base).join("\n"));

interface Unit {
  suite: string;
  unit: string;
  selections: { entry: Entry }[];
}
interface Result {
  record: { test: unknown; outcome: string };
  message?: string;
}
const without = files.filter((file) =>
  ![...gap.chosen, ...gap.apart.map((it: { unit: Unit }) => it.unit)].some((
    it: Unit,
  ) => file.endsWith(it.unit))
);
const listed = (units: Unit[]) =>
  units.map((it) =>
    `- \`${it.unit}\` (${it.suite}, ${it.selections.length} tests)`
  );
const titles: Record<string, string> = {
  typescript: "Tests that the pull request's CI leaves out, without Rust",
  rust: `Rust tests, part ${detail}`,
  files: `The tests of ${detail}`,
  servers: "TypeScript tests with a real server",
  again: `The failed tests on main \`${base}\``,
};
const lines = [
  `### ${titles[kind!]}`,
  "",
  `${gap.chosen.length} test programs.` +
  (kind === "rust"
    ? " All programs of the crates that the change edits and of those that " +
      `use them: ${crates.join(", ")}.`
    : ""),
  "",
  ...without.map((file) => `- **No lane has tests of \`${file}\`.**`),
];

/** The test files that call a function with one of these names. */
async function callingFiles(names: string): Promise<string[]> {
  const { stdout, code } = await new Deno.Command("git", {
    args: ["grep", "-lwE", names.replaceAll(",", "|"), "--", "*.test.ts*"],
    stderr: "inherit",
  }).output();
  if (code !== 0) throw new Error(`No test file calls ${names}`);
  return new TextDecoder().decode(stdout).trim().split("\n");
}

/**
 * The folders of the crates that the change edits, and of all crates that use
 * them. A crate also counts as edited if its source names an edited file.
 */
async function usedCrates(): Promise<string[]> {
  const output = async (command: string, args: string[]) => {
    const { stdout, code } = await new Deno.Command(command, {
      args,
      stderr: "inherit",
    }).output();
    // `git grep` ends with 1 if it finds nothing.
    if (code > (command === "git" ? 1 : 0)) {
      throw new Error(`${command}: exit code ${code}`);
    }
    return new TextDecoder().decode(stdout);
  };
  interface Package {
    name: string;
    manifest_path: string;
    dependencies: { name: string }[];
  }
  const { packages }: { packages: Package[] } = JSON.parse(
    await output("cargo", [
      "metadata",
      "--no-deps",
      "--format-version=1",
      "--manifest-path=runtime/core/Cargo.toml",
    ]),
  );
  const folders = new Map(packages.map((it) => [
    it.name,
    it.manifest_path.slice(it.manifest_path.indexOf("runtime/core/"))
      .replace(/Cargo\.toml$/, ""),
  ]));
  const used = new Set<string>(
    Deno.env.get("EVERY_CRATE") === "true" ? folders.keys() : [],
  );
  const use = (path: string) => {
    // The longest folder is that of the innermost crate.
    const [found] = [...folders].filter(([, folder]) => path.startsWith(folder))
      .sort((a, b) => b[1].length - a[1].length);
    if (found) used.add(found[0]);
    // The workspace's own files and shared tests belong to every crate.
    else for (const name of folders.keys()) used.add(name);
  };
  for (const file of changed) {
    if (file.endsWith(".md")) continue;
    if (file.startsWith("runtime/core/")) use(file);
    const naming = await output("git", [
      "grep",
      "-lF",
      file,
      "--",
      "runtime/core/**/*.rs",
    ]);
    for (const source of naming.split("\n").filter(Boolean)) use(source);
  }
  for (let size = -1; size !== used.size;) {
    size = used.size;
    for (const { name, dependencies } of packages) {
      if (dependencies.some((it) => used.has(it.name))) used.add(name);
    }
  }
  const omitted = (Deno.env.get("LEAVE_OUT") ?? "").split(" ").filter(Boolean)
    .map((crate) => `runtime/core/${crate}/`);
  return [...used].map((name) => folders.get(name)!)
    .filter((folder) => !omitted.includes(folder)).sort();
}

/** The programs of this part. The parts take about as long as each other. */
function partOf(units: Unit[]): Unit[] {
  const [part, parts] = detail!.split("/").map(Number) as [number, number];
  const shares = Array.from({ length: parts }, () => ({
    seconds: 0,
    units: [] as Unit[],
  }));
  const costs = units.map((unit) => ({
    unit,
    cost: unit.selections.reduce((sum, { entry }) => sum + entry.cost, 1),
  })).sort((a, b) => b.cost - a.cost || (a.unit.unit < b.unit.unit ? -1 : 1));
  for (const { unit, cost } of costs) {
    const share = shares.reduce((a, b) => b.seconds < a.seconds ? b : a);
    share.seconds += cost;
    share.units.push(unit);
  }
  for (const { units, seconds } of shares) {
    console.log(`A part has ${units.length} programs, ${minutes(seconds)}`);
  }
  return shares[part - 1]!.units;
}

/** A list that a reader opens. */
function folded(title: string, entries: string[]): string[] {
  return entries.length === 0 ? [] : [
    `<details><summary>${title}: ${entries.length}</summary>`,
    "",
    ...entries,
    "",
    "</details>",
    "",
  ];
}

let ok = true;
try {
  // A job without a test proves nothing, so it does not end green.
  if (!dryRun && kind !== "again" && gap.chosen.length === 0) {
    ok = false;
    lines.push(
      "**Failed: 0 tests were executed.** No test program was chosen.",
    );
  }
  if (!dryRun && gap.chosen.length > 0) {
    ok = false;
    const run = await gaps.runGap(gap, {
      root,
      base,
      suites,
      manifest,
      spool: undefined,
      stop: lanes.stopOnSignals(),
      ...(githubToken === undefined ? {} : { githubToken }),
      registry: LABS.capabilities,
      rerun: LABS.rerunCommand(root),
    });
    ok = run.ok && (kind === "again" || run.summary.tests.length > 0);
    printSummary(run.summary);
    if (run.summary.tests.length === 0) {
      lines.push("**0 tests were executed.**");
    }
    console.log(gaps.afterSummaryLines(gap, run).join("\n"));
    const excused = new Set(run.excused);
    const failed: Result[] = run.summary.tests.filter(({ record }: Result) =>
      record.outcome === "fail" && !excused.has(record)
    );
    const file = Deno.env.get("FAILED_TESTS");
    if (kind !== "again" && file && failed.length > 0) {
      const names = failed.map(({ record }) => nameOf(record.test));
      await Deno.writeTextFile(file, JSON.stringify(names));
    }
    const ran = new Set(
      run.summary.tests.map(({ record }: Result) => nameOf(record.test)),
    );
    lines.push(
      ...[...failedBefore].filter((name) => !ran.has(name))
        .map((name) => `- Main does not have this test: \`${name}\``),
      `**${ok ? "All passed" : "Failed"}**: ` +
        `${run.summary.tests.length} tests in ` +
        `${minutes(run.summary.seconds)}.`,
      "",
      ...failed.map(({ record, message }) =>
        `- Failed: \`${JSON.stringify(record.test)}\`` +
        (message ? `: ${message.replaceAll("\n", " ").slice(0, 400)}` : "")
      ),
      ...run.summary.commands.map((
        command: { label: string; reason: string },
      ) => `- ${command.label}: ${command.reason}`),
      ...run.excused.map((record: { test: unknown }) =>
        `- Failed, but known as flaky: \`${JSON.stringify(record.test)}\``
      ),
      "",
    );
  }
} finally {
  if (!ok && !lines.some((line) => line.startsWith("**"))) {
    lines.push("**The run broke off. The log of this job says why.**", "");
  }
  lines.push(
    ...folded(dryRun ? "Would run" : "Ran", listed(gap.chosen)),
    ...folded("Left out, because the time is used", listed(gap.over)),
    ...folded(
      "Left out, because this runner cannot run them",
      gap.apart.map(({ unit, reason }: { unit: Unit; reason: string }) =>
        `${listed([unit])[0]}: ${reason}`
      ),
    ),
  );
  // The log can be read from a command line, and the summary cannot.
  console.log(`REPORT\n${lines.join("\n")}\nEND OF REPORT`);
  const summary = Deno.env.get("GITHUB_STEP_SUMMARY");
  if (summary) {
    await Deno.writeTextFile(summary, `${lines.join("\n")}\n`, {
      append: true,
    });
  }
}
Deno.exit(ok ? 0 : 1);
