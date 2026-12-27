/** Reads and updates the compiled Topics board from a Labs checkout. */

import { parseArgs } from "@std/cli/parse-args";

import { boardFor, messageOf, pathOf } from "./board.ts";
import { browse } from "./browse.ts";
import { Connection } from "./connection.ts";
import { follow, kinds, record } from "./follow.ts";
import {
  formatTopic,
  formatTopicLine,
  type Listing,
  topicRecord,
} from "./topic.ts";
import { Session } from "./session.ts";
import { activity, discussion, search } from "./views.ts";
import { watch } from "./watch.ts";
import { write } from "./write.ts";

const help = `Usage: deno task -q topics <command> [options]

Defaults to the team Topics board on Watershed (override with TOPICS_BOARD).
Set CF_KEY_FILE to your authorized signing key. CF_SERVER, CF_DEPLOYMENT and
CF_JOURNAL work as in cf. -i, --identity FILE overrides CF_KEY_FILE.

  search [words...]        Match words and the last prefix, or list activity.
  similar [text]           Rank related titles and bodies by relevant words.
      -n, --limit N        List up to N matches (default 20, maximum 50).
      --exclude REGEX      Exclude matching titles from the top 50 (repeatable).
  show TOPIC...            Read by top/42, 42, #42, row address or unique ID
                           fragment of at least eight hex digits.
      --last N             Last N live comments, numbered in the full thread.
      --comments-since DATE  Only comments since this date or time.
      --seen FILE          Record these threads for follow.
  --json                   Available with search, similar and show.
  follow TOPIC... --seen FILE  Print changes since last seen or wait for one.
      --only KINDS         Comma-separated ${kinds.join(", ")}.
      --match REGEX        Match change text. Filtered changes count as seen.
      --agent-name NAME    Ignore new comments and links by NAME.
  watch                    Show recent activity and changes live until q or
                           Ctrl-C; without a terminal, stream activity.
  browse [TOPIC]           Search, read, file and reply interactively.

  new TITLE [body]         File a Topic.
  title TOPIC TITLE        Rename a Topic.
  body TOPIC [body]        Replace its body.
  comment TOPIC [text]     Post a comment.
  retract TOPIC ADDRESS    Retract a comment by its row address.
  link TOPIC URL [label]   Attach a resource. Use --kind pr or web.
  unlink TOPIC URL         Retract the newest live link to this URL.
  mention TOPIC OTHER      Record a reference.
  unmention TOPIC OTHER    Remove a reference.

Omitted text and bodies come from stdin. Supply --agent-name NAME or
CF_AGENT_NAME for authored writes. --seen FILE records the initial state.
After a lost reply, repeat the command with --invocation ID to check the
original outcome. Running it without the ID requests another write.`;

const authored = ["agent-name", "seen", "invocation"];
const options: Record<string, readonly string[]> = {
  search: ["json", "limit", "exclude"],
  similar: ["json", "limit", "exclude"],
  show: ["json", "last", "comments-since", "seen"],
  follow: ["seen", "agent-name", "match", "only"],
  browse: ["agent-name"],
  watch: [],
  new: authored,
  comment: authored,
  title: authored,
  body: authored,
  link: [...authored, "kind"],
  unlink: authored,
  retract: authored,
  mention: ["invocation"],
  unmention: ["invocation"],
};

function pattern(term: string) {
  try {
    return new RegExp(term, "i");
  } catch {
    return new RegExp(RegExp.escape(term), "i");
  }
}

function list<T extends string>(
  value: string | undefined,
  allowed: readonly T[],
) {
  return value?.split(",").map((word) => {
    const entry = allowed.find((item) => item === word.trim());
    if (!entry) throw new Error("Choose from " + allowed.join(", ") + ".");
    return entry;
  });
}

function count(given?: string) {
  if (given === undefined) return;
  const n = Number(given);
  if (!Number.isSafeInteger(n) || n < 1) {
    throw new Error("Expected a positive integer.");
  }
  return n;
}

function line(t: Listing) {
  return formatTopicLine(t, {
    now: Date.now(),
    timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone,
  });
}

