/**
 * The command-line client for the team's Topics board: search, read, and write
 * Topics in one command each, run as `deno task topics` from a labs checkout.
 * `skills/topics/SKILL.md` is how to use it; `README.md` beside this file is
 * how it works.
 *
 * Reads come from a local copy of the board that every command first brings
 * up to date. Writes run the Topics verbs through the checkout's own
 * `cf piece call`, then refresh the copy and check that the write reads back.
 * Each write is a fresh invocation and announces its id before it dispatches;
 * naming that id again with `--invocation` settles on the first outcome
 * rather than writing twice, which is how a write whose answer was lost is
 * recovered.
 */

import { parseArgs } from "@std/cli/parse-args";
import { dirname } from "@std/path/dirname";
import { fromFileUrl } from "@std/path/from-file-url";
import { join } from "@std/path/join";
import { resolve } from "@std/path/resolve";
import { debugStr } from "@commonfabric/data-model";
import {
  defaultDisplayFit,
  type LabelDisplayFit,
} from "@commonfabric/html/display-fit-atoms";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { urlToAppView } from "@commonfabric/navigation";
import { hashStringForEntityAddress } from "@commonfabric/runner/entity-kind";
import {
  parseCellReference,
  type ReferenceParts,
} from "@commonfabric/runner/shared";

import {
  FIELDS,
  formatTopic,
  formatTopicLine,
  type Now,
  type SearchScope,
  searchTopics,
  type ThreadWindow,
  type Topic,
  topicRecord,
} from "./mirror.ts";
import {
  boardFile,
  copySource,
  identityDid,
  loadMirror,
  openDocSource,
  type OpenedDocSource,
  type OpenedSession,
  openSession,
  type Refreshed,
  refreshMirror,
  resolvePieces,
  saveMirror,
  spaceDid,
} from "./sync.ts";
import { redact } from "./labels.ts";
import type { Opening, WriteOutcome, WriteRequest } from "./browser.ts";
import type { Programs } from "./browse.ts";
import { FOLLOWED_KINDS, followTopics, recordSeen } from "./follow.ts";
import { similarTopics } from "./similar.ts";
import {
  type Clock,
  consoleTerminal,
  systemClock,
  type Terminal,
  watchBoard,
} from "./watch.ts";

/** The board this client addresses unless the environment names another. */
const DEFAULT_BOARD = {
  apiUrl: "https://estuary.saga-castor.ts.net",
  space: "did:key:z6Mkky5eGsGLSjX6Pjc6hnX9yHsisYupwLX4Gh98KoaMKptK",
  board: "of:fid1:_J-gfw4TTpzgbtQPhQLPqmKAiVqbyuQ2Gl93CwaM9gE",
};

/** The checkout's `cf` launcher, which writes run. */
const LAUNCHER = fromFileUrl(
  new URL("../../../../runtime/cli/launcher.ts", import.meta.url),
);

/** What a write's report adds when an earlier run had already made it. */
const REPEATED = ", by an earlier run of this invocation";

/** Topics a search lists unless told otherwise. */
const DEFAULT_LIMIT = 20;

/** The options a command takes, from its flags and environment. */
export interface TopicsOptions {
  identity?: string;
  agentName?: string;
  offline?: boolean;
  invocation?: string;

  /**
   * The seen file `follow` reads, in which a write records the Topic it
   * writes to as it was read before the write, when the file does not hold
   * it yet.
   */
  seen?: string;
}

/** The board, its connection, and where the client keeps its files. */
export interface Board {
  apiUrl: string;
  space: string;
  identity: string;
  board: string;

  /** Where the board's local copy is kept. */
  mirror: string;

  /** Where the invocation session writes are chosen within is kept. */
  session: string;
}

/** What one run of a program produced. */
export interface ProgramRun {
  code: number;
  stdout: string;
  stderr: string;
}

/** The effects the client has, injectable so the commands run in a test. */
export interface TopicsDeps {
  openDocSource: (board: Board) => Promise<OpenedDocSource>;

  /** Opens the session `watch` follows the board over. */
  openSession: (board: Board) => Promise<OpenedSession>;

  /**
   * The terminal `watch` takes over, and the clock it animates by and a
   * listing tells how long ago a Topic was active by.
   */
  terminal: Terminal;
  clock: Clock;

  /** The time zone a listing gives the day a Topic was last active in. */
  timeZone: string;

  /** The `cf` launcher writes are run through. */
  launcher: string;

  /** Runs `program` as {@link runProgram} does. */
  run: typeof runProgram;

  /** Whether the deployment `board` is on runs its pieces itself. */
  serverExecutes: (board: Board) => Promise<boolean>;

  /** Where a write's text is read from when it is not an argument. */
  stdin: Pick<typeof Deno.stdin, "isTerminal" | "readable">;

  write: (text: string) => void;

  /** Where notes about the run go, apart from its output. */
  warn: (text: string) => void;

  env: (name: string) => string | undefined;

  /**
   * The programs `browse` opens an address in a web browser and puts text on
   * the clipboard with.
   */
  programs: Programs;

  /** The DID of the identity the keyfile at `path` holds, for `browse`. */
  identityDid: (path: string) => Promise<string>;
}

/**
 * The terminal browser and what it runs, which only the command that draws it
 * reads, since every other command starts without its modules.
 */
// deno-lint-ignore cf-imports/no-inline-module-import -- every other command starts without the terminal browser's modules
const loadBrowser = () => import("./browse.ts");

const defaultDeps: TopicsDeps = {
  openDocSource,
  openSession,
  terminal: consoleTerminal(Deno),
  clock: systemClock,
  timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone,
  launcher: LAUNCHER,
  run: runProgram,
  serverExecutes,
  stdin: Deno.stdin,
  write: console.log,
  warn: console.error,
  env: Deno.env.get,
  programs: systemPrograms(Deno.build.os),
  identityDid,
};

/**
 * The program that opens an address in a web browser, and the one that
 * puts text on the clipboard, on the operating system `os`.
 */
export function systemPrograms(os: typeof Deno.build.os): Programs {
  return os === "darwin"
    ? { open: ["open"], copy: ["pbcopy"] }
    : os === "windows"
    ? { open: ["explorer"], copy: ["clip"] }
    : { open: ["xdg-open"], copy: ["xclip", "-selection", "clipboard"] };
}

/**
 * Whether the deployment `board` is on publishes server execution. One that
 * cannot be asked counts as not running its pieces, and the `cf` command that
 * then runs the Topic reports what is wrong with it.
 */
export async function serverExecutes(board: Board): Promise<boolean> {
  try {
    const response = await fetch(new URL("/api/meta", board.apiUrl));
    const meta: unknown = await response.json();
    return isObjectNotArray(meta) && isObjectNotArray(meta.experimental) &&
      meta.experimental.serverExecution === true;
  } catch {
    return false;
  }
}

/**
 * Runs the Deno program at `program` with `args`, the variables in `env` added
 * to this process's environment, and `stdin` on its standard input, and
 * returns what it wrote and how it exited.
 */
