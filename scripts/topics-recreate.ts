#!/usr/bin/env -S deno run -A

/**
 * Recreate the topics of a `topics-export.ts` export on a fresh board, against
 * a live server, in one process.
 *
 * Usage:
 *   scripts/topics-recreate.ts <export.json> --board <fid> --space <did>
 *     --agent-name <name> --progress <file> [--api-url <url>]
 *     [--limit <count>]
 *
 * CF_API_URL and CF_IDENTITY are honored as everywhere else. `--board` names
 * a board already deployed from `patterns/apps/topics/main.tsx` that holds no
 * topics yet; `--agent-name` signs the `addTopic` calls the first pass makes,
 * whose attribution the second pass then replaces with the export's.
 *
 * An export whose `spaceDid` is `null` is refused before the run connects:
 * it followed no redirect whose link names a space, so its `redirects` can
 * lack the ones its topics' mentions link (`exportedRedirects` in
 * `topics-rehearsal-lib.ts`). Exporting the snapshot again with `--space`
 * gives one the run takes.
 *
 * The board's collection takes a write from the board's own verbs and from
 * nothing else, so every topic is created through `addTopic`, which numbers
 * it, creates it, adds it to the collection and wires its `board` and
 * `mentionable` in one transaction. The export's numbers run densely from 1,
 * and the topics are created in that order, so each topic gets the number it
 * had; a number that comes back different stops the run.
 *
 * The board numbers a topic from its `lastNumber` counter: `addTopic` adds
 * one to it and gives the new topic that number. Creating the topics in
 * order therefore leaves the counter at the highest number recreated, and
 * the next topic anyone files takes the number after it. The run confirms
 * that rather than assuming it: before pass 1 and after it, it reads the
 * counter and raises it to the highest number among the topics created so
 * far if it is lower. A counter that is higher is reported and left alone.
 *
 * Two passes, because a topic's mentions point at other topics, which have
 * to exist first:
 *
 * 1. Each topic is created with its title. `--progress` records each
 *    created topic, old reference and new, as one line of JSON, so a run
 *    that stopped is finished by running it again with the same file. A run
 *    that stopped after a create and before its line was written leaves a
 *    topic the file does not record, so each run first asks the board's
 *    collection which topics it holds and under which numbers, and records
 *    any topic the file lacks, rather than creating it again.
 * 2. Each topic's input document takes the export's fields: the title, body,
 *    comments and links, creation and activity times and authors, its number,
 *    and its `mentioned` list and the destinations of its `references` (the
 *    body's `[Label][key]` mentions) with every topic of the old board
 *    replaced by the topic recreated from it. That includes an entry that
 *    links a redirect document the export's `redirects` maps to a topic. A
 *    mention of anything else is kept as it was. The `board` and
 *    `mentionable` links `addTopic` wrote are kept, and the inputs only an
 *    earlier topic pattern declared are left out. The pass writes the same
 *    fields each time it runs.
 *
 * The progress file and every link pass 2 writes name the topic piece
 * itself, which is what the board's collection holds. The address `addTopic`
 * returns names a redirect document that links the piece, so each create
 * resolves it once.
 *
 * What a connection loads decides how long a step takes. A session that is sent a document a topic derives has demanded
 * that topic, so the serving runtime starts it and keeps it running, and a
 * topic that runs asks the board's collection which topics mention it again
 * whenever the collection changes. A read of a topic through its own schema
 * is such a read, and it watches every document the topic's result reaches. So the run reads each
 * topic through cells that carry no schema: the document `addTopic` returned,
 * the topic piece that document links, and the piece's input document, which
 * are three documents a topic stores and none it derives. After each step it
 * asks the runtime to release the documents nothing reads
 * (`Runtime.releaseUnreadDocuments()`, docs/features/document-release.md),
 * which removes their watches once the cells that loaded them have been
 * collected. The lines the run prints every hundred topics carry the average
 * time of a step over that hundred.
 *
 * The release does not cover a create. The process's runtime runs each topic
 * it creates and goes on running it, so pass 1 replaces its runtime and
 * connection every {@link CREATES_PER_RUNTIME} creates; the constant says
 * what was measured. Pass 2 runs no topic, and one runtime serves all of it.
 *
 * `--limit` bounds both passes to the topics numbered 1 to that count, for a
 * rehearsal on a few. Running again with a larger count goes on from there,
 * and writes the earlier topics' documents again, so that their mentions of
 * the topics it creates point at those.
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isSqliteDbRef, type SqliteDbRef } from "@commonfabric/memory/v2";
import { type Cell, parseLink } from "@commonfabric/runner";
import {
  executePieceCallable,
  loadPieces,
  type PieceConfig,
  type SpaceConfig,
} from "../runtime/cli/lib/piece.ts";
import { parseCellSelectionOptions } from "../runtime/cli/lib/cell-selection.ts";
import { newSessionId } from "../runtime/cli/lib/session.ts";
import {
  exportedRedirects,
  normalizeFid,
  type ProgressLine,
  recreateTopics,
  type TopicExportRow,
  type TopicsExport,
} from "./topics-rehearsal-lib.ts";

/**
 * What a create's readback selects: the number, and the topic as an address.
 * Reading the topic itself would subscribe this process to it, and the
 * serving runtime keeps every topic something subscribes to running, so each
 * create would re-run the backlink query of every topic created before it.
 */
