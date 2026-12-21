/** Selects complete Topics discussions from the rendered activity window. */

import { searchText } from "@commonfabric/pattern-language";

import type { SnapshotTopic as Topic } from "../bench/bench-topics-snapshot.ts";

/** The selected article includes live replies in filing order. */
export function discussion(topic: Topic) {
  const comments = topic.comments.filter((c) => !c.removedAt).slice(0, 4096);
  return {
    heading: "#" + topic.numericId + " " + topic.title,
    body: topic.body,
    count: comments.length,
    last: comments.at(-1)?.body.trim(),
  };
}

/** Picks the two busiest discussions the viewer can select without paging. */
export function switches(topics: Topic[], numbers: number[]) {
  const candidates = numbers.map((number) => {
    const topic = topics[number - 1];
    if (!topic || topic.numericId !== number) {
      throw new Error("Unexpected Topics activity entry");
    }
    return { topic, count: discussion(topic).count };
  }).sort((a, b) => b.count - a.count || a.topic.numericId - b.topic.numericId);
  const [a, b] = candidates;
  if (!a || !b || !b.count || a.topic === b.topic) {
    throw new Error("Expected two distinct discussions with replies");
  }
  return [a.topic, b.topic];
}

/**
 * The mention picker uses filing order, independent of activity. Find a new
 * target that Words can also open to exercise the incoming link.
 */
export function mentionTarget(topics: Topic[], source: Topic) {
  const tried = new Set<string>();
  for (const candidate of topics.slice(0, 50)) {
    const term = candidate.title.match(/[\p{L}\p{N}]+/u)?.[0];
    if (!term || tried.has(term)) continue;
    tried.add(term);
    const matches = searchText(topics, term, {
      fields: (row) => [row.title, row.body],
      weights: [2, 1],
      prefix: true,
    }).slice(0, 50).map(({ row }) => row.numericId);
    const target = topics.slice(0, 50).find((topic) =>
      topic !== source && !source.mentions.includes(topic.id) &&
      matches.includes(topic.numericId)
    );
    if (target) return { target, term, matches };
  }
  throw new Error("No new mention available in the Topics picker");
}
