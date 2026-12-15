/**
 * `deno task topics follow`: waits until one of the Topics named changes,
 * prints what changed, and exits. A program that runs it in the background is
 * told of the change when it exits, and runs it again to go on waiting.
 *
 * A file the caller names records what it has been told of each Topic, so
 * that a change made while nothing was following is reported as soon as the
 * next run starts. The board is followed over a memory session, as `watch`
 * follows it, so the command does nothing while nothing changes.
 */

import { dirname } from "@std/path/dirname";
import { debugStr } from "@commonfabric/data-model";
import { defaultDisplayFit } from "@commonfabric/html/display-fit-atoms";
import {
  isObjectNotArray,
  type ReadonlyRecord,
} from "@commonfabric/js-values/types";

import type { Opening } from "./browser.ts";
import { changes, type TopicEvent } from "./events.ts";
import { redact } from "./labels.ts";
import { followBoard } from "./live.ts";
import {
  matches,
  minute,
  presentComments,
  type Topic,
  type TopicComment,
  type TopicLink,
} from "./mirror.ts";
import {
  loadMirror,
  type OpenedSession,
  replaceFile,
  saveMirror,
} from "./sync.ts";
import type { WatchBoard } from "./watch.ts";

/** The kinds of change to a followed Topic, as `--only` names them. */
export const FOLLOWED_KINDS = [
  "comment",
  "edited",
  "retracted",
  "retitled",
  "body",
  "link",
  "unlinked",
  "mention",
  "unmentioned",
] as const satisfies readonly TopicEvent["kind"][];

/** Which changes are reported; a change that is not is taken as seen. */
export interface FollowFilter {
  /**
   * The name the caller signs its writes with. Comments and links the board
   * shows as written by the agent of that name are the caller's own, and are
   * not reported.
   */
  agentName?: string;

  /** The kinds of change reported; every kind when absent. */
  only?: ReadonlySet<TopicEvent["kind"]>;

  /**
   * What a change's text must match to be reported: a comment's body, a new
   * title or body, a link's address and label, or the number and title of the
   * Topic a reference names.
   */
  match?: RegExp;
}

/** The board followed, and the files the command keeps. */
export type FollowBoard = Pick<WatchBoard, "board" | "viewer" | "mirror"> & {
  /** Where what the caller has been told of each Topic is kept. */
  seen: string;
};

/** What following needs from the world, injectable so a test can drive it. */
export interface FollowDeps {
  /** Opens the session the board is followed over. */
  connect(): Promise<OpenedSession>;

  /** The time, which dates a change that records no time of its own. */
  now(): number;

  /** Where the changes reported are written. */
  write(text: string): void;

  /**
   * Where a note goes, apart from the changes: once the Topics are being
   * followed with nothing to report yet, a line naming them.
   */
  note(text: string): void;
}

/**
 * Follows the Topics `wanted` names on `board` until a change to one of them
 * passes `filter`, then writes each change that does and returns. Each time
 * the board changes, the Topics named are compared with what the file
 * `board.seen` names holds, read afresh, so a change made since it was written
 * is reported at once. The file is rewritten whenever a Topic named differs
 * from what it holds, after anything reported is written, and so holds
 * changes that `filter` leaves out too. A Topic it does not hold counts as
 * seen as it stands when it is first read; one it holds that is not named
 * keeps its record. The file is locked only while it is read, and while it
 * is read again and rewritten, never while anything is printed, so other
 * commands may record Topics in it while this follows.
 *
 * @throws Error when the file is not one this wrote for the same board, when
 * the board has no Topic that one of `wanted` names when following starts, or
 * when the session ends before anything is reported.
 */
