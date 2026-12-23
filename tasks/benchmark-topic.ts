/**
 * Files a Topic on a Topics board for each action that a benchmark comparison
 * found slower than the accepted version.
 *
 *     deno run -A tasks/benchmark-topic.ts text finding.json
 *     deno run -A tasks/benchmark-topic.ts post finding.json
 *
 * `text` prints the Topics as Markdown and connects to nothing. `post` files
 * them on the board that `TOPICS_BOARD` names, or on the team board, and signs
 * with the key that `deno task topics` uses. An action has one Topic for each
 * accepted version. While the action stays slow, `post` adds a comment only
 * when it has become slower again by more than its limit. Nights run on
 * different machines, so it compares how much slower than the accepted version
 * the action was, not its timings.
 *
 * Standard output never holds what was read from the board. Errors can, and
 * they go to standard error.
 *
 * `sample` in place of the file's name stands for a made-up finding, which
 * `post` refuses to file on the team board.
 */

import { z } from "zod";

import { maxOf } from "@commonfabric/collections/math";

import {
  type Board,
  boardFor,
  DEFAULT_TOPICS_BOARD,
  messageOf,
} from "./topics/board.ts";
import { CfFailure, Session } from "./topics/session.ts";
import type { Topic } from "./topics/topic.ts";
import { discussion, search } from "./topics/views.ts";
import { write, WriteFailure } from "./topics/write.ts";

const AUTHOR = "labs-benchmarks";

const REPOSITORY = "https://github.com/commonfabric/labs";

const commit = z.string().regex(/^[0-9a-f]{40}$/);

/**
 * One line of text, which cannot start a new Markdown block. The board trims
 * titles, so a title is found again only when its parts are trimmed too.
 */
const line = z.string().trim().min(1).max(200).regex(
  /^[^\p{Cc}\p{Bidi_Control}\u2028\u2029]+$/u,
);

/** Text from a commit, which can hold anything, made into one short line. */
const commitText = z.string().transform((text) => {
  const clean = [
    ...text.replace(/[\p{Cc}\p{Bidi_Control}\u2028\u2029]+/gu, " ").trim(),
  ];
  return clean.length > 200
    ? clean.slice(0, 199).join("") + "…"
    : clean.join("") || "(none)";
});

const measureSchema = z.object({
  /** What was measured, such as `time`. */
  name: z.string().regex(/^[a-z][a-z ]{0,40}$/),
  unit: z.string().regex(/^[A-Za-zµ]{1,10}$/),
  // Growth between these bounds prints without an exponent.
  before: z.number().min(0.001).max(1e15),
  after: z.number().min(0).max(1e15),
  /**
   * The growth, in percent, that the comparison allows. A Topic gives growth to
   * a tenth of a percent, which must stay well below the limit.
   */
  limitPercent: z.number().min(1),
});

const causeSchema = z.object({
  /** The newest commit known to be fast enough. */
  after: commit,
  /** The commits that can hold the cause, oldest first. */
  commits: z.array(
    z.object({ sha: commit, author: commitText, title: commitText }),
  ).min(1),
  /** Why the range could not be narrowed, when it could not. */
  unresolved: line.optional(),
});

function areUnique(values: string[]) {
  return new Set(values).size === values.length;
}

/** What a comparison writes when an action exceeds a limit. */
export const findingSchema = z.object({
  /** The benchmark's name, such as `Topics page`. */
  benchmark: line,
  accepted: commit,
  tested: commit,
  run: z.string().regex(
    /^https:\/\/github\.com\/commonfabric\/labs\/actions\/runs\/\d+$/,
  ),
  slowdowns: z.array(z.object({
    action: line,
    measures: z.array(measureSchema).refine(
      (measures) => measures.some(isOver),
      "No measure exceeds its limit",
    ).refine(
      (measures) => areUnique(measures.map((m) => m.name)),
      "Two measures have one name",
    ),
    cause: causeSchema.optional(),
  })).min(1).refine(
    (slowdowns) => areUnique(slowdowns.map((s) => s.action)),
    "Two slowdowns have one action",
  ),
});

/** The result of a comparison in which at least one action got slower. */
export type Finding = z.infer<typeof findingSchema>;
type Slowdown = Finding["slowdowns"][number];
type Measure = z.infer<typeof measureSchema>;

/** The board operations that filing needs. */
export interface TopicBoard {
  /** Returns the addresses and titles of the Topics that match `title`. */
  find(title: string): Promise<{ address: string; title: string }[]>;
  read(address: string): Promise<Pick<Topic, "body" | "comments">>;
  file(title: string, body: string): Promise<unknown>;
  comment(address: string, text: string): Promise<unknown>;
}

