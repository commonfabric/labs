import { assert, assertEquals, assertStringIncludes } from "@std/assert";
import { expect } from "@std/expect";
import { expandGlob } from "@std/fs";
import { fromFileUrl, normalize, relative, resolve } from "@std/path";
import { parse as parseYaml } from "@std/yaml";
import { getBinary } from "@astral/astral";
import { COVERAGE_ARTIFACT } from "@commonfabric/test-support/records";
import { test } from "@commonfabric/test-support/test";
import { commandWords, withoutComments } from "./ci-workflow.ts";
import { phaseOf } from "./ci-step-phases.ts";
import {
  COVERAGE_REPORT_DIR,
  COVERAGE_REPORT_FILE,
  coverageRoot,
  DEFAULT_COVERAGE_DIR,
  LANE_CAPABILITIES_OUTPUT,
  measuredSetOfReport,
  parseLaneArgs,
  profileRoot,
} from "@commonfabric/ci/lane";
import { measuredSetDirectory } from "@commonfabric/ci/coverage-gates";
import { LABS_DIALS } from "./ci-repository.ts";
import { ORDER_JOB_NAME } from "./test-records-config.ts";

function jobBlock(workflow: string, jobId: string): string {
  const jobsStart = workflow.indexOf("jobs:\n");
  assert(jobsStart >= 0, "workflow jobs section not found");

  const header = `  ${jobId}:\n`;
  const start = workflow.indexOf(header, jobsStart);
  assert(start >= 0, `${jobId} job not found`);

  const bodyStart = start + header.length;
  const nextJobOffset = workflow.slice(bodyStart).search(
    /^ {2}[A-Za-z_][A-Za-z0-9_-]*:\n/m,
  );
  const end = nextJobOffset < 0 ? workflow.length : bodyStart + nextJobOffset;
  return workflow.slice(start, end);
}

function jobIds(workflow: string): string[] {
  const jobsStart = workflow.indexOf("jobs:\n");
  assert(jobsStart >= 0, "workflow jobs section not found");
  return [
    ...workflow.slice(jobsStart).matchAll(
      /^ {2}([A-Za-z_][A-Za-z0-9_-]*):\n/gm,
    ),
  ].map((match) => match[1]);
}

function stepBlock(job: string, stepName: string): string {
  const header = `      - name: ${stepName}\n`;
  const start = job.indexOf(header);
  assert(start >= 0, `${stepName} step not found`);

  const bodyStart = start + header.length;
  const nextStepOffset = job.slice(bodyStart).search(/^ {6}- name: /m);
  const end = nextStepOffset < 0 ? job.length : bodyStart + nextStepOffset;
  return job.slice(start, end);
}

// The minutes each YAML anchor in the workflow stands for, by anchor name.
function anchoredMinutes(contents: string): Map<string, number> {
  return new Map(
    [...contents.matchAll(/^ +[A-Za-z_]+: &([a-z][a-z0-9-]*) (\d+)$/gm)].map((
      match,
    ) => [match[1], Number(match[2])]),
  );
}

// A `timeout-minutes` value is an alias to one of those anchors, so that the
// minutes themselves are written once. A value that is anything else — a number
// written in place, or an expression, whose arithmetic GitHub does not document
// anyway — has no minutes to give back and fails the check that asked.
function boundMinutes(
  anchors: Map<string, number>,
  value: string,
): number | null {
  const alias = value.match(/^\*([a-z][a-z0-9-]*)$/);
  return alias ? anchors.get(alias[1]) ?? null : null;
}

const workflowDirectory = new URL("../.github/workflows/", import.meta.url);

async function workflow(name: string): Promise<string> {
  return await Deno.readTextFile(new URL(name, workflowDirectory));
}

async function workflowNames(): Promise<string[]> {
  const names: string[] = [];
  for await (const entry of Deno.readDir(workflowDirectory)) {
    if (entry.isFile && /\.ya?ml$/.test(entry.name)) names.push(entry.name);
  }
  return names.sort();
}

// Every YAML file under .github, so the composite actions are read alongside
// the workflows that use them.
async function* githubYamlPaths(
  directory: URL = new URL("../.github/", import.meta.url),
): AsyncGenerator<URL> {
  for await (const entry of Deno.readDir(directory)) {
    const path = new URL(
      `${entry.name}${entry.isDirectory ? "/" : ""}`,
      directory,
    );
    if (entry.isDirectory) yield* githubYamlPaths(path);
    else if (/\.ya?ml$/.test(entry.name)) yield path;
  }
}

function stepNames(contents: string): string[] {
  return [...contents.matchAll(/^ *- name: (.+)$/gm)].map((match) => match[1]);
}

function workflowTriggers(contents: string): string {
  const triggerEnd = contents.indexOf("\npermissions:");
  if (triggerEnd >= 0) return contents.slice(0, triggerEnd);

  const concurrencyStart = contents.indexOf("\nconcurrency:");
  assert(concurrencyStart >= 0, "workflow trigger section not found");
  return contents.slice(0, concurrencyStart);
}

test("every workflow and composite action is valid YAML", async () => {
  // Every other check in this file reads the workflow files as TEXT (regex over
  // job and step blocks), so none of them can notice that a file has stopped
  // being valid YAML — and a workflow that does not parse produces ZERO jobs on
  // every push while every text-level check here stays green. Parsing is what
  // catches that, and an unquoted `default: ` inside a step name is enough to
  // turn a workflow into a nested mapping the runner refuses.

  const broken: string[] = [];
  for await (const path of githubYamlPaths()) {
    const contents = await Deno.readTextFile(path);
    try {
      parseYaml(contents);
    } catch (error) {
      broken.push(
        `${path.pathname.split("/.github/")[1]}: ${
          String(error).split("\n")[0]
        }`,
      );
    }
  }
  assertEquals(
    broken,
    [],
    "these files under .github do not parse as YAML — the runner will " +
      "schedule NO jobs from them, and every text-level check in this file " +
      "stays green while it does",
  );
});

test("cache-only binary builders install their entrypoint graphs", async () => {
  const installAction = await Deno.readTextFile(
    new URL("../.github/actions/deno-install/action.yml", import.meta.url),
  );
  const expectedEntrypoints = [
    "runtime/shell/scripts/row-assets.ts",
    "runtime/shell/src/row/start.ts",
    "runtime/client/src/worker/core-worker.ts",
  ];
  const listedEntrypoints = installAction.match(
    /binary_entrypoints=\(\n(?<paths>(?: +\S+\n)+) +\)/,
  )?.groups?.paths.trim().split(/\s+/);

  assertEquals(listedEntrypoints, expectedEntrypoints);
  assertStringIncludes(
    installAction,
    'deno install --entrypoint --cached-only "${frozen_arg[@]}"',
  );
  assertStringIncludes(
    installAction,
    'deno install --entrypoint "${frozen_arg[@]}"',
  );
});

test("the test-selection publisher installs only what it runs", async () => {
  const publisher = (await parsedWorkflow("test-selection.yml")).jobs.publish;

  assertEquals(
    publisher.steps?.filter((step) =>
      step.uses === "./.github/actions/deno-install"
    ),
    [],
  );
  assertEquals(
    namedStep(publisher, "📦 Cache publisher dependencies").run,
    "deno cache --frozen tasks/ci-repository.ts " +
      "base/ci/src/test-selection-publish.ts base/ci/src/step-summary.ts",
  );
});

test("each credentialed workflow runs the library's action from its own checkout", async () => {
  // The workflows that may mint the store's credential run on the default
  // branch, and run the library's steps from that checkout's composite
  // actions, handed this repository's dispatcher, rather than from any
  // code a pull request could change.
  const uses = {
    "test-selection.yml": ["./.github/actions/test-selection-publish"],
    "test-records-compact.yml": ["./.github/actions/test-records-compact"],
    "test-records-relay.yml": [
      "./.github/actions/test-records-relay-decide",
      "./.github/actions/test-records-relay",
    ],
  };
  for (const [name, actions] of Object.entries(uses)) {
    const parsed = await parsedWorkflow(name);
    assertEquals(Object.keys(parsed.on).includes("pull_request"), false, name);
    assertEquals(
      Object.keys(parsed.on).includes("pull_request_target"),
      false,
      name,
    );
    const steps = Object.values(parsed.jobs).flatMap((job) => job.steps ?? []);
    assertEquals(
      steps.filter((step) => step.uses?.startsWith("./.github/actions/test-"))
        .map((step) => step.uses),
      actions,
      name,
    );
    for (const step of steps) {
      if (step.uses?.startsWith("actions/checkout@")) {
        assertEquals(step.with?.ref, undefined, `${name} checks out a ref`);
        assertEquals(step.with?.["persist-credentials"], false, name);
      }
      if (step.uses?.startsWith("./.github/actions/test-")) {
        assertEquals(step.with?.dispatcher, "tasks/ci.ts", name);
      }
    }
  }
});

/**
 * Runs the publisher's build step on a machine whose `/proc/meminfo` holds
 * `memory`, printing each argument it gives Deno on a line of its own.
 */
async function runPublisherBuild(
  env: Record<string, string>,
  memory = "MemTotal:       16384000 kB",
): Promise<StepRun> {
  const build = namedStep(
    await parsedAction("test-selection-publish"),
    "📊 Build the manifest",
  );
  assertEquals(build.env?.MEMINFO, "/proc/meminfo");
  return await runStep(
    `printf '%s\\n' "$MEMORY" > meminfo\n${build.run}`,
    { DISPATCHER: "tasks/ci.ts", MEMINFO: "meminfo", MEMORY: memory, ...env },
    { deno: 'printf "%s\\n" "$@"' },
  );
}

test("the test-selection publisher's heap may take three quarters of the machine's memory", async () => {
  for (
    const [memory, heap] of [
      ["MemFree: 1 kB\nMemTotal:       16384000 kB\nCached: 2 kB", 12000],
      ["MemTotal:        8192000 kB", 6000],
    ] as const
  ) {
    const run = await runPublisherBuild({}, memory);
    assertStepCode(run, 0, "the build step failed");
    assertStringIncludes(
      run.stdout,
      `The publisher's heap may reach ${heap} MB.\n`,
    );
    assertStringIncludes(
      run.stdout,
      `\n--v8-flags=--max-old-space-size=${heap}\n`,
    );
  }
  // With no limit worked out, V8's own would stand without a word.
  const unread = await runPublisherBuild({}, "MemFree: 1 kB");
  assertStepFailed(unread, "a machine of unknown memory");
  assertEquals(unread.stdout, "");
});

test("the test-selection publisher may run git, the programs its caller names, and nothing else", async () => {
  // The build step's run asks git for the checked-out commit, which the
  // manifest names, and lists the repository's tests, which may take programs
  // of the repository's own. The credentialed job grants it those alone, and
  // the create step, which only uploads what the build wrote, none.
  const publisher = await parsedAction("test-selection-publish");
  const build = namedStep(publisher, "📊 Build the manifest").run ?? "";
  const create = namedStep(publisher, "📤 Create the manifest").run ?? "";
  const broad = /(^|\s)(-A|--allow-all)(\s|$)/;

  for (
    const [programs, granted] of [
      ["", "--allow-run=git"],
      ["python3", "--allow-run=git,python3"],
      ["python3 -A", "--allow-run=git,python3 -A"],
    ]
  ) {
    const run = await runPublisherBuild({ TOPOLOGY_PROGRAMS: programs! });
    assertStepCode(run, 0, `the build step refused "${programs}"`);
    assertEquals(
      run.stdout.split("\n").filter((arg) => /^(--allow-run|-A)/.test(arg)),
      [granted],
    );
  }
  assertEquals(build.match(broad), null);
  assertStringIncludes(create, "--create selection");
  assertEquals(create.match(/--allow-run\S*/g), null);
  assertEquals(create.match(broad), null);
});

test("the test-selection publisher reaches the record store's host and no other", async () => {
  // Both steps run the repository's own code in a job that may mint the
  // store's credential, and the create step holds it.
  const publisher = await parsedAction("test-selection-publish");
  for (const name of ["📊 Build the manifest", "📤 Create the manifest"]) {
    const run = namedStep(publisher, name).run ?? "";
    assertEquals(
      run.match(/--allow-net\S*/g),
      ["--allow-net=storage.googleapis.com"],
      name,
    );
  }
});

test("the test-selection publisher reads its window of days as a decimal number", async () => {
  const asked = (days: string) =>
    runPublisherBuild({ PUBLISH_BOOTSTRAP: "false", PUBLISH_DAYS: days });

  for (const days of ["2", "08", "010"]) {
    const run = await asked(days);
    assertStepCode(run, 0, `a window of ${days} days is refused`);
    assertStringIncludes(run.stdout, `--out\nselection\n--days\n${days}\n`);
  }
  for (
    const [days, why] of [
      ["0", "days must be at least 1"],
      ["00", "days must be at least 1"],
      ["-1", "days must be a positive whole number"],
      ["two", "days must be a positive whole number"],
    ]
  ) {
    const run = await asked(days!);
    assertStepCode(run, 1, `a window of ${days} days is taken`);
    assertEquals(run.stdout, `::error::${why}\n`);
  }
});