export async function followTopics(
  board: FollowBoard,
  wanted: readonly Opening[],
  filter: FollowFilter,
  deps: FollowDeps,
): Promise<void> {
  const data = await loadMirror(board.mirror);
  const fit = defaultDisplayFit(board.viewer);
  const connection = await deps.connect();
  const stop = new AbortController();
  let waiting = false;
  let first = true;
  try {
    await followBoard(
      connection.session,
      connection.space,
      data,
      board.board,
      async (refreshed) => {
        const topics = redact(refreshed.topics, fit);
        const seen = await readSeen(board.seen, board.board);
        // A Topic the board stops leading to while it is followed, as an
        // entry can for a moment, is passed over until it leads there again.
        const followed = new Map(
          wanted.flatMap((opening): [string, Topic][] => {
            const topic = opening.find(topics);
            if (topic !== undefined) {
              const was = seen.get(topic.address);
              return [[topic.address, recorded(topic, topics, was)]];
            }
            if (first) {
              throw new Error(`The board has no Topic ${opening.name}.`);
            }
            return [];
          }),
        );
        first = false;
        // A Topic not followed is compared with itself, and so changes not;
        // one followed is compared under the number it has now.
        const before = topics.map((topic) => {
          const was = followed.has(topic.address)
            ? seen.get(topic.address)
            : undefined;
          return was === undefined ? topic : { ...was, number: topic.number };
        });
        const shown = changes(before, topics, deps.now()).filter((event) =>
          reported(event, filter)
        );
        if (shown.length > 0) {
          await saveMirror(board.mirror, data);
          deps.write(shown.map(describeEvent).join("\n\n"));
        }
        // Compared as written, where a key holding `undefined` is no key.
        if (
          [...followed].some(([address, topic]) =>
            JSON.stringify(topic) !== JSON.stringify(seen.get(address))
          )
        ) {
          // Another command may have recorded one of them since it was read
          // here, and that record stands, to be compared with next time.
          await recordSeen(
            board.seen,
            board.board,
            [...followed.values()],
            topics,
            (address, was) =>
              JSON.stringify(was) === JSON.stringify(seen.get(address)),
          );
        }
        if (shown.length > 0) {
          stop.abort();
        } else if (!waiting) {
          waiting = true;
          deps.note(
            `Following ${
              [...followed.values()].map((topic) => `top/${topic.number}`)
                .join(", ")
            }; waiting for a change.`,
          );
        }
      },
      stop.signal,
    );
  } finally {
    stop.abort();
    await connection.close();
  }
}

/** Whether `filter` reports `event`. */
export function reported(
  event: TopicEvent,
  { agentName, only, match }: FollowFilter,
): boolean {
  const { author, text } = partsOf(event);
  return (only?.has(event.kind) ?? true) &&
    // The board shows an author as `Name (kind)`, and a legacy one as `Name`.
    (agentName === undefined ||
      (author !== agentName && author !== `${agentName} (agent)`)) &&
    (match === undefined || matches(text, match));
}

/**
 * Who made `event`, where the board records it, as it shows an author, and
 * the text of it that `--match` is matched against.
 */
function partsOf(event: TopicEvent): { author?: string; text: string } {
  switch (event.kind) {
    // The board records who wrote a comment or added a link, not who
    // retracted or took it back.
    case "comment":
    case "edited":
      return { author: event.comment.author, text: event.comment.body };
    case "retracted":
      return { text: event.comment.body };
    case "link":
      return {
        author: event.link.addedBy,
        text: `${event.link.url} ${event.link.label}`,
      };
    case "unlinked":
      return { text: `${event.link.url} ${event.link.label}` };
    case "retitled":
    case "filed":
      return { text: event.topic.title };
    case "body":
      return { text: event.topic.body };
    case "mention":
    case "unmentioned":
      return { text: `top/${event.other.number} ${event.other.title}` };
  }
}

