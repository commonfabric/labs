/**
 * What happened to a Topic: the events between two readings of it, and the
 * events one reading still records by their own timestamps. An event carries
 * the Topic it happened to as it now stands.
 */

import { presentComments, type Topic } from "./topic.ts";

type Comment = Topic["comments"][number];
type Link = Topic["links"][number];

/** A Topic another one mentions, by its row address and how it is labeled. */
export interface Mentioned {
  address: string;

  /** `top/42 Title`, as the board labels the mention, when it does. */
  label?: string;
}

/** One thing that happened to a Topic, at `at`, in milliseconds. */
export type TopicEvent =
  & { topic: Topic; at: number }
  & (
    | { kind: "filed" }
    | { kind: "comment"; comment: Comment }
    | { kind: "edited"; comment: Comment }
    | { kind: "retracted"; comment: Comment }
    | { kind: "retitled"; before: string }
    | { kind: "body"; before: string }
    | { kind: "link"; link: Link }
    | { kind: "unlinked"; link: Link }
    | { kind: "mention"; other: Mentioned }
    | { kind: "unmentioned"; other: Mentioned }
  );

/**
 * The events that turn `before` into `after`, two readings of one Topic: its
 * title, its body, then what it gained, then what it lost. Comments and links
 * are told apart by their row addresses, so a retraction moves nothing else.
 * A change with no timestamp of its own, such as a new body, is dated `now`.
 */
export function changes(
  before: Topic,
  after: Topic,
  now: number,
): TopicEvent[] {
  const topic = after;
  const events: TopicEvent[] = [];
  if (before.title !== after.title) {
    events.push({ kind: "retitled", topic, before: before.title, at: now });
  }
  if (before.body !== after.body) {
    events.push({ kind: "body", topic, before: before.body, at: now });
  }
  for (
    const [left, right, added] of [
      [before, after, true],
      [after, before, false],
    ] as const
  ) {
    const comments = new Map(left.comments.map((c) => [c.address, c]));
    for (const comment of right.comments) {
      const previous = comments.get(comment.address);
      if (previous === undefined) {
        events.push(
          added
            ? { kind: "comment", topic, comment, at: comment.sentAt || now }
            : { kind: "retracted", topic, comment, at: now },
        );
      } else if (added && previous.body !== comment.body) {
        events.push({ kind: "edited", topic, comment, at: now });
      }
    }
    const links = new Set(left.links.map((l) => l.address));
    for (const link of right.links) {
      if (links.has(link.address)) continue;
      events.push(
        added
          ? { kind: "link", topic, link, at: link.addedAt || now }
          : { kind: "unlinked", topic, link, at: now },
      );
    }
    for (const address of right.mentions) {
      if (left.mentions.includes(address)) continue;
      const other = { address, label: right.mentionLabels?.[address] };
      events.push({
        kind: added ? "mention" : "unmentioned",
        topic,
        other,
        at: now,
      });
    }
  }
  return events;
}

/**
 * The events one reading of `topic` records as happening after `at`, by
 * their own timestamps: its filing, its comments, and its links. What
 * changes without a timestamp, such as a title, is not among them.
 */
export function since(topic: Topic, at: number): TopicEvent[] {
  return [
    ...(topic.createdAt > at
      ? [{ kind: "filed" as const, topic, at: topic.createdAt }]
      : []),
    ...presentComments(topic).flatMap((comment) =>
      comment.sentAt > at
        ? [{ kind: "comment" as const, topic, comment, at: comment.sentAt }]
        : []
    ),
    ...topic.links.flatMap((link) =>
      link.addedAt > at
        ? [{ kind: "link" as const, topic, link, at: link.addedAt }]
        : []
    ),
  ];
}