test("the test-selection publisher's summary leaves out only the lines counting objects", async () => {
  const summarize = namedStep(
    await parsedAction("test-selection-publish"),
    "📝 Summarize",
  ).run!;
  const counting = "test selection: folded 12 object(s) of 2026-12-11";
  const kept = [
    "test selection: folded 59 of 60 day(s) from their rollups",
    "test selection: 4 tests withheld",
  ];
  const summaryOf = async (lines: string[]) => {
    const run = await runStep(
      `printf '%s\\n' "$LOG" > publish.log\n${summarize}`,
      {
        LOG: lines.join("\n"),
        GITHUB_STEP_SUMMARY: "/dev/stdout",
        STEP_SUMMARY: "step-summary.ts",
        SUMMARY_BYTES: "1000",
      },
      { deno: "cat" },
    );
    assertStepCode(run, 0, "the summary failed");
    return run.stdout;
  };

  assertEquals(
    await summaryOf([counting, ...kept]),
    ["## Test selection", "", "```", ...kept, "```", ""].join("\n"),
  );
  assertEquals(
    await summaryOf([counting]),
    ["## Test selection", "", "```", "```", ""].join("\n"),
  );
});

test("the library's actions run deno over a frozen lock file, wherever they are vendored", async () => {
  // A repository whose own configuration does not freeze its lock file
  // would otherwise let a step holding a credential resolve its
  // dependencies anew.
  for (
    const name of [
      "test-records-relay-decide",
      "test-records-relay",
      "test-records-compact",
      "test-selection-publish",
    ]
  ) {
    const runs = ((await parsedAction(name)).steps ?? []).flatMap((step) =>
      step.run?.match(/deno run\b.*/g) ?? []
    );
    assert(runs.length > 0, `${name} runs no deno`);
    for (const run of runs) {
      assert(run.startsWith("deno run --frozen "), `${name}: ${run}`);
    }
  }
  // The summary script is named beside the action itself, so a copy of
  // this repository vendored under another finds its own.
  const summary = namedStep(
    await parsedAction("test-selection-publish"),
    "📝 Summarize",
  ).env?.STEP_SUMMARY ?? "";
  const at = (action: string) =>
    normalize(summary.replace("${{ github.action_path }}", action));
  assertEquals(
    at("/work/vendor/labs/.github/actions/test-selection-publish"),
    "/work/vendor/labs/base/ci/src/step-summary.ts",
  );
  const own = fromFileUrl(
    new URL("../.github/actions/test-selection-publish", import.meta.url),
  );
  assert((await Deno.stat(at(own))).isFile, at(own));
});

test("CI browser tests use the runner's installed Chrome", async () => {
  const contents = await workflow("deno.yml");
  const configuredPath = contents.match(
    /^ {2}ASTRAL_BIN_PATH: (\S+)$/m,
  )?.[1];
  const cache = await Deno.makeTempDir();
  const savedPath = Deno.env.get("ASTRAL_BIN_PATH");
  const savedCi = Deno.env.get("CI");
  const savedFetch = globalThis.fetch;

  try {
    assertEquals(configuredPath, "/usr/bin/google-chrome");
    Deno.env.set("CI", "1");
    Deno.env.delete("ASTRAL_BIN_PATH");
    if (configuredPath) Deno.env.set("ASTRAL_BIN_PATH", Deno.execPath());
    globalThis.fetch = (input) => {
      const url = String(input);
      if (url.endsWith("known-good-versions-with-downloads.json")) {
        return Promise.resolve(Response.json({
          versions: [{
            version: "125.0.6400.0",
            downloads: {
              chrome: [
                "linux64",
                "mac-arm64",
                "mac-x64",
                "win64",
              ].map((platform) => ({
                platform,
                url: "https://example.invalid/truncated.zip",
              })),
            },
          }],
        }));
      }
      const truncatedArchive = new Uint8Array(22);
      truncatedArchive.set([0x50, 0x4b, 0x03, 0x04]);
      return Promise.resolve(new Response(truncatedArchive));
    };

    assertEquals(
      await getBinary("chrome", { cache }),
      Deno.execPath(),
    );
  } finally {
    globalThis.fetch = savedFetch;
    if (savedPath === undefined) Deno.env.delete("ASTRAL_BIN_PATH");
    else Deno.env.set("ASTRAL_BIN_PATH", savedPath);
    if (savedCi === undefined) Deno.env.delete("CI");
    else Deno.env.set("CI", savedCi);
    await Deno.remove(cache, { recursive: true });
  }
});

test("the first CI wave leaves runner capacity for another run", async () => {
  const ci = await parsedWorkflow("deno.yml");
  const githubParallelRunnerLimit = 60;
  // A job without dependencies starts at once, as many times as its matrix
  // has entries. The full run's matrix waits for the job counting it.
  const firstWaveRunnerCount = Object.values(ci.jobs)
    .filter((job) => needsOf(job).length === 0)
    .reduce((count, job) => {
      const lanes = job.strategy?.matrix?.lane;
      return count + (Array.isArray(lanes) ? lanes.length : 1);
    }, 0);

  assert(
    firstWaveRunnerCount < githubParallelRunnerLimit / 2,
    `the dependency-free wave expands to ${firstWaveRunnerCount} jobs; ` +
      `two overlapping runs must fit within GitHub's ` +
      `${githubParallelRunnerLimit}-runner limit`,
  );
  assert(
    LABS_DIALS.LANES_MAX <= githubParallelRunnerLimit / 2,
    `a pull request may take ${LABS_DIALS.LANES_MAX} lanes, more than half of GitHub's ` +
      `${githubParallelRunnerLimit}-runner limit`,
  );
  const parallel = ci.jobs.tests!.strategy?.["max-parallel"];
  assert(parallel !== undefined && parallel > 0);
  assert(
    parallel <= githubParallelRunnerLimit * 2 / 3,
    `the test matrix may use ${parallel} runners at once, which leaves ` +
      `less than a third of GitHub's runner capacity for anything else`,
  );
  assert(LABS_DIALS.FULL_LANES_MAX > parallel);
  assert(
    LABS_DIALS.FULL_LANES_MAX <= 256,
    "a job matrix may contain at most 256 jobs",
  );
});

test("every step we name carries a phase marker", async () => {
  // A step whose name starts with no marker in `PHASE_MARKERS` is charted as
  // "other", which is how a job's setup time goes missing from the timings
  // people read when deciding what to make faster. The classifier reads the
  // marker rather than the wording, so the check is the classifier itself.

  const unmarked: string[] = [];
  let steps = 0;
  for await (const path of githubYamlPaths()) {
    for (const name of stepNames(await Deno.readTextFile(path))) {
      steps++;
      if (phaseOf(name) !== "other") continue;
      unmarked.push(`${path.pathname.split("/.github/")[1]}: ${name}`);
    }
  }

  assert(steps > 100, `only ${steps} steps found; the search read nothing`);
  assertEquals(
    unmarked,
    [],
    "these steps start with no marker from docs/development/CI_PERFORMANCE.md",
  );
});

test("every work step is bounded before its job is", async () => {
  // GitHub ends a job that runs past the job's own `timeout-minutes` by
  // cancelling it, so the job's conclusion is `cancelled` — the same conclusion
  // a run stopped by hand or superseded by a newer push carries, and one that
  // reads as nobody's fault. A step that runs past the step's own bound fails
  // instead, and its job fails with it. Each work step therefore carries a
  // bound of its own, below the bound on the job by the headroom the setup and
  // upload steps around it normally need. Both bounds are aliases to an anchor,
  // so each is a name here rather than a number, and the minutes behind the
  // names are written once.

  const headroom = 10;
  const contents = await workflow("deno.yml");
  const anchors = anchoredMinutes(contents);
  // Every bound is written as an alias, which the text shows and the parsed
  // workflow, having resolved it, does not.
  for (const bound of contents.matchAll(/^ +timeout-minutes: (.+)$/gm)) {
    assert(
      boundMinutes(anchors, bound[1]!) !== null,
      `timeout-minutes ${bound[1]} is not an anchored bound`,
    );
  }

  // The shell deploy hands the work to Cloud Storage, and how long that takes
  // is not this workflow's to say. It carries no bound here.
  const unboundedJobs = new Set([] as string[]);
  const ci = await parsedWorkflow("deno.yml");
  for (const [jobId, job] of Object.entries(ci.jobs)) {
    if (unboundedJobs.has(jobId)) continue;
    const jobBound = job["timeout-minutes"];
    assert(
      typeof jobBound === "number",
      `${jobId}: job has no timeout-minutes`,
    );

    const work = (job.steps ?? []).filter((step) =>
      step.name !== undefined && phaseOf(step.name) === "work"
    );
    // Every job here does work of its own, so an empty list means the steps
    // went unread rather than that this job had none to bound.
    assert(work.length > 0, `${jobId}: no work step found`);

    for (const step of work) {
      const stepBound = step["timeout-minutes"];
      assert(
        typeof stepBound === "number",
        `${jobId}: "${step.name}" has no timeout-minutes`,
      );
      assert(
        jobBound - stepBound >= headroom,
        `${jobId}: "${step.name}" is bounded at ${stepBound} minutes within a ` +
          `job bounded at ${jobBound}, leaving under ${headroom} minutes ` +
          `between that step bound and the outer job bound`,
      );
    }
  }
});

test("a lane's step is bounded above what a lane is packed to finish inside", async () => {
  // A lane packs its work against a budget derived from the bound of the
  // run it is part of, and the bound on the step that runs it only stops a
  // lane that hangs. At or below either run's bound, it would stop a lane
  // that was running to plan, with its later batches unrun. A lane of the
  // full run may also rerun its failures after its batches, for as long
  // as its rerun budget allows.
  const job = (await parsedWorkflow("deno.yml")).jobs.tests;
  const minutes = namedStep(job, "🧪 Run the lane")["timeout-minutes"];
  assert(typeof minutes === "number", "the lane step has no timeout-minutes");
  const packed = Math.max(
    LABS_DIALS.LANE_BOUND_SECONDS,
    LABS_DIALS.FULL_LANE_BOUND_SECONDS + LABS_DIALS.RERUN_BUDGET_SECONDS,
  );
  assert(
    minutes * 60 > packed,
    `the lane step is bounded at ${minutes} minutes, and a lane is packed ` +
      `to finish inside ${packed} seconds, reruns included`,
  );
});

test("Pull Request Comments follows CI and the nightly comparisons by name", async () => {
  const names = [];
  for (
    const file of [
      "deno.yml",
      "topics-timing.yml",
      "topics-web-timing.yml",
      "server-timing.yml",
      "pattern-timing.yml",
      "apps-timing.yml",
    ]
  ) {
    names.push((await parsedWorkflow(file)).name);
  }
  const comment = await parsedWorkflow("pull-request-comments.yml");
  assertEquals(comment.on.workflow_run, {
    workflows: names,
    types: ["completed"],
  });
});

test("the slowdown comment follows only comparisons of main, and may write only to pull requests", async () => {
  const job = (await parsedWorkflow("pull-request-comments.yml"))
    .jobs["post-slowdown-comment"]!;
  for (
    const guard of [
      `contains(fromJSON('["schedule", "workflow_dispatch"]'), github.event.workflow_run.event) &&`,
      "github.event.workflow_run.head_branch == 'main' &&",
    ]
  ) assertStringIncludes(job.if!, guard);
  assertEquals(job.permissions, {
    contents: "read",
    actions: "read",
    "pull-requests": "write",
  });
});

// A workflow_run payload describes the run it names, not the run that
// triggered it, so only a first-level follower of the test workflow can
// read a run's own event, branch and head. A follower of a follower gets
// the default branch and its tip whatever the triggering run was.
test("each comment job selects runs by the triggering run's own facts", async () => {
  const comment = await workflow("pull-request-comments.yml");
  assertStringIncludes(
    comment,
    "github.event.workflow_run.event == 'pull_request' &&",
  );
  assertStringIncludes(
    comment,
    "github.event.workflow_run.event == 'push' &&",
  );
  assertStringIncludes(
    comment,
    "github.event.workflow_run.head_branch == 'main' &&",
  );
});

// The run report reads the tree of the commit it reports on, so that the
// topology it packs is the pull request's tree as it landed and the diff
// it reads is the change itself. That commit is on the default branch,
// which is what makes it safe to run in a job holding a write token; a
// pull request head in the same job would be running fork-authored code
// with permission to comment as the repository. Its whole history is
// there because the report lists what the default branch gained since
// the commit a manifest was published from, as the lanes do.
test("the run report checks out the commit it reports on", async () => {
  const comment = await workflow("pull-request-comments.yml");
  assertStringIncludes(
    comment,
    "ref: ${{ github.event.workflow_run.head_sha }}",
  );
  assertStringIncludes(comment, "fetch-depth: 0");
});

//
// The workflow as GitHub reads it
//
// The lanes' steps are written once, under a YAML anchor, and the two lane
// jobs alias them. A reader of the text sees them in one job only, so the
// checks about the lanes read the parsed workflow, where every job holds its
// own steps.
//

interface Step {
  name?: string;
  "continue-on-error"?: string | boolean;
  id?: string;
  if?: string;
  uses?: string;
  run?: string;
  env?: Record<string, string>;
  with?: Record<string, string | boolean | number>;
  "timeout-minutes"?: unknown;
  "working-directory"?: string;
}

interface Job {
  "runs-on"?: string;
  "continue-on-error"?: string | boolean;
  name?: string;
  if?: string;
  needs?: string | string[];
  uses?: string;
  with?: Record<string, string>;
  secrets?: unknown;
  environment?: string;
  "timeout-minutes"?: unknown;
  permissions?: Record<string, string>;
  env?: Record<string, string>;
  outputs?: Record<string, string>;
  strategy?: {
    "fail-fast"?: boolean;
    "max-parallel"?: number;
    matrix?: Record<string, unknown>;
  };
  steps?: Step[];
}

interface Workflow {
  name: string;
  on: Record<string, unknown>;
  env?: Record<string, string | number>;
  concurrency?: { group: string; "cancel-in-progress": boolean | string };
  jobs: Record<string, Job>;
}