const CREATE_SELECTION = await parseCellSelectionOptions({
  select: "name,topic@",
});

/** Every topic the board's collection holds, with its mirrored number. */
const HELD_SQL = "SELECT number, member_cf_link FROM topics";

/** How many steps a progress line on stderr covers. */
const REPORT_EVERY = 100;

/**
 * How many topics pass 1 creates on one runtime before it replaces it.
 *
 * A runtime runs every topic it creates, and nothing the run does stops one:
 * on a board of 3,774 topics the session gained about 16 watches a create,
 * each create took longer than the one before, and the process ran out of a
 * 4 GB heap at about 1,800 creates. A replacement costs one load of the
 * board, which the next create pays.
 */
const CREATES_PER_RUNTIME = 100;

function usage(): never {
  console.error(
    "usage: topics-recreate.ts <export.json> --board <fid> --space <did> " +
      "--agent-name <name> --progress <file> [--api-url <url>] " +
      "[--limit <count>]",
  );
  Deno.exit(2);
}

let exportPath: string | undefined;
let board: string | undefined;
let space: string | undefined;
let agentName: string | undefined;
let progressPath: string | undefined;
let apiUrl = Deno.env.get("CF_API_URL");
let limit = Infinity;
for (let i = 0; i < Deno.args.length; i++) {
  const arg = Deno.args[i];
  if (arg === "--board") board = normalizeFid(Deno.args[++i]);
  else if (arg === "--space") space = Deno.args[++i];
  else if (arg === "--agent-name") agentName = Deno.args[++i];
  else if (arg === "--progress") progressPath = Deno.args[++i];
  else if (arg === "--api-url") apiUrl = Deno.args[++i];
  else if (arg === "--limit") limit = Number(Deno.args[++i]);
  else if (arg.startsWith("--")) usage();
  else if (exportPath === undefined) exportPath = arg;
  else usage();
}
const identity = Deno.env.get("CF_IDENTITY");
if (
  !exportPath || !board || !space || !agentName?.trim() || !progressPath ||
  !apiUrl || !identity || !(limit > 0)
) {
  usage();
}

const exported = JSON.parse(
  await Deno.readTextFile(exportPath),
) as TopicsExport;
const topics = orderByNumber(exported.topics);
let redirects: Map<string, string>;
try {
  redirects = exportedRedirects(exported);
} catch (error) {
  if (!(error instanceof Error)) throw error;
  console.error(`refusing: ${error.message}`);
  Deno.exit(1);
}

const spaceConfig: SpaceConfig = { apiUrl, space, identity };
let pieces = await loadPieces(spaceConfig);
const deps = { loadPieces: () => Promise.resolve(pieces) };
const boardConfig: PieceConfig = { ...spaceConfig, piece: board };
const session = newSessionId();

