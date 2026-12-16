/** Sends signed board verbs and verifies each committed change by row address. */

import { z } from "zod";

import { sha256 } from "@commonfabric/content-hash";
import { tokenize } from "@commonfabric/pattern-language/tokenizer";

import { load, save } from "./board.ts";
import type { Session } from "./session.ts";
import { discussion, search } from "./views.ts";
import { record } from "./follow.ts";
import type { Topic } from "./topic.ts";

/** Keeps surrogate pairs together at the event codec's UTF-16 field limit. */
export function split(text: string) {
  const parts = [];
  for (let start = 0; start < text.length;) {
    let end = start + 32768;
    if ((text.codePointAt(end - 1) ?? 0) > 0xffff) end--;
    parts.push(text.slice(start, end));
    start = end;
  }
  return { first: parts[0] ?? "", rest: parts.slice(1) };
}

/** Rejects oversized words before a write reaches the full-text index. */
export function checkIndexedText(value: string) {
  // FTS5 reserves 18 bytes of the 32 KiB term for the field identifier.
  const encoder = new TextEncoder();
  for (const { term } of tokenize(value)) {
    if (encoder.encode(term).length > 32768 - 18) {
      throw new Error(
        "Break up the long word in the indexed text before submitting it.",
      );
    }
  }
}

/** One author-approved change, before resolving row references. */
export interface Request {
  command: string;
  args: string[];
  agent?: string;
  kind?: string;
  seen?: string;
  invocation?: string;
  expected?: string;
}

interface Action {
  removed?: string;
  verb: string;
  args: unknown;
  verify: (current: Topic, minted?: string) => boolean;
}

function action(
  request: Request,
  target?: Topic,
  destination?: Topic,
  removed?: string,
): Action {
  const { command, agent: author, args: [, text, label = ""], kind = "web" } =
    request;
  if (command === "new") {
    const title = request.args[0].trim();
    checkIndexedText(title);
    checkIndexedText(text);
    const { first, rest } = split(text);
    return {
      verb: "file",
      args: { rows: [{ 0: author, 1: first, 2: rest, 3: title }] },
      verify: (t) =>
        t.title === title && t.body === text && t.createdBy === author,
    };
  }
  if (!target) throw new Error("Missing Topic.");
  const topic = target.address;
  switch (command) {
    case "title":
    case "body": {
      const value = command === "title" ? text.trim() : text;
      checkIndexedText(value);
      const { first, rest } = split(value);
      return {
        verb: "update",
        args: command === "title"
          ? { author, topic, text: value, body: false }
          : { author, topic, text: first, continuation: rest, body: true },
        verify: (t) => t[command] === value,
      };
    }
    case "comment": {
      const body = text.trim();
      checkIndexedText(body);
      const { first, rest } = split(body);
      return {
        verb: "comment",
        args: { rows: [{ 0: author, 1: rest, 2: false, 3: first, 4: topic }] },
        verify: (t, id) =>
          t.comments.some((c) =>
            c.address === id && c.body === body && c.author === author
          ),
      };
    }
    case "link": {
      if (!["web", "pr"].includes(kind)) {
        throw new Error("Choose web or pr for --kind.");
      }
      const url = text.trim();
      checkIndexedText(url);
      const caption = label.trim();
      checkIndexedText(caption);
      return {
        verb: "link",
        args: {
          rows: [{
            0: author,
            1: caption,
            2: kind,
            3: false,
            4: topic,
            5: url,
          }],
        },
        verify: (t, id) =>
          t.links.some((l) =>
            l.address === id && l.url === url && l.label === caption &&
            l.kind === kind && l.addedBy === author
          ),
      };
    }
    case "unlink": {
      const item = removed ??
        target.links.findLast((l) => l.url === text.trim())?.address;
      if (!item) throw new Error("No live link with that URL.");
      return {
        verb: "retractLink",
        removed: item,
        args: { author, item },
        verify: (t) => !t.links.some((l) => l.address === item),
      };
    }
    case "retract": {
      if (!removed && !target.comments.some((c) => c.address === text)) {
        throw new Error("Choose a live comment address from show --json.");
      }
      return {
        verb: "retractComment",
        removed: text,
        args: { author, item: text },
        verify: (t) => !t.comments.some((c) => c.address === text),
      };
    }
    case "mention":
    case "unmention": {
      if (!destination) throw new Error("Missing mention target.");
      const other = destination.address;
      if (command === "mention") {
        return {
          verb: "cite",
          args: { number: Number(target.number), target: other },
          verify: (t) => t.mentions.includes(other),
        };
      }
      const edge = removed ?? target.edges[other];
      if (!edge) throw new Error("This Topic has no such mention.");
      return {
        verb: "unmention",
        removed: edge,
        args: { edge },
        verify: (t) => t.edges[other] !== edge,
      };
    }
    default:
      throw new Error("Unknown write.");
  }
}

