/** Compares live row identities so retractions cannot shift the rest of a thread. */

import { dirname } from "@std/path/dirname";

import { z } from "zod";

import { type Board, load, messageOf, save } from "./board.ts";
import { CfFailure, type Session } from "./session.ts";
import { ConcurrentEdit, discussion as readDiscussion } from "./views.ts";
import { changes as between } from "./events.ts";
import { discussion, type Topic } from "./topic.ts";

/** Kinds accepted by the follow filter. */
export const kinds = [
  "comment",
  "edited",
  "retracted",
  "retitled",
  "body",
  "link",
  "unlinked",
  "mention",
  "unmentioned",
] as const;

interface Change {
  kind: typeof kinds[number];
  author?: string;
  text: string;
}

/** Changes to a single discussion between two reads. */
export function changes(before: Topic, after: Topic, topics: Topic[]) {
  return between(before, after, 0).flatMap((event): Change[] => {
    switch (event.kind) {
      case "filed":
        return [];
      case "retitled":
        return [{ kind: event.kind, text: after.title }];
      case "body":
        return [{ kind: event.kind, text: after.body }];
      case "comment":
        return [{
          kind: event.kind,
          text: event.comment.body,
          author: event.comment.author,
        }];
      case "edited":
      case "retracted":
        return [{ kind: event.kind, text: event.comment.body }];
      case "link":
        return [{
          kind: event.kind,
          text: event.link.url + " " + event.link.label,
          author: event.link.addedBy,
        }];
      case "unlinked":
        return [{
          kind: event.kind,
          text: event.link.url + " " + event.link.label,
        }];
      case "mention":
      case "unmentioned": {
        const other = topics.find((t) => t.address === event.other.address);
        return [{
          kind: event.kind,
          text: other
            ? "top/" + other.number + " " + other.title
            : event.other.label ?? event.other.address,
        }];
      }
    }
  });
}

const seenFile = z.looseObject({
  scope: z.string().optional(),
  topics: z.record(z.string(), z.unknown()),
});

/** The discussions a seen file records, or none when it is from another version. */
async function baseline(board: Board, path: string) {
  const stored = await load(path).catch((error) => {
    if (error instanceof SyntaxError) return null;
    throw error;
  });
  if (stored === undefined) return {};
  const file = seenFile.safeParse(stored);
  if (!file.success) {
    throw new Error(path + " is not a seen file. Name a new file with --seen.");
  }
  if (file.data.scope !== undefined && file.data.scope !== board.scope) {
    throw new Error(
      "The seen file " + path + " records Topics for another signer, board," +
        " server or deployment. Use a separate seen file for each.",
    );
  }
  const topics = z.record(z.string(), discussion).safeParse(file.data.topics);
  if (file.data.scope && topics.success) return topics.data;
  console.error(
    "Replacing the seen file " + path + ", which this version of the" +
      " Topics client cannot read. Changes made before now are not reported.",
  );
  return {};
}

/** Updates selected baselines together while other followers can be active. */
export async function record(
  board: Board,
  path: string,
  selected: Topic[],
  visit: (was: Topic | undefined, topic: Topic) => boolean,
) {
  await Deno.mkdir(dirname(path), { recursive: true, mode: 0o700 });
  using lock = await Deno.open(path + ".lock", {
    create: true,
    write: true,
    mode: 0o600,
  });
  await lock.lock(true);
  const file = { scope: board.scope, topics: await baseline(board, path) };
  for (const topic of selected) {
    if (visit(file.topics[topic.address], topic)) {
      file.topics[topic.address] = topic;
    }
  }
  await save(path, file);
}

/**
 * How long to wait before following on a new connection after `error`, or
 * `undefined` when a new connection cannot help. The wait is at least what the
 * server asked for, and doubles from 1 to 60 seconds with each `attempt`, the
 * connections that have failed since the last complete observation. A server
 * that cannot be reached is retried only once following has `started`.
 */
export function reconnection(
  error: unknown,
  started: boolean,
  attempt: number,
) {
  if (!(error instanceof CfFailure)) return;
  const { status, reason, retry_after_ms: after } = error.reply;
  const transient = status === "closing"
    ? reason === "restart" || reason === "expired"
    : status === "refused"
    ? reason === "unavailable"
    : status === "unreachable" && started;
  if (!transient) return;
  return Math.max(
    typeof after === "number" ? after : 0,
    attempt && Math.min(500 * 2 ** attempt, 60_000),
  );
}

type Following = Pick<Session, "board" | "read" | "follow"> & AsyncDisposable;

/**
 * Returns the matching changes once there are any, advancing the baseline for
 * filtered changes too. When the server closes the connection, follows again
 * on a new one from the same baseline.
 */
export async function follow(
  open: () => Following,
  path: string,
  refs: string[],
  agent?: string,
  only?: readonly string[],
  match?: RegExp,
) {
  let waiting = false;
  let started = false;
  let attempt = 0;
  for (;;) {
    try {
      await using session = open();
      for await (const _revision of session.follow("revision")) {
        let topics: Topic[];
        try {
          topics = await Promise.all(
            refs.map((ref) => readDiscussion(session, ref)),
          );
        } catch (error) {
          if (error instanceof ConcurrentEdit) continue;
          throw error;
        }
        const reports: string[] = [];
        await record(session.board, path, topics, (was, topic) => {
          for (const change of was ? changes(was, topic, topics) : []) {
            if (
              (only && !only.includes(change.kind)) ||
              (agent && agent === change.author) ||
              (match && !match.test(change.text))
            ) continue;
            reports.push(
              "top/" + topic.number + " " + change.kind +
                (change.author ? " by " + change.author : "") + "\n" +
                change.text,
            );
          }
          return true;
        });
        started = true;
        attempt = 0;
        if (reports.length) return reports.join("\n");
        if (!waiting) console.error("Following Topics. Waiting for a change.");
        waiting = true;
      }
      throw new Error("The board ended the subscription.");
    } catch (error) {
      const delay = reconnection(error, started, attempt++);
      if (delay === undefined) throw error;
      console.error(
        messageOf(error) + " Following again in " + delay / 1000 + " s.",
      );
      await new Promise((resolve) => setTimeout(resolve, delay));
    }
  }
}
