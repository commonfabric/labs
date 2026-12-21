import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  parseTopics,
  replayTopics,
  type SnapshotTopic,
} from "../bench/bench-topics-snapshot.ts";

describe("bench-topics-snapshot", () => {
  const author = { name: "Taylor" };
  const link = {
    addedBy: author,
    kind: "web",
    url: "https://example.org/",
    label: "Minutes",
  };

  function topic(numericId: number): SnapshotTopic {
    return {
      id: "top/" + numericId,
      numericId,
      title: "Meeting " + numericId,
      body: "Agenda",
      author,
      confidentiality: "public",
      comments: [],
      links: [],
      mentions: [],
    };
  }

  describe("parseTopics()", () => {
    it("returns a numbered prefix with only references within the prefix", () => {
      const first = topic(1);
      first.title = " ";
      first.mentions = ["top/3", "top/2"];
      const text = JSON.stringify({ topics: [topic(2), topic(3), first] });
      expect(parseTopics(text, 2)).toEqual([
        { ...first, title: "Untitled #1", mentions: ["top/2"] },
        topic(2),
      ]);
    });

    it("throws for a private or noncontiguous prefix even when skipping invalid replies", () => {
      for (
        const row of [topic(2), { ...topic(1), confidentiality: "private" }]
      ) {
        const text = JSON.stringify({ topics: [row] });
        expect(() => parseTopics(text, 1, "skip")).toThrow(
          "Expected public topic",
        );
      }
    });

    it("throws for invalid edges and replies unless explicitly asked to skip them", () => {
      const invalid = [
        { comments: [{ author, body: " " }] },
        { links: [{ ...link, url: "https://example.org/invalid path" }] },
        { mentions: ["top/1"] },
        { mentions: ["top/9"] },
        { mentions: ["top/2", "top/2"] },
      ];
      for (const fields of invalid) {
        const text = JSON.stringify({
          topics: [{ ...topic(1), ...fields }, topic(2)],
        });
        expect(() => parseTopics(text, 1)).toThrow();
        expect(parseTopics(text, 1, "skip")).toEqual([topic(1)]);
      }
    });
  });

  describe("replayTopics()", () => {
    it("returns committed IDs in order and attaches replies, links and mentions to those IDs", async () => {
      const first = topic(1), second = topic(2);
      const prefix = "a".repeat(32767);
      first.body = prefix + "🌿";
      first.mentions = [second.id];
      second.links = [{ ...link, removedAt: "today" }];
      second.comments = [{ author, body: prefix + "🌿", removedAt: 5000 }];
      const ids = ["bb".repeat(32), "aa".repeat(32)];
      const [a, b] = ids.map((id) => Uint8Array.fromHex(id));
      const calls: unknown[] = [];
      const result = await replayTopics([first, second], (verb, batch) => {
        calls.push([verb, batch]);
        return Promise.resolve(verb === "file" ? ids : ["cc".repeat(32)]);
      });
      expect(result).toEqual(ids);
      expect(calls).toEqual([
        ["file", [
          ["Taylor", prefix, ["🌿"], first.title],
          ["Taylor", "Agenda", [], second.title],
        ]],
        ["link", [["Taylor", "Minutes", "web", true, b, link.url]]],
        ["mention", [[a, b]]],
        ["comment", [["Taylor", ["🌿"], true, prefix, b]]],
      ]);
    });

    it("submits replies in the order they were sent, with one event per time", async () => {
      const first = topic(1), second = topic(2);
      first.comments = [
        { author, body: "Late", sentAt: 2 },
        { author, body: "Undated" },
      ];
      second.comments = [
        { author, body: "Early", sentAt: 1 },
        { author, body: "Also undated" },
      ];
      const events: unknown[][] = [];
      await replayTopics([first, second], (verb, batch) => {
        if (verb === "comment") events.push(batch.map((row) => row[3]));
        return Promise.resolve(batch.map((_, i) => String(i).repeat(64)));
      });
      expect(events).toEqual([["Undated", "Also undated"], ["Early"], [
        "Late",
      ]]);
    });

    it("shrinks mention batches as the board grows without losing any edges", async () => {
      const topics = Array.from({ length: 5001 }, (_, i) => topic(i + 1));
      topics[0].mentions = topics.slice(1).map((t) => t.id);
      const ids = topics.map((t) => t.numericId.toString(16).padStart(64, "0"));
      const mentions: unknown[] = [];
      const sizes: number[] = [];
      const result = await replayTopics(topics, (verb, batch, offset) => {
        if (verb === "mention") {
          sizes.push(batch.length);
          for (const row of batch) mentions.push(row[1]);
        }
        return Promise.resolve(ids.slice(offset, offset + batch.length));
      });
      expect(result).toEqual(ids);
      expect(sizes[0]).toBe(4);
      expect(sizes.slice(-10)).toEqual(Array(10).fill(1));
      expect(mentions).toEqual(
        ids.slice(1).map((id) => Uint8Array.fromHex(id)),
      );
    });
  });
});