const receipt = z.object({
  status: z.literal("committed"),
  address: z.string(),
  client_event_id: z.string(),
  minted: z.array(z.string()),
});

/** Binds recovery to this principal, board and exact command. */
export async function write(
  session: Session,
  request: Request,
  report: (id: string) => void | Promise<void>,
) {
  const { board } = session;
  const { command, args, agent, kind, invocation, seen } = request;
  if (!agent && command !== "mention" && command !== "unmention") {
    throw new Error("Pass --agent-name or set CF_AGENT_NAME.");
  }
  const id = invocation ?? crypto.getRandomValues(new Uint8Array(32)).toHex();
  if (!/^[0-9a-f]{64}$/.test(id)) {
    throw new Error("Expected a 64-digit hexadecimal invocation ID.");
  }
  if (agent) checkIndexedText(agent);
  const target = command === "new"
    ? undefined
    : await discussion(session, args[0]);
  if (
    (command === "body" || command === "title") &&
    request.expected !== undefined && target?.[command] !== request.expected
  ) {
    throw new Error(
      "This Topic changed since drafting. Check the live version before replacing it.",
    );
  }
  const destination = command === "mention" || command === "unmention"
    ? await discussion(session, args[1])
    : undefined;
  const intent = JSON.stringify([
    board.scope,
    command,
    args,
    agent,
    kind,
    target?.address,
  ]);
  const digest = sha256(new TextEncoder().encode(intent)).toHex();
  const path = board.path + "." + id;
  // Recover the exact row chosen for removal even when it has already gone.
  const removed = invocation
    ? z.object({ digest: z.literal(digest), removed: z.string().optional() })
      .parse(await load(path)).removed
    : undefined;
  const operation = action(request, target, destination, removed);
  const address = board.address + "/" + operation.verb;
  if (seen && target) await record(board, seen, [target], (was) => !was);
  if (!invocation) await save(path, { digest, removed: operation.removed });
  await report(id);
  const result = await session.request(
    invocation
      ? { op: "outcome", event: id }
      : { op: "call", event: id, address, args: operation.args },
  );
  const committed = receipt.parse(result);
  if (committed.client_event_id !== id || committed.address !== address) {
    throw new Error("Unexpected event receipt.");
  }
  try {
    const ref = target?.number ?? (await search(session, "")).find((t) =>
      t.address === committed.minted[0]
    )?.number ?? committed.minted[0];
    const topic = await discussion(session, ref);
    if (
      topic.address !== (target?.address ?? committed.minted[0]) ||
      !operation.verify(topic, committed.minted[0])
    ) {
      throw new Error("Expected change is absent.");
    }
    if (seen && command === "new") {
      await record(board, seen, [{
        ...topic,
        comments: [],
        links: [],
        mentions: [],
        edges: {},
      }], (was) =>
        !was);
    }
    return topic;
  } catch (error) {
    throw new Error("Committed. Read-back failed. " + String(error));
  }
}
