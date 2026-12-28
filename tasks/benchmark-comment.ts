/**
 * Reports the slowdowns that a nightly benchmark comparison found.
 *
 *     deno run --allow-env --allow-read tasks/benchmark-comment.ts text finding.json
 *     deno run -A tasks/benchmark-comment.ts comment RUN
 *
 * `text` prints the slowdowns as Markdown, for the summary of the comparison's
 * own run. It lists every commit that can be the cause.
 *
 * `comment` reads the finding that the workflow run `RUN` uploaded. When the
 * search for a slowdown's cause ended at one commit, it comments on the pull
 * request that merged as that commit. When several commits remain, it comments
 * nowhere, because all but one of them are innocent. A pull request gets one
 * comment for each benchmark, which lists all of its slowdowns. A later run that
 * finds the same cause edits that comment, and GitHub notifies nobody of an edit.
 * On the third night in a row it also posts a reminder, so that GitHub notifies
 * the author once more. Later nights edit the reminder too.
 *
 * `comment` needs `GITHUB_TOKEN`, with permission to read the repository's
 * Actions and to write to its pull requests, and `GITHUB_REPOSITORY`.
 */

import { join } from "@std/path";
import { z } from "zod";

import {
  downloadAndExtractArtifact,
  fetchArtifactsForRun,
  fetchIssueComments,
  githubGet,
  githubPatch,
  githubPost,
  type IssueComment,
  WORKFLOW_AUTHOR,
} from "@commonfabric/ci/github";
import { maxOf } from "@commonfabric/collections/math";

const REPOSITORY = "https://github.com/commonfabric/labs";

const GUIDE = `${REPOSITORY}/blob/main/docs/development/BENCHMARKS.md` +
  "#when-the-nightly-comparison-comments-on-a-pull-request";

/** The artifact that a comparison uploads, and the file in it. */
const ARTIFACT = "benchmark-finding";
const FILE = "finding.json";

/** The number of nights in a row after which a reminder is posted. */
const REMINDER_NIGHTS = 3;

const commit = z.string().regex(/^[0-9a-f]{40}$/);

const measureSchema = z.object({
  name: z.string(),
  unit: z.string(),
  before: z.number().positive(),
  after: z.number().min(0),
  limitPercent: z.number(),
});

const causeSchema = z.object({
  /** The newest commit known to be fast enough. */
  after: commit,

  /** The commits that can be the cause, oldest first. */
  commits: z.array(
    z.object({ sha: commit, author: z.string(), title: z.string() }),
  ).min(1),

  /** Why the cause is not known to be one commit, if it is not. */
  unresolved: z.string().optional(),
});

/**
 * What `finding()` in `runtime/client/scripts/bench-guard.ts` writes when an
 * action exceeds a limit.
 */
export const findingSchema = z.object({
  /** The benchmark's name, which the hidden mark of a comment holds. */
  benchmark: z.string().regex(/^[A-Za-z0-9 ]+$/),
  accepted: commit,
  tested: commit,
  run: z.string().url(),
  slowdowns: z.array(z.object({
    action: z.string(),
    measures: z.array(measureSchema).min(1),
    cause: causeSchema.optional(),
  })).min(1),
});

/** The result of a comparison in which at least one action got slower. */
export type Finding = z.infer<typeof findingSchema>;
type Slowdown = Finding["slowdowns"][number];
type Measure = z.infer<typeof measureSchema>;

/** The requests to GitHub that commenting needs. */
export interface PullRequests {
  /** The number of the pull request that merged as `sha`, if there is one. */
  mergedAs(sha: string): Promise<number | undefined>;

  comments(pull: number): Promise<IssueComment[]>;
  post(pull: number, body: string): Promise<unknown>;
  edit(comment: number, body: string): Promise<unknown>;
}

/** Writes a number with at most four significant digits, or as an integer. */
function amount(value: number) {
  return String(value >= 1000 ? Math.round(value) : +value.toPrecision(4));
}