/** How many creates the runtime in use has run. */
let createsOnRuntime = 0;
const createStep = releasingStep("created");
const writeStep = releasingStep("wrote");
const recorded = await readProgress(progressPath);
const counts = await recreateTopics(
  topics,
  recorded,
  await heldTopics(board, new Set(recorded.values())),
  limit,
  {
    create: async (name, topic) => {
      await replaceRuntimeWhenDue();
      return await createStep(() => createTopic(name, topic));
    },
    record: (line) =>
      Deno.writeTextFile(progressPath, JSON.stringify(line) + "\n", {
        append: true,
      }),
    confirmLastNumber,
    write: (id, fields) => writeStep(() => writeFields(id, fields)),
  },
  redirects,
);
if (counts.reconciled > 0) {
  console.log(
    `recorded ${counts.reconciled} topic(s) an earlier run created and did ` +
      "not record",
  );
}
console.log(`pass 1: created ${counts.created}`);
console.log(`pass 2: wrote ${counts.written} documents`);
await pieces.synced();
await pieces.dispose();
Deno.exit(0);

/**
 * Returns a function that runs one step of a pass and then releases the
 * documents the step loaded. Every {@link REPORT_EVERY} steps it prints
 * `label`, the count, and the average time of a step and its release over
 * those.
 */
function releasingStep(
  label: string,
): <T>(step: () => Promise<T>) => Promise<T> {
  let count = 0;
  let spent = 0;
  return async (step) => {
    const began = performance.now();
    const result = await step();
    await pieces.runtime.releaseUnreadDocuments();
    spent += performance.now() - began;
    count++;
    if (count % REPORT_EVERY === 0) {
      const each = spent / REPORT_EVERY / 1000;
      console.error(`${label} ${count} (${each.toFixed(2)} s each)`);
      spent = 0;
    }
    return result;
  };
}

/**
 * Counts a create that is about to run, and first replaces the runtime where
 * the one in use has run {@link CREATES_PER_RUNTIME} of them. The runtime
 * replaced has stored every write it made before it is disposed.
 */
async function replaceRuntimeWhenDue(): Promise<void> {
  if (createsOnRuntime === CREATES_PER_RUNTIME) {
    await pieces.synced();
    await pieces.dispose();
    pieces = await loadPieces(spaceConfig);
    createsOnRuntime = 0;
  }
  createsOnRuntime++;
}

/**
 * Files `topic` through the board's `addTopic` with its title, and returns
 * the topic piece created. Throws when the board numbers it other than
 * `name`.
 */
async function createTopic(
  name: string,
  topic: TopicExportRow,
): Promise<string> {
  const title = typeof topic.content.title === "string" &&
      topic.content.title.trim()
    ? topic.content.title
    : "(untitled topic)";
  const outcome = await executePieceCallable(
    boardConfig,
    "addTopic",
    ["--json", JSON.stringify({ title, agentName })],
    {
      ...deps,
      invocation: { id: crypto.randomUUID(), session },
      selection: CREATE_SELECTION,
    },
  );
  const result = outcome.invocation?.result as
    | { name?: unknown; topic?: unknown }
    | undefined;
  if (result?.name !== name) {
    throw new Error(
      `addTopic numbered ${topic.fid} ${String(result?.name)}, not ${name}: ` +
        "the board filed a topic this run did not count. Where an earlier " +
        "run stopped with a create still to be handled, the board has " +
        "handled it since, and running again records that topic. Otherwise " +
        "the board is not the fresh board this run was started on",
    );
  }
  return await topicPieceId(createdTopicId(result.topic));
}

/**
 * The cell the links from the document `id` at `path` end at, with every
 * document on the way loaded, the last one included. Each cell on the way
 * carries no schema, so that loading it loads its document, and at most the
 * document a link at that document's root leads to, and nothing else either
 * links. Throws for links that lead back to a cell already followed.
 */
