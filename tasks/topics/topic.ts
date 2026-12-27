/** The visible discussion, search results and thread windows of a Topics board. */

import { z } from "zod";

/** A complete discussion as stored in a private follow baseline. */
export const discussion = z.object({
  address: z.string(),
  number: z.string(),
  title: z.string(),
  body: z.string(),
  createdAt: z.number(),
  createdBy: z.string(),
  lastActivityAt: z.number(),
  comments: z.array(z.object({
    address: z.string(),
    body: z.string(),
    author: z.string(),
    sentAt: z.number(),
  })),
  links: z.array(z.object({
    address: z.string(),
    kind: z.string(),
    label: z.string(),
    url: z.string(),
    addedBy: z.string(),
    addedAt: z.number(),
  })),
  mentions: z.array(z.string()),
  mentionLabels: z.record(z.string(), z.string()).optional(),
  edges: z.record(z.string(), z.string()),
});

/** A discussion with references to live rows only. */
export type Topic = z.infer<typeof discussion>;
type TopicComment = Topic["comments"][number];

/**
 * What the link a Topic cited as `top/42` carries starts with: the team's
 * short link to it, which the browser opens in its reader.
 */
export const TOPIC_LINK = "http://top/";

/** The link a Topic cited as `top/<number>` carries. */
export function topicLink(number: string): string {
  return TOPIC_LINK + number;
}

/** The fields a result row needs without downloading a discussion. */
export type Listing =
  & Pick<
    Topic,
    | "address"
    | "number"
    | "title"
    | "createdAt"
    | "createdBy"
    | "lastActivityAt"
  >
  & { comments: number };

/** The moment a listing is made, and the time zone it is read in. */
export interface Now {
  now: number;
  timeZone: string;
}

/**
 * When `at` was, as seen at `now`: an age within the last day (`just now`,
 * `12m ago`, `5h ago`), and otherwise the day in the time zone, as
 * `2026-10-18`; `-` for a missing timestamp. Ten columns wide, so a listing's
 * titles line up.
 */
function when(at: number, { now, timeZone }: Now): string {
  const minutes = Math.floor((now - at) / 60_000);
  const label = at <= 0
    ? "-"
    : minutes < 1
    ? "just now"
    : minutes < 60
    ? `${minutes}m ago`
    : minutes < 24 * 60
    ? `${Math.floor(minutes / 60)}h ago`
    : new Intl.DateTimeFormat("en-CA", {
      timeZone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
    }).format(at);
  return label.padEnd(10);
}

/**
 * Formats the minute `at` falls in, in UTC: `2026-10-18 14:31Z`, `-` for
 * none.
 */
export function minute(at: number): string {
  return at > 0
    ? new Date(at).toISOString().slice(0, 16).replace("T", " ") + "Z"
    : "-";
}

/** The comments that are not retracted, oldest first, as the Topic shows them. */
export function presentComments(topic: Topic): TopicComment[] {
  return topic.comments.toSorted((a, b) => a.sentAt - b.sentAt);
}

/** `1 comment`, `2 comments`. */
function count(n: number, noun: string): string {
  return `${n} ${noun}${n === 1 ? "" : "s"}`;
}

/**
 * One line naming a Topic: its number, when it was last active as seen at
 * `now`, its title, and its size.
 */
export function formatTopicLine(topic: Listing, now: Now): string {
  const present = topic.comments;
  return `top/${topic.number}  ${when(topic.lastActivityAt, now)}  ` +
    topic.title +
    (present === 0 ? "" : `  [${count(present, "comment")}]`);
}

/**
 * A whole Topic as Markdown: a header, the body, the links, and the thread.
 * Retracted comments and links are left out, as the Topic's own view leaves
 * them out.
 */
export function formatTopic(
  topic: Topic,
  address: string,
  window: ThreadWindow = {},
): string {
  const comments = presentComments(topic);
  const shown = threadOf(topic, window);
  const links = topic.links;
  const lines = [
    `# top/${topic.number}: ${topic.title}`,
    "",
    `Address: ${address}`,
    `Created ${minute(topic.createdAt)}` +
    (topic.createdBy === "" ? "" : ` by ${topic.createdBy}`) +
    `; last activity ${minute(topic.lastActivityAt)}; ` +
    `${count(comments.length, "comment")}; ${count(links.length, "link")}.`,
    "",
    topic.body.trim() === "" ? "(no body)" : topic.body.trimEnd(),
  ];
  if (links.length > 0) {
    lines.push("", "## Links", "");
    for (const link of links) {
      const label = link.label === "" || link.label === link.url
        ? ""
        : ` ${link.label}`;
      lines.push(
        `- [${link.kind}]${label} <${link.url}>` +
          (link.addedBy === "" ? "" : ` (${link.addedBy})`),
      );
    }
  }
  if (topic.mentions.length) {
    lines.push("", "## Mentions", "");
    for (const id of topic.mentions) lines.push("- " + id);
  }
  if (comments.length > 0) {
    lines.push("", "## Comments");
    if (shown.length < comments.length) {
      lines.push("", `${shown.length} of ${comments.length} shown.`);
    }
    for (const { number, comment } of shown) {
      lines.push(
        "",
        `### ${number}. ${comment.author || "unknown"}, ` +
          `${minute(comment.sentAt)}`,
        "",
        comment.body.trimEnd(),
      );
    }
  }
  return lines.join("\n");
}

/** Which of a long thread's comments to show. */
export interface ThreadWindow {
  /** Only comments sent at or after this time, in milliseconds. */
  since?: number;

  /** Only the last this many comments, after `since`. */
  last?: number;
}

/**
 * The comments of `topic` that `window` shows, oldest first, each with its
 * number in the whole thread.
 */
export function threadOf(
  topic: Topic,
  { since, last }: ThreadWindow,
): { number: number; comment: TopicComment }[] {
  const numbered = presentComments(topic).map((comment, index) => ({
    number: index + 1,
    comment,
  })).filter(({ comment }) => since === undefined || comment.sentAt >= since);
  return last === undefined
    ? numbered
    : numbered.slice(Math.max(0, numbered.length - last));
}

/**
 * A Topic as plain data for a program to read: its present comments, those
 * `window` shows, numbered in the whole thread, and its present links.
 */
export function topicRecord(topic: Topic, window: ThreadWindow = {}) {
  return {
    number: topic.number,
    address: topic.address,
    title: topic.title,
    body: topic.body,
    createdAt: topic.createdAt,
    createdBy: topic.createdBy,
    lastActivityAt: topic.lastActivityAt,
    comments: threadOf(topic, window).map(({ number, comment }) => ({
      number,
      address: comment.address,
      author: comment.author,
      body: comment.body,
      sentAt: comment.sentAt,
    })),
    links: topic.links.map((link) => ({
      address: link.address,
      kind: link.kind,
      url: link.url,
      label: link.label,
      addedBy: link.addedBy,
      addedAt: link.addedAt,
    })),
    mentions: topic.mentions,
  };
}
