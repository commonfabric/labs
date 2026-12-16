/** The visible discussion, search results and thread windows of a Topics board. */

import { z } from "zod";

import { minOf } from "@commonfabric/collections/math";

/** A complete discussion as stored in the private offline copy and seen file. */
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
  edges: z.record(z.string(), z.string()),
});

/** A discussion with references to live rows only. */
export type Topic = z.infer<typeof discussion>;
type TopicComment = Topic["comments"][number];

/** A Topic that matched a search, with the lines that matched. */
export interface SearchHit {
  topic: Topic;
  snippets: string[];
}

/** Lines of context shown for each matching Topic. */
const SNIPPETS_PER_TOPIC = 3;

/** Characters of a matching line shown around its first match. */
const SNIPPET_WIDTH = 200;

/**
 * The Topics matching every one of `patterns` somewhere in the title, the
 * body, a comment, a link, or the name of an author, or in those of them
 * `fields` names, newest activity first, less those whose titles match a
 * pattern of `exclude`. Retracted comments and links are not searched. With
 * no patterns, every Topic not excluded matches.
 */
export function searchTopics(
  topics: readonly Topic[],
  patterns: readonly RegExp[],
  { fields = FIELDS, exclude = [] }: SearchScope = {},
): SearchHit[] {
  const hits: SearchHit[] = [];
  for (const topic of topics) {
    if (exclude.some((pattern) => matches(topic.title, pattern))) continue;
    const sections = topicSections(topic).filter(({ field }) =>
      fields.includes(field)
    );
    if (!patterns.every((p) => sections.some(({ text }) => matches(text, p)))) {
      continue;
    }
    const snippets = sections.flatMap(({ field, label, text }) =>
      field === "title" || field === "authors"
        ? []
        : text.split("\n").flatMap((line) => {
          const at = firstMatch(line, patterns);
          return at === undefined ? [] : [`${label}: ${excerpt(line, at)}`];
        })
    ).slice(0, SNIPPETS_PER_TOPIC);
    hits.push({ topic, snippets });
  }
  return hits.sort((a, b) => b.topic.lastActivityAt - a.topic.lastActivityAt);
}

/** The parts of a Topic a search term can match. */
export const FIELDS = [
  "title",
  "body",
  "comments",
  "links",
  "authors",
] as const;

/** One of {@link FIELDS}. */
export type Field = typeof FIELDS[number];

/** Where a search looks, and which Topics it leaves out by their titles. */
export interface SearchScope {
  /** The parts a term may match, every part when not given. */
  fields?: readonly Field[];

  /** Patterns a Topic's title matches to be left out. */
  exclude?: readonly RegExp[];
}

/**
 * The searchable parts of a Topic: each is one of {@link FIELDS}, with a
 * label a match is shown under and the text it matches.
 */
function topicSections(
  topic: Topic,
): { field: Field; label: string; text: string }[] {
  const comments = presentComments(topic);
  const links = topic.links;
  return [
    { field: "title", label: "title", text: topic.title },
    { field: "body", label: "body", text: topic.body },
    ...comments.map((comment, index) => ({
      field: "comments" as const,
      label: `comment ${index + 1} (${comment.author})`,
      text: comment.body,
    })),
    ...links.map((link) => ({
      field: "links" as const,
      label: "link",
      text: `${link.label} ${link.url}`,
    })),
    ...[
      topic.createdBy,
      ...comments.map((comment) => comment.author),
      ...links.map((link) => link.addedBy),
    ].map((text) => ({ field: "authors" as const, label: "author", text })),
  ];
}

/**
 * Whether `pattern` matches `text`, searching from its start whatever the
 * pattern's `lastIndex`, which this leaves as it was. `RegExp.prototype.test`
 * instead starts a global or sticky pattern at its `lastIndex` and moves it.
 */
export function matches(text: string, pattern: RegExp): boolean {
  return text.search(pattern) >= 0;
}

function firstMatch(
  line: string,
  patterns: readonly RegExp[],
): number | undefined {
  const found = patterns.map((pattern) => line.search(pattern)).filter((at) =>
    at >= 0
  );
  return found.length === 0 ? undefined : minOf(found);
}

function excerpt(line: string, at: number): string {
  const trimmed = line.trim();
  const offset = at - (line.length - line.trimStart().length);
  if (trimmed.length <= SNIPPET_WIDTH) return trimmed;
  const start = Math.max(
    0,
    Math.min(offset - 60, trimmed.length - SNIPPET_WIDTH),
  );
  const end = start + SNIPPET_WIDTH;
  return (start > 0 ? "…" : "") + trimmed.slice(start, end) +
    (end < trimmed.length ? "…" : "");
}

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
export function formatTopicLine(topic: Topic, now: Now): string {
  const present = presentComments(topic).length;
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