async function loadedTarget(
  id: string,
  path: readonly string[] = [],
): Promise<Cell<unknown>> {
  const followed = new Set<string>();
  let cell = pieces.runtime.getCellFromEntityId(pieces.getSpace(), id, path);
  for (;;) {
    const at = cell.getAsNormalizedFullLink();
    const key = JSON.stringify([at.space, at.scope, at.id, at.path]);
    if (followed.has(key)) {
      throw new Error(`the links from ${id} lead back to ${at.id}`);
    }
    followed.add(key);
    await cell.sync();
    const next = cell.resolveAsCell().getAsNormalizedFullLink();
    if (
      next.id === at.id && next.space === at.space &&
      next.scope === at.scope && next.path.join("/") === at.path.join("/")
    ) {
      return cell;
    }
    cell = pieces.runtime.getCellFromLink({ ...next, schema: undefined });
  }
}

/**
 * The piece the document `id` is or redirects to, loaded as its result
 * document alone. The address `addTopic` returns, and the reference the
 * board's collection holds a topic under until it first re-reads it, name a
 * document whose whole value is a link to the piece.
 */
function loadedPiece(id: string): Promise<Cell<unknown>> {
  return loadedTarget(id);
}

/** The id of the topic piece the document `id` is or redirects to. */
async function topicPieceId(id: string): Promise<string> {
  return (await loadedPiece(id)).getAsNormalizedFullLink().id;
}

/**
 * The input document of the piece `id`, loaded, as a cell that carries the
 * input schema the piece's result names, which is what a write goes through.
 * The load is of that document alone.
 */
async function loadedInput(id: string): Promise<Cell<unknown>> {
  const input = pieces.getArgument(await loadedPiece(id));
  const { id: inputId, path } = input.getAsNormalizedFullLink();
  await loadedTarget(inputId, path);
  return input;
}

/**
 * The topics the collection of the board `boardId` holds, each number to
 * the topic piece held under it. `known` is the pieces the progress file
 * records.
 *
 * A row's reference names the piece, and its `number` mirrors the topic's
 * stored `shortName`, once the collection has re-read the topic. Until then
 * the row holds the redirect document `addTopic` returned and no number,
 * which is the state a run stopped right after a create can leave. So a row
 * whose reference is not in `known` is resolved to its piece, and a row with
 * no number takes the `shortName` its topic's input stores. Throws for a
 * topic that stores no number: the board holds a topic this run did not
 * create.
 */
async function heldTopics(
  boardId: string,
  known: ReadonlySet<string>,
): Promise<Map<string, string>> {
  const handle = await loadedTarget(boardId, ["board"]);
  const db = handle.getRaw();
  if (!isSqliteDbRef(db)) {
    throw new Error(
      `the board publishes no collection as \`board\`: ${describeFailure(db)}`,
    );
  }
  const provider = pieces.runtime.storageManager.open(pieces.getSpace());
  if (!provider.sqliteQuery) {
    throw new Error("the storage provider cannot query a collection");
  }
  const ref: SqliteDbRef = {
    id: db.id,
    tables: db.tables,
    scope: db.scope,
    owner: db.owner,
  };
  const { rows } = await provider.sqliteQuery(ref, HELD_SQL);
  const held = new Map<string, string>();
  for (const row of rows) {
    const { number, member_cf_link: member } = row as Record<string, unknown>;
    const link = typeof member === "string"
      ? parseLink(JSON.parse(member), handle)
      : undefined;
    if (link?.id === undefined) {
      throw new Error(
        `the board's collection holds a row with no topic reference: ${
          describeFailure(member)
        }`,
      );
    }
    const id = known.has(link.id) ? link.id : await topicPieceId(link.id);
    const name = typeof number === "number"
      ? String(number)
      : await storedShortName(id);
    if (held.has(name)) {
      throw new Error(
        `the board's collection holds two topics numbered ${name}: ` +
          `${held.get(name)} and ${id}`,
      );
    }
    held.set(name, id);
  }
  await pieces.runtime.releaseUnreadDocuments();
  return held;
}

/** The `shortName` the input of the topic `id` stores. Throws for none. */
async function storedShortName(id: string): Promise<string> {
  const name = (await loadedInput(id)).key("shortName").getRaw();
  if (typeof name !== "string" || name === "") {
    throw new Error(
      `the board's collection holds ${id}, which stores no number; the ` +
        "board is not the fresh board this run was started on",
    );
  }
  return name;
}

