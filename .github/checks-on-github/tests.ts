/**
 * Runs the tests of the checkout in the current folder that the continuous
 * integration of its pull request leaves out, as `deno task test-gap` does,
 * with one difference: if the change edits `exec`, the compiler or the server,
 * the Rust test programs of that crate run first.
 *
 *   tests.ts BASE SECONDS [--dry-run]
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

/** The crates whose Rust test programs go before all other tests. */
const CRATES = ["exec", "compiler", "server"];

pinShuffleSeed();
const githubToken = takeGithubToken();
const [base, budget, dryRun] = Deno.args;
if (!base || !(Number(budget) > 0)) throw new Error("tests.ts BASE SECONDS");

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

const edited = CRATES.map((crate) => `runtime/core/${crate}/`)
  .filter((dir) => [...changed].some((file) => file.startsWith(dir)));
const reached = new Map([...near].map(([key, hops]) => [key, hops + 1]));
for (const key of sources.keys()) {
  const [suite, unit] = key.split("\t");
  if (suite === "cargo" && edited.some((dir) => unit!.startsWith(dir))) {
    reached.set(key, 0);
  }
}

const gap = gaps.gapOf({
  manifest,
  suites,
  ci,
  reached,
  budgetSeconds: Number(budget),
  registry: LABS.capabilities,
  lacking: dryRun
    ? new Map()
    : await gaps.machineLacks(LABS.capabilities, root),
});
console.log(gaps.describeGap(gap, changed.size, base).join("\n"));

interface Unit {
  suite: string;
  unit: string;
  selections: unknown[];
}
interface Result {
  record: { test: unknown; outcome: string };
  message?: string;
}
const listed = (units: Unit[]) =>
  units.map((it) =>
    `- \`${it.unit}\` (${it.suite}, ${it.selections.length} tests)`
  );
const minutes = (seconds: number) => `${Math.round(seconds / 60)} minutes`;
const lines = [
  "### Tests that the pull request's CI leaves out",
  "",
  `${gap.chosen.length} test programs, projected at ` +
  `${minutes(gap.projectedSeconds)} of ${minutes(Number(budget))}. ` +
  (edited.length
    ? `The Rust test programs of ${edited.join(", ")} go first.`
    : "The change edits none of the crates whose Rust tests go first."),
  "",
];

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
    ok = run.ok;
    printSummary(run.summary);
    console.log(gaps.afterSummaryLines(gap, run).join("\n"));
    const excused = new Set(run.excused);
    const failed: Result[] = run.summary.tests.filter(({ record }: Result) =>
      record.outcome === "fail" && !excused.has(record)
    );
    lines.push(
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
  const summary = Deno.env.get("GITHUB_STEP_SUMMARY");
  if (summary) {
    await Deno.writeTextFile(summary, `${lines.join("\n")}\n`, {
      append: true,
    });
  } else console.log(lines.join("\n"));
}
Deno.exit(ok ? 0 : 1);