async function main() {
  const f = parseArgs(Deno.args, {
    string: [
      "_",
      "identity",
      "agent-name",
      "invocation",
      "limit",
      "kind",
      "exclude",
      "last",
      "comments-since",
      "seen",
      "only",
      "match",
    ],
    boolean: ["json", "help"],
    collect: ["exclude"],
    alias: { i: "identity", n: "limit", h: "help" },
    unknown: (arg) => {
      if (arg.startsWith("-")) throw new Error("Unknown option. See --help.");
      return true;
    },
  });
  const [command, ...args] = f._.map(String);
  if (!command || f.help) return console.log(help);
  if (!Object.hasOwn(options, command)) {
    throw new Error("Unknown command. See --help.");
  }
  for (
    const key of [
      "agent-name",
      "invocation",
      "limit",
      "kind",
      "last",
      "comments-since",
      "seen",
      "only",
      "match",
      "json",
      "exclude",
    ] as const
  ) {
    if (
      (key === "exclude"
        ? f.exclude.length > 0
        : f[key] !== undefined && f[key] !== false) &&
      !options[command].includes(key)
    ) {
      throw new Error("Unexpected option --" + key + " for " + command + ".");
    }
  }
  if (
    ["similar", "new", "body", "comment"].includes(command) &&
    args.length === (command === "similar" ? 0 : 1)
  ) {
    if (Deno.stdin.isTerminal()) {
      throw new Error("Supply the text as an argument or on stdin.");
    }
    args.push(await new Response(Deno.stdin.readable).text());
  }
  const range: Record<string, number[]> = {
    search: [0, Infinity],
    similar: [1],
    show: [1, Infinity],
    watch: [0],
    browse: [0, 1],
    follow: [1, Infinity],
    link: [2, 3],
  };
  const [min, max = min] = range[command] ?? [2];
  if (
    args.length < min || args.length > max || args.some((arg) => !arg.trim())
  ) throw new Error("Invalid arguments. See --help.");
  const agent = (f["agent-name"] ?? Deno.env.get("CF_AGENT_NAME"))?.trim();
  const seen = f.seen === undefined ? undefined : pathOf(f.seen);
  const board = await boardFor(f.identity);
  if (command === "follow") {
    if (!seen) throw new Error("Pass --seen FILE to follow.");
    return console.log(
      await follow(
        () => new Session(board),
        seen,
        args,
        agent,
        list(f.only, kinds),
        f.match ? pattern(f.match) : undefined,
      ),
    );
  }
  if (command === "browse") return await browse(board, args[0], agent);
  if (
    command === "watch" && Deno.stdin.isTerminal() && Deno.stdout.isTerminal()
  ) return await watch(board);
  if (command === "watch") {
    await using connection = new Connection(
      () => new Session(board),
      (problem) => problem !== undefined && console.error(problem),
    );
    for await (const topics of activity(connection)) {
      console.log(topics.slice(0, 20).map(line).join("\n"));
    }
    return;
  }
  await using session = new Session(board);
  if (command === "show") {
    const selected = await Promise.all(
      args.map((ref) => discussion(session, ref)),
    );
    const date = f["comments-since"];
    const since = date === undefined
      ? undefined
      : Date.parse(/^\d{4}-\d\d-\d\d$/.test(date) ? date + "T00:00" : date);
    if (Number.isNaN(since)) throw new Error("Expected a date or time.");
    const window = { since, last: count(f.last) };
    console.log(
      f.json
        ? JSON.stringify(selected.map((t) => topicRecord(t, window)), null, 2)
        : selected.map((t) => formatTopic(t, t.address, window)).join("\n\n"),
    );
    if (seen) await record(board, seen, selected, () => true);
    return;
  }
  if (command === "search" || command === "similar") {
    const limit = count(f.limit) ?? 20;
    const exclude = f.exclude.map(pattern);
    if (limit > 50) throw new Error("Choose a limit of 50 or less.");
    const hits = (await search(session, args.join(" "), command === "similar"))
      .filter((t) => !exclude.some((re) => re.test(t.title)));
    const topics = hits.slice(0, limit);
    if (f.json) {
      console.log(JSON.stringify({ matching: hits.length, topics }, null, 2));
    } else {
      for (const topic of topics) console.log(line(topic));
      console.log(
        topics.length + " of " + hits.length + " matching Topics shown.",
      );
    }
    return;
  }
  const topic = await write(session, {
    command,
    args,
    agent,
    seen,
    kind: f.kind,
    invocation: f.invocation,
  }, (id) => console.error("Invocation " + id));
  console.log(
    (command === "new" ? "Created" : "Confirmed") + " top/" + topic.number +
      " (" + topic.address + ").",
  );
}

/** Reports a command failure without losing its exit status. */
export async function runCli() {
  try {
    await main();
  } catch (error) {
    console.error(messageOf(error));
    Deno.exitCode = 1;
  }
}

if (import.meta.main) await runCli();
