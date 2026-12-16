/** Reads and updates the compiled Topics board from a Labs checkout. */

import { parseArgs } from "@std/cli/parse-args";

import { type Board, boardFor, pathOf, refresh, updates } from "./board.ts";
import { follow, kinds, record } from "./follow.ts";
import {
  FIELDS,
  formatTopic,
  formatTopicLine,
  searchTopics,
  type Topic,
  topicRecord,
} from "./mirror.ts";
import { similarTopics } from "./similar.ts";
import { find, write } from "./write.ts";

const help = `Usage: deno task -q topics <command> [options]

Set TOPICS_BOARD to the cf:// instance and CF_KEY_FILE to your authorized
signing key. CF_SERVER, CF_DEPLOYMENT and CF_JOURNAL work as in cf.
-i, --identity FILE overrides CF_KEY_FILE.

  search [regex...]        Match every term, most recent activity first.
      --in FIELDS          Comma-separated ${FIELDS.join(", ")}.
  similar [text]           Rank shared words in titles and bodies.
      -n, --limit N        List up to N matches (default 20).
      --exclude REGEX      Exclude matching titles (repeatable).
  show TOPIC...            Read by top/42, 42, #42, row address or unique ID
                           fragment of at least eight hex digits.
      --last N             Last N live comments, numbered in the full thread.
      --comments-since DATE  Only comments since this date or time.
      --seen FILE          Record these threads for follow.
  --json, --offline        Available with search, similar and show.
  sync [--rebuild]         Refresh the local copy and print its path.
  follow TOPIC... --seen FILE  Print changes since last seen or wait for one.
      --only KINDS         Comma-separated ${kinds.join(", ")}.
      --match REGEX        Match change text. Filtered changes count as seen.
      --agent-name NAME    Ignore new comments and links by NAME.
  watch                    Stream recent activity until Ctrl-C.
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
  search: ["json", "offline", "in", "limit", "exclude"],
  similar: ["json", "offline", "limit", "exclude"],
  show: ["json", "offline", "last", "comments-since", "seen"],
  sync: ["rebuild"],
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

function line(t: Topic) {
  return formatTopicLine(t, {
    now: Date.now(),
    timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone,
  });
}

function listing(t: Topic) {
  const { number, address, title, createdAt, createdBy, lastActivityAt } = t;
  return {
    number,
    address,
    title,
    createdAt,
    createdBy,
    lastActivityAt,
    comments: t.comments.length,
  };
}

/** Interactive commands share the same signed write and verification path. */
async function browse(
  board: Board,
  topics: Topic[],
  initial?: string,
  agent?: string,
) {
  if (!Deno.stdin.isTerminal()) throw new Error("Run browse in a terminal.");
  let term: string | null = initial ?? "";
  while (term !== null && term !== "q") {
    try {
      const reply = /^reply (\S+)$/.exec(term);
      if (term === "new" || reply) {
        const target = reply ? find(topics, reply[1]) : undefined;
        const title = target ? "top/" + target.number : prompt("Title")?.trim();
        const text = title && prompt(target ? "Comment on " + title : "Body");
        if (
          title && text?.trim() &&
          confirm(target ? "Post comment?" : "File Topic?")
        ) {
          await write(board, topics, {
            command: target ? "comment" : "new",
            args: [title, text],
            agent: agent || prompt("Author")?.trim(),
          });
          topics = await refresh(board);
        }
      } else if (
        /^(?:top\/|#)?\d+$/.test(term) || term.startsWith("cf://") ||
        term.startsWith("cfrow1:")
      ) {
        const t = find(topics, term);
        console.log(formatTopic(t, t.address));
      } else {
        if (term === "refresh") {
          topics = await refresh(board);
          term = "";
        }
        console.log(
          searchTopics(topics, [pattern(term)]).slice(0, 20).map((hit) =>
            line(hit.topic)
          ).join("\n"),
        );
      }
    } catch (error) {
      console.error(error instanceof Error ? error.message : String(error));
    }
    term = prompt("Search, Topic number, new, reply NUMBER, refresh or q");
  }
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
      "in",
      "exclude",
      "last",
      "comments-since",
      "seen",
      "only",
      "match",
    ],
    boolean: ["json", "offline", "rebuild", "help"],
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
      "in",
      "last",
      "comments-since",
      "seen",
      "only",
      "match",
      "json",
      "offline",
      "rebuild",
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
    sync: [0],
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
  const select = (topics: Topic[]) => args.map((arg) => find(topics, arg));
  if (command === "follow") {
    if (!seen) throw new Error("Pass --seen FILE to follow.");
    return await follow(
      board,
      seen,
      select,
      agent,
      list(f.only, kinds),
      f.match ? pattern(f.match) : undefined,
    );
  }
  if (command === "watch") {
    for await (const topics of updates(board)) {
      console.log(
        searchTopics(topics, []).slice(0, 20).map((hit) => line(hit.topic))
          .join("\n"),
      );
    }
    return;
  }
  const topics = await refresh(board, f);
  if (command === "sync") {
    return console.log(topics.length + " Topics in " + board.path);
  }
  if (command === "browse") {
    return await browse(board, topics, args[0], agent);
  }
  if (command === "show") {
    const selected = select(topics);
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
    const hits = command === "search"
      ? searchTopics(topics, args.map(pattern), {
        fields: list(f.in, FIELDS),
        exclude,
      })
      : similarTopics(topics, args[0], { exclude });
    const listed = hits.slice(0, limit);
    if (f.json) {
      console.log(
        JSON.stringify(
          {
            matching: hits.length,
            topics: listed.map((hit) => ({
              ...listing(hit.topic),
              ...("snippets" in hit
                ? { matches: hit.snippets }
                : { similarity: hit.similarity, shared: hit.shared }),
            })),
          },
          null,
          2,
        ),
      );
    } else {
      for (const hit of listed) {
        console.log(line(hit.topic));
        for (
          const snippet of "snippets" in hit
            ? hit.snippets
            : ["Shared words: " + hit.shared.join(", ")]
        ) console.log("    " + snippet);
      }
      console.log(hits.length + " of " + topics.length + " Topics match.");
    }
    return;
  }
  await write(board, topics, {
    command,
    args,
    agent,
    seen,
    kind: f.kind,
    invocation: f.invocation,
  });
}

if (import.meta.main) {
  try {
    await main();
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    Deno.exitCode = 1;
  }
}
