import { expect } from "@std/expect";

import { maxOf } from "@commonfabric/collections/math";
import { describe, it } from "@commonfabric/test-support/test";

import { generateTopics } from "../bench/bench-generated-topics.ts";
import {
  parseTopics,
  type SnapshotTopic,
} from "../bench/bench-topics-snapshot.ts";
import { discussion, switches } from "./bench-discussion.ts";

describe("bench-generated-topics", () => {
  /** The value that `share` of the sorted values fall below. */
  function at(values: number[], share: number) {
    return values.toSorted((a, b) => a - b)[Math.floor(share * values.length)];
  }

  /** The discussions replied to last, in the order the page lists them. */
  function active(topics: SnapshotTopic[]) {
    const last = (t: SnapshotTopic) =>
      maxOf([0, ...t.comments.map((c) => c.sentAt ?? 0)]);
    return topics.filter((t) => last(t) > 0).sort((a, b) => last(b) - last(a));
  }

  describe("generateTopics()", () => {
    it("returns the same board each time and a valid snapshot at every size", () => {
      for (const size of [1, 2, 100, 1000]) {
        const topics = generateTopics(size);
        expect(topics).toHaveLength(size);
        expect(generateTopics(size)).toEqual(topics);
        expect(parseTopics(JSON.stringify({ topics }))).toEqual(topics);
      }
    });

    it("returns mostly short discussions beside a few very long ones", () => {
      const topics = generateTopics(4800);
      const counts = topics.map((t) => t.comments.length);
      expect(at(counts, 0.5)).toBe(1);
      expect(at(counts, 0.9)).toBe(7);
      expect(maxOf(counts)).toBeGreaterThan(400);
      const total = counts.reduce((sum, count) => sum + count, 0);
      expect(total / topics.length).toBeGreaterThan(3);
      expect(total / topics.length).toBeLessThan(4);
      const bodies = topics.map((t) => t.body.length);
      expect(at(bodies, 0.5)).toBeGreaterThan(1500);
      expect(at(bodies, 0.5)).toBeLessThan(1800);
      expect(maxOf(bodies)).toBeGreaterThan(50000);
      expect(at(topics.map((t) => t.links.length), 0.5)).toBe(0);
      expect(maxOf(topics.map((t) => t.links.length)))
        .toBeGreaterThan(40);
      expect(maxOf(topics.map((t) => t.mentions.length)))
        .toBeGreaterThan(50);
    });

    it("returns a varied vocabulary in which a few words are most of the text", () => {
      const words = new Map<string, number>();
      let total = 0;
      for (const topic of generateTopics(1000)) {
        for (const word of topic.body.split(/\s+/)) {
          words.set(word, (words.get(word) ?? 0) + 1);
          total++;
        }
      }
      expect(words.size).toBeGreaterThan(10000);
      const top = [...words.values()].sort((a, b) => b - a).slice(0, 100)
        .reduce((sum, count) => sum + count, 0);
      expect(top / total).toBeGreaterThan(0.35);
      expect(top / total).toBeLessThan(0.5);
    });

    it("returns recent replies to older discussions, among them long ones", () => {
      for (const size of [100, 4800]) {
        const topics = generateTopics(size);
        const window = active(topics);
        expect(window).toHaveLength(30);
        const [a, b] = switches(topics, window.map((t) => t.numericId));
        expect(discussion(a).count).toBe(282);
        expect(discussion(b).count).toBe(131);
        expect(discussion(b).body).not.toBe(discussion(a).body);
      }
    });
  });
});