async function parsedWorkflow(name: string): Promise<Workflow> {
  return parseYaml(await workflow(name)) as Workflow;
}

/** The steps of the composite action under `.github/actions/<name>`. */
async function parsedAction(name: string): Promise<Job> {
  const action = parseYaml(
    await Deno.readTextFile(
      new URL(`../.github/actions/${name}/action.yml`, import.meta.url),
    ),
  ) as {
    outputs?: Record<string, { value: string }>;
    runs: { steps: Step[] };
  };
  return {
    steps: action.runs.steps,
    outputs: Object.fromEntries(
      Object.entries(action.outputs ?? {}).map(([name, { value }]) => [
        name,
        value,
      ]),
    ),
  };
}

function needsOf(job: Job): string[] {
  return job.needs === undefined
    ? []
    : typeof job.needs === "string"
    ? [job.needs]
    : job.needs;
}

function namedStep(job: Job, name: string): Step {
  const step = job.steps?.find((step) => step.name === name);
  assert(step, `${name} step not found`);
  return step;
}

/** The jobs that lay out a pull request's lanes or the full run's. */
const LANE_JOBS = ["tests"] as const;

/**
 * What one run of a step's script did: its exit code, what it wrote to
 * `GITHUB_OUTPUT`, and what it wrote to its standard output and error.
 */
interface StepRun {
  code: number;
  output: string;
  stdout: string;
  stderr: string;
}

/**
 * Runs a step's script the way GitHub runs one with no `shell` of its own,
 * `bash -e`, with the named commands replaced by stand-ins written as shell
 * scripts. Expressions are replaced by `x`, and `GITHUB_OUTPUT` names a file
 * whose contents come back.
 */