function growth({ before, after }: Measure) {
  return (after - before) / before * 100;
}

function isOver(measure: Measure) {
  return growth(measure) > measure.limitPercent;
}

/** Writes a number with at most four significant digits, or as an integer. */
function amount(value: number) {
  return String(value >= 1000 ? Math.round(value) : +value.toPrecision(4));
}

/**
 * Makes `text` literal in Markdown, and keeps it from naming a person or
 * becoming a link.
 */
function literal(text: string) {
  return text.replace(/[\\`*_{}[\]<>()#|~!&@]/g, "\\$&")
    .replace(/:\/\//g, ":\\/\\/").replace(
      /www\./gi,
      (www) => www.slice(0, 3) + "\\.",
    );
}

function link(sha: string) {
  return `[${sha.slice(0, 12)}](${REPOSITORY}/commit/${sha})`;
}

/** The title that identifies one action measured against one version. */
export function titleOf(
  { benchmark, accepted }: Finding,
  { action }: Slowdown,
) {
  return `${benchmark} is slower than accepted version ` +
    `${accepted.slice(0, 12)}: ${action}`;
}

/** Marks a change over its limit, for the reader and for `reported()`. */
const OVER = " (over the limit)";

function table(measures: Measure[]) {
  return [
    "| Measure | Accepted version | This version | Change | Limit |",
    "| --- | ---: | ---: | ---: | ---: |",
    ...measures.map((m) =>
      `| ${m.name} | ${amount(m.before)} ${m.unit} ` +
      `| ${amount(m.after)} ${m.unit} ` +
      `| ${growth(m) < 0 ? "" : "+"}${growth(m).toFixed(1)}%` +
      `${isOver(m) ? OVER : ""} ` +
      `| ${m.limitPercent}% |`
    ),
  ].join("\n");
}

function causeText(cause: Slowdown["cause"]) {
  if (!cause) return "The run did not look for the commit that caused this.";
  const { commits, after, unresolved } = cause;
  const last = commits[commits.length - 1].sha;
  const range = `[${after.slice(0, 12)}...${last.slice(0, 12)}]` +
    `(${REPOSITORY}/compare/${after}...${last})`;
  // The board limits the length of a Topic, and nobody reads a longer list.
  const shown = commits.slice(-50);
  return [
    unresolved
      ? `The cause was not found: ${literal(unresolved)}. It is in ${range}:`
      : commits.length === 1
      ? "This commit caused it:"
      : `One of these commits caused it (${range}):`,
    "",
    ...(shown.length < commits.length
      ? [`- ${commits.length - shown.length} older commits`]
      : []),
    ...shown.map((c) =>
      `- ${link(c.sha)} ${literal(c.title)}, by ${literal(c.author)}`
    ),
  ].join("\n");
}

/** The body of a new Topic, or the text of a comment on an existing one. */
export function textOf(finding: Finding, slowdown: Slowdown) {
  return [
    `**${literal(slowdown.action)}** in the benchmark ` +
    `"${literal(finding.benchmark)}" exceeds its limit. The run compared ` +
    `${link(finding.tested)} with the accepted version ` +
    `${link(finding.accepted)} on one machine.`,
    table(slowdown.measures),
    causeText(slowdown.cause),
    `Run: ${finding.run}`,
  ].join("\n\n");
}

/**
 * Returns the highest growth, in percent, that `texts` report over the limit
 * for a measure, or nothing when none does.
 */
function reported(texts: string[], { name, unit }: Measure) {
  const row = new RegExp(
    `^\\| ${name} \\| [^|]* ${unit} \\| [^|]* ${unit} \\| ` +
      `\\+([\\d.]+)% \\(over the limit\\) \\|`,
    "gm",
  );
  const found = texts.flatMap((text) =>
    [...text.matchAll(row)].map((match) => Number(match[1]))
  );
  return found.length ? maxOf(found) : undefined;
}

/**
 * Whether a measure over its limit is so for the first time in `texts`, or has
 * grown by more than the limit since they reported it. Growth is relative to
 * the accepted version, which each night times on its own machine.
 */
export function isWorse(measures: Measure[], texts: string[]) {
  return measures.some((m) => {
    if (!isOver(m)) return false;
    const last = reported(texts, m);
    return last === undefined ||
      100 + growth(m) > (100 + last) * (1 + m.limitPercent / 100);
  });
}

/**
 * The kind of an error, without its text, which can quote the board. For a
 * write it also says whether the board holds the change.
 */
export function kindOf(error: unknown): string {
  if (error instanceof WriteFailure) {
    return `${kindOf(error.cause)}; invocation ${error.invocation}: ` +
      error.outcome;
  }
  const status = error instanceof CfFailure ? error.reply.status : "";
  return /^[a-z-]{1,40}$/.test(status)
    ? "cf reported " + status
    : error instanceof Error
    ? error.name
    : "unknown error";
}

/**
 * Files or updates the Topic of each slowdown. `report` receives what it did,
 * and nothing that it read from the board. `detail` receives the text of errors.
 */
export async function post(
  board: TopicBoard,
  finding: Finding,
  report: (message: string) => void,
  detail: (message: string) => void,
) {
  let failures = 0;
  for (const slowdown of finding.slowdowns) {
    const title = titleOf(finding, slowdown);
    const text = textOf(finding, slowdown);
    try {
      const known = (await board.find(title)).find((t) => t.title === title);
      if (!known) {
        await board.file(title, text);
        report(`Filed a Topic for "${slowdown.action}".`);
        continue;
      }
      const topic = await board.read(known.address);
      const texts = [
        topic.body,
        ...topic.comments.filter((c) => c.author === AUTHOR)
          .map((c) => c.body),
      ];
      if (isWorse(slowdown.measures, texts)) {
        await board.comment(known.address, text);
        report(`Added a comment for "${slowdown.action}".`);
      } else {
        report(`A Topic already reports "${slowdown.action}".`);
      }
    } catch (error) {
      failures++;
      report(`Could not post "${slowdown.action}" (${kindOf(error)}).`);
      detail(messageOf(error));
    }
  }
  if (failures) {
    throw new Error(
      `Could not post ${failures} of ${finding.slowdowns.length} slowdowns`,
    );
  }
}

/** Reads and writes the Topics of `board` over one signed session. */
export function topicBoard(session: Session): TopicBoard {
  const send = (command: string, args: string[]) =>
    write(
      session,
      { command, args, agent: AUTHOR },
      (id) => console.error("Invocation " + id),
    );
  return {
    find: (title) => search(session, title),
    read: (address) => discussion(session, address),
    file: (title, body) => send("new", [title, body]),
    comment: (address, text) => send("comment", [address, text]),
  };
}

/** Throws when a made-up finding would reach the team board. */
export function checkBoard(
  source: string,
  { address }: Pick<Board, "address">,
) {
  const instance = (board: string) => board.slice(board.lastIndexOf("/"));
  if (
    source === "sample" && instance(address) === instance(DEFAULT_TOPICS_BOARD)
  ) {
    throw new Error("Set TOPICS_BOARD to a test board to post the sample.");
  }
}

/** A made-up finding, for a trial of the posting job on a test board. */
export const sample: Finding = {
  benchmark: "Trial of the benchmark report",
  accepted: "0".repeat(40),
  tested: "1".repeat(40),
  run: REPOSITORY + "/actions/runs/1",
  slowdowns: [{
    action: "Made-up action",
    measures: [
      { name: "time", unit: "ms", before: 100, after: 130, limitPercent: 15 },
    ],
    cause: {
      after: "0".repeat(40),
      commits: [{
        sha: "1".repeat(40),
        author: "Nobody",
        title: "Made-up commit",
      }],
    },
  }],
};

async function main([command, source, ...rest]: string[]) {
  if (!["text", "post"].includes(command) || !source || rest.length) {
    throw new Error("usage: benchmark-topic.ts text|post FILE|sample");
  }
  const finding = source === "sample"
    ? sample
    : findingSchema.parse(JSON.parse(await Deno.readTextFile(source)));
  if (command === "text") {
    for (const slowdown of finding.slowdowns) {
      console.log(
        `## ${literal(titleOf(finding, slowdown))}\n\n` +
          textOf(finding, slowdown) + "\n",
      );
    }
    return;
  }
  const board = await boardFor();
  checkBoard(source, board);
  // The workflow withholds errors that follow this line. Those before it are
  // from before the board was contacted.
  console.log(`Posting ${finding.slowdowns.length} slowdowns.`);
  await using session = new Session(board);
  await post(topicBoard(session), finding, console.log, console.error);
}

if (import.meta.main) {
  try {
    await main(Deno.args);
  } catch (error) {
    console.error(messageOf(error));
    Deno.exitCode = 1;
  }
}