/** `event` as the command prints it, starting with the Topic's number. */
export function describeEvent(event: TopicEvent): string {
  const { topic } = event;
  const at = `top/${topic.number}`;
  switch (event.kind) {
    case "filed":
      return `${at} was filed: ${topic.title}`;
    case "comment":
      return `${at}: ${commentName(topic, event.comment)}, ` +
        `${minute(event.comment.sentAt)}:\n\n${event.comment.body.trimEnd()}`;
    case "edited":
      return `${at}: ${commentName(topic, event.comment)}, edited ` +
        `${minute(event.at)}:\n\n${event.comment.body.trimEnd()}`;
    case "retracted":
      return `${at}: the comment${byWhom(event.comment.author)} sent ` +
        `${minute(event.comment.sentAt)} was retracted.`;
    case "retitled":
      return `${at} was renamed from ${JSON.stringify(event.before)} to ` +
        `${JSON.stringify(topic.title)}.`;
    case "body":
      return `${at} has a new body:\n\n${topic.body.trimEnd()}`;
    case "link":
      return `${at}: ${linkName(event.link)} was added` +
        `${byWhom(event.link.addedBy)}.`;
    case "unlinked":
      return `${at}: ${linkName(event.link)} was taken back.`;
    case "mention":
      return `${at} now mentions top/${event.other.number}: ` +
        event.other.title;
    case "unmentioned":
      return `${at} no longer mentions top/${event.other.number}: ` +
        event.other.title;
  }
}

/** `comment 7 by Ada (person)`, numbered as `show` numbers comments. */
function commentName(topic: Topic, comment: TopicComment): string {
  const number = presentComments(topic).indexOf(comment) + 1;
  return `comment ${number}${byWhom(comment.author)}`;
}

/** ` by Ada (person)`, or nothing for an author the board does not record. */
function byWhom(author: string): string {
  return author === "" ? "" : ` by ${author}`;
}

/** `the pr link https://… (Fix)`. */
function linkName(link: TopicLink): string {
  const label = link.label === "" || link.label === link.url
    ? ""
    : ` (${link.label})`;
  return `the ${link.kind} link ${link.url}${label}`;
}

/**
 * Reads the seen file at `path` for the board `board` as {@link loadSeen}
 * does, holding its lock while it reads.
 */
async function readSeen(
  path: string,
  board: string,
): Promise<Map<string, Topic>> {
  using _lock = await holdSeen(path);
  return await loadSeen(path, board);
}

/**
 * Records `topics`, among the board's Topics `all`, in the seen file at
 * `path`, for the board `board`, reading the file afresh under its lock, so
 * that following them prints every change made after they were read: each
 * where `replaces`, given its address and what the file holds of it, says
 * so.
 *
 * @throws Error when the file is not one this wrote for the same board.
 */
export async function recordSeen(
  path: string,
  board: string,
  topics: readonly Topic[],
  all: readonly Topic[],
  replaces: (address: string, was: Topic | undefined) => boolean,
): Promise<void> {
  using _lock = await holdSeen(path);
  const seen = await loadSeen(path, board);
  const fresh = topics.flatMap((topic): [string, Topic][] => {
    const was = seen.get(topic.address);
    return replaces(topic.address, was)
      ? [[topic.address, recorded(topic, all, was)]]
      : [];
  });
  if (fresh.length > 0) {
    await saveSeen(path, board, new Map([...seen, ...fresh]));
  }
}

/**
 * Takes the exclusive lock on the file beside the seen file at `path`, its
 * name and `.lock`, waiting until no other run holds it. Closing what this
 * returns releases it, which disposing of it does however the holder ends.
 */
async function holdSeen(path: string): Promise<Deno.FsFile> {
  await Deno.mkdir(dirname(path), { recursive: true });
  const lock = await Deno.open(`${path}.lock`, {
    write: true,
    create: true,
    mode: 0o600,
  });
  await lock.lock(true);
  return lock;
}

/** What a seen file holds. */
interface SeenFile {
  /** The board the Topics are on. */
  board: string;

  /** Each Topic followed, by address, as {@link recorded} records it. */
  topics: Record<string, Topic>;
}

/**
 * The Topics the seen file at `path` holds for the board `board`, by address;
 * none when there is no such file.
 *
 * @throws Error when the file is not one {@link saveSeen} wrote, or was
 * written for another board.
 */