export async function runProgram(
  program: string,
  args: readonly string[],
  env: Record<string, string>,
  stdin: string,
): Promise<ProgramRun> {
  const child = new Deno.Command(Deno.execPath(), {
    args: [
      "run",
      "--allow-run",
      "--allow-env",
      "--allow-read",
      program,
      ...args,
    ],
    env,
    stdin: "piped",
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  // Fed and drained at once, so that neither side waits on a full pipe.
  const writer = child.stdin.getWriter();
  const [{ code, stdout, stderr }] = await Promise.all([
    child.output(),
    writer.write(new TextEncoder().encode(stdin)).then(() => writer.close())
      .catch(() => {
        // A child that exits without reading its input leaves the write to
        // fail; its exit code and output say why.
      }),
  ]);
  const decoder = new TextDecoder();
  return {
    code,
    stdout: decoder.decode(stdout),
    stderr: decoder.decode(stderr),
  };
}

/** Everything `stdin` holds, or `undefined` when it is a terminal. */
export async function stdinText(
  stdin: Pick<typeof Deno.stdin, "isTerminal" | "readable">,
): Promise<string | undefined> {
  return stdin.isTerminal()
    ? undefined
    : await new Response(stdin.readable).text();
}

/**
 * The board `TOPICS_API_URL`, `TOPICS_SPACE`, and `TOPICS_BOARD` name, the
 * team's by default, read as the identity `options` names.
 */
function boardFrom(deps: TopicsDeps, options: TopicsOptions): Board {
  const { env } = deps;
  const apiUrl = env("TOPICS_API_URL") ?? DEFAULT_BOARD.apiUrl;
  const space = env("TOPICS_SPACE") ?? DEFAULT_BOARD.space;
  const board = (env("TOPICS_BOARD") ?? DEFAULT_BOARD.board).replace(/^\//, "");
  return {
    apiUrl,
    space,
    // `deno task` runs this script from the checkout's root and `cf` from
    // where the command was typed, so a relative path is made absolute
    // against the latter before either reads it.
    identity: resolve(
      env("INIT_CWD") ?? Deno.cwd(),
      options.identity ?? env("CF_IDENTITY") ??
        join(env("HOME") ?? ".", ".config/commonfabric/identity.key"),
    ),
    board,
    mirror: boardFile("copy", apiUrl, space, board, env),
    session: boardFile("session", apiUrl, space, board, env),
  };
}

/**
 * The board's Topics, from its copy brought up to date first; from the copy
 * as it stands when `offline` is set; or, when `rebuild` is set, from a new
 * copy that reads the whole board again.
 */
async function readTopics(
  deps: TopicsDeps,
  board: Board,
  { offline = false, rebuild = false } = {},
): Promise<Read> {
  const data = rebuild
    ? { pieces: {}, docs: {} }
    : await loadMirror(board.mirror);
  if (offline) {
    if (data.space === undefined) {
      throw new Error(
        "There is no local copy of the board yet: run without `--offline`.",
      );
    }
    const refreshed = await refreshMirror(
      data,
      board.board,
      copySource(data.space),
    );
    return read(deps, refreshed, board, data.space);
  }
  const source = await deps.openDocSource(board);
  try {
    const refreshed = await refreshMirror(data, board.board, source);
    await saveMirror(board.mirror, data);
    return read(deps, refreshed, board, source.space);
  } finally {
    await source.close();
  }
}

/**
 * The board's Topics as {@link readTopics} reads them, less what the
 * default display ceiling for the identity reading them does not admit:
 * output is a display no authored policy covers, as `watch` is.
 */
async function shownTopics(
  deps: TopicsDeps,
  board: Board,
  options: { offline?: boolean } = {},
): Promise<Read> {
  const read = await readTopics(deps, board, options);
  return {
    ...read,
    topics: redact(read.topics, await displayFit(deps, board)),
  };
}

/**
 * What output shows to the identity `board` reads as: what the default
 * display ceiling for it admits, or, with no identity to read, as offline
 * a keyfile need not be, what names no one.
 */
async function displayFit(
  deps: TopicsDeps,
  board: Board,
): Promise<LabelDisplayFit> {
  let viewer: string | undefined;
  try {
    viewer = await deps.identityDid(board.identity);
  } catch {
    viewer = undefined;
  }
  return defaultDisplayFit(viewer);
}

/** The board's Topics, and where a reference may say the board is. */
interface Read extends Refreshed {
  /**
   * The names of the board's space: the one configured, then its DID, the
   * one it is read under.
   */
  spaces: string[];

  /** The server the board is on. */
  apiUrl: string;
}

/**
 * Helper for {@link readTopics}, which reports Topics that read as blank and
 * records the board's server and the two names of its space: the one `board`
 * gives and `space`, the one the copy was read under.
 */
function read(
  deps: TopicsDeps,
  refreshed: Refreshed,
  board: Board,
  space: string,
): Read {
  if (refreshed.unreached.length > 0) {
    deps.warn(
      "These board entries lead to no Topic piece the copy has read, so " +
        "they are left out: " +
        refreshed.unreached.map((number) => `top/${number}`).join(", "),
    );
  }
  if (refreshed.unreadable.length > 0) {
    deps.warn(
      "These Topics are not stored where this client reads a Topic's title, " +
        "comments, and links, so they show blank; the deployed Topics " +
        "pattern may store Topics differently: " +
        refreshed.unreadable.map((number) => `top/${number}`).join(", "),
    );
  }
  return { ...refreshed, spaces: [board.space, space], apiUrl: board.apiUrl };
}

/**
 * The Topic `reference` names among `topics`: a number, written `42` or `#42`,
 * or `top/42` alone or after `/` or `//<space>/`; an address, written `fid1:…`
 * or `of:fid1:…`, alone or after `/` or `//<space>/`; the URL of the board
 * server's page for either; or any other part of the Topic's address or its
 * piece's address, `/of:fid1:…`, that is part of no other Topic's and quotes
 * enough of the id, such as the end of the id.
 *
 * @throws Error naming the Topic when the board has none by that name, or
 * saying why `reference` names no Topic on this board.
 */
export function findTopic(
  read: Pick<Read, "topics" | "spaces" | "apiUrl">,
  reference: string,
): Topic {
  const topic = lookUp(read, reference);
  if (topic === undefined) {
    throw new Error(`The board has no Topic ${topicName(reference)}.`);
  }
  return topic;
}

/** Helper for {@link findTopic}, which is `undefined` for no such Topic. */
function lookUp(
  read: Pick<Read, "topics" | "spaces" | "apiUrl">,
  reference: string,
): Topic | undefined {
  return opening(read, reference).find(read.topics);
}

/**
 * How to find the Topic `reference` names on the board at `where`, as
 * written in {@link findTopic}: its name in a message, and how to find it
 * among the board's Topics.
 *
 * @throws Error saying why `reference` names no Topic on this board, at once
 * where that does not turn on the board's Topics, and from `find` where it
 * does.
 */
function opening(
  where: Pick<Read, "spaces" | "apiUrl">,
  reference: string,
): Opening {
  const refused = (error: unknown) =>
    new Error(
      debugStr`$quote,long${reference} names no Topic on this board: ` +
        describeFailure(error),
      { cause: error },
    );
  let is: (topic: Topic) => boolean;
  try {
    is = matcher(where, reference);
  } catch (error) {
    throw refused(error);
  }
  return {
    name: topicName(reference),
    find: (topics) => {
      const topic = topics.find(is);
      if (topic !== undefined || !quotesAnId(reference)) return topic;
      const holding = topics.filter(({ address, piece }) =>
        [address, piece].some((id) => `/${id}`.includes(reference))
      );
      if (holding.length <= 1) return holding[0];
      throw refused(
        new Error(
          "it is part of the address or piece address of each of " +
            holding.map((topic) => `top/${topic.number}`).join(", ") + ".",
        ),
      );
    },
  };
}

/**
 * The fewest characters of an id a reference quotes to name a Topic by part
 * of its address, so that a short or mistyped one is not read as some other
 * Topic's.
 */
const QUOTED_ID_LENGTH = 8;

/**
 * Whether `reference` may name a Topic by part of its address: it is not a
 * number, and it ends in at least {@link QUOTED_ID_LENGTH} characters after
 * its last `:`.
 */
function quotesAnId(reference: string): boolean {
  return numberName(reference) === undefined &&
    reference.length - reference.lastIndexOf(":") - 1 >= QUOTED_ID_LENGTH;
}

/**
 * Helper for {@link opening}, which is a test for the Topic `reference` names.
 *
 * @throws Error saying why `reference` names no Topic on this board.
 */
function matcher(
  { spaces, apiUrl }: Pick<Read, "spaces" | "apiUrl">,
  reference: string,
): (topic: Topic) => boolean {
  const parts = referenceParts(apiUrl, numberName(reference) ?? reference);
  if (parts.space !== undefined && !spaces.includes(parts.space)) {
    throw new Error(
      `it names the space ${parts.space}, not the board's, ${spaces[0]}.`,
    );
  }
  const plain = (parts.member ?? "result") === "result" &&
    parts.pin === undefined && (parts.scope ?? "space") === "space";
  if (plain && parts.id === "top" && parts.path.length === 1) {
    return (t) => t.number === parts.path[0];
  }
  if (!plain || !parts.id || parts.path.length > 0) {
    throw new Error("it names neither a Topic's number nor a piece.");
  }
  const id = `of:${hashStringForEntityAddress(parts.id)}`;
  return (t) => t.address === id || t.piece === id;
}

/**
 * Helper for {@link matcher}, which reads the URL of a page on the server at
 * `apiUrl`, or a cell reference, with the leading `/` that roots it optional.
 */
function referenceParts(apiUrl: string, reference: string): ReferenceParts {
  const url = URL.parse(reference);
  if (url?.protocol !== "http:" && url?.protocol !== "https:") {
    return parseCellReference(
      reference.startsWith("/") ? reference : `/${reference}`,
    );
  }
  const server = new URL(apiUrl).origin;
  if (url.origin !== server) {
    throw new Error(
      `it is a page on ${url.origin}, not on the board's server, ${server}.`,
    );
  }
  const view = urlToAppView(url);
  if ("builtin" in view) return { id: "", path: [] };
  return {
    space: "spaceName" in view ? view.spaceName : view.spaceDid,
    id: view.pieceSlug ?? view.pieceId ?? "",
    scope: view.pieceScope,
    path: view.pieceMember === undefined
      ? view.piecePath ?? []
      : [view.pieceMember, ...view.pieceExtraPath?.split("/") ?? []],
  };
}

/** A Topic named by its number, with the space it is in or without. */
const NUMBERED = /^(?:\/\/([^/]+)\/)?(?:top\/|#)?(\d+)$/;

/** How a message names the Topic `reference` names: `top/42`, or the address. */
function topicName(reference: string): string {
  return numberName(reference) ?? debugStr`$quote,long${reference}`;
}

/**
 * `reference` written as `top/42`, or as `//<space>/top/42` when it names its
 * space, if it names a Topic by its number alone.
 */
function numberName(reference: string): string | undefined {
  const [, space, number] = NUMBERED.exec(reference) ?? [];
  return number === undefined
    ? undefined
    : `${space === undefined ? "" : `//${space}/`}top/${number}`;
}

/**
 * The text a command takes, such as a write's body: the argument given, else
 * everything on stdin.
 */
async function textFrom(
  deps: TopicsDeps,
  given: string | undefined,
  what: string,
): Promise<string> {
  const text = given ?? await stdinText(deps.stdin) ?? "";
  if (text.trim() === "") {
    throw new Error(
      `Give the ${what} as an argument or on stdin.`,
    );
  }
  return text;
}

function agentFrom(deps: TopicsDeps, options: TopicsOptions): string {
  const agent = (options.agentName ?? deps.env("CF_AGENT_NAME"))?.trim();
  if (!agent) {
    throw new Error(
      "A write names the agent making it: pass `--agent-name <name>` or " +
        "set `CF_AGENT_NAME`.",
    );
  }
  return agent;
}

/**
 * The invocation session this machine's writes to `board` are chosen within,
 * minted on first use into a file only its owner can read.
 */
export async function writeSession(
  board: Pick<Board, "session">,
): Promise<string> {
  const path = board.session;
  await Deno.mkdir(dirname(path), { recursive: true });
  // Linking a finished file into place mints the session atomically: a
  // second run, or a concurrent one, finds the name taken and reads the
  // session already there.
  const minted = join(dirname(path), `.${crypto.randomUUID()}.tmp`);
  await Deno.writeTextFile(minted, crypto.randomUUID(), { mode: 0o600 });
  try {
    await Deno.link(minted, path);
  } catch (error) {
    if (!(error instanceof Deno.errors.AlreadyExists)) throw error;
  } finally {
    await Deno.remove(minted);
  }
  return (await Deno.readTextFile(path)).trim();
}

/** One write: the verb, the piece it is called on, and its payload. */
interface Write {
  target: string;
  verb: string;
  payload: Record<string, unknown>;

  /** The result's projection, for a verb whose result is read. */
  resultSchema?: string;
}

/** What a write that settled produced. */
interface Written {
  result: unknown;

  /** The invocation's id. */
  invocation: string;

  /** Whether an earlier run of the same invocation had already made it. */
  repeated: boolean;
}

/** The variables that point `cf` at `board`, as the identity it names. */
function cfEnv(board: Board): Record<string, string> {
  return {
    CF_API_URL: board.apiUrl,
    CF_SPACE: board.space,
    CF_IDENTITY: board.identity,
  };
}

/**
 * Runs `cf` with `args` against `board`, failing with what it wrote to
 * standard error when it fails.
 */
async function cf(
  deps: TopicsDeps,
  board: Board,
  args: readonly string[],
  env: Record<string, string> = {},
  stdin = "",
): Promise<ProgramRun> {
  // The launcher takes options of its own; `--` hands the rest to `cf`.
  const run = await deps.run(
    deps.launcher,
    ["--", ...args],
    { ...cfEnv(board), ...env },
    stdin,
  );
  if (run.code !== 0) {
    // `cf` names the invocation session as it dispatches; the session stays
    // in its file rather than in a report.
    const report = run.stderr.split("\n").filter((line) =>
      !line.startsWith("session: ")
    ).join("\n").trim();
    throw new Error(`\`cf ${args.slice(0, 2).join(" ")}\` failed:\n${report}`);
  }
  return run;
}

/**
 * Makes `write` as the invocation `options.invocation` names, or a fresh one,
 * through `cf piece call`, and runs `settle` over what it produced. The
 * invocation's id is announced before the write dispatches, and a failure
 * once it has dispatched, which may have committed, says how to settle it by
 * naming the id again.
 */
async function invoke<T>(
  deps: TopicsDeps,
  board: Board,
  options: TopicsOptions,
  { target, verb, payload, resultSchema }: Write,
  settle: (written: Written) => Promise<T>,
): Promise<T> {
  if (options.invocation?.trim() === "") {
    throw new Error("`--invocation` names an invocation id.");
  }
  const id = options.invocation ?? `topics-${crypto.randomUUID()}`;
  const session = await writeSession(board);
  deps.warn(
    `Writing as invocation ${id}; if no answer arrives, run the same ` +
      `command with \`--invocation ${id}\` to settle it.`,
  );
  // How far a failed call got decides what it leaves unknown. `cf piece call`
  // names the phase it reached; only one that never dispatched cannot have
  // committed, so any other failure, named or not, names this id to settle it.
  const unsettled = (error: unknown): Error => {
    const message = describeFailure(error);
    const phases = [...message.matchAll(/^invocation: \S+ phase: (\S+)$/gm)];
    return phases.at(-1)?.[1] === "initial_sync"
      ? new Error(message, { cause: error })
      : new UnsettledWrite(
        `${message}\nThe write may have committed: run the same command ` +
          `with \`--invocation ${id}\` to settle it without writing twice.`,
        { reason: message, cause: error },
      );
  };
  let stdout: string;
  try {
    ({ stdout } = await cf(
      deps,
      board,
      [
        "piece",
        "call",
        "--cell",
        `/${target}`,
        "--invocation",
        id,
        verb,
        "-",
        ...(resultSchema === undefined ? [] : ["--", "--schema", resultSchema]),
      ],
      { CF_INVOCATION_SESSION: session },
      JSON.stringify(payload),
    ));
  } catch (error) {
    throw unsettled(error);
  }
  let outcome: unknown;
  try {
    outcome = JSON.parse(stdout);
  } catch {
    throw unsettled(debugStr`\`${verb}\` answered $quote,long${stdout}.`);
  }
  if (!isObjectNotArray(outcome) || outcome.status !== "settled") {
    throw unsettled(
      debugStr`\`${verb}\` did not settle: $quote,long${outcome}.`,
    );
  }
  try {
    return await settle({
      result: outcome.result,
      invocation: id,
      repeated: outcome.deduplicated === true,
    });
  } catch (error) {
    // The write settled, so whatever failed after it leaves the write
    // made: running the Topic or reading the board again is finished by
    // naming the invocation again, which a write that reads back otherwise
    // than it was made cannot be.
    throw error instanceof UnsettledWrite || error instanceof UnconfirmedWrite
      ? error
      : new UnsettledWrite(
        describeFailure(error),
        { reason: describeFailure(error), cause: error },
      );
  }
}

/**
 * A write that settled and does not read back as it was made, which naming
 * its invocation again cannot change: something else changed the Topic
 * since, or the deployed board stores it otherwise.
 */
export class UnconfirmedWrite extends Error {
  constructor(message: string) {
    super(message);
    this.name = "UnconfirmedWrite";
  }
}

/**
 * A write that failed once it may have committed: naming its invocation
 * again settles it without writing twice.
 */
export class UnsettledWrite extends Error {
  readonly #reason: string;

  /**
   * A write that failed for `reason`, saying `message`, which may add how to
   * settle it from the command line.
   */
  constructor(
    message: string,
    { reason, cause }: { reason: string; cause: unknown },
  ) {
    super(message, { cause });
    this.name = "UnsettledWrite";
    this.#reason = reason;
  }

  /** What went wrong, without how to settle it from the command line. */
  get reason(): string {
    return this.#reason;
  }
}

/**
 * Runs the Topic at `cell` to completion once, after the write `written` to
 * it. The board lists each Topic with a comment count and a last activity
 * that the Topic derives and stores only when a run of it completes, and
 * `cf piece call` returns before that. A deployment that runs its pieces itself
 * has that run in hand already, and this asks for nothing.
 */
async function step(
  deps: TopicsDeps,
  board: Board,
  cell: string,
  written: Written,
) {
  if (await deps.serverExecutes(board)) return;
  try {
    await cf(deps, board, ["piece", "step", "--cell", cell]);
  } catch (error) {
    const reason = `${describeFailure(error)}\nThe write was made, but the ` +
      `board will not show it until ${cell} runs`;
    throw new UnsettledWrite(
      `${reason}: run the same command with ` +
        `\`--invocation ${written.invocation}\` to run it without writing ` +
        "again.",
      { reason: `${reason}.`, cause: error },
    );
  }
}

/**
 * Refreshes the copy after a write and prints the Topic it wrote to, which
 * `find` finds in what reads back, failing when `wrote` does not hold of it.
 */
async function confirm(
  deps: TopicsDeps,
  board: Board,
  find: (read: Read) => Topic | Promise<Topic>,
  wrote: (topic: Topic) => boolean | Promise<boolean>,
  done: (topic: Topic) => string,
): Promise<Topic> {
  const topic = await find(await readTopics(deps, board));
  if (!await wrote(topic)) {
    throw new UnconfirmedWrite(
      `The write settled but does not read back on top/${topic.number}.`,
    );
  }
  const [shown] = redact([topic], await displayFit(deps, board));
  deps.write(`${done(shown)}\n${formatTopicLine(shown, nowFor(deps))}`);
  return shown;
}

/**
 * Writes to the Topic `reference` names with `verb`, then confirms the write
 * reads back.
 */
async function writeTopic(
  deps: TopicsDeps,
  options: TopicsOptions,
  reference: string,
  verb: string,
  payload: (agentName: string) => Record<string, unknown>,
  wrote: (before: Topic, after: Topic, repeated: boolean) => boolean,
  done: string,
): Promise<void> {
  const board = boardFrom(deps, options);
  const agentName = agentFrom(deps, options);
  const read = await readTopics(deps, board);
  const target = findTopic(read, reference);
  if (options.seen !== undefined) {
    const [shown] = redact([target], await displayFit(deps, board));
    await recordSeen(
      options.seen,
      board.board,
      [shown],
      read.topics,
      (_, was) => was === undefined,
    );
  }
  await invoke(
    deps,
    board,
    options,
    { target: target.address, verb, payload: payload(agentName) },
    async (written) => {
      const { repeated } = written;
      await step(deps, board, `/${target.address}`, written);
      await confirm(
        deps,
        board,
        (read) => findTopic(read, target.number),
        (after) => wrote(target, after, repeated),
        () => `${done} top/${target.number}${repeated ? REPEATED : ""}.`,
      );
    },
  );
}

/** Runs the `search` command. */
export async function searchAction(
  options: TopicsOptions & SearchScope & { limit?: number; json?: boolean },
  terms: string[],
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  const { topics } = await shownTopics(
    deps,
    boardFrom(deps, options),
    { offline: options.offline },
  );
  const hits = searchTopics(topics, terms.map(patternOf), options);
  const limit = options.limit ?? DEFAULT_LIMIT;
  const listed = hits.slice(0, limit);
  if (options.json) {
    deps.write(JSON.stringify(
      {
        matching: hits.length,
        topics: listed.map(({ topic, snippets }) => ({
          ...listing(topic),
          matches: snippets,
        })),
      },
      null,
      2,
    ));
    return;
  }
  const lines = listed.flatMap(({ topic, snippets }) => [
    formatTopicLine(topic, nowFor(deps)),
    ...snippets.map((snippet) => `    ${snippet}`),
  ]);
  lines.push(
    hits.length > limit
      ? `${hits.length} Topics match; these are the ${limit} most recently ` +
        "active (`--limit` lists more)."
      : `${hits.length} of ${topics.length} Topics match.`,
  );
  deps.write(lines.join("\n"));
}

/** Runs the `similar` command. */
export async function similarAction(
  options: TopicsOptions & Pick<SearchScope, "exclude"> & {
    limit?: number;
    json?: boolean;
  },
  given: string | undefined,
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  const text = await textFrom(deps, given, "text");
  const { topics } = await shownTopics(
    deps,
    boardFrom(deps, options),
    { offline: options.offline },
  );
  const hits = similarTopics(topics, text, options);
  const limit = options.limit ?? DEFAULT_LIMIT;
  const listed = hits.slice(0, limit);
  if (options.json) {
    deps.write(JSON.stringify(
      {
        matching: hits.length,
        topics: listed.map(({ topic, similarity, shared }) => ({
          ...listing(topic),
          similarity,
          shared,
        })),
      },
      null,
      2,
    ));
    return;
  }
  const lines = listed.flatMap(({ topic, similarity, shared }) => [
    formatTopicLine(topic, nowFor(deps)),
    `    similarity ${similarity.toPrecision(2)}; shared words: ${
      shared.join(", ")
    }`,
  ]);
  lines.push(
    hits.length > limit
      ? `${hits.length} Topics share words with the text; these are the ` +
        `${limit} most like it (\`--limit\` lists more).`
      : `${hits.length} of ${topics.length} Topics share words with the text.`,
  );
  deps.write(lines.join("\n"));
}

/** What a listing in JSON says of `topic`, beyond why it is listed. */
function listing(topic: Topic) {
  return {
    number: topic.number,
    address: `/${topic.address}`,
    title: topic.title,
    createdAt: topic.createdAt,
    createdBy: topic.createdBy,
    lastActivityAt: topic.lastActivityAt,
    comments: topic.comments.filter((c) => !c.removed).length,
  };
}

/**
 * The case-insensitive pattern `term` is, or that matches it literally when
 * it is not a valid regular expression.
 */
function patternOf(term: string): RegExp {
  try {
    return new RegExp(term, "i");
  } catch {
    return new RegExp(RegExp.escape(term), "i");
  }
}

/**
 * Runs the `show` command: prints each Topic named that the board holds, in
 * the order named, then fails naming any it does not. A reference that names
 * no Topic on this board, such as one in another space, fails the command
 * before anything is printed.
 */
export async function showAction(
  options: TopicsOptions & { window?: ThreadWindow; json?: boolean },
  references: readonly string[],
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  const board = boardFrom(deps, options);
  const read = await shownTopics(deps, board, { offline: options.offline });
  const found = references.map((reference) => lookUp(read, reference));
  const present = found.flatMap((topic) => topic === undefined ? [] : [topic]);
  if (options.json) {
    deps.write(JSON.stringify(
      present.map((topic) => topicRecord(topic, options.window)),
      null,
      2,
    ));
  } else if (present.length > 0) {
    deps.write(
      present.map((topic) =>
        formatTopic(topic, `/${topic.address}`, options.window)
      ).join("\n\n"),
    );
  }
  if (options.seen !== undefined) {
    // Shown whole, so read whole, whatever the file held.
    await recordSeen(
      options.seen,
      board.board,
      present,
      read.topics,
      () => true,
    );
  }
  const missing = references.filter((_, index) => found[index] === undefined);
  if (missing.length > 0) {
    throw new Error(
      `The board has no ${missing.length === 1 ? "Topic" : "Topics"} ` +
        `${missing.map(topicName).join(", ")}.`,
    );
  }
}

/** The moment a listing is made at, and the time zone it is read in. */
function nowFor(deps: TopicsDeps): Now {
  return { now: deps.clock.now(), timeZone: deps.timeZone };
}

/** Runs the `sync` command. */
export async function syncAction(
  options: TopicsOptions & { rebuild?: boolean },
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  const board = boardFrom(deps, options);
  const { topics, fetched } = await readTopics(deps, board, {
    rebuild: options.rebuild,
  });
  deps.write(
    `${topics.length} Topics; the server sent ${fetched} changed ` +
      `documents.\nLocal copy: ${board.mirror}`,
  );
}

/**
 * Runs the `new` command, recording the Topic as filed, with no comments,
 * links, or references, in the seen file `options.seen` names, if any.
 */
export async function newAction(
  options: TopicsOptions,
  title: string,
  body: string | undefined,
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  const board = boardFrom(deps, options);
  const agentName = agentFrom(deps, options);
  const text = await textFrom(deps, body, "body");
  await invoke(
    deps,
    board,
    options,
    {
      target: board.board,
      verb: "addTopic",
      payload: { title, body: text, agentName },
      // Only the address: a selection of nothing but addresses is answered
      // from the stored links, without the pattern graph any other selection
      // runs. The Topic's number comes back with the copy refreshed below.
      resultSchema: JSON.stringify({
        properties: { topic: { $link: true } },
      }),
    },
    async (written) => {
      const { result, repeated } = written;
      const topic = isObjectNotArray(result) && isObjectNotArray(result.topic)
        ? result.topic.$link
        : undefined;
      if (typeof topic !== "string") {
        throw new Error(
          "`addTopic` settled without naming the Topic it created.",
        );
      }
      await step(deps, board, topic, written);
      const created = await confirm(
        deps,
        board,
        (read) => createdTopic(deps, board, read, topic),
        (created) => created.title === title.trim(),
        (created) =>
          `Created top/${created.number} (${topic})${
            repeated ? REPEATED : ""
          }.`,
      );
      if (options.seen !== undefined) {
        const filed = { ...created, comments: [], links: [], mentions: [] };
        await recordSeen(
          options.seen,
          board.board,
          [filed],
          [],
          (_, was) => was === undefined,
        );
      }
    },
  );
}

/**
 * The Topic among those `read` holds that `addTopic` answered `address` for.
 * A board that keeps a list answers with the address it names the Topic by.
 * One that keeps a collection names a Topic by its piece and may answer with
 * a document that leads to it, so an address that is no Topic's is followed
 * to its piece.
 *
 * @throws Error when the board has no such Topic.
 */
async function createdTopic(
  deps: TopicsDeps,
  board: Board,
  read: Read,
  address: string,
): Promise<Topic> {
  const named = lookUp(read, address);
  if (named !== undefined) return named;
  const { id } = referenceParts(read.apiUrl, address);
  const answered = `of:${hashStringForEntityAddress(id)}`;
  const source = await deps.openDocSource(board);
  try {
    const { resolved } = await resolvePieces(source, [answered]);
    const piece = resolved.get(answered)?.piece;
    return read.topics.find((topic) => topic.piece === piece) ??
      findTopic(read, address);
  } finally {
    await source.close();
  }
}

/** Runs the `comment` command. */
export async function commentAction(
  options: TopicsOptions,
  reference: string,
  body: string | undefined,
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  const text = await textFrom(deps, body, "comment");
  // A comment like an earlier one confirms nothing: the count has to grow,
  // unless an earlier run of this invocation already made it.
  const like = (topic: Topic) =>
    topic.comments.filter((c) => c.body.trim() === text.trim() && !c.removed)
      .length;
  await writeTopic(
    deps,
    options,
    reference,
    "addComment",
    (agentName) => ({ body: text, agentName }),
    (before, after, repeated) => like(after) > (repeated ? 0 : like(before)),
    "Commented on",
  );
}

/** Runs the `body` command. */
export async function bodyAction(
  options: TopicsOptions,
  reference: string,
  body: string | undefined,
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  const text = await textFrom(deps, body, "body");
  await writeTopic(
    deps,
    options,
    reference,
    "setBody",
    (agentName) => ({ body: text, agentName }),
    (_, after) => after.body === text,
    "Replaced the body of",
  );
}

/** Runs the `title` command. */
export async function titleAction(
  options: TopicsOptions,
  reference: string,
  title: string,
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  await writeTopic(
    deps,
    options,
    reference,
    "setTitle",
    (agentName) => ({ title, agentName }),
    (_, after) => after.title === title.trim(),
    "Retitled",
  );
}

/** Runs the `link` command. */
export async function linkAction(
  options: TopicsOptions & { kind?: string },
  reference: string,
  url: string,
  label: string | undefined,
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  const like = (topic: Topic) => linksTo(topic, url);
  await writeTopic(
    deps,
    options,
    reference,
    "addLink",
    (agentName) => ({
      url,
      ...(options.kind === undefined ? {} : { kind: options.kind }),
      ...(label === undefined ? {} : { label }),
      agentName,
    }),
    (before, after, repeated) => like(after) > (repeated ? 0 : like(before)),
    "Linked",
  );
}

/** How many links of `topic` to `url` are present. */
function linksTo(topic: Topic, url: string): number {
  return topic.links.filter((l) => l.url === url.trim() && !l.removed).length;
}

/** Runs the `unlink` command. */
export async function unlinkAction(
  options: TopicsOptions,
  reference: string,
  url: string,
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  // `removeLink` takes back the most recently added link still present with
  // the address, so the count of those has to fall.
  const like = (topic: Topic) => linksTo(topic, url);
  await writeTopic(
    deps,
    options,
    reference,
    "removeLink",
    (agentName) => ({ url, agentName }),
    (before, after, repeated) =>
      repeated ? like(after) <= like(before) : like(after) < like(before),
    "Took back a link of",
  );
}

/** Runs the `mention` or `unmention` command. */
export async function mentionAction(
  options: TopicsOptions,
  verb: "mention" | "unmention",
  reference: string,
  other: string,
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  const board = boardFrom(deps, options);
  const read = await readTopics(deps, board);
  const from = findTopic(read, reference);
  const to = findTopic(read, other);
  // A reference is stored as whatever address it was given, and one piece
  // answers to several, so each is followed to its piece and compared there.
  const mentions = async (topic: Topic) => {
    const source = await deps.openDocSource(board);
    try {
      const { resolved } = await resolvePieces(source, topic.mentions);
      return [...resolved.values()].some(({ piece }) => piece === to.piece);
    } finally {
      await source.close();
    }
  };
  await invoke(
    deps,
    board,
    options,
    { target: from.address, verb, payload: { topic: `/${to.address}` } },
    async (written) => {
      const { repeated } = written;
      await step(deps, board, `/${from.address}`, written);
      await confirm(
        deps,
        board,
        (read) => findTopic(read, from.number),
        async (after) => await mentions(after) === (verb === "mention"),
        () =>
          `top/${from.number} ${verb === "mention" ? "now" : "no longer"} ` +
          `mentions top/${to.number}${repeated ? REPEATED : ""}.`,
      );
    },
  );
}

/** The options each command takes, beyond `--identity` and `--help`. */
const OPTIONS: Record<string, readonly string[]> = {
  search: ["limit", "offline", "in", "exclude", "json"],
  similar: ["limit", "offline", "exclude", "json"],
  show: ["offline", "json", "last", "comments-since", "seen"],
  sync: ["rebuild"],
  watch: [],
  follow: ["agent-name", "seen", "only", "match"],
  new: ["agent-name", "invocation", "seen"],
  comment: ["agent-name", "invocation", "seen"],
  body: ["agent-name", "invocation", "seen"],
  title: ["agent-name", "invocation", "seen"],
  link: ["agent-name", "invocation", "kind", "seen"],
  unlink: ["agent-name", "invocation", "seen"],
  browse: ["agent-name"],
  mention: ["invocation"],
  unmention: ["invocation"],
};

/** What `--help` prints. */
export const USAGE = `Usage: deno task -q topics <command> [options]

Search, read, and write the team's Topics board. Every command first brings a
local copy of the board up to date, asking the server only for documents that
changed. The copy lives under $XDG_CACHE_HOME (or ~/.cache), in
commonfabric/topics/.

Reading:
  search [term...]          The Topics matching every term, most recently
                            active first, with the lines that matched. A term
                            is a case-insensitive regular expression; with no
                            terms, the most recently active Topics.
      -n, --limit <count>   How many Topics to list (default ${DEFAULT_LIMIT}).
      --in <fields>         Match only in these, comma-separated: title,
                            body, comments, links, authors (default all).
      --exclude <pattern>   Leave out Topics whose title matches, such as
                            '^\\[(RESOLVED|DUPLICATE|OBSOLETE)'. Repeatable.
  similar [text]            The Topics most like the text, such as an issue
                            filed elsewhere or the body of a Topic about to be
                            filed, most similar first, with the words they
                            share. A Topic is compared by its title and body,
                            word for word; a word counts for more the fewer
                            Topics use it. Takes --limit and --exclude as
                            search does.
  show <topic>...           Each Topic as Markdown: body, links, and comments.
      --last <count>        Only the last this many comments of each.
      --comments-since <date>
                            Only comments sent since then: 2026-10-27 or
                            2026-10-27T14:00 in local time, or ...Z in UTC.
  sync                      Bring the copy up to date and say where it is.
      --rebuild             Read the whole board again.
  watch                     The board, live, on the whole terminal: each
                            change shown as it happens. q quits.
  follow <topic>...         Wait until one of the Topics changes, print
                            each change, and exit; run it again to go on
                            waiting. For a program, such as an agent's
                            background command, rather than a terminal.
      --seen <file>         Where what has been printed or left out of
                            each Topic is kept (required). A change made
                            since the file was last written is printed at
                            once; a Topic the file lacks is taken as seen
                            as it stands.
      --agent-name <name>   Leave out comments and links signed with this
                            name (default CF_AGENT_NAME).
      --only <kinds>        Only these kinds of change, comma-separated:
                            ${FOLLOWED_KINDS.slice(0, 5).join(", ")},
                            ${FOLLOWED_KINDS.slice(5).join(", ")}.
      --match <pattern>     Only changes whose text matches: a comment,
                            a new title or body, a link, or a Topic a
                            reference names.
                            A change --agent-name, --only, or --match
                            leaves out is taken as seen.
  browse [topic]            The board to read and write on the whole
                            terminal: a list searched as you type beside
                            a Topic read whole, live, with menus, the
                            mouse, and drafts kept until saved. F1 lists
                            its keys; Alt-X quits.
  --offline                 Read the copy as it stands (search, similar,
                            show).
  --json                    Print JSON for a program to read (search,
                            similar, show).

Writing:
  new <title> [body]        File a Topic.
  comment <topic> [body]    Add a comment to a Topic's thread.
  body <topic> [body]       Replace a Topic's body whole.
  title <topic> <title>     Rename a Topic.
  link <topic> <url> [label]
      --kind <kind>         Link kind: web (default) or pr.
  unlink <topic> <url>      Take back the newest link to the address.
  mention <topic> <other>   Record that one Topic references another.
  unmention <topic> <other> Remove those references.
  --seen <file>             Record the Topic in this file, which follow
                            --seen reads, unless the file holds it: as
                            filed, for new, and otherwise as read before
                            the write, so that following it prints every
                            change made since (new, comment, body, title,
                            link, unlink). show --seen records each Topic
                            as shown, replacing what the file holds; the
                            comments --last or --comments-since leave out
                            count as seen too.

A body or a text omitted from the arguments is read from stdin; give one that
begins with - there, or after --. A Topic is named by its number (42, #42,
top/42, //<space>/top/42), by its address (fid1:..., of:fid1:..., /of:fid1:...,
//<space>/of:fid1:...), by the URL of its page on the board's server, or by
any part of its address, other than a number, that holds at least
${QUOTED_ID_LENGTH} characters of its id and is part of no other Topic's address or
piece's address, such as the end of its id.

Writes of authored content need --agent-name <name> (or CF_AGENT_NAME). Every
write is a new one, and prints its invocation id before it is made. When a
write fails saying it may have committed, or its answer is lost, run the same
command with --invocation <id>: that settles on the first outcome, where
running it again without the id writes a second time.

The identity is --identity (-i), else CF_IDENTITY, else
~/.config/commonfabric/identity.key. TOPICS_API_URL, TOPICS_SPACE, and
TOPICS_BOARD name a board other than the team's on Estuary.`;

/** Runs the command `args` name. */
export async function main(
  args: readonly string[],
  deps: TopicsDeps = defaultDeps,
): Promise<void> {
  const flags = parseArgs([...args], {
    string: [
      "_",
      "identity",
      "agent-name",
      "invocation",
      "limit",
      "kind",
      "in",
      "exclude",
      "last",
      "comments-since",
      "seen",
      "only",
      "match",
    ],
    boolean: ["offline", "rebuild", "json", "help"],
    collect: ["exclude"],
    alias: { i: "identity", n: "limit", h: "help" },
    unknown: (arg) => {
      if (arg.startsWith("-")) {
        throw new Error(debugStr`Unknown option $quote${arg}; see \`--help\`.`);
      }
      return true;
    },
  });
  const [command, ...operands] = flags._.map(String);
  const options = {
    identity: flags.identity,
    agentName: flags["agent-name"],
    invocation: flags.invocation,
    offline: flags.offline,
    // Made absolute where the command was typed.
    seen: flags.seen === undefined
      ? undefined
      : resolve(deps.env("INIT_CWD") ?? Deno.cwd(), flags.seen),
  };
  // The operands a command takes, at least `min` and at most `max`.
  const take = (min: number, max: number): (string | undefined)[] => {
    if (operands.length < min || operands.length > max) {
      const range = min === max
        ? `${min}`
        : max === Infinity
        ? `at least ${min}`
        : `${min} to ${max}`;
      throw new Error(
        `\`${command}\` takes ${range} argument` +
          `${
            min === 1 && (max === 1 || max === Infinity) ? "" : "s"
          }; see \`--help\`.`,
      );
    }
    return operands;
  };
  // The positive whole number an option gives, if it gives one.
  const count = (option: "limit" | "last"): number | undefined => {
    const given = flags[option];
    if (given === undefined) return undefined;
    const value = Number(given);
    if (!(Number.isInteger(value) && value > 0)) {
      throw new Error(`\`--${option}\` takes a positive whole number.`);
    }
    return value;
  };
  // The names a comma-separated option gives, each one of `names`.
  const list = <T extends string>(
    option: "in" | "only",
    names: readonly T[],
  ): T[] | undefined =>
    flags[option]?.split(",").map((named) => {
      const name = names.find((name) => name === named.trim());
      if (name === undefined) {
        throw new Error(
          `\`--${option}\` takes a comma-separated list of ${
            names.join(", ")
          }.`,
        );
      }
      return name;
    });
  // Where a reference may say the board is, named before the board is read,
  // by either name of its space.
  const where = async (board: Board) => ({
    spaces: [board.space, await spaceDid(board.space)],
    apiUrl: board.apiUrl,
  });
  const agentName = (options.agentName ?? deps.env("CF_AGENT_NAME"))?.trim();
  if (flags.help || command === undefined) {
    deps.write(USAGE);
    return;
  }
  const allowed = OPTIONS[command];
  if (allowed === undefined) {
    throw new Error(
      debugStr`Unknown command $quote${command}; see \`--help\`.`,
    );
  }
  const valued = [
    "agent-name",
    "invocation",
    "limit",
    "kind",
    "in",
    "last",
    "comments-since",
    "seen",
    "only",
    "match",
  ] as const;
  for (const option of valued) {
    if (flags[option] !== undefined && !allowed.includes(option)) {
      throw new Error(`\`${command}\` takes no \`--${option}\`.`);
    }
  }
  if (flags.exclude.length > 0 && !allowed.includes("exclude")) {
    throw new Error(`\`${command}\` takes no \`--exclude\`.`);
  }
  for (const option of ["offline", "rebuild", "json"] as const) {
    if (flags[option] && !allowed.includes(option)) {
      throw new Error(`\`${command}\` takes no \`--${option}\`.`);
    }
  }
  switch (command) {
    case "search": {
      return await searchAction(
        {
          ...options,
          limit: count("limit"),
          fields: list("in", FIELDS),
          exclude: flags.exclude.map(patternOf),
          json: flags.json,
        },
        operands,
        deps,
      );
    }
    case "similar": {
      const [text] = take(0, 1);
      return await similarAction(
        {
          ...options,
          limit: count("limit"),
          exclude: flags.exclude.map(patternOf),
          json: flags.json,
        },
        text,
        deps,
      );
    }
    case "show": {
      take(1, Infinity);
      const last = count("last");
      // A day alone is the start of that day where the command runs, as a
      // time without a zone is.
      const given = flags["comments-since"];
      const since = given === undefined ? undefined : Date.parse(
        /^\d{4}-\d{2}-\d{2}$/.test(given) ? `${given}T00:00` : given,
      );
      if (since !== undefined && Number.isNaN(since)) {
        throw new Error(
          "`--comments-since` takes a date or time, such as 2026-10-27 or " +
            "2026-10-27T14:00.",
        );
      }
      return await showAction(
        { ...options, window: { since, last }, json: flags.json },
        operands,
        deps,
      );
    }
    case "watch": {
      take(0, 0);
      if (!deps.stdin.isTerminal()) {
        throw new Error("`watch` takes over a terminal; run it in one.");
      }
      const board = boardFrom(deps, options);
      return await watchBoard({
        ...board,
        viewer: await deps.identityDid(board.identity),
      }, {
        terminal: deps.terminal,
        clock: deps.clock,
        connect: () => deps.openSession(board),
      });
    }
    case "follow": {
      take(1, Infinity);
      const seen = options.seen;
      if (seen === undefined) {
        throw new Error(
          "`follow` records what it has seen in a file: pass `--seen <file>`.",
        );
      }
      const only = list("only", FOLLOWED_KINDS);
      const board = boardFrom(deps, options);
      const at = await where(board);
      return await followTopics(
        {
          ...board,
          viewer: await deps.identityDid(board.identity),
          seen,
        },
        operands.map((reference) => opening(at, reference)),
        {
          ...(agentName ? { agentName } : {}),
          ...(only === undefined ? {} : { only: new Set(only) }),
          ...(flags.match === undefined
            ? {}
            : { match: patternOf(flags.match) }),
        },
        {
          connect: () => deps.openSession(board),
          now: () => deps.clock.now(),
          write: deps.write,
          note: deps.warn,
        },
      );
    }
    case "browse": {
      const [open] = take(0, 1);
      if (!deps.stdin.isTerminal()) {
        throw new Error("`browse` takes over a terminal; run it in one.");
      }
      const board = boardFrom(deps, options);
      const opened = open === undefined
        ? undefined
        : opening(await where(board), open);
      const viewer = await deps.identityDid(board.identity);
      const { browseBoard, programHost } = await loadBrowser();
      return await browseBoard(
        {
          ...board,
          viewer,
          state: boardFile(
            { browse: viewer },
            board.apiUrl,
            board.space,
            board.board,
            deps.env,
          ),
        },
        {
          terminal: deps.terminal,
          clock: deps.clock,
          connect: () => deps.openSession(board),
          write: (request, signer, invocation) =>
            browseWrite(deps, options, request, signer, invocation),
          ...programHost(deps.programs),
        },
        { open: opened, ...(agentName ? { agentName } : {}) },
      );
    }
    case "sync":
      take(0, 0);
      return await syncAction({ ...options, rebuild: flags.rebuild }, deps);
    case "new": {
      const [title, body] = take(1, 2);
      return await newAction(options, title!, body, deps);
    }
    case "comment": {
      const [topic, body] = take(1, 2);
      return await commentAction(options, topic!, body, deps);
    }
    case "body": {
      const [topic, body] = take(1, 2);
      return await bodyAction(options, topic!, body, deps);
    }
    case "title": {
      const [topic, title] = take(2, 2);
      return await titleAction(options, topic!, title!, deps);
    }
    case "link": {
      const [topic, url, label] = take(2, 3);
      return await linkAction(
        { ...options, kind: flags.kind },
        topic!,
        url!,
        label,
        deps,
      );
    }
    case "unlink": {
      const [topic, url] = take(2, 2);
      return await unlinkAction(options, topic!, url!, deps);
    }
    case "mention":
    case "unmention": {
      const [topic, other] = take(2, 2);
      return await mentionAction(options, command, topic!, other!, deps);
    }
  }
}

/**
 * Makes the write `request` for `browse`, signed as `agentName`, as the
 * invocation `invocation`, through the command that makes it from the
 * command line: what the command prints is the report, and a failure says
 * whether the write may have committed, did and does not read back, or
 * failed before it was made.
 */
export async function browseWrite(
  deps: TopicsDeps,
  options: TopicsOptions,
  request: WriteRequest,
  agentName: string,
  invocation: string,
): Promise<WriteOutcome> {
  const printed: string[] = [];
  const quiet: TopicsDeps = {
    ...deps,
    write: (text) => printed.push(text),
    warn: () => {},
  };
  const as = { ...options, agentName, invocation };
  try {
    switch (request.verb) {
      case "new":
        await newAction(as, request.title, request.body, quiet);
        break;
      case "comment":
        await commentAction(as, request.topic, request.text, quiet);
        break;
      case "body":
        await bodyAction(as, request.topic, request.text, quiet);
        break;
      case "title":
        await titleAction(as, request.topic, request.text, quiet);
        break;
      case "link":
        await linkAction(
          { ...as, kind: request.kind },
          request.topic,
          request.url,
          request.label === "" ? undefined : request.label,
          quiet,
        );
        break;
      case "unlink":
        await unlinkAction(as, request.topic, request.url, quiet);
        break;
      case "mention":
      case "unmention":
        await mentionAction(
          as,
          request.verb,
          request.topic,
          request.other,
          quiet,
        );
        break;
    }
    return {
      result: "written",
      report: printed.join("\n").split("\n")[0],
    };
  } catch (error) {
    return error instanceof UnsettledWrite
      ? { result: "unsettled", message: error.reason }
      : error instanceof UnconfirmedWrite
      ? { result: "unconfirmed", message: error.message }
      : { result: "failed", message: describeFailure(error) };
  }
}

/** Reports `error` as what the command failed with, giving the exit status. */
function failure(error: unknown): number {
  console.error(describeFailure(error));
  return 1;
}

/** Runs the Topics command and exits with its status. */
export async function runCli(): Promise<never> {
  Deno.exit(await main(Deno.args).then(() => 0, failure));
}

// A session `watch` was still opening when it quit is not waited for.
if (import.meta.main) await runCli();
