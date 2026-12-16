import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { assemble, load, readWindows, refresh, rowsOf, save } from "./board.ts";
import { changes, record } from "./follow.ts";
import { searchTopics, topicRecord } from "./mirror.ts";
import { checkIndexedText, find, split } from "./write.ts";

const space = "cf://localhost:8090/did:peer:example/cfrow1:";
const first = space + "a".repeat(64);
const second = space + "a".repeat(8) + "b".repeat(56);

function board() {
  return assemble([
    [
      {
        address: second,
        value: { 0: 300, 1: "Bob", 2: "Two", 3: [], 4: 150, 5: 42, 6: "Bread" },
      },
      {
        address: first,
        value: {
          0: 500,
          1: "Ada",
          2: "Apple",
          3: [" Pie"],
          4: 100,
          5: 7,
          6: "Pastry",
        },
      },
    ],
    [
      {
        address: space + "c".repeat(64),
        value: { 0: "Eve", 1: ["d"], 2: 200, 3: "Col", 4: first },
      },
      {
        address: space + "d".repeat(64),
        value: { 0: "Bob", 1: [], 2: 500, 3: "Warm", 4: first },
      },
    ],
    [{
      address: space + "e".repeat(64),
      value: {
        0: "Tom",
        1: "Fix",
        2: "pr",
        3: 400,
        4: first,
        5: "https://example.org/",
      },
    }],
    [{ address: space + "f".repeat(64), value: { 0: first, 1: second } }],
  ]);
}

describe("Topics board", () => {
  it("joins placements to updates by address across reordered edits", () => {
    expect(rowsOf({
      generation: 1,
      status: "first",
      edits: [
        { op: "place", address: first, at: 1 },
        { op: "place", address: second, at: 0 },
        { op: "update", address: first, fields: { 120: "one" } },
        { op: "update", address: second, fields: { 120: "two" } },
      ],
    })).toEqual([{ address: second, value: "two" }, {
      address: first,
      value: "one",
    }]);
  });
  it("follows offsets across empty pages and stops on the last nonempty page", async () => {
    const field = { 0: "example" };
    const page = (next: number, addresses: string[]) => ({
      generation: 1,
      status: "first",
      edits: [
        { op: "place", address: first, at: 0 },
        {
          op: "update",
          address: first,
          fields: {
            42: {
              0: next,
              1: addresses.map((address) => ({ 0: address, 1: field })),
            },
          },
        },
      ],
    });
    const parameters: string[] = [];
    const pages = [page(512, []), page(0, [first, second])];
    const result = await readWindows((params) => {
      parameters.push(params);
      return Promise.resolve(pages.shift());
    });
    expect(parameters).toEqual([
      "01000000030000000000000000",
      "01000000030000000000008040",
    ]);
    expect(result).toEqual([{ address: first, value: field }, {
      address: second,
      value: field,
    }]);
    await expect(readWindows(() => Promise.resolve(page(512, [first])))).rejects
      .toThrow(/twice/);
    await expect(readWindows(() => Promise.resolve(page(512, [])))).rejects
      .toThrow(/advance/);
  });
  it("rejects incomplete windows and missing parents", () => {
    expect(() =>
      rowsOf({
        generation: 1,
        status: "first",
        edits: [{ op: "place", address: first, at: 0 }],
      })
    ).toThrow();
    expect(() =>
      assemble([
        [],
        [{
          address: second,
          value: { 0: "Bob", 1: [], 2: 200, 3: "Cold", 4: first },
        }],
        [],
        [],
      ])
    ).toThrow(/missing Topic/);
  });
  it("resolves numbers and row IDs on this board and rejects ambiguous fragments", () => {
    const topics = board();
    for (
      const ref of [
        "#42",
        "42",
        "top/42",
        second,
        second.slice(-71),
        "bbbbbbbb",
      ]
    ) {
      expect(find(topics, ref).address).toBe(second);
    }
    expect(() => find(topics, "aaaaaaaa")).toThrow(/Ambiguous/);
    expect(() => find(topics, "bbbbbbb")).toThrow();
    expect(() => find(topics, second.replace("8090", "8091"))).toThrow();
  });
  it("keeps thread numbering, timestamps and continued text when filtering", () => {
    const topics = board();
    const t = find(topics, "7");
    expect(t.body).toBe("Apple Pie");
    expect(t.createdAt).toBe(100000);
    expect(t.comments[0].body).toBe("Cold");
    expect(t.mentions).toEqual([second]);
    expect(t.links[0].addedBy).toBe("Tom");
    expect(topicRecord(t, { since: 300000, last: 1 }).comments).toEqual([{
      address: space + "d".repeat(64),
      author: "Bob",
      body: "Warm",
      number: 2,
      sentAt: 500000,
    }]);
    expect(searchTopics(topics, [/Cold/, /Fix/]).map((h) => h.topic.number))
      .toEqual(["7"]);
    expect(searchTopics(topics, [/cold/i], { fields: ["title"] })).toEqual([]);
  });
  it("reports changed comment text once under its original row identity", () => {
    const topics = board();
    const before = find(topics, "7");
    const after = structuredClone(before);
    after.comments[0].body = "Revised";
    expect(changes(before, after, topics)).toEqual([{
      kind: "edited",
      text: "Revised",
    }]);
  });
  it("reports only the removed row when the first comment is retracted", () => {
    const topics = board();
    const before = find(topics, "7");
    const after = { ...before, comments: before.comments.slice(1) };
    expect(changes(before, after, topics)).toEqual([{
      kind: "retracted",
      text: "Cold",
      author: undefined,
    }]);
  });
  it("keeps private snapshots and prevents a different signer from consuming the watch", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const client = {
        address: first,
        env: {},
        scope: "Alice",
        path: dir + "/board",
      };
      const topics = board();
      await save(client.path, { version: "1/3", topics });
      expect(await refresh(client, { offline: true })).toEqual(topics);
      const path = dir + "/seen";
      await record(client, path, topics, () => true);
      const original = await load(path);
      await expect(
        record({ ...client, scope: "Bob" }, path, topics, () => true),
      ).rejects.toThrow();
      expect(await load(path)).toEqual(original);
      const mode = (await Deno.stat(path)).mode;
      if (mode !== null) expect(mode & 0o077).toBe(0);
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
  it("accepts long prose and catches an oversized indexed word", () => {
    checkIndexedText("a bc".repeat(12000));
    checkIndexedText("猫".repeat(11000));
    checkIndexedText("a".repeat(32750));
    expect(() => checkIndexedText("և".repeat(11000))).toThrow(/long word/);
    expect(() => checkIndexedText("a".repeat(32751))).toThrow(/long word/);
  });
  it("keeps a surrogate pair intact at the codec boundary", () => {
    const text = "a".repeat(32767) + "🍎" + "b".repeat(32768);
    const { first, rest } = split(text);
    expect(first.length).toBe(32767);
    expect(rest[0].startsWith("🍎")).toBe(true);
    expect(first + rest.join("")).toBe(text);
  });
});