/**
 * Raises the board's `lastNumber` counter to `highest` where it is lower,
 * and says so. Says so too, and writes nothing, where it is higher.
 */
async function confirmLastNumber(highest: number): Promise<void> {
  const input = (await loadedInput(board!)).getAsNormalizedFullLink();
  const counter = await loadedTarget(input.id, [...input.path, "lastNumber"]);
  let found: unknown;
  const result = await pieces.runtime.editWithRetry((tx) => {
    const cell = counter.withTx(tx);
    found = cell.getRaw() ?? 0;
    if (typeof found !== "number" || !Number.isSafeInteger(found)) {
      throw new Error(
        `the board's lastNumber is not a count: ${describeFailure(found)}`,
      );
    }
    if (found < highest) cell.setRaw(highest);
  });
  if (result.error) {
    throw new Error(
      `confirming the board's lastNumber failed: ${result.error.message}`,
      { cause: result.error },
    );
  }
  if ((found as number) < highest) {
    console.log(
      `raised the board's lastNumber from ${found} to ${highest}, the ` +
        "highest number recreated",
    );
  } else if ((found as number) > highest) {
    console.log(
      `the board's lastNumber is ${found}, past the highest number ` +
        `recreated, ${highest}; left as it is`,
    );
  }
}

/**
 * Writes each of `fields` into the input document of the topic `id`, at its
 * own path and in one transaction, leaving the fields it does not name alone.
 * The `board` and `mentionable` links `addTopic` wrote are among those: a
 * write of the whole document would carry them back through the link checks a
 * stored link to the board's collection does not pass.
 */
async function writeFields(
  id: string,
  fields: Record<string, unknown>,
): Promise<void> {
  const input = await loadedInput(id);
  const result = await pieces.runtime.editWithRetry((tx) => {
    const argument = input.withTx(tx);
    for (const [field, value] of Object.entries(fields)) {
      argument.key(field).set(value);
    }
  });
  if (result.error) {
    throw new Error(`writing topic ${id} failed: ${result.error.message}`, {
      cause: result.error,
    });
  }
}

/**
 * The export's topics keyed by number, in number order. Throws unless the
 * numbers run densely from 1, which is what lets creating them in order give
 * each topic its number.
 */
function orderByNumber(rows: TopicExportRow[]): [string, TopicExportRow][] {
  const byNumber = new Map<number, TopicExportRow>();
  for (const row of rows) {
    const name = (row.rawArgument as Record<string, unknown>).shortName;
    const number = typeof name === "string" ? Number(name) : NaN;
    if (!Number.isInteger(number) || number < 1 || byNumber.has(number)) {
      throw new Error(`${row.fid} has no number of its own: ${String(name)}`);
    }
    byNumber.set(number, row);
  }
  const ordered: [string, TopicExportRow][] = [];
  for (let number = 1; number <= byNumber.size; number++) {
    const row = byNumber.get(number);
    if (row === undefined) {
      throw new Error(`the export's numbers skip ${number}`);
    }
    ordered.push([String(number), row]);
  }
  return ordered;
}

/** The progress file's topics, old reference to new; empty when absent. */
async function readProgress(path: string): Promise<Map<string, string>> {
  const map = new Map<string, string>();
  let text = "";
  try {
    text = await Deno.readTextFile(path);
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
  for (const line of text.split("\n").filter(Boolean)) {
    const { from, to } = JSON.parse(line) as ProgressLine;
    map.set(from, to);
  }
  return map;
}

/**
 * The topic an `addTopic` call created, from the `topic@` its result carries:
 * the topic's address, read without reading the topic.
 */
function createdTopicId(topic: unknown): string {
  const address = (topic as { $link?: unknown } | undefined)?.$link;
  if (typeof address !== "string" || !address.startsWith("/of:")) {
    throw new Error(
      `addTopic reported no topic address: ${describeFailure(topic)}`,
    );
  }
  return address.slice(1);
}
