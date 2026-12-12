/**
 * Decides whether a run of a repository's tomorrow's-order workflow runs
 * the suites under the next Pacific day's seed. It does when the
 * repository's CI workflow (`OrderRepository.workflow`) passed on the
 * commit the run checks out, which is the head of the default branch, and
 * no other run of the asking workflow has run the suites under that seed
 * yet.
 *
 *   test-order-tomorrow SEED
 *
 * The commit is `GITHUB_SHA`, the run asking is `GITHUB_RUN_ID`, the asking
 * workflow is the file `GITHUB_WORKFLOW_REF` names, and the runs are those
 * of the repository hosting it (`hostRepository()`). It prints `true` or
 * `false` to standard output, and why to standard error.
 *
 * The workflow names the job calling the CI workflow `<job> (<seed>)`,
 * where the repository names `<job>` (`OrderRepository.job`), which is how
 * this finds the runs of a seed.
 */

import { githubGet, hostRepository, type WorkflowRun } from "./ci-check-lib.ts";

/**
 * The repository whose runs these are, the file under `.github/workflows/`
 * of its CI workflow, and the name its tomorrow's-order workflow gives the
 * job calling that workflow, before ` (<seed>)`.
 */
export interface OrderRepository {
  name: string;
  workflow: string;
  job: string;
}

/**
 * Where the runs this reads are: the repository hosting them, the
 * repository whose CI workflow and calling job they are, and the file under
 * `.github/workflows/` of the workflow asking.
 */
export interface Runs {
  host: string;
  repository: OrderRepository;
  order: string;
}

/**
 * How far back the runs that may have run a seed were created. A run
 * picks its seed on the Pacific day before that seed's, which is at most
 * 25 hours long, and it may have waited behind the run ahead of it for
 * as long as that run took.
 */
const LOOKBACK_MS = 48 * 60 * 60 * 1000;

export interface Job {
  name: string;
  conclusion: string | null;
}

export type Get = <T>(path: string) => Promise<T>;

/** Every entry under `key` of every page `path` lists. */
async function listed<T>(
  get: Get,
  path: string,
  params: Record<string, string>,
  key: string,
): Promise<T[]> {
  const all: T[] = [];
  const perPage = 100;
  for (let page = 1;; page++) {
    const query = new URLSearchParams({
      ...params,
      per_page: `${perPage}`,
      page: `${page}`,
    });
    const data = await get<Record<string, T[] | undefined>>(
      `${path}?${query}`,
    );
    const found = data[key];
    if (found === undefined) {
      throw new Error(`GitHub's answer to ${path} has no "${key}".`);
    }
    for (const entry of found) all.push(entry);
    if (found.length < perPage) return all;
  }
}

/** Whether a CI run, of those `where` holds, for a push of `commit` passed. */
export async function commitIsGreen(
  where: Runs,
  commit: string,
  get: Get = githubGet,
): Promise<boolean> {
  const runs = await listed<WorkflowRun>(
    get,
    `/repos/${where.host}/actions/workflows/${where.repository.workflow}/runs`,
    { event: "push", head_sha: commit },
    "workflow_runs",
  );
  return runs.some((run) => run.conclusion === "success");
}

/**
 * Whether a run of the asking workflow `where` names, other than `self`,
 * created after `since`, started the suites under `seed`, whatever came of
 * them. The jobs of the called CI workflow, listed under the calling
 * job's name and `/`, exist once the suites have started. A run that skipped
 * every job started nothing, so its jobs are not read.
 */
export async function seedHasRun(
  where: Runs,
  seed: number,
  self: number,
  since: Date,
  get: Get = githubGet,
): Promise<boolean> {
  const runs = await listed<WorkflowRun>(
    get,
    `/repos/${where.host}/actions/workflows/${where.order}/runs`,
    { created: `>=${since.toISOString()}` },
    "workflow_runs",
  );
  const prefix = `${where.repository.job} (${seed}) / `;
  for (const run of runs) {
    if (run.id === self || run.conclusion === "skipped") continue;
    const jobs = await listed<Job>(
      get,
      `/repos/${where.host}/actions/runs/${run.id}/jobs`,
      {},
      "jobs",
    );
    if (jobs.some((job) => job.name.startsWith(prefix))) return true;
  }
  return false;
}

/**
 * Whether the run `self` of the asking workflow `where` names runs, at
 * `now`, the suites at `commit` under `seed`, and why, in a line. A head CI
 * has not passed on leaves the seed to a later green head.
 */
export async function decide(
  where: Runs,
  seed: number,
  commit: string,
  self: number,
  now: Date,
  get: Get = githubGet,
): Promise<{ run: boolean; reason: string }> {
  if (!await commitIsGreen(where, commit, get)) {
    return {
      run: false,
      reason: `CI has not passed on the head of the default branch, ` +
        `${commit}; a later ` +
        `green head runs seed ${seed}.`,
    };
  }
  const since = new Date(now.getTime() - LOOKBACK_MS);
  if (await seedHasRun(where, seed, self, since, get)) {
    return { run: false, reason: `Another run has run seed ${seed}.` };
  }
  return { run: true, reason: `Running seed ${seed} at ${commit}.` };
}

/** The workflow file a `GITHUB_WORKFLOW_REF` names, or nothing. */
export function workflowFileOf(ref: string | undefined): string | undefined {
  return ref?.match(/\/\.github\/workflows\/([^/@]+)@/)?.[1];
}

/**
 * Runs the command line `args` for `repository`, reading `GITHUB_*` from
 * `env`, and returns the status to exit with. The decision goes to `print`
 * and why to `announce`.
 */
export async function main(
  args: readonly string[],
  repository: OrderRepository,
  env: (name: string) => string | undefined = Deno.env.get,
  now: Date = new Date(),
  get: Get = githubGet,
  print: (line: string) => void = console.log,
  announce: (line: string) => void = console.error,
): Promise<number> {
  const [seed, ...extra] = args;
  const commit = env("GITHUB_SHA");
  const self = env("GITHUB_RUN_ID") ?? "";
  const order = workflowFileOf(env("GITHUB_WORKFLOW_REF"));
  if (
    seed === undefined || extra.length > 0 || !/^\d+$/.test(seed) ||
    !commit || !/^\d+$/.test(self) || order === undefined
  ) {
    announce(
      "test-order-tomorrow takes a seed, and reads GITHUB_SHA, " +
        "GITHUB_RUN_ID and GITHUB_WORKFLOW_REF.",
    );
    return 2;
  }
  const { run, reason } = await decide(
    { host: hostRepository(repository.name, env), repository, order },
    Number(seed),
    commit,
    Number(self),
    now,
    get,
  );
  announce(reason);
  print(String(run));
  return 0;
}
