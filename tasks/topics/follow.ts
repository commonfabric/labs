/** Compares live row identities so retractions cannot shift the rest of a thread. */

import { dirname } from "@std/path/dirname";

import { z } from "zod";

import { type Board, load, save } from "./board.ts";
import type { Session } from "./session.ts";
import { ConcurrentEdit, discussion as readDiscussion } from "./views.ts";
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
  const results: Change[] = [];
  if (before.title !== after.title) {
    results.push({ kind: "retitled", text: after.title });
  }
  if (before.body !== after.body) {
    results.push({ kind: "body", text: after.body });
  }
  for (
    const [left, right, added] of [[before, after, true], [
      after,
      before,
      false,
    ]] as const
  ) {
    const comments = new Map(left.comments.map((c) => [c.address, c]));
    for (const c of right.comments) {
      const previous = comments.get(c.address);
      if (previous && added && previous.body !== c.body) {
        results.push({ kind: "edited", text: c.body });
      } else if (!previous) {
        results.push({
          kind: added ? "comment" : "retracted",
          text: c.body,
          author: added ? c.author : undefined,
        });
      }
    }
    const links = new Set(left.links.map((l) => l.address));
    for (const l of right.links) {
      if (!links.has(l.address)) {
        results.push({
          kind: added ? "link" : "unlinked",
          text: l.url + " " + l.label,
          author: added ? l.addedBy : undefined,
        });
      }
    }
    for (const address of right.mentions) {
      if (left.mentions.includes(address)) continue;
      const other = topics.find((t) => t.address === address);
      results.push({
        kind: added ? "mention" : "unmentioned",
        text: other
          ? "top/" + other.number + " " + other.title
          : right.mentionLabels?.[address] ?? address,
      });
    }
  }
  return results;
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
  const file = z.object({
    scope: z.literal(board.scope),
    topics: z.record(z.string(), discussion),
  }).optional().parse(await load(path)) ?? { scope: board.scope, topics: {} };
  for (const topic of selected) {
    if (visit(file.topics[topic.address], topic)) {
      file.topics[topic.address] = topic;
    }
  }
  await save(path, file);
}

/** Prints matching changes once and advances the baseline for filtered events too. */
export async function follow(
  session: Session,
  path: string,
  refs: string[],
  agent?: string,
  only?: readonly string[],
  match?: RegExp,
) {
  let waiting = false;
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
    let reported = false;
    await record(session.board, path, topics, (was, topic) => {
      if (was) {
        for (const change of changes(was, topic, topics)) {
          if (
            (only && !only.includes(change.kind)) ||
            (agent && agent === change.author) ||
            (match && !match.test(change.text))
          ) continue;
          console.log(
            "top/" + topic.number + " " + change.kind +
              (change.author ? " by " + change.author : "") + "\n" +
              change.text,
          );
          reported = true;
        }
      }
      return true;
    });
    if (reported) return;
    if (!waiting) console.error("Following Topics. Waiting for a change.");
    waiting = true;
  }
}