async function loadSeen(
  path: string,
  board: string,
): Promise<Map<string, Topic>> {
  let parsed: unknown;
  try {
    parsed = JSON.parse(await Deno.readTextFile(path));
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return new Map();
    if (!(error instanceof SyntaxError)) throw error;
  }
  if (!isSeenFile(parsed)) {
    throw new Error(
      debugStr`$quote,long${path} is not a file \`follow\` wrote: name a ` +
        "new file, or delete this one to take the Topics as seen as they " +
        "stand.",
    );
  }
  if (parsed.board !== board) {
    throw new Error(
      debugStr`$quote,long${path} records Topics of the board ` +
        debugStr`$quote,long${parsed.board}, not of $quote,long${board}.`,
    );
  }
  return new Map(Object.entries(parsed.topics));
}

/** Writes `topics` to the seen file at `path`, for the board `board`. */
async function saveSeen(
  path: string,
  board: string,
  topics: ReadonlyMap<string, Topic>,
): Promise<void> {
  const file: SeenFile = { board, topics: Object.fromEntries(topics) };
  await replaceFile(path, JSON.stringify(file));
}

/**
 * `topic`, one of the board's Topics `topics`, as a seen file records it,
 * given what it recorded before, `was`: without what CFC says of each part,
 * since what a change turns on is whether a part is shown, `withheld`; and
 * with only the references that `was` holds or that name one of `topics`, by
 * its address or its piece, since one naming a Topic not on the board yet is
 * reported once that Topic is.
 */
function recorded(
  { labels: _, ...topic }: Topic,
  topics: readonly Topic[],
  was: Topic | undefined,
): Topic {
  const onBoard = new Set(
    topics.flatMap(({ address, piece }) => [address, piece]),
  );
  return {
    ...topic,
    mentions: topic.mentions.filter((id) =>
      onBoard.has(id) || was?.mentions.includes(id)
    ),
    comments: topic.comments.map(({ labels: _, ...comment }) => comment),
    links: topic.links.map(({ labels: _, ...link }) => link),
  };
}

/** Whether `value` is what {@link saveSeen} writes. */
function isSeenFile(value: unknown): value is SeenFile {
  return isObjectNotArray(value) && typeof value.board === "string" &&
    isObjectNotArray(value.topics) &&
    Object.entries(value.topics).every(([address, topic]) =>
      isTopic(topic) && topic.address === address
    );
}

/** Whether `value` is a Topic as {@link recorded} records one. */
function isTopic(value: unknown): value is Topic {
  return isObjectNotArray(value) &&
    strings(value, [
      "number",
      "address",
      "piece",
      "title",
      "body",
      "createdBy",
    ]) &&
    numbers(value, ["createdAt", "updatedAt", "lastActivityAt"]) &&
    (value.withheld === undefined || value.withheld === true) &&
    Array.isArray(value.mentions) &&
    value.mentions.every((id) => typeof id === "string") &&
    Array.isArray(value.comments) && value.comments.every(isComment) &&
    Array.isArray(value.links) && value.links.every(isLink);
}

/** Whether `value` is a comment as {@link recorded} records one. */
function isComment(value: unknown): value is TopicComment {
  return isObjectNotArray(value) && strings(value, ["author", "body"]) &&
    numbers(value, ["sentAt"]) && optionalNumbers(value, ["editedAt"]) &&
    shared(value);
}

/** Whether `value` is a link as {@link recorded} records one. */
function isLink(value: unknown): value is TopicLink {
  return isObjectNotArray(value) &&
    strings(value, ["kind", "url", "label", "addedBy"]) &&
    optionalNumbers(value, ["addedAt"]) && shared(value);
}

/**
 * Helper for {@link isComment} and {@link isLink}, which checks what comments
 * and links share.
 */
function shared(value: ReadonlyRecord): boolean {
  return typeof value.removed === "boolean" &&
    optionalNumbers(value, ["removedAt"]) &&
    (value.withheld === undefined || value.withheld === true);
}

function strings(value: ReadonlyRecord, keys: string[]): boolean {
  return keys.every((key) => typeof value[key] === "string");
}

function numbers(value: ReadonlyRecord, keys: string[]): boolean {
  return keys.every((key) => typeof value[key] === "number");
}

function optionalNumbers(
  value: ReadonlyRecord,
  keys: string[],
): boolean {
  return keys.every((key) =>
    value[key] === undefined || typeof value[key] === "number"
  );
}