/** Makes `text` literal in Markdown, and keeps it from naming a person. */
function literal(text: string) {
  return text.replace(/[\\`*_{}[\]<>()#|~!&@]/g, "\\$&");
}

function link(sha: string) {
  return `[${sha.slice(0, 12)}](${REPOSITORY}/commit/${sha})`;
}

function row(action: string, measure: Measure) {
  const { name, unit, before, after, limitPercent } = measure;
  const growth = (after - before) / before * 100;
  const change = `${growth < 0 ? "" : "+"}${growth.toFixed(1)}%`;
  return `| ${literal(action)} | ${literal(name)} ` +
    `| ${amount(before)} ${unit} | ${amount(after)} ${unit} ` +
    `| ${growth > limitPercent ? `**${change}**` : change} ` +
    `| ${limitPercent}% |`;
}

function table(slowdowns: Slowdown[]) {
  return [
    "| Action | Measure | Accepted version | Tested version | Change | Limit |",
    "| --- | --- | ---: | ---: | ---: | ---: |",
    ...slowdowns.flatMap(({ action, measures }) =>
      measures.map((measure) => row(action, measure))
    ),
  ].join("\n");
}

/** The commit that the search ended at, if it did not leave several. */
function culprit({ cause }: Slowdown) {
  return cause?.commits.length === 1 && cause.unresolved === undefined
    ? cause.commits[0].sha
    : undefined;
}

function causeText(cause: Slowdown["cause"]) {
  if (!cause) return "The run did not finish the search for the cause.";
  const { after, commits, unresolved } = cause;
  const last = commits[commits.length - 1].sha;
  return [
    commits.length === 1
      ? unresolved === undefined
        ? "The first slow version is this commit:"
        : `The cause can be this commit. ${literal(unresolved)}`
      : `The cause is one of the ${commits.length} commits in ` +
        `[${after.slice(0, 12)}...${last.slice(0, 12)}]` +
        `(${REPOSITORY}/compare/${after}...${last}). ` +
        literal(unresolved ?? ""),
    "",
    ...commits.map(({ sha, author, title }) =>
      `- ${link(sha)} ${literal(title)}, by ${literal(author)}`
    ),
  ].join("\n");
}

/** The slowdowns for the summary of the comparison's run. */
export function summaryOf({ benchmark, slowdowns }: Finding) {
  const groups = Map.groupBy(slowdowns, ({ cause }) => JSON.stringify(cause));
  return [
    `## ${benchmark}: slower than the accepted version`,
    ...[...groups.values()].flatMap((group) => [
      table(group),
      causeText(group[0].cause),
    ]),
  ].join("\n\n") + "\n";
}

/** The hidden first line by which a later run finds the comment to edit. */
export function markOf({ benchmark }: Pick<Finding, "benchmark">) {
  return `<!-- benchmark-slowdown: ${benchmark} -->`;
}

/** The hidden first line of the reminder. */
export function reminderMarkOf({ benchmark }: Pick<Finding, "benchmark">) {
  return `<!-- benchmark-slowdown-reminder: ${benchmark} -->`;
}

/** The nights in a row in which a comment's slowdown was found. */
interface Streak {
  nights: number;

  /** The date of the last of them, such as `2026-01-31`. */
  last: string;
}

/** The hidden second line of a comment, from which a later run counts on. */
function streakLine({ nights, last }: Streak) {
  return `<!-- nights in a row: ${nights}, last: ${last} -->`;
}

/** The streak after a run on the date `night`, given the comment so far. */
function streakOn(night: string, body = ""): Streak {
  const [, count, last] = body.split(/\r?\n/, 2)[1]?.match(
    /^<!-- nights in a row: (\d+), last: (\d{4}-\d\d-\d\d) -->$/,
  ) ?? [];
  if (!last) return { nights: 1, last: night };
  const nights = Number(count);
  const days = (Date.parse(night) - Date.parse(last)) / 86_400_000;
  // A second run on one date, or an old run started again, adds no night.
  if (days <= 0) return { nights, last };
  return { nights: days === 1 ? nights + 1 : 1, last: night };
}

/** The comment on the pull request that merged as `sha`. */
function commentOf(
  finding: Finding,
  sha: string,
  slowdowns: Slowdown[],
  streak: Streak,
) {
  const { benchmark, accepted, tested, run } = finding;
  return [
    markOf(finding) + "\n" + streakLine(streak),
    `**The nightly benchmark "${benchmark}" went over its limit with this pull request.**`,
    `The run timed \`main\` at ${link(tested)} beside the accepted version ` +
    `${
      link(accepted)
    } on one machine. The actions below were over their limit, ` +
    `and over it again when the comparison was repeated. The run then timed ` +
    `versions in between. The first slow one is ${link(sha)}, which is this ` +
    `pull request. It was timed again with the version before it, and added at ` +
    `least half of the slowdown.`,
    table(slowdowns),
    `Run: ${run}`,
    "What you can do:",
    [
      "- If the slowdown is not intended, repair it in a new pull request. " +
      "The nightly run passes again when the action is within its limit.",
      "- If the change is worth its cost, move the accepted version forward " +
      "in a pull request that states the timings before and after.",
      "- If this pull request is not the cause, say so here. Slowdowns are " +
      "measured from the accepted version, so smaller ones that merged " +
      "earlier can be part of the change.",
    ].join("\n"),
    `[The guide](${GUIDE}) says how to do each. A later run that finds this ` +
    "slowdown again edits this comment.",
  ].join("\n\n");
}

/** The reminder that the slowdown in the comment `first` is still there. */
function reminderOf(
  finding: Finding,
  { nights, last }: Streak,
  pull: number,
  first: number,
) {
  return [
    reminderMarkOf(finding),
    `**The slowdown of the nightly benchmark "${finding.benchmark}" is still ` +
    `there after ${nights} nights in a row.**`,
    `The last of these nights is ${last}. The latest timings, and what you ` +
    `can do, are in [the first comment]` +
    `(${REPOSITORY}/pull/${pull}#issuecomment-${first}).`,
    `Run: ${finding.run}`,
    "This is the only reminder. Later runs edit it.",
  ].join("\n\n");
}

/**
 * Comments on the pull request behind each slowdown whose cause is one commit.
 * `night` is the date on which the run started. `report` receives what was done
 * for each slowdown.
 */
export async function comment(
  pulls: PullRequests,
  finding: Finding,
  night: string,
  report: (message: string) => void,
) {
  for (const [sha, slowdowns] of Map.groupBy(finding.slowdowns, culprit)) {
    const actions = slowdowns.map(({ action }) => `"${action}"`).join(", ");
    if (sha === undefined) {
      report(`No single commit is known to have slowed ${actions}.`);
      continue;
    }
    const pull = await pulls.mergedAs(sha);
    if (pull === undefined) {
      report(`No pull request merged as ${sha}, which slowed ${actions}.`);
      continue;
    }
    const comments = await pulls.comments(pull);
    // Another author's comment can quote the mark.
    const find = (mark: string) =>
      comments.find((c) =>
        c.author === WORKFLOW_AUTHOR && c.body.startsWith(mark)
      );
    const known = find(markOf(finding));
    const streak = streakOn(night, known?.body);
    const body = commentOf(finding, sha, slowdowns, streak);
    if (known) await pulls.edit(known.id, body);
    else await pulls.post(pull, body);
    report(
      `${known ? "Edited the" : "Posted a"} comment on #${pull}, ` +
        `which slowed ${actions}.`,
    );
    if (!known || streak.nights < REMINDER_NIGHTS) continue;
    const text = reminderOf(finding, streak, pull, known.id);
    const reminder = find(reminderMarkOf(finding));
    if (reminder) await pulls.edit(reminder.id, text);
    else await pulls.post(pull, text);
    report(`${reminder ? "Edited the" : "Posted a"} reminder on #${pull}.`);
  }
}

/** The pull requests of the repository `repo`, such as `owner/name`. */
export function pullRequestsOf(repo: string): PullRequests {
  return {
    async mergedAs(sha) {
      const pulls = await githubGet<
        {
          number: number;
          merged_at: string | null;
          merge_commit_sha: string | null;
        }[]
      >(`/repos/${repo}/commits/${sha}/pulls`);
      return pulls.find((pull) =>
        pull.merged_at !== null && pull.merge_commit_sha === sha
      )?.number;
    },
    comments: (pull) => fetchIssueComments(repo, pull),
    post: (pull, body) =>
      githubPost(`/repos/${repo}/issues/${pull}/comments`, { body }),
    edit: (id, body) =>
      githubPatch(`/repos/${repo}/issues/comments/${id}`, { body }),
  };
}

async function read(file: string) {
  return findingSchema.parse(JSON.parse(await Deno.readTextFile(file)));
}

/** The finding that a run uploaded, if it uploaded one. */
async function findingOf(repo: string, run: number) {
  const ids = (await fetchArtifactsForRun(repo, run))
    .filter(({ name }) => name === ARTIFACT).map(({ id }) => id);
  if (!ids.length) return;
  // Each attempt of a run uploads an artifact of its own.
  const dir = await downloadAndExtractArtifact(repo, maxOf(ids), ARTIFACT);
  if (dir === null) throw new Error(`Could not download ${ARTIFACT}`);
  try {
    return await read(join(dir, FILE));
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

async function main([command, source, ...rest]: string[]) {
  if (command === "text" && source && !rest.length) {
    console.log(summaryOf(await read(source)));
    return;
  }
  if (command !== "comment" || !/^\d+$/.test(source ?? "") || rest.length) {
    throw new Error("usage: benchmark-comment.ts text FILE | comment RUN");
  }
  const repo = Deno.env.get("GITHUB_REPOSITORY");
  if (!repo) throw new Error("`GITHUB_REPOSITORY` is required.");
  const finding = await findingOf(repo, Number(source));
  if (!finding) {
    console.log(`Run ${source} uploaded no slowdowns.`);
    return;
  }
  const { created_at } = await githubGet<{ created_at: string }>(
    `/repos/${repo}/actions/runs/${source}`,
  );
  const night = created_at.slice(0, "2026-01-31".length);
  await comment(pullRequestsOf(repo), finding, night, console.log);
}

if (import.meta.main) await main(Deno.args);
