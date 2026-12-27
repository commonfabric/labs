import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { changes, since } from "./events.ts";
import type { Topic } from "./topic.ts";

const SPACE = "cf://localhost:8090/did:peer:example/cfrow1:";
const row = (c: string) => SPACE + c.repeat(64);

const before: Topic = {
  address: row("a"),
  number: "7",
  title: "Pastry",
  body: "Apple",
  createdAt: 100,
  createdBy: "Ada",
  lastActivityAt: 300,
  comments: [
    { address: row("c"), author: "Eve", body: "Cold", sentAt: 200 },
    { address: row("d"), author: "Bob", body: "Warm", sentAt: 300 },
  ],
  links: [{
    address: row("e"),
    kind: "pr",
    label: "Fix",
    url: "https://example.org/",
    addedBy: "Tom",
    addedAt: 250,
  }],
  mentions: [row("b")],
  mentionLabels: { [row("b")]: "top/42 Bread" },
  edges: { [row("b")]: row("f") },
};

describe("events", () => {
  it("names what turns one reading of a Topic into the next, in order", () => {
    const after: Topic = {
      ...before,
      title: "Tart",
      body: "Pear",
      comments: [
        { ...before.comments[0], body: "Colder" },
        { address: row("9"), author: "Ann", body: "New", sentAt: 400 },
      ],
      links: [{ ...before.links[0], address: row("8"), addedAt: 0 }],
      mentions: [row("7")],
      mentionLabels: { [row("7")]: "top/43 Rye" },
    };
    const found = changes(before, after, 999);
    expect(found.map((e) => [e.kind, e.at])).toEqual([
      ["retitled", 999],
      ["body", 999],
      ["edited", 999],
      ["comment", 400],
      // A link with no time of its own is dated when it was seen.
      ["link", 999],
      ["mention", 999],
      ["retracted", 999],
      ["unlinked", 999],
      ["unmentioned", 999],
    ]);
    expect(found.every((e) => e.topic === after)).toBe(true);
    expect(found[0]).toMatchObject({ before: "Pastry" });
    expect(found[1]).toMatchObject({ before: "Apple" });
    expect(found[5]).toMatchObject({
      other: { address: row("7"), label: "top/43 Rye" },
    });
    expect(found[6]).toMatchObject({ comment: { body: "Warm" } });
    expect(found[8]).toMatchObject({
      other: { address: row("b"), label: "top/42 Bread" },
    });
    // The same reading twice names nothing.
    expect(changes(before, before, 999)).toEqual([]);
  });

  it("names what one reading places after a time, by its own timestamps", () => {
    expect(since(before, 0).map((e) => [e.kind, e.at])).toEqual([
      ["filed", 100],
      ["comment", 200],
      ["comment", 300],
      ["link", 250],
    ]);
    expect(since(before, 250).map((e) => [e.kind, e.at])).toEqual([
      ["comment", 300],
    ]);
    expect(since(before, 300)).toEqual([]);
  });
});