async function runStep(
  run: string,
  env: Record<string, string>,
  standIns: Record<string, string> = {},
): Promise<StepRun> {
  const dir = await Deno.makeTempDir({ prefix: "ci-workflow-step-" });
  try {
    for (const [command, body] of Object.entries(standIns)) {
      await Deno.writeTextFile(`${dir}/${command}`, `#!/bin/sh\n${body}\n`, {
        mode: 0o755,
      });
    }
    await Deno.writeTextFile(
      `${dir}/step.sh`,
      run.replaceAll(/\$\{\{.*?\}\}/g, "x"),
    );
    await Deno.writeTextFile(`${dir}/output`, "");
    const { code, stdout, stderr } = await new Deno.Command("bash", {
      args: ["-e", "step.sh"],
      cwd: dir,
      env: {
        PATH: `${dir}:${Deno.env.get("PATH")}`,
        GITHUB_OUTPUT: `${dir}/output`,
        GITHUB_STEP_SUMMARY: `${dir}/summary`,
        ...env,
      },
    }).output();
    return {
      code,
      output: await Deno.readTextFile(`${dir}/output`),
      stdout: new TextDecoder().decode(stdout),
      stderr: new TextDecoder().decode(stderr),
    };
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** `message`, followed by what the script of `run` wrote to stderr. */
function withStderr(message: string, run: StepRun): string {
  return `${message}; the script's stderr:\n${run.stderr}`;
}

/** Asserts that the script of `run` exited with `code`. */
function assertStepCode(run: StepRun, code: number, what: string): void {
  assertEquals(run.code, code, withStderr(what, run));
}

/** Asserts that the script of `run` failed. */
function assertStepFailed(run: StepRun, what: string): void {
  assert(run.code !== 0, withStderr(what, run));
}

test("the lanes run as many lanes, and with the arguments, the plan says", async () => {
  // Every run counts its lanes before they start, and the lanes read the
  // count and their arguments from the plan and from nowhere else.
  const ci = await parsedWorkflow("deno.yml");
  const plan = ci.jobs.plan;
  const tests = ci.jobs.tests;
  assertEquals(plan.if, undefined);
  assertEquals(plan.outputs, {
    of: "${{ steps.count.outputs.of }}",
    lanes: "${{ steps.count.outputs.lanes }}",
    args: "${{ steps.count.outputs.args }}",
    count: "${{ steps.count.outputs.count }}",
  });
  assertEquals(needsOf(tests), ["plan"]);
  // A run the count found nothing to run in starts no lane, and a failed
  // or cancelled plan is a run that cannot know its lanes.
  assertEquals(tests.if, "needs.plan.outputs.of != '0'");
  const of = "${{ needs.plan.outputs.of }}";
  assertEquals(
    tests.strategy?.matrix?.lane,
    "${{ fromJSON(needs.plan.outputs.lanes) }}",
  );
  assertEquals(tests.name, `Tests (\${{ matrix.lane }}/${of})`);
  assertEquals(tests.env?.LANE_JOB, `Tests (\${{ matrix.lane }}/${of})`);
  assertEquals(
    tests.env?.LANE_ARGS,
    `--lane \${{ matrix.lane }} --of ${of} \${{ needs.plan.outputs.args }}`,
  );
});

test("every job restoring the runtime's Rust builds keys the cache alike", async () => {
  // The Rust cache action keys on some of its inputs, on the toolchains
  // installed when it runs, and on every variable the job holds under these
  // prefixes, after setting `CARGO_INCREMENTAL` to 0 itself. The lanes find
  // what the `rust-cache` job saved only where those agree, so this holds
  // every input but `save-if` to agreeing, and the steps before the restore to
  // agreeing on whether they run Rust's tools.
  const ci = await parsedWorkflow("deno.yml");
  const restores = Object.entries(ci.jobs).flatMap(([id, job]) =>
    (job.steps ?? []).flatMap((step, index, steps) => {
      if (!step.uses?.startsWith("Swatinem/rust-cache@")) return [];
      const { "save-if": _saves, ...inputs } = step.with ?? {};
      const env = Object.entries({
        ...ci.env,
        ...job.env,
        ...step.env,
        CARGO_INCREMENTAL: "0",
      }).filter(([name]) => /^(CARGO|CC|CFLAGS|CXX|CMAKE|RUST)/.test(name));
      const toolsBefore = steps.slice(0, index)
        .some((earlier) => /\b(rustup|cargo)\b/.test(earlier.run ?? ""));
      return [[id, {
        inputs,
        env: Object.fromEntries(env),
        toolsBefore,
      }]] as const;
    })
  );
  expect(restores.map(([id]) => id).sort()).toEqual(
    [...LANE_JOBS, "rust-cache"].sort(),
  );
  const keyed = Object.fromEntries(restores);
  for (const id of LANE_JOBS) {
    expect(keyed[id], `${id} keys the Rust cache unlike rust-cache`)
      .toEqual(keyed["rust-cache"]);
  }
});

test("a lane runs the lane runner and holds the token alone", async () => {
  const ci = await parsedWorkflow("deno.yml");

  for (const id of LANE_JOBS) {
    const job = ci.jobs[id];
    assertEquals(job.strategy?.["fail-fast"], false);
    assertEquals(job.permissions, { contents: "read" });
    // Only the lane step holds the token, which the lane hands on to the
    // suites that declared `github-api` and to nothing else.
    assertEquals(job.env?.GITHUB_TOKEN, undefined);
    const lane = namedStep(job, "🧪 Run the lane");
    assertEquals(lane.env?.GITHUB_TOKEN, "${{ secrets.GITHUB_TOKEN }}");
    for (const step of job.steps ?? []) {
      if (step !== lane) {
        assertEquals(
          step.env?.GITHUB_TOKEN,
          undefined,
          `${step.name} holds the token`,
        );
      }
    }
    // The plan heads a step of its own, ahead of the lane's step, which
    // packs the same plan and only names it.
    const plan = namedStep(job, "🗺️ Plan the lane");
    assertStringIncludes(
      plan.run ?? "",
      "\ndeno run -A --unstable-lazy-dynamic-imports tasks/ci.ts lane $LANE_ARGS --dry-run\n",
    );
    // The lane replaces the step's shell, so the signal GitHub stops the
    // step with reaches the lane, which passes it on to its tests.
    assertStringIncludes(
      lane.run ?? "",
      "\nexec deno run -A --unstable-lazy-dynamic-imports tasks/ci.ts lane $LANE_ARGS " +
        "--described\n",
    );
    const steps = job.steps ?? [];
    assert(steps.indexOf(plan) < steps.indexOf(lane));
    // The diff behind a change is taken against the merge base.
    const checkout = namedStep(job, "📥 Checkout repository");
    assertEquals(checkout.with?.["fetch-depth"], 0);
    assertEquals(checkout.with?.["persist-credentials"], false);
  }
});

/**
 * The line of a step's script that hands the steps after it the run's root,
 * with every symbolic link resolved.
 */
const RESOLVED_ROOT = 'echo "CF_TEST_ROOT=$(pwd -P)"';

/** The step of a recording job that names its spool and its root. */
const SPOOL_STEP = "📥 Name the spool and the root";

/**
 * Where `workflow` names a spool or a skip list without the root its tests
 * are named relative to beside it, or a root without either, or a root that
 * is not `RESOLVED_ROOT`, by the job and step it belongs to. An expression
 * cannot resolve a link, so an `env` block naming any of the three is one.
 */
function unrootedRecording(workflow: Workflow): string[] {
  const unrooted: string[] = [];
  const checkEnv = (where: string, env: Record<string, unknown> = {}) => {
    const names = ["CF_TEST_RECORDS_DIR", "CF_TEST_SKIP_LIST", "CF_TEST_ROOT"];
    if (names.some((name) => name in env)) unrooted.push(where);
  };
  checkEnv("the workflow", workflow.env);
  for (const [id, job] of Object.entries(workflow.jobs)) {
    checkEnv(id, job.env);
    for (const step of job.steps ?? []) {
      const where = `${id}: ${step.name ?? step.id ?? step.uses}`;
      checkEnv(where, step.env);
      const run = step.run ?? "";
      const recording = /CF_TEST_(RECORDS_DIR|SKIP_LIST)=/.test(run);
      const rooted = run.includes(RESOLVED_ROOT);
      if (recording !== rooted || run.includes("CF_TEST_ROOT=") !== rooted) {
        unrooted.push(where);
      }
    }
  }
  return unrooted;
}

/**
 * What the script `run` hands the steps after it through `GITHUB_ENV`, run in
 * a workspace whose path holds a symbolic link, with that path and the
 * workspace's real one.
 */
async function envFromLinkedWorkspace(
  run: string,
): Promise<{ link: string; real: string; env: Record<string, string> }> {
  const dir = await Deno.makeTempDir({ prefix: "ci-workflow-workspace-" });
  try {
    const link = `${dir}/link`;
    await Deno.mkdir(`${dir}/real`);
    await Deno.symlink(`${dir}/real`, link);
    const file = `${dir}/env`;
    await Deno.writeTextFile(file, "");
    // GitHub starts a step in the workspace, by the path it names.
    const ran = await runStep(`cd "$GITHUB_WORKSPACE"\n${run}`, {
      GITHUB_WORKSPACE: link,
      GITHUB_ENV: file,
    });
    assertStepCode(ran, 0, "the step");
    const lines = (await Deno.readTextFile(file)).split("\n").filter(Boolean);
    const env = Object.fromEntries(lines.map((line) => {
      const at = line.indexOf("=");
      return [line.slice(0, at), line.slice(at + 1)];
    }));
    return { link, real: await Deno.realPath(link), env };
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

test("a workflow that names a spool or a skip list names the root beside it", async () => {
  // A test process asked to record or skip names its files relative to
  // `CF_TEST_ROOT`, compares paths as written, and refuses to run without it.
  for (const name of await workflowNames()) {
    assertEquals(unrootedRecording(await parsedWorkflow(name)), [], name);
  }
  const spool = '  echo "CF_TEST_RECORDS_DIR=$GITHUB_WORKSPACE/spool"\n';
  const toEnv = (lines: string) => `{\n${lines}} >> "$GITHUB_ENV"\n`;
  assertEquals(
    unrootedRecording({
      name: "example",
      on: {},
      env: { CF_TEST_SKIP_LIST: "skips.json" },
      jobs: {
        spooled: {
          env: { CF_TEST_ROOT: "${{ github.workspace }}" },
          steps: [
            { name: "rooted", run: toEnv(`${spool}  ${RESOLVED_ROOT}\n`) },
            {
              name: "unresolved",
              run: toEnv(`${spool}  echo "CF_TEST_ROOT=$GITHUB_WORKSPACE"\n`),
            },
            { name: "unrooted", run: toEnv(spool) },
            { name: "root alone", run: toEnv(`  ${RESOLVED_ROOT}\n`) },
            {
              name: "in an env block",
              env: { CF_TEST_RECORDS_DIR: "spool", CF_TEST_ROOT: "/tree" },
            },
          ],
        },
      },
    }),
    [
      "the workflow",
      "spooled",
      "spooled: unresolved",
      "spooled: unrooted",
      "spooled: root alone",
      "spooled: in an env block",
    ],
  );
});

test("a recording job names its spool and its resolved root right after checkout", async () => {
  // The step's script runs where the workspace lies behind a link, and the
  // root it names is the real path.
  const ci = await parsedWorkflow("deno.yml");
  for (const id of [...LANE_JOBS, "status"]) {
    const job = ci.jobs[id];
    const steps = job.steps ?? [];
    const step = namedStep(job, SPOOL_STEP);
    assertEquals(
      steps.indexOf(step),
      steps.indexOf(namedStep(job, "📥 Checkout repository")) + 1,
      id,
    );
    const named = await envFromLinkedWorkspace(step.run ?? "");
    assertEquals(named.env, {
      CF_TEST_RECORDS_DIR: `${named.link}/test-records-spool`,
      CF_TEST_ROOT: named.real,
    }, id);
  }

  // The workspace as written keeps the link, which a test file named from
  // its working directory does not.
  const unresolved = await envFromLinkedWorkspace(
    'echo "CF_TEST_ROOT=$GITHUB_WORKSPACE" >> "$GITHUB_ENV"',
  );
  assertEquals(unresolved.env, { CF_TEST_ROOT: unresolved.link });
  assert(unresolved.link !== unresolved.real);
});

test("a lane runs the repository's code from a path with a space and an emoji", async () => {
  // A test that turns a file URL into a path without decoding it passes in a
  // checkout whose path is plain ASCII, so the lane runs from one whose path
  // is not.
  const job = (await parsedWorkflow("deno.yml")).jobs.tests;
  const steps = job.steps ?? [];
  const mount = namedStep(
    job,
    "📥 Mount the checkout at a path with a space and an emoji",
  );
  assert(
    steps.indexOf(namedStep(job, "📥 Checkout repository")) <
      steps.indexOf(mount),
  );
  for (const name of ["🗺️ Plan the lane", "🧪 Run the lane"]) {
    const step = namedStep(job, name);
    assertEquals(step["working-directory"], "${{ env.CHECKOUT }}", name);
    assert(steps.indexOf(mount) < steps.indexOf(step), name);
  }

  const home = await Deno.makeTempDir({ prefix: "ci-workflow-home-" });
  try {
    const run = await runStep(mount.run ?? "", {
      HOME: home,
      GITHUB_WORKSPACE: "/work/labs/labs",
      GITHUB_ENV: `${home}/env`,
    }, { sudo: `printf '%s\\n' "$@" > '${home}/sudo'` });
    assertStepCode(run, 0, "the mount step failed");
    const checkout = `${home}/checkout 🦆`;
    assert((await Deno.stat(checkout)).isDirectory);
    assertEquals(
      await Deno.readTextFile(`${home}/sudo`),
      `mount\n--bind\n/work/labs/labs\n${checkout}\n`,
    );
    assertEquals(
      await Deno.readTextFile(`${home}/env`),
      `CHECKOUT=${checkout}\n`,
    );
  } finally {
    await Deno.remove(home, { recursive: true });
  }
});

test("the plan reaches the lanes as a count, a list of lanes, and arguments", async () => {
  const plan = (await parsedWorkflow("deno.yml")).jobs.plan;
  const count = namedStep(plan, "🗺️ Count the lanes the run needs");
  assertEquals(count.env, {
    EVENT: "${{ github.event_name }}",
    BASE_REF: "${{ github.base_ref }}",
    BEFORE: "${{ github.event.before }}",
    LABELS: "${{ toJSON(github.event.pull_request.labels.*.name) }}",
  });
  // A pull request's plan reads the diff against its merge base.
  assertEquals(
    namedStep(plan, "📥 Checkout repository").with?.["fetch-depth"],
    "${{ github.event_name == 'pull_request' && '0' || '1' }}",
  );

  // The stand-in says what it was asked on the error stream, one word to
  // a line, and answers with `answer`.
  const counted = (event: string, answer: string, labels = "null") =>
    runStep(
      count.run ?? "",
      {
        EVENT: event,
        BASE_REF: "main",
        BEFORE: "b".repeat(40),
        LABELS: labels,
      },
      {
        deno: `printf '%s\\n' "$@" >&2\n${answer}`,
      },
    );
  const answer = (of: number, args: string[]) =>
    `echo '${JSON.stringify({ linux: { of, args } })}'`;

  // A push names the commit before it, and anything but a pull request or
  // a push runs everything, a called run included.
  for (
    const [event, words] of [
      ["push", `--push\n--base\n${"b".repeat(40)}\n`],
      ...["workflow_dispatch", "schedule", "workflow_run"].map((event) =>
        [event, "--full\n"] as const
      ),
    ]
  ) {
    const full = await counted(event, answer(3, ["--full"]));
    assertStepCode(full, 0, `a ${event} run's count fails`);
    assertEquals(
      full.stderr,
      "run\n-A\n--unstable-lazy-dynamic-imports\ntasks/ci.ts\nlane\n--lane-count\n" +
        words,
    );
    assertEquals(
      full.output,
      "of=3\nlanes=[1,2,3]\nargs=--full\ncount=" +
        '{"linux":{"of":3,"args":["--full"]}}\n',
      withStderr(`a ${event} run's count`, full),
    );
  }

  // A pull request's count is told its base and each of its labels, whole,
  // and hands the lanes what it decided.
  const change = await counted(
    "pull_request",
    answer(7, ["--base", "origin/main", "--scale", "2.5"]),
    JSON.stringify(["ci: 2.5x", "a label with spaces"]),
  );
  assertStepCode(change, 0, "a pull request's count fails");
  assertEquals(
    change.stderr,
    "run\n-A\n--unstable-lazy-dynamic-imports\ntasks/ci.ts\nlane\n--lane-count\n--base\norigin/main\n" +
      "--label\nci: 2.5x\n--label\na label with spaces\n",
  );
  assertEquals(
    change.output,
    "of=7\nlanes=[1,2,3,4,5,6,7]\n" +
      "args=--base origin/main --scale 2.5\ncount=" +
      JSON.stringify({
        linux: { of: 7, args: ["--base", "origin/main", "--scale", "2.5"] },
      }) + "\n",
  );
  // A count of no lanes starts none.
  const idle = await counted("pull_request", answer(0, ["--scale", "0"]), "[]");
  assertStepCode(idle, 0, "a count of no lanes fails");
  assert(idle.output.startsWith("of=0\nlanes=[]\n"), idle.output);
  const unlabelled = await counted(
    "pull_request",
    answer(5, ["--base", "origin/main", "--scale", "1"]),
    "[]",
  );
  assertStepCode(unlabelled, 0, "an unlabelled pull request's count fails");
  assertEquals(
    unlabelled.stderr,
    "run\n-A\n--unstable-lazy-dynamic-imports\ntasks/ci.ts\nlane\n--lane-count\n--base\norigin/main\n",
  );

  // Labels that cannot be read fail the step rather than reading as none.
  assertStepFailed(
    await counted("pull_request", answer(5, ["--full"]), "not json"),
    "unreadable labels pass",
  );

  // A planner that failed, or that answered with something other than a
  // count and arguments, fails the step rather than handing the lanes an
  // empty matrix.
  for (
    const failing of [
      "exit 1",
      "echo three",
      `echo '{"linux": {"args": []}}'`,
      `echo '{"of": 3, "args": []}'`,
    ]
  ) {
    assertStepFailed(
      await counted("push", failing),
      `a count answering \`${failing}\` passes`,
    );
  }
  assertStepFailed(
    await counted("push", `echo '{"linux": {"of": 3}}'`),
    "a count without arguments passes",
  );
});

test("a lane plans its capabilities before execution", async () => {
  const steps = (await parsedWorkflow("deno.yml")).jobs.tests.steps ?? [];
  const plan = steps.find((step) => step.id === "plan");
  assertStringIncludes(plan?.run ?? "", " --dry-run");
  assertEquals(LANE_CAPABILITIES_OUTPUT, "capabilities");
});

test("a lane uploads what Status and a reader of a failure need", async () => {
  const ci = await parsedWorkflow("deno.yml");
  const job = ci.jobs.tests;

  // Upload reports with their markers. Keep raw profiles outside the
  // upload directory because the upload walks every directory under the
  // path it is given, and one directory of them can hold more entries
  // than the walk can take in one call.
  const coverage = namedStep(job, "📤 Upload the lane's coverage reports");
  const paths = String(coverage.with?.path).trim().split("\n");
  assertEquals(paths, [`${DEFAULT_COVERAGE_DIR}/`]);
  const options = parseLaneArgs([], "/repo")!;
  assertEquals(coverageRoot(options), `/repo/${paths[0]!.replace(/\/$/, "")}`);
  assert(
    relative(coverageRoot(options), profileRoot(options)).startsWith("../"),
    "the raw profiles are inside the uploaded directory",
  );
  assertEquals(
    coverage.with?.name,
    "lane-coverage-${{ github.job }}-${{ matrix.lane }}",
  );
  // A re-run of a lane replaces its first attempt's reports rather than
  // sitting beside them.
  assertEquals(coverage.with?.overwrite, true);

  // An artifact is rooted at the directory its included paths share, and a
  // download of several artifacts puts each under a directory named for it.
  // A report the lane wrote therefore arrives at the path below, and the
  // readers have to find its set there.
  const root = paths[0]!.replace(/\/$/, "");
  const set = measuredSetDirectory({
    suite: "workspace-unit",
    set: { member: "runtime/bakery", reachedBy: [], units: [] },
  });
  const written = [
    DEFAULT_COVERAGE_DIR,
    COVERAGE_REPORT_DIR,
    set,
    COVERAGE_REPORT_FILE,
  ].join("/");
  assert(written.startsWith(`${root}/`), "the report is outside the artifact");
  const status = ci.jobs.status;
  const download = namedStep(status, "📥 Download the lanes' coverage reports");
  assertEquals(download.with?.pattern, "lane-coverage-*");
  assertEquals(download.with?.["merge-multiple"], false);
  const arrived = [
    download.with?.path,
    "lane-coverage-tests-1",
    written.slice(root.length + 1),
  ].join("/");
  assertEquals(measuredSetOfReport(arrived), set);

  // Status reads what the lanes uploaded, from where it downloaded it.
  assertStringIncludes(
    namedStep(status, "🔎 Hold the measured sets to their baselines").run ??
      "",
    `--reports ${download.with?.path}`,
  );
  assertStringIncludes(
    namedStep(status, "📊 Report the run's coverage").run ?? "",
    `tasks/ci.ts coverage-report --reports ${download.with?.path}`,
  );

  // A lane that failed, or that excused a failure, keeps its working
  // directory under the job's temporary directory, which is where this
  // reaches for it, and a process in the lane that crashes natively leaves
  // its core beside it. A lane that excused a failure passes, and says it
  // kept its directory through the lane step's `kept` output. Each Toolshed
  // server's store is left out, and its log, which sits beside the store, is
  // not.
  const failure = namedStep(job, "📋 Upload what a lane kept");
  assertEquals(
    failure.if,
    "${{ failure() || steps.run-lane.outputs.kept == 'true' }}",
  );
  assertEquals(namedStep(job, "🧪 Run the lane").id, "run-lane");
  assertEquals(
    failure.with?.path,
    "${{ runner.temp }}/ci-lane-*\n",
  );
  const lane = namedStep(job, "🧪 Run the lane").run ?? "";
  assertStringIncludes(lane, "ulimit -c unlimited");
  assertStringIncludes(
    lane,
    'kernel.core_pattern="$RUNNER_TEMP/ci-lane-cores/',
  );

  // The lane gathered every batch's records and marked each with its suite's
  // variant already, so the ship step carries neither of its own.
  const ship = namedStep(job, "📤 Ship test records");
  assertEquals(ship.if, "always()");
  assertEquals(ship.with, {
    artifact: "${{ github.job }}-${{ matrix.lane }}",
    job: "${{ env.LANE_JOB }}",
  });
});

test("Status waits for every job that runs a test", async () => {
  const ci = await parsedWorkflow("deno.yml");
  const status = ci.jobs.status;
  const release = Object.keys(ci.jobs).filter((id) =>
    ci.jobs[id].if ===
      "github.event_name == 'push' && github.ref == 'refs/heads/main'"
  );
  assertEquals(
    needsOf(status).sort(),
    Object.keys(ci.jobs).filter((id) =>
      id !== "status" && !release.includes(id)
    ).sort(),
  );
  assertEquals(status.name, "Status");
  assertEquals(
    status.if,
    "!cancelled() && (github.event_name == 'pull_request' || " +
      "github.event_name == 'push')",
  );
  assertEquals(status.permissions, {
    actions: "read",
    contents: "read",
    "pull-requests": "read",
  });

  // A path filter would leave the required check pending on a pull request
  // that touches none of the listed paths.
  const triggers = workflowTriggers(await workflow("deno.yml"));
  assertStringIncludes(triggers, "  pull_request:\n");
  assertEquals(triggers.includes("\n    paths:"), false);
  // Adding or removing the full-run label starts a run that reads it.
  const pullRequest = ci.on.pull_request;
  assert(
    typeof pullRequest === "object" && pullRequest !== null &&
      "types" in pullRequest && Array.isArray(pullRequest.types),
    "the pull_request trigger names no types",
  );
  for (const type of ["labeled", "unlabeled", "synchronize", "opened"]) {
    assert(pullRequest.types.includes(type), `a ${type} event starts no run`);
  }
});

test("nothing is released that the full run has not passed", async () => {
  const ci = await parsedWorkflow("deno.yml");
  for (const id of ["attest-binaries"]) {
    assert(
      needsOf(ci.jobs[id]).includes("tests"),
      `${id} does not wait for the full run`,
    );
  }
  assertEquals(ci.jobs["deploy-rapids"], undefined);
});

test("Status fails unless every job passed and the lanes ran", async () => {
  const status = (await parsedWorkflow("deno.yml")).jobs.status;
  const verify = namedStep(status, "🔎 Verify the run's jobs");
  assertEquals(verify.if, "always()");
  assertEquals(verify.env?.JOB_RESULTS, "${{ toJSON(needs) }}");
  assertEquals(verify.env?.OF, "${{ needs.plan.outputs.of }}");
  const verdict = async (
    results: Record<string, string>,
    code: number,
    what: string,
    of = "3",
  ) =>
    assertStepCode(
      await runStep(verify.run ?? "", {
        OF: of,
        JOB_RESULTS: JSON.stringify(
          Object.fromEntries(
            Object.entries(results).map(([job, result]) => [job, { result }]),
          ),
        ),
      }),
      code,
      what,
    );

  const passed = { plan: "success", tests: "success" };
  await verdict(passed, 0, "a passing run fails");

  // A lane that failed, or was cancelled, fails the run.
  await verdict(
    { ...passed, tests: "failure" },
    1,
    "a failed lane passes",
  );
  await verdict(
    { ...passed, tests: "cancelled" },
    1,
    "a cancelled lane passes",
  );
  // A failed plan skips the lanes, which is a run that tested nothing and
  // would otherwise pass.
  await verdict(
    { plan: "failure", tests: "skipped" },
    1,
    "a failed plan passes",
  );
  await verdict(
    { plan: "skipped", tests: "skipped" },
    1,
    "a run that tested nothing passes",
  );
  // A run the count found nothing to run in starts no lane, and passes.
  await verdict(
    { plan: "success", tests: "skipped" },
    1,
    "a run that skipped the lanes it counted passes",
  );
  await verdict(
    { plan: "success", tests: "skipped" },
    0,
    "a run that counted no lane fails",
    "0",
  );
  await verdict(
    { plan: "success", tests: "failure" },
    1,
    "a failed lane of a run that counted none passes",
    "0",
  );
});

test("Status judges the coverage gates of every run", async () => {
  const status = (await parsedWorkflow("deno.yml")).jobs.status;
  const gate = namedStep(
    status,
    "🔎 Hold the measured sets to their baselines",
  );
  assertEquals(gate.if, "${{ !cancelled() }}");
  assertEquals(gate.env?.JOB_RESULTS, "${{ toJSON(needs) }}");
  // A push reads what its parent commit's run measured through the API.
  assertEquals(gate.env?.GITHUB_TOKEN, "${{ secrets.GITHUB_TOKEN }}");
  // The gate packs each platform's plan as its lanes packed it, from the
  // whole of what `plan` counted.
  assertEquals(gate.env?.COUNT, "${{ needs.plan.outputs.count }}");
  assertEquals(gate.env?.OF, "${{ needs.plan.outputs.of }}");
  // The gate asks git which baselines' commits the branch holds.
  assertEquals(
    namedStep(status, "📥 Checkout repository").with?.["fetch-depth"],
    0,
  );

  // The description is read as it stands, so an acceptance written after
  // the push counts on a re-run. A push reads the description of the pull
  // request it merged. A run whose tests did not pass measured coverage
  // through the failure, so the gate is told, and reports rather than
  // gates; a run that counted no lane, and so started none, did not fail.
  const count = JSON.stringify({
    linux: { of: 7, args: ["--base", "origin/main"] },
  });
  const words = async (
    event: string,
    tests: string,
    gh = "echo '$DESCRIPTION'",
    of = "7",
  ) =>
    await runStep(gate.run ?? "", {
      EVENT: event,
      COUNT: count,
      OF: of,
      GITHUB_REPOSITORY: "commonfabric/labs",
      GITHUB_SHA: "c".repeat(40),
      JOB_RESULTS: JSON.stringify({ tests: { result: tests } }),
      PR_NUMBER: "42",
      DESCRIPTION: "ACCEPT_COVERAGE_DEBT: runtime/memory +1 lines",
    }, {
      deno: 'printf "%s\\n" "$@"',
      gh: `case "$2" in\n` +
        `  "repos/$GITHUB_REPOSITORY/pulls/$PR_NUMBER") ;;\n` +
        `  "repos/$GITHUB_REPOSITORY/commits/$GITHUB_SHA/pulls") ;;\n` +
        `  *) exit 9 ;;\n` +
        `esac\n` +
        gh.replace("'$DESCRIPTION'", '"$DESCRIPTION"'),
    });
  const passing = await words("pull_request", "success");
  assertStepCode(passing, 0, "a passing run's gate fails");
  const pullRequest = [
    "run",
    "-A",
    "--unstable-lazy-dynamic-imports",
    "tasks/ci.ts",
    "coverage-gate",
    "--body",
    "ACCEPT_COVERAGE_DEBT: runtime/memory +1 lines",
    "--comment",
    "coverage-comment.json",
    "--pr",
    "42",
    "--count",
    count,
    "--reports",
    "lane-coverage",
  ];
  assertEquals(
    passing.stdout.trim().split("\n"),
    pullRequest,
    withStderr("a passing run's gate", passing),
  );
  const failed = await words("pull_request", "failure");
  assertEquals(
    failed.stdout.trim().split("\n"),
    [...pullRequest, "--tests-failed"],
    withStderr("a failed run's gate", failed),
  );
  assertEquals(
    (await words("pull_request", "skipped")).stdout.trim().split("\n"),
    [...pullRequest, "--tests-failed"],
  );
  assertEquals(
    (await words("pull_request", "skipped", undefined, "0")).stdout.trim()
      .split("\n"),
    pullRequest,
  );
  const pushed = await words("push", "success");
  assertEquals(
    pushed.stdout.trim().split("\n"),
    [
      "run",
      "-A",
      "--unstable-lazy-dynamic-imports",
      "tasks/ci.ts",
      "coverage-gate",
      "--default-branch",
      "--body",
      "ACCEPT_COVERAGE_DEBT: runtime/memory +1 lines",
      "--count",
      count,
      "--reports",
      "lane-coverage",
    ],
    withStderr("a push's gate", pushed),
  );
  // A pull request's description that cannot be read fails the step rather
  // than gating against an empty one. The default branch fails for no gate,
  // so there it judges them as though nothing were accepted, and warns.
  assertStepFailed(
    await words("pull_request", "success", "exit 1"),
    "an unread description passes",
  );
  const unread = await words("push", "success", "exit 1");
  assertStepCode(unread, 0, "a push whose description is unread fails");
  assertEquals(
    unread.stdout.trim().split("\n").filter((line) => !line.startsWith("::")),
    [
      "run",
      "-A",
      "--unstable-lazy-dynamic-imports",
      "tasks/ci.ts",
      "coverage-gate",
      "--default-branch",
      "--body",
      "",
      "--count",
      count,
      "--reports",
      "lane-coverage",
    ],
    withStderr("a push whose description is unread", unread),
  );
  assert(
    unread.stdout.includes("::warning::"),
    "a push whose description is unread says nothing",
  );

  const comment = namedStep(status, "📤 Upload coverage comment");
  assertEquals(comment.with?.name, "coverage-comment");
  assertEquals(comment.with?.path, "coverage-comment.json");
});

test("no artifact is unpacked over the checkout", async () => {
  // A download that names no directory unpacks into the checkout, where an
  // artifact can replace a file that a later step of the job runs.
  const places: string[] = [];
  for await (const path of githubYamlPaths()) {
    const { jobs = {}, runs } = parseYaml(await Deno.readTextFile(path)) as
      & Partial<Workflow>
      & { runs?: Job };
    for (const { steps = [] } of [...Object.values(jobs), runs ?? {}]) {
      for (const { uses, with: inputs } of steps) {
        if (!uses?.startsWith("actions/download-artifact@")) continue;
        const place = `${inputs?.path ?? ""}`
          .replace("${{ github.workspace }}", "/checkout")
          .replace("${{ runner.temp }}", "/temp");
        places.push(resolve("/checkout", place));
      }
    }
  }
  assertEquals(places.filter((place) => place === "/checkout"), []);
  assert(places.includes("/temp/coverage-comment"), "a download is not read");
});

test("the coverage comment a pull request wrote is read from outside the checkout", async () => {
  // This job runs the checkout's code with a token that writes to pull
  // requests, and a pull request chooses everything its artifact holds.
  const job = (await parsedWorkflow("pull-request-comments.yml"))
    .jobs["post-coverage-comment"]!;
  const at = namedStep(job, "📥 Download coverage comment artifact").with?.path;
  assertEquals(at, "${{ runner.temp }}/coverage-comment");
  // The name the gate's own job uploads the comment under.
  assertEquals(
    namedStep(job, "💬 Post coverage comment").env?.COVERAGE_COMMENT_FILE,
    `${at}/coverage-comment.json`,
  );
});

test("Status ships its gates' records from every run, and the run's coverage from a push", async () => {
  const status = (await parsedWorkflow("deno.yml")).jobs.status;

  // It reads what every lane of the run produced, so no lane can be asked to
  // run it: no wrapper, and no tests of its own. What its spool holds is
  // the record of each coverage gate it judged, which every run ships, and
  // the run's coverage measurements, which only a push writes, because every
  // reader takes a figure from a push to main alone.
  assert(
    !(status.steps ?? []).some((step) => step.run?.includes("run-recorded")),
    "the job wraps a command in run-recorded",
  );
  const ship = namedStep(status, "📤 Ship test records");
  assertEquals(ship.with, { artifact: COVERAGE_ARTIFACT, job: "Status" });
  assertEquals(ship.if, "${{ !cancelled() }}");
  assertEquals(
    namedStep(status, "📊 Report the run's coverage").if,
    "${{ !cancelled() && github.event_name == 'push' }}",
  );
});

test("the store half of the drift guard reads every record artifact", async () => {
  const ci = await parsedWorkflow("deno.yml");
  const status = ci.jobs.status;

  // An identity is claimed by the suite that would run it, so a record
  // artifact this does not see is a surface it cannot hold the topology to.
  // It therefore waits for every job that ships records, and downloads them
  // by the prefix the ship step names them under. Status ships the records
  // of the coverage gates it judges after the guard has read the lanes', and
  // cannot wait for itself; the coverage-gate suite that claims those is
  // built from the measured sets rather than read from the tree.
  const shippers = Object.keys(ci.jobs).filter((id) =>
    (ci.jobs[id].steps ?? []).some((step) =>
      step.uses === "./.github/actions/test-records-ship" &&
      step.with?.artifact !== COVERAGE_ARTIFACT
    )
  );
  assertEquals(shippers.sort(), [...LANE_JOBS].sort());
  assertEquals(
    shippers.filter((id) => !needsOf(status).includes(id)),
    [],
    "record-shipping jobs the store half does not wait for",
  );
  const download = namedStep(status, "📥 Download the lanes' test records");
  assertEquals(download.with?.pattern, "test-records-*");

  // The records are held to the commit the run checked out, and the
  // directory is named rather than the files under it, so the guard is
  // handed the download itself and fails when it holds nothing.
  const check = namedStep(
    status,
    "🔎 Check the topology against this run's records",
  );
  assertEquals(check.if, "${{ !cancelled() }}");
  assertEquals(check.env?.OF, "${{ needs.plan.outputs.of }}");
  const guarded = (of: string) =>
    runStep(check.run ?? "", { OF: of, GITHUB_SHA: "c".repeat(40) }, {
      deno: 'printf "%s\\n" "$@"; exit 1',
    });
  // A run whose lanes ran is judged by what they shipped, which fails where
  // they shipped nothing.
  const ran = await guarded("3");
  assertStepFailed(ran, "a run whose lanes shipped nothing passes");
  assertEquals(ran.stdout.trim().split("\n"), [
    "task",
    "check-test-topology",
    "--commit",
    "c".repeat(40),
    "--records",
    String(download.with?.path),
  ]);
  // A run that counted no lane started none, and passes with nothing to
  // judge.
  const idle = await guarded("0");
  assertStepCode(idle, 0, "a run that counted no lane fails");
  assert(!idle.stdout.includes("check-test-topology"), idle.stdout);
});

test("no step selects a server-execution arm by literal", async () => {
  // Every assignment of the flag belongs to the lane runner's capabilities,
  // which resolve both roles from one constant, so a flip of the default
  // moves both together and a value pinned by hand cannot turn a flip into a
  // mixed posture. Every assignment form counts — a YAML `env:` entry in
  // either quote style, a shell `NAME=value`, and the shell
  // default-assignment `${NAME:=value}`. Comments are stripped so a note
  // naming a value is not read as setting it.
  const literal = withoutComments(await workflow("deno.yml")).match(
    /EXPERIMENTAL_SERVER_EXECUTION\s*(?::=|[:=])\s*['"]?(?:true|false)\b/,
  );
  assert(
    literal === null,
    `deno.yml selects a server-execution arm by literal: ${literal?.[0]}`,
  );
});

test("Dashboard publishes only from main, never from a pull request", async () => {
  const deno = await workflow("deno.yml");
  const dashboard = await workflow("dashboard-image.yml");

  assertEquals(deno.includes("dashboard-image.yml"), false);
  assertEquals(jobIds(deno).includes("dashboard"), false);

  assertStringIncludes(dashboard, "name: Dashboard\n");
  const triggers = workflowTriggers(dashboard);
  assertStringIncludes(triggers, "  workflow_dispatch: {}");
  assertStringIncludes(
    triggers,
    "  push:\n    branches: [main]\n    paths:\n",
  );
  assertEquals(triggers.includes("  pull_request:"), false);
  assertEquals(triggers.includes("  workflow_call:"), false);
  assertStringIncludes(
    dashboard,
    "\npermissions:\n  contents: read\n\nconcurrency:\n",
  );
  assertStringIncludes(dashboard, "group: dashboard-${{ github.ref }}");
  assertEquals(jobIds(dashboard).sort(), ["publish", "tests"]);

  // A manual run can name any ref, so the tests job refuses anything but main
  // before the publish job it gates gets a credential. The guard has to fail
  // the run, not just report: a guard that only warns lets a dispatch from any
  // branch move the `latest` tag.
  const tests = jobBlock(dashboard, "tests");
  assertEquals(tests.includes("id-token: write"), false);
  const guard = stepBlock(tests, "🔎 Verify the run is on main");
  assertStringIncludes(guard, "if: ${{ github.ref != 'refs/heads/main' }}");
  assertStringIncludes(guard, "\n          exit 1\n");

  const publish = jobBlock(dashboard, "publish");
  assertStringIncludes(publish, "needs: [tests]");
  assertEquals(publish.includes("\n    if:"), false);
  assertStringIncludes(
    publish,
    "permissions:\n      contents: read\n      id-token: write",
  );

  // Both tags go up in the one push: the immutable commit tag, whose digest
  // the infra overlay pins, and `latest`.
  const build = stepBlock(publish, "🏗️ Build and push dashboard image");
  assertStringIncludes(build, "\n          push: true\n");
  assertStringIncludes(
    build,
    "\n          build-args: |\n" +
      "            DASHBOARD_GIT_COMMIT=${{ github.sha }}\n",
  );
  assertStringIncludes(
    build,
    "\n          tags: |\n" +
      "            ${{ env.IMAGE }}:${{ github.sha }}\n" +
      "            ${{ env.IMAGE }}:latest\n",
  );

  // The infra repository's image-provenance check reads these labels from the
  // image config and refuses a digest whose labels do not show a push to main.
  const labelsAt = build.indexOf("\n          labels: |\n");
  assert(labelsAt >= 0, "the build step sets no labels");
  const labels = build.slice(labelsAt);
  for (
    const label of [
      "org.opencontainers.image.revision=${{ github.sha }}",
      "dev.commontools.provenance.repository=${{ github.repository }}",
      "dev.commontools.provenance.ref=${{ github.ref }}",
      "dev.commontools.provenance.event=${{ github.event_name }}",
      "dev.commontools.provenance.workflow-ref=${{ github.workflow_ref }}",
      "dev.commontools.provenance.run-id=${{ github.run_id }}",
    ]
  ) {
    assertStringIncludes(labels, `\n            ${label}\n`);
  }
});

test("the Dashboard workflow records no tests", async () => {
  const dashboard = withoutComments(await workflow("dashboard-image.yml"));
  const relay = withoutComments(await workflow("test-records-relay.yml"));

  // CI runs `dashboard`'s test task on the same commit and records
  // what it runs. Recording the same task again here would file each of those
  // tests twice against one commit, so this workflow takes no part in test
  // records at either end: it spools nothing, and the relay does not follow
  // it. Reinstating either half alone produces a run whose records are
  // gathered and never shipped.
  assertEquals(dashboard.includes("CF_TEST_RECORDS_DIR"), false);
  assertEquals(dashboard.includes("run-recorded"), false);
  assertEquals(dashboard.includes("test-records-ship"), false);
  const name = dashboard.match(/^name: (.+)$/m);
  assert(name, "the workflow has no name");
  assertEquals(
    workflowTriggers(relay).includes(name[1]),
    false,
    `the relay follows ${name[1]}, whose records nothing gathers`,
  );
});

test("compiled row releases pin both binaries while Watershed consumes Linux", async () => {
  const release = await parsedWorkflow("compiled-row-publish.yml");
  const { build, publish, "build-macos-arm64": mac } = release.jobs;
  assertEquals((release.on.push as { branches: string[] }).branches, [
    "main",
  ]);
  assertEquals(build["runs-on"], "ubuntu-24.04");
  assertEquals(release.jobs.test.needs, "build");
  assertEquals(release.jobs.test["continue-on-error"], undefined);
  assertEquals(publish.needs, ["build", "test"]);
  assertEquals(mac.needs, undefined);
  assertEquals(mac["continue-on-error"], undefined);
  assertEquals(mac["runs-on"], "macos-latest");
  assertEquals(mac.env?.MACOSX_DEPLOYMENT_TARGET, "14.0");
  assert(mac.steps!.some((step) => step.run?.includes("aarch64-apple-darwin")));
  for (const job of [build, mac, publish]) {
    assertEquals(
      job.if,
      "github.ref == 'refs/heads/main'",
    );
  }
  for (
    const [job, artifact] of [[build, "cf"], [mac, "cf-macos-arm64"]] as const
  ) {
    const upload = job.steps!.find((step) =>
      step.uses?.startsWith("actions/upload-artifact@")
    );
    assertEquals(upload?.with?.name, artifact);
    const commands = job.steps!.map((step) => step.run).join("\n");
    for (
      const command of [
        "deno task row-assets",
        "cargo build --locked --release -p commonfabric-core-cf --features embed-assets",
        "SOURCE_COMMIT",
        "shasum -a 256 cf",
        "SHA256SUMS",
      ]
    ) assertStringIncludes(commands, command);
  }
  assertEquals(publish.steps![0].with?.name, "cf");
  assert(
    publish.steps!.some((step) =>
      step.uses?.startsWith("actions/attest-build-provenance@") &&
      step.with?.["subject-path"] === "publication/cf"
    ),
  );
  for (const job of [publish, mac]) {
    const summary = job.steps!.find((step) =>
      step.run?.includes("GITHUB_STEP_SUMMARY")
    )!;
    assertStringIncludes(summary.run!, "ref: $ENV.GITHUB_REF");
    assertStringIncludes(summary.run!, "binary_sha256");
  }
});

test("the check of a published deployment reports and stops no publication", async () => {
  const release = await parsedWorkflow("compiled-row-publish.yml");
  const job = release.jobs["open-previous-deployment"];
  assertEquals(job.needs, "build");
  // Watershed rolls a run that is successful as a whole.
  assertEquals(job["continue-on-error"], true);
  for (const [id, { needs }] of Object.entries(release.jobs)) {
    assert(
      ![needs].flat().includes("open-previous-deployment"),
      `${id} waits for a check that only reports`,
    );
  }
  const check = job.steps!.find((step) =>
    step.run?.includes("deno task open-previous-deployment")
  )!;
  assertStringIncludes(check.run!, "--next publication/cf");
  assertEquals(check.if, undefined);
  // The job shows as failed only when its step does.
  assertEquals(check["continue-on-error"], undefined);
  const last = job.steps!.at(-1)!;
  assertEquals(last.if, "${{ failure() }}");
  assertStringIncludes(last.run!, "::error::");
});

test("the parts of the publication's browser tests run each test file once", async () => {
  const { jobs } = await parsedWorkflow("compiled-row-publish.yml");
  const { strategy, steps } = jobs.test;
  assertEquals(strategy?.["fail-fast"], false);
  const parts = strategy?.matrix?.include as { files: string }[];
  assertEquals(parts.flatMap(({ files }) => files.split(/\s+/)).sort(), [
    "runtime/shell/test/row-assets.test.ts",
    "runtime/shell/test/row-entry.test.ts",
    "runtime/shell/test/row-host-browser.test.ts",
    "runtime/shell/test/row-shell-browser.test.ts",
  ]);
  const run = steps!.find((step) => step.run?.includes("deno test"))!.run!;
  assertStringIncludes(run, "${{ matrix.files }}");
});

test("a merge lets the publication in progress finish", async () => {
  const release = await parsedWorkflow("compiled-row-publish.yml");
  assertEquals(release.concurrency, {
    group: "compiled-row-publish-${{ github.ref }}",
    "cancel-in-progress": false,
  });
});

test("a publication that hangs ends and lets the next one start", async () => {
  // The next publication waits for this one, and GitHub's own bound on a job
  // is six hours.
  const contents = await workflow("compiled-row-publish.yml");
  const anchors = anchoredMinutes(contents);
  for (const bound of contents.matchAll(/^ +timeout-minutes: (.+)$/gm)) {
    assert(
      boundMinutes(anchors, bound[1]!) !== null,
      `timeout-minutes ${bound[1]} is not an anchored bound`,
    );
  }
  const { env, jobs } = await parsedWorkflow("compiled-row-publish.yml");
  assert(
    Number(env?.MIRROR_TIMEOUT_MINUTES) < Number(env?.INSTALL_TIMEOUT_MINUTES),
    "the step that downloads from the mirrors ends before it can change them",
  );
  const headroom = 10;
  let browserInstalls = 0;
  for (const [id, job] of Object.entries(jobs)) {
    const jobBound = job["timeout-minutes"];
    assert(typeof jobBound === "number", `${id}: job has no timeout-minutes`);
    assert(jobBound <= 60, `${id}: a bound of ${jobBound} minutes is too long`);
    for (const step of job.steps!) {
      const name = step.name ?? step.uses;
      const installs = step.run?.includes("playwright-core") ?? false;
      if (installs) browserInstalls++;
      const works = step.name !== undefined && phaseOf(step.name) === "work";
      if (!installs && !works) continue;
      const stepBound = step["timeout-minutes"];
      assert(
        typeof stepBound === "number",
        `${id}: "${name}" has no timeout-minutes`,
      );
      assert(
        jobBound - stepBound >= headroom,
        `${id}: "${name}" leaves under ${headroom} minutes to its job's bound`,
      );
    }
  }
  assertEquals(browserInstalls, 3, "the steps that install the browsers");
});

for (
  const [name, id, script] of [
    ["Topics", "topics-timing", "bench-topics-guard"],
    ["Topics web page", "topics-web-timing", "bench-topics-guard"],
    ["server", "server-timing", "bench-server-guard"],
    ["pattern", "pattern-timing", "bench-patterns-guard"],
    ["apps", "apps-timing", "bench-apps-guard"],
  ]
) {
  test(`the ${name} comparison runs without a passing version, and skips its upload only without a finding`, async () => {
    const { jobs } = await parsedWorkflow(id + ".yml");
    const job = jobs[id];
    // An empty value in an argument of its own is refused.
    const compare = job.steps!.find((step) => step.run?.includes(script));
    assertStringIncludes(compare!.run!, '--passed="$PASSED"');
    const look = job.steps!.find((step) => step.id === "slowdowns")!;
    assertEquals(look.if, "always()");
    assertStringIncludes(look.run!, '! -e "$RUNNER_TEMP/finding.json"');
    const upload = namedStep(job, "📤 Upload the slowdowns");
    const summary = namedStep(
      job,
      "📊 Add the slowdowns and their cause to the summary",
    );
    for (const step of [summary, upload]) {
      assertEquals(
        step.if,
        "always() && steps.slowdowns.outputs.none != 'true'",
      );
    }
    assertEquals(upload.with?.name, "benchmark-finding");
    assertEquals(upload.with?.["if-no-files-found"], "error");
  });
}

test("Watershed receives successful main publications", async () => {
  const release = await parsedWorkflow("compiled-row-publish.yml");
  const notify = await parsedWorkflow("notify-watershed.yml");
  assertEquals(notify.on.workflow_run, {
    workflows: [release.name],
    types: ["completed"],
    branches: ["main"],
  });
  const condition = notify.jobs.notify.if!;
  for (
    const guard of [
      "conclusion == 'success'",
      "head_branch == 'main'",
      "head_repository.full_name == github.repository",
      "path == '.github/workflows/compiled-row-publish.yml'",
    ]
  ) assertStringIncludes(condition, "github.event.workflow_run." + guard);
});

test("the Topics engine is timed on the machine that the charted report describes", async () => {
  const { jobs } = await parsedWorkflow("benchmarks.yml");
  const steps = jobs.benchmarks.steps!;
  const measurement = steps.findIndex((step) =>
    step.run?.includes("--test topics-figures -- --measure")
  );
  assertStringIncludes(
    steps[measurement].run!,
    "cargo test --release --locked",
  );
  // Without a condition, a failed measurement uploads and charts nothing.
  const [upload, report] = steps.slice(measurement + 1);
  assertEquals([upload.if, report.if], [undefined, undefined]);
  assertEquals(upload.with?.name, "compiled-row-bench-results");
  assertStringIncludes(
    report.run!,
    'add-topics-engine-benchmarks.ts \\\n  "$RUNNER_TEMP/topics-figures.jsonl" ' +
      "bench-results/results.json",
  );
  assertEquals(upload.with?.path, "${{ runner.temp }}/topics-figures.jsonl");
  const deno = steps.find((step) => step.run?.includes("deno bench"))!;
  assert(
    !/runtime\/(runner|piece|memory)\/|base\/data-model\//.test(deno.run!),
  );
});

test("the FUSE on Linux workflow runs its tests and records none of them", async () => {
  // Its tests are units of `workspace-unit`, which records them when CI runs
  // them.
  const fuse = withoutComments(await workflow("fuse-linux.yml"));
  const relay = withoutComments(await workflow("test-records-relay.yml"));
  for (const recording of ["CF_TEST_RECORDS_DIR", "run-recorded"]) {
    assert(!fuse.includes(recording), `the workflow uses ${recording}`);
  }
  assert(!relay.includes("FUSE on Linux"), "the relay follows the workflow");

  const script = fuse.match(/^ +run: (\S+)/m)?.[1];
  assert(script, "the workflow runs no script");
  const root = new URL("../", import.meta.url);
  const { mode } = await Deno.stat(new URL(script, root));
  assert(mode !== null && (mode & 0o111) !== 0, `${script} is not executable`);

  // A path the filter names that is gone filters nothing.
  const paths = [...fuse.matchAll(/^ +- "(runtime\/.+)"$/gm)];
  assert(paths.length > 0, "the workflow filters on no path of the bindings");
  for (const [, path] of paths) {
    const matches = await Array.fromAsync(expandGlob(path, {
      root: fromFileUrl(root),
    }));
    assert(matches.length > 0, `nothing matches ${path}`);
  }
});

test("One commit publishes one set of release artifacts", async () => {
  // A release artifact is named after the commit it was built from, and the
  // deploy hands the bastion a commit rather than a build. So a commit has one
  // tarball and one checksum for that tarball, and they stay as they were
  // published. Two builds of one commit do not produce the same tarball: the
  // binaries are compiled again, and `tar` records modification times. Publish
  // a second build over a first and a reader can come away holding one build's
  // tarball beside the other build's checksum, which is what the deploy's
  // `sha256sum -c` reports as a failure. docs/development/deploying.md covers
  // the invariant.

  const contents = await workflow("deno.yml");

  // Main can receive the same head commit twice, which starts two runs of that
  // commit. Grouping a push by the commit makes the second run wait for the
  // first, so the two builds never publish at once. Grouping it by anything
  // that differs between runs of one commit, `github.run_id` among them, puts
  // them in separate groups and lets them overlap.
  assertStringIncludes(
    contents,
    "\nconcurrency:\n" +
      "  group: ${{ github.workflow }}-" +
      "${{ github.event.pull_request.number || github.sha }}\n" +
      "  cancel-in-progress: ${{ github.event_name == 'pull_request' }}\n",
  );
});

test("a commit keeps the release files that its first build published", async () => {
  // The step's script runs against a stand-in `gsutil` whose bucket is a
  // folder. As with the real login, a copy into the bucket cannot replace an
  // object.
  const jobs = (parseYaml(await workflow("deno.yml")) as {
    jobs: Record<string, { steps: { name?: string; run?: string }[] }>;
  }).jobs;
  const step = jobs["attest-binaries"].steps.find((step) =>
    step.name === "📤 Upload artifacts to Google Cloud Storage"
  );
  const script = step?.run;
  assert(script !== undefined, "the publish step's script not found");

  const gsutil = `
root="$PWD/bucket"
case "$1" in
  -q) test -f "$root/\${3##*/}" ;;
  cp)
    case "$2" in
      gs://*) cp "$root/\${2##*/}" "$3" ;;
      *)
        [ "\${2##*/}" != "$FAIL_COPY" ] || exit 1
        [ ! -e "$root/\${2##*/}" ] || { echo "403 replacing $2" >&2; exit 1; }
        cp "$2" "$root/"
        ;;
    esac
    ;;
  *) exit 64 ;;
esac`;
  const sha256sum = `echo "digest-of-$(cat "$1")  $1"`;
  const publish = async (
    published: Record<string, string>,
    env: Record<string, string> = {},
  ) => {
    const lines = [
      "mkdir bucket release",
      ...Object.entries(published).map(([name, text]) =>
        `echo '${text}' > 'bucket/${name}'`
      ),
      "echo second > release/labs-x.tar.gz",
      "echo digest-of-second > release/labs-x.hash.txt",
      "echo second > release/labs-x.lcov",
      `trap 'for f in bucket/*; do echo "\${f#bucket/}=$(cut -d" " -f1 "$f")"; done > "$GITHUB_OUTPUT"' EXIT`,
      script,
    ];
    const run = await runStep(lines.join("\n"), { FAIL_COPY: "", ...env }, {
      gsutil,
      sha256sum,
    });
    return {
      run,
      bucket: Object.fromEntries(
        run.output.trim().split("\n").map((line) => line.split("=")),
      ),
    };
  };
  const [tarball, checksum, lcov] = [
    "labs-x.tar.gz",
    "labs-x.hash.txt",
    "labs-x.lcov",
  ];

  const fresh = await publish({});
  assertStepCode(fresh.run, 0, "a first build publishes");
  assertEquals(fresh.bucket, {
    [tarball]: "second",
    [checksum]: "digest-of-second",
    [lcov]: "second",
  });

  const first = {
    [tarball]: "first",
    [checksum]: "digest-of-first",
    [lcov]: "first",
  };
  const repeated = await publish(first);
  assertStepCode(repeated.run, 0, "a later build passes");
  assertEquals(repeated.bucket, first);

  // A build that stops between the two copies leaves the tarball alone, and
  // the next build adds that tarball's checksum.
  const stopped = await publish({}, { FAIL_COPY: checksum });
  assertStepFailed(stopped.run, "a failed copy fails the step");
  assertEquals(stopped.bucket, { [tarball]: "second" });
  const completed = await publish({ [tarball]: "first" });
  assertStepCode(completed.run, 0, "a later build completes the pair");
  assertEquals(completed.bucket, {
    [tarball]: "first",
    [checksum]: "digest-of-first",
    [lcov]: "second",
  });

  const orphan = { [checksum]: "digest-of-first" };
  const refused = await publish(orphan);
  assertStepFailed(refused.run, "a checksum without its tarball is refused");
  assertEquals(refused.bucket, orphan);
});

test("no workflow signs in to Google Cloud with a stored key", async () => {
  for await (
    const { path } of expandGlob("*.yml", {
      root: resolve(
        fromFileUrl(new URL("../.github/workflows", import.meta.url)),
      ),
    })
  ) {
    const contents = await Deno.readTextFile(path);
    assert(
      !/credentials_json|GCP_SA_KEY/.test(contents),
      `${path} uses a stored Google Cloud key`,
    );
  }
});

test("a release subject whose attestation does not verify fails the job", async () => {
  // The verification step's script runs here against a stand-in `gh` that
  // lists the subjects it is asked about and fails on the one named by
  // FAIL_SUBJECT, and a stand-in `jq` that prints what it reads.
  const job = jobBlock(await workflow("deno.yml"), "attest-binaries");
  const step = stepBlock(job, "🔎 Verify binary attestations");
  // A step with no `shell` is run by GitHub as `bash -e {0}`.
  assert(!/^ {8}shell:/m.test(step), "the step names its own shell");
  const run = step.indexOf("\n        run: |\n");
  assert(run >= 0, "the step's script not found");
  const script = step.slice(run + "\n        run: |\n".length)
    .split("\n").map((line) => line.slice(10)).join("\n")
    .replaceAll(/\$\{\{.*?\}\}/g, "x");
  // Each subject is attested under a name ending in the file name it is
  // verified by.
  const baseName = (path: string) =>
    path.replaceAll(/\$\{\{.*?\}\}/g, "x").split("/").at(-1);
  const attested = [...job.matchAll(/^ {10}subject-name: (.+)$/gm)]
    .map((match) => baseName(match[1])).sort();

  const subjectsFile = await Deno.makeTempFile();
  try {
    const verify = async (failing: string) => {
      await Deno.writeTextFile(subjectsFile, "");
      const run = await runStep(
        script,
        { FAIL_SUBJECT: failing, SUBJECTS: subjectsFile },
        {
          gh: 'echo "$3" >> "$SUBJECTS"\n' +
            '[ "$3" = "$FAIL_SUBJECT" ] && { echo "no attestation" >&2; exit 1; }\n' +
            "echo '{\"verified\":true}'",
          jq: "exec cat",
        },
      );
      const subjects = (await Deno.readTextFile(subjectsFile)).split("\n")
        .filter(Boolean);
      return { ...run, subjects };
    };

    const passing = await verify("");
    assertStepCode(passing, 0, "verifying every subject fails");
    assertEquals(
      passing.subjects.map(baseName).sort(),
      attested,
      withStderr("the verified subjects", passing),
    );
    assertEquals(
      passing.stdout.match(
        /^::group::.*\n\{"verified":true\}\n::endgroup::$/gm,
      )?.length,
      attested.length,
      "each subject's details are not printed inside a log group",
    );
    for (const subject of passing.subjects) {
      assertStepFailed(
        await verify(subject),
        `a failed verification of ${subject} passes the step`,
      );
    }
  } finally {
    await Deno.remove(subjectsFile);
  }
});

test("Deploy steps call the bastion wrapper the way it accepts", async () => {
  // The bastion's /opt/cf/deploy.sh takes an environment name and a
  // 40-character commit SHA, and nothing else. Hand it a third argument, an
  // environment it does not know, or a revision that is not a full SHA, and it
  // prints its usage and exits 1, failing the deploy job. That script belongs
  // to the infra repository, so nothing else here sees it and the call sites
  // are checked instead. docs/development/deploying.md covers the seam.

  const environments = ["estuary"];
  // The revision has to expand to a full SHA, which is a property of what the
  // expression reads rather than of the expression itself. `github.ref_name`
  // would look just as much like a revision here and fail on the bastion, so
  // the expressions whose value is a full SHA are named.
  const revisions = ["${{ github.sha }}", "${{ steps.resolve.outputs.sha }}"];
  const ssh = 'ssh -F "$RUNNER_TEMP/bastion/config" bastion ';

  const callers: string[] = [];
  for (const name of await workflowNames()) {
    const contents = withoutComments(await workflow(name));
    const mentions = [...contents.matchAll(/\/opt\/cf\/deploy\.sh/g)].length;
    if (mentions === 0) continue;
    callers.push(name);

    // Invocations are the steps whose whole `run:` is one call through the
    // bastion's SSH configuration. Counting the mentions of the script
    // separately catches a call site written some other way, which would
    // otherwise go unchecked.
    const invocations = Object.values((await parsedWorkflow(name)).jobs)
      .flatMap((job) => job.steps ?? [])
      .flatMap(({ run, env = {} }) =>
        run?.startsWith(`${ssh}/opt/cf/deploy.sh `) ? [{ run, env }] : []
      );
    assertEquals(
      invocations.length,
      mentions,
      `${name}: every deploy.sh call belongs on a single run: line`,
    );

    for (const { run, env } of invocations) {
      const words = commandWords(run.slice(ssh.length));
      // Each argument is a variable the step's env sets, quoted for the
      // bastion's shell, so the expression it reads is what is checked.
      const args = words.slice(1).map((word) => {
        const name = word.match(/^"\$\{([A-Z_]+)@Q\}"$/)?.[1];
        return name === undefined ? word : env[name] ?? word;
      });
      assertEquals(args.length, 2, `${name}: wrong arity in \`${run}\``);
      assert(
        args[0].startsWith("${{") || environments.includes(args[0]),
        `${name}: unknown environment in \`${run}\``,
      );
      assert(
        revisions.includes(args[1]),
        `${name}: \`${args[1]}\` is not known to be a full SHA, in ` +
          `\`${run}\``,
      );
    }
  }

  // Rapids uses its candidate receiver; this wrapper deploys production.
  assertEquals(callers, ["deploy-production.yml"]);
});

test("the relay decides without a credential, and only the job it lets run holds one", async () => {
  // The first job holds no credential and reads nothing but the trusted
  // event payload and the run's artifact listing; the job that may mint
  // the store's credential runs only for a run that decision says ships.
  const relay = await parsedWorkflow("test-records-relay.yml");
  assertEquals(
    Object.values(relay.jobs).filter((job) =>
      job.permissions?.["id-token"] === "write"
    ),
    [relay.jobs.relay],
  );
  assertEquals(relay.jobs.relay.if, "needs.decide.outputs.ships == 'true'");
  assertEquals(needsOf(relay.jobs.relay), ["decide"]);
  const decided = namedStep(
    relay.jobs.decide,
    "🔎 Decide whether the run ships",
  );
  assertEquals(decided.uses, "./.github/actions/test-records-relay-decide");
  const relayed = namedStep(
    relay.jobs.relay,
    "📤 Relay the run's test records",
  );
  assertEquals(relayed.uses, "./.github/actions/test-records-relay");
  for (const output of ["run-id", "attempt", "lone"]) {
    assertEquals(
      relay.jobs.decide.outputs?.[output],
      `\${{ steps.decide.outputs.${output} }}`,
    );
    assertEquals(
      relayed.with?.[output],
      `\${{ needs.decide.outputs.${output} }}`,
    );
  }

  // The decision asks for nothing that reaches the network.
  const decide = await parsedAction("test-records-relay-decide");
  const decision = namedStep(decide, "🔎 Decide whether the run ships").run!;
  assertStringIncludes(decision, "records-relay --decide");
  assertEquals(decision.match(/--allow-net\S*/g), null);
});

test("a dispatched relay ships the attempt its decision read, not the run's latest", async () => {
  // A dispatch that names no attempt decides on the run's latest, and a
  // rerun can start a later one before the relay job runs. So the decision
  // passes on the attempt it read (`records-relay --decide` prints it), and
  // the relay asks for that attempt's description rather than the run's,
  // and only for a dispatch, whose event payload names no run.
  const decide = await parsedAction("test-records-relay-decide");
  assertEquals(decide.outputs?.attempt, "${{ steps.decide.outputs.attempt }}");
  const resolve = namedStep(decide, "🔍 Resolve the run to ship").run!;
  const fetching = namedStep(
    await parsedAction("test-records-relay"),
    "🔍 Fetch the dispatched run",
  );
  assertEquals(fetching.if, "github.event_name == 'workflow_dispatch'");
  const asked = async (
    run: string,
    env: Record<string, string>,
  ): Promise<{ run: StepRun; paths: string }> => {
    const temp = await Deno.makeTempDir({ prefix: "relay-attempt-" });
    try {
      const done = await runStep(run, {
        GITHUB_REPOSITORY: "commonfabric/bakery",
        RUNNER_TEMP: temp,
        ...env,
      }, { gh: `echo "$2" >> "${temp}/asked"; echo '{}'` });
      return { run: done, paths: await Deno.readTextFile(`${temp}/asked`) };
    } finally {
      await Deno.remove(temp, { recursive: true });
    }
  };
  const runPath = "repos/commonfabric/bakery/actions/runs/42";

  for (const attempt of ["", "2"]) {
    const resolved = await asked(resolve, {
      DISPATCH_RUN_ID: "42",
      DISPATCH_ATTEMPT: attempt,
    });
    assertStepCode(resolved.run, 0, "the resolve step failed");
    assertEquals(
      resolved.paths.split("\n")[0],
      attempt === "" ? runPath : `${runPath}/attempts/2`,
    );
  }

  const fetched = await asked(fetching.run!, { RUN_ID: "42", ATTEMPT: "3" });
  assertStepCode(fetched.run, 0, "the fetch step failed");
  assertEquals(fetched.paths, `${runPath}/attempts/3\n`);

  // The relay reads that description in place of the payload only then.
  const ship = namedStep(
    await parsedAction("test-records-relay"),
    "📤 Ship records to the store",
  ).run!;
  for (
    const [event, json] of [["workflow_dispatch", true], [
      "workflow_run",
      false,
    ]] as const
  ) {
    const shipped = await runStep(ship, {
      EVENT: event,
      RUNNER_TEMP: "/tmp/r",
      DISPATCHER: "tasks/ci.ts",
    }, { deno: 'printf "%s\\n" "$@"' });
    assertStepCode(shipped, 0, `a ${event} relay failed`);
    assertEquals(
      shipped.stdout.includes("--run-json\n/tmp/r/test-records-run.json\n"),
      json,
      shipped.stdout,
    );
  }
});

test("the relay downloads every test-records artifact into a directory named after it", async () => {
  // The download action puts each of several artifacts in a directory named
  // after it, and a lone artifact's files in the path it is given. The relay
  // ships one directory per artifact under the directory's name, so a lone
  // artifact is given a path ending in its own name, which the decision
  // names (`decideRun()` in base/ci/src/test-records-relay.ts) from the
  // listing the resolve step writes.
  const relay = await parsedAction("test-records-relay");
  const download = namedStep(relay, "📥 Download test-records artifacts");
  assertEquals(download.with?.pattern, "test-records-*");
  assertEquals(
    download.with?.path,
    "${{ runner.temp }}/test-records-artifacts/${{ inputs.lone }}",
  );
  assertEquals(download.with?.["merge-multiple"], false);

  const resolve = namedStep(
    await parsedAction("test-records-relay-decide"),
    "🔍 Resolve the run to ship",
  ).run!;
  const resolved = async (gh: string) => {
    const temp = await Deno.makeTempDir({ prefix: "relay-resolve-" });
    try {
      const run = await runStep(resolve, {
        DISPATCH_RUN_ID: "",
        EVENT_RUN_ID: "42",
        RUNNER_TEMP: temp,
        GITHUB_EVENT_PATH: "/event.json",
      }, { gh });
      const listing = await Deno.readTextFile(
        `${temp}/test-records-artifacts.txt`,
      ).catch(() => undefined);
      return { run, listing };
    } finally {
      await Deno.remove(temp, { recursive: true });
    }
  };
  const listed = await resolved(
    "printf 'test-records-tests-1-a1\\nlane-coverage-tests-1\\n'",
  );
  assertStepCode(listed.run, 0, "the resolve step failed");
  assertEquals(listed.run.output, "payload=/event.json\nid=42\n");
  assertEquals(
    listed.listing,
    "test-records-tests-1-a1\nlane-coverage-tests-1\n",
  );

  // A listing that fails is not a run with no artifacts.
  const unlisted = await resolved("exit 1");
  assertStepFailed(unlisted.run, "the resolve step passed a failed listing");
});

test("every test-records artifact name is store-safe and unique", async () => {
  // The relay derives each store object's name from the artifact's name
  // through objectNameSlug, which collapses characters unsafe in object
  // names. Two artifacts in one run whose names differ only by collapsed
  // characters would produce one object name, and the second would be
  // mistaken for an idempotent re-ship and silently lost. Holding every
  // literal to the already-safe alphabet makes the slug the identity on
  // these names, so distinct names stay distinct in the store. Uniqueness
  // matters per workflow: object names carry the run id, so two different
  // workflows can reuse a name.

  let shipSteps = 0;
  for (const name of await workflowNames()) {
    const contents = withoutComments(await workflow(name));
    const artifacts: string[] = [];
    const chunks = contents.split("uses: ./.github/actions/test-records-ship");
    for (const chunk of chunks.slice(1)) {
      shipSteps++;
      const artifact = chunk.match(/^\s*artifact: (.+)$/m);
      assert(artifact, `${name}: a ship step with no artifact input`);
      artifacts.push(artifact[1].trim());
    }
    for (const artifact of artifacts) {
      const literal = artifact.replaceAll(/\$\{\{[^}]*\}\}/g, "");
      assert(
        /^[A-Za-z0-9._-]*$/.test(literal),
        `${name}: artifact name \`${artifact}\` has characters the store ` +
          "slug would collapse",
      );
    }
    assertEquals(
      new Set(artifacts).size,
      artifacts.length,
      `${name}: duplicate test-records artifact names`,
    );
  }
  // The count pins the search itself: zero found steps would mean the
  // extraction broke, not that the repository stopped shipping records. The
  // lanes' step is written once, and Status ships the run's coverage.
  assert(shipSteps >= 2, `only ${shipSteps} ship steps found`);
});

test("test-records-ship forwards its optional variant input", async () => {
  const action = await Deno.readTextFile(
    new URL(
      "../.github/actions/test-records-ship/action.yml",
      import.meta.url,
    ),
  );
  assertStringIncludes(action, "  variant:\n");
  assertStringIncludes(action, "SHIP_VARIANT: ${{ inputs.variant }}");
  assertStringIncludes(
    action,
    'RESOLVED_VARIANT="${SHIP_VARIANT:-${CF_TEST_RECORDS_VARIANT:-}}"',
  );
  assertStringIncludes(action, 'args+=(--variant "$RESOLVED_VARIANT")');
});

interface TomorrowJob {
  name?: string;
  if?: string;
  environment?: string;
  uses?: string;
  with?: Record<string, string>;
  secrets?: unknown;
  permissions?: Record<string, string>;
  outputs?: Record<string, string>;
  steps?: { id?: string; run?: string }[];
}

interface TomorrowWorkflow {
  name: string;
  on: Record<string, unknown>;
  env?: Record<string, string>;
  concurrency?: { group: string; "cancel-in-progress": boolean };
  jobs: Record<string, TomorrowJob>;
}

/**
 * The value of the expression `expression` given `github`, read as
 * JavaScript, which agrees with Actions on the comparisons, `&&`, and `||`
 * these workflows use.
 */
function evaluate(expression: string, github: unknown): unknown {
  return new Function("github", `return (${expression});`)(github);
}

test("the run in tomorrow's order runs once a seed, at a green head", async () => {
  const ci = parseYaml(await workflow("deno.yml")) as TomorrowWorkflow;
  const tomorrow = parseYaml(
    await workflow("test-order-tomorrow.yml"),
  ) as TomorrowWorkflow;

  // It starts each time CI finishes on main, and once a day early on a Pacific
  // day.
  assertEquals(tomorrow.on.workflow_run, {
    workflows: [ci.name],
    types: ["completed"],
    branches: ["main"],
  });
  assertEquals(tomorrow.on.schedule, [{ cron: "17 11 * * *" }]);
  assertEquals(Object.keys(tomorrow.on).sort(), [
    "schedule",
    "workflow_dispatch",
    "workflow_run",
  ]);

  // A run that CI failing or a pull request's CI started skips every job. The
  // runs that CI passing on main or the schedule started wait for one another,
  // and the others wait for nothing. Actions reads a property of a missing object as
  // null, where JavaScript throws, so an event other than `workflow_run`
  // carries an empty `workflow_run`.
  const context = (
    event_name: string,
    workflow_run: { event?: string; conclusion?: string } = {},
  ) => ({
    event_name,
    workflow: tomorrow.name,
    run_id: 7,
    event: { workflow_run },
  });
  const passed = context("workflow_run", {
    event: "push",
    conclusion: "success",
  });
  const failed = context("workflow_run", {
    event: "push",
    conclusion: "failure",
  });
  const proposed = context("workflow_run", {
    event: "pull_request",
    conclusion: "success",
  });
  const scheduled = context("schedule");
  const dispatched = context("workflow_dispatch");
  const seed = tomorrow.jobs.seed;
  for (const github of [passed, scheduled, dispatched]) {
    assertEquals(evaluate(seed.if!, github), true, github.event_name);
  }
  for (const github of [failed, proposed]) {
    assertEquals(evaluate(seed.if!, github), false, github.event_name);
  }
  const group = (github: unknown) =>
    tomorrow.concurrency!.group.replaceAll(
      /\$\{\{(.*?)\}\}/g,
      (_, expression: string) => String(evaluate(expression, github)),
    );
  assertEquals(group(passed), `${tomorrow.name}-deciding`);
  assertEquals(group(scheduled), `${tomorrow.name}-deciding`);
  assertEquals(group(failed), `${tomorrow.name}-7`);
  assertEquals(group(proposed), `${tomorrow.name}-7`);
  assertEquals(group(dispatched), `${tomorrow.name}-7`);
  assertEquals(tomorrow.concurrency!["cancel-in-progress"], false);

  // The `test-order-tomorrow` tool decides whether the suites run, and finds
  // the runs of a seed by the name of their jobs. A run dispatched by hand
  // runs them without asking.
  assertEquals(seed.permissions?.actions, "read");
  assertEquals(seed.outputs?.run, "${{ steps.decide.outputs.run }}");
  const decide = seed.steps?.find((step) => step.id === "decide")?.run;
  assert(decide !== undefined, "no step decides whether the suites run");
  const echo = (answer: string) => `printf '%s\\n' "$@" >&2\necho ${answer}`;
  const script =
    "run\n--unstable-lazy-dynamic-imports\n--allow-read=base,tasks\n" +
    "--allow-env\n--allow-net=api.github.com\ntasks/ci.ts\n" +
    "test-order-tomorrow\n";
  for (const event of ["workflow_run", "schedule"]) {
    const asked = await runStep(decide, { EVENT: event, SEED: "20261029" }, {
      deno: echo("false"),
    });
    assertStepCode(asked, 0, `a ${event} run's decision fails`);
    assertEquals(asked.output, "run=false\n");
    assertEquals(asked.stderr, `${script}20261029\n`);
  }
  const forced = await runStep(decide, {
    EVENT: "workflow_dispatch",
    SEED: "20261029",
  }, { deno: echo("false") });
  assertStepCode(forced, 0, "a dispatched run's decision fails");
  assertEquals(forced.output, "run=true\n");
  assertEquals(forced.stderr, "");
  assertEquals(tomorrow.jobs.ci.if, "needs.seed.outputs.run == 'true'");
  assertEquals(
    tomorrow.jobs.ci.name,
    `${ORDER_JOB_NAME} (\${{ needs.seed.outputs.seed }})`,
  );
});

test("the run in tomorrow's order runs the CI suites and ships nothing", async () => {
  const ciText = await workflow("deno.yml");
  const ci = parseYaml(ciText) as TomorrowWorkflow;
  const tomorrow = parseYaml(
    await workflow("test-order-tomorrow.yml"),
  ) as TomorrowWorkflow;
  const relay = withoutComments(await workflow("test-records-relay.yml"));

  // The workflow works out the next Pacific day's seed and hands it to the CI
  // workflow, which puts it where every test runner reads it.
  assert(
    tomorrow.jobs.seed.steps?.some((step) =>
      step.run?.includes("deno task -q test-seed --tomorrow")
    ),
    "no step asks for the next day's seed",
  );
  const call = tomorrow.jobs.ci;
  assertEquals(call.uses, "./.github/workflows/deno.yml");
  assertEquals(call.with, { "shuffle-seed": "${{ needs.seed.outputs.seed }}" });
  assertEquals(ci.env?.CF_TEST_SHUFFLE_SEED, "${{ inputs.shuffle-seed }}");

  // GitHub refuses to start the run when a called job asks for a permission
  // the call does not grant, whether or not the job would run. The call hands
  // on no secrets, so the only jobs that name one run for a push alone.
  const asked = new Map<string, string>();
  for (const job of Object.values(ci.jobs)) {
    for (const [scope, level] of Object.entries(job.permissions ?? {})) {
      if (asked.get(scope) !== "write") asked.set(scope, level);
    }
  }
  assertEquals(call.permissions, Object.fromEntries(asked));
  assertEquals(call.secrets, undefined);

  // A called run takes its caller's event and ref, and the ref of every run of
  // this workflow is main. So a job that holds a deployment environment or a
  // secret runs only for a push to main, and a guard on the branch alone would
  // let this workflow's run attest and deploy. The gates on coverage and topology
  // judge the commit, which the commit's own run already does.
  const shipping = jobIds(ciText).filter((id) =>
    ci.jobs[id].environment !== undefined ||
    /secrets\.(?!GITHUB_TOKEN\b)/.test(jobBlock(ciText, id))
  );
  assertEquals(shipping.sort(), [
    "attest-binaries",
  ]);
  for (const id of shipping) {
    assertEquals(
      ci.jobs[id].if,
      "github.event_name == 'push' && github.ref == 'refs/heads/main'",
      `${id} can run in a called run`,
    );
  }
  assertEquals(
    ci.jobs.status.if,
    "!cancelled() && (github.event_name == 'pull_request' || " +
      "github.event_name == 'push')",
    "status can run in a called run",
  );
  // A called run is not a pull request, so it runs every test: the plan's
  // count says `--full` for any event but a pull request or a push, which
  // the test of that step holds.

  // The relay follows a workflow by its own name, and a called run belongs to
  // its caller, so the relay names this workflow as well as the CI workflow
  // for the records of both to ship.
  const followed = workflowTriggers(relay);
  assertStringIncludes(followed, `"${ci.name}"`);
  assertStringIncludes(followed, `"${tomorrow.name}"`);
});
