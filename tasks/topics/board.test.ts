import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { assemble, identityWarning, load } from "./board.ts";
import {
  discussion,
  numberOf,
  observe,
  relatedTerms,
  watchSearch,
  Window,
} from "./views.ts";
import { detailPage } from "./test/pages.ts";
import { CfFailure, failure, parameters } from "./session.ts";
import { changes, record } from "./follow.ts";
import { formatTopic, formatTopicLine, topicRecord } from "./topic.ts";
import { split } from "./write.ts";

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
    [{
      address: space + "f".repeat(64),
      value: { 0: first, 1: second, 2: 42, 3: "Bread" },
    }],
  ]);
}

describe("Topics board", () => {
  it("joins placements to updates by address across reordered edits", () => {
    const view = new Window();
    expect(view.apply({
      status: "first",
      edits: [
        { op: "place", address: first, at: 0 },
        { op: "place", address: second, at: 1 },
        { op: "update", address: second, fields: { 120: "two" } },
        { op: "update", address: first, fields: { 120: "one" } },
      ],
    })).toEqual([{ 120: "one" }, { 120: "two" }]);
    expect(
      view.apply({
        status: "delta",
        edits: [{ op: "place", address: second, at: 0 }, {
          op: "update",
          address: first,
          fields: { 42: "title" },
        }],
      }),
    ).toEqual([{ 120: "two" }, { 120: "one", 42: "title" }]);
    expect(
      view.apply({
        status: "delta",
        edits: [{ op: "remove", address: first }],
      }),
    ).toEqual([{ 120: "two" }]);
  });
  it("encodes strings as UTF-16 and detail fields in lexical order", () => {
    expect(parameters("🍎")).toBe("0100000004020000003cd84edf");
    expect(parameters({ start: 0, number: 1 })).toBe(
      "0100000009020000000000000003000000000000f03f01000000030000000000000000",
    );
    expect(relatedTerms("The query query for storage")).toBe("query storage");
  });
  it("rejects incomplete windows and missing parents", () => {
    expect(() =>
      new Window().apply({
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
  it("resolves numbers and row IDs on this board and rejects ambiguous fragments", async () => {
    const session = {
      read: () =>
        Promise.resolve({
          status: "first",
          edits: [
            { op: "place", address: first, at: 0 },
            {
              op: "update",
              address: first,
              fields: { 42: { 0: [{ 0: first, 1: 7 }, { 0: second, 1: 42 }] } },
            },
          ],
        }),
    };
    for (
      const ref of [
        "#42",
        "42",
        "top/042",
        second,
        second.slice(-71),
        "bbbbbbbb",
      ]
    ) {
      expect(await numberOf(session, ref)).toBe(42);
    }
    await expect(numberOf(session, "aaaaaaaa")).rejects.toThrow(/Ambiguous/);
    await expect(numberOf(session, "bbbbbbb")).rejects.toThrow();
    await expect(numberOf(session, second.replace("8090", "8091"))).rejects
      .toThrow();
  });
  it("settles an already canceled search without opening a subscription", async () => {
    await watchSearch(
      {
        follow: () => {
          throw new Error("Unexpected subscription");
        },
      },
      "pie",
      AbortSignal.abort(),
      () => {
        throw new Error("Unexpected delivery");
      },
    );
  });
  it("counts distinct Topics after repeated hits in the same discussion", async () => {
    const reply = (parents: string[]) => ({
      status: "first",
      edits: parents.flatMap((parent, i) => {
        const address = space + i.toString(16).padStart(64, "0");
        return [{ op: "place", address, at: i }, {
          op: "update",
          address,
          fields: {
            40: {
              0: 500,
              1: parent,
              2: "Ada",
              3: 1,
              4: 200,
              5: i + 1,
              6: "Pie",
            },
          },
        }];
      }),
    });
    const session = {
      follow: (view: string) =>
        ReadableStream.from([
          reply(
            view === "replies"
              ? [...Array.from({ length: 50 }, () => first), second]
              : [],
          ),
        ]),
    };
    let seen: string[] = [];
    await watchSearch(session, "pie", new AbortController().signal, (items) => {
      seen = items.map((item) => item.address);
    });
    expect(seen).toEqual([first, second]);
  });
  it("delivers direct search hits before secondary results and ignores superseded updates", async () => {
    const stop = new AbortController();
    type Packet = { status: string; edits: unknown[] };
    const sources = new Map<string, ReadableStreamDefaultController<Packet>>();
    const session = {
      follow: (name: string) =>
        new ReadableStream<Packet>({
          start: (c) => {
            sources.set(name, c);
          },
        }),
    };
    const firstSeen = Promise.withResolvers<void>();
    const updates: string[][] = [];
    const watching = watchSearch(session, "pie", stop.signal, (list) => {
      updates.push(list.map((t) => t.title));
      firstSeen.resolve();
    });
    const result = {
      status: "first",
      edits: [{ op: "place", address: first, at: 0 }, {
        op: "update",
        address: first,
        fields: {
          40: { 0: 500, 1: first, 2: "Ada", 3: 2, 4: 200, 5: 7, 6: "Pie" },
        },
      }],
    };
    sources.get("matches")!.enqueue(result);
    await firstSeen.promise;
    expect(updates).toEqual([["Pie"]]);
    stop.abort();
    sources.get("replies")!.enqueue(result);
    for (const source of sources.values()) source.close();
    await watching;
    expect(updates).toHaveLength(1);
  });
  it("skips an interrupted detail page and delivers the next complete revision", async () => {
    function result(revision: number, n: number) {
      const replies = Array.from(
        { length: n },
        (_, i) => ({
          0: space + i.toString(16).padStart(64, "0"),
          1: { 0: "Ben", 1: [], 2: 200, 3: "Hello", 4: first },
        }),
      );
      const thread = {
        0: first,
        1: { 0: 500, 1: "Ada", 2: "Body", 3: [], 4: 100, 5: 7, 6: "Pie" },
      };
      return {
        status: "first",
        edits: [{ op: "place", address: first, at: 0 }, {
          op: "update",
          address: first,
          fields: {
            42: { 0: [], 1: [], 2: replies, 3: revision, 4: [thread] },
          },
        }],
      };
    }
    const session = {
      follow: () => ReadableStream.from([result(1, 128), result(2, 1)]),
      read: () => Promise.resolve(result(2, 0)),
    };
    const topics = await Array.fromAsync(observe(session, 7));
    expect(topics.map((t) => t.comments.length)).toEqual([1]);
  });
  it("pages outgoing mention rows and labels targets outside the watch list", async () => {
    function result(start: number, count: number) {
      const mentions = Array.from({ length: count }, (_, i) => ({
        0: space + (i + start + 200).toString(16).padStart(64, "0"),
        1: {
          0: first,
          1: space + (i + start).toString(16).padStart(64, "0"),
          2: i + start + 10,
          3: "Bread",
        },
      }));
      const thread = {
        0: first,
        1: { 0: 500, 1: "Ada", 2: "Body", 3: [], 4: 100, 5: 7, 6: "Pie" },
      };
      return {
        status: "first",
        edits: [{ op: "place", address: first, at: 0 }, {
          op: "update",
          address: first,
          fields: { 42: { 0: [], 1: mentions, 2: [], 3: 1, 4: [thread] } },
        }],
      };
    }
    const session = {
      follow: () => ReadableStream.from([result(0, 128)]),
      read: () => Promise.resolve(result(128, 1)),
    };
    const [topic] = await Array.fromAsync(observe(session, 7));
    expect(topic.mentions).toHaveLength(129);
    const before = { ...topic, mentions: topic.mentions.slice(0, 128) };
    expect(changes(before, topic, [topic])).toEqual([{
      kind: "mention",
      text: "top/138 Bread",
    }]);
    expect(changes(topic, before, [before])).toEqual([{
      kind: "unmentioned",
      text: "top/138 Bread",
    }]);
  });
  it("says the checkout is older than the board when a row has another shape", async () => {
    const read = (number: unknown) => () =>
      Promise.resolve(detailPage([], number));
    expect((await discussion({ read: read(7) }, "7")).title).toBe("Pie");
    await expect(discussion({ read: read("7") }, "7")).rejects.toThrow(
      /^This checkout's Topics client does not understand the board \(.* at 5\)\. The checkout is probably older than the board\./,
    );
  });
  it("warns only when CF_IDENTITY names a key other than the signing key", () => {
    expect(identityWarning("/keys/a.key", "/keys/a.key")).toBeUndefined();
    expect(identityWarning("/keys/a.key", undefined)).toBeUndefined();
    expect(identityWarning("/keys/a.key", "/keys/old.key")).toBe(
      "The Topics task does not sign with CF_IDENTITY (/keys/old.key). It signs" +
        " with /keys/a.key. Set CF_KEY_FILE to the key to sign with.",
    );
    expect(identityWarning(undefined, "/keys/old.key")).toContain(
      "(/keys/old.key). CF_KEY_FILE is not set. Set CF_KEY_FILE",
    );
  });
  it("reads a missing export as another version and other failures as cf's reply", () => {
    expect(
      failure({
        status: "not-found",
        message: "No such visible export",
        address: first + "/revision",
      }).message,
    ).toContain("(the board has no export " + first + "/revision)");
    expect(failure({ status: "refused", reason: "update-required" }).message)
      .toContain("(the board's server requires a newer client)");
    expect(failure({ status: "refused", reason: "authentication" }))
      .toBeInstanceOf(CfFailure);
    const missing = failure({ status: "not-found", message: "No such Topic" });
    expect(missing).toBeInstanceOf(CfFailure);
    const hostile = new CfFailure({
      status: "error",
      message: "a\x1b]0;x\x07b",
    });
    expect(hostile.message).toBe(
      "cf request failed (error): a\\u001b]0;x\\u0007b",
    );
    expect(missing.message).toBe(
      "cf request failed (not-found): No such Topic",
    );
  });
  it("formats a Topic whole, and as one line of a listing", () => {
    const t = board()[1];
    expect(formatTopic(t, t.address, { last: 1 }).split("\n")).toEqual([
      "# top/7: Pastry",
      "",
      "Address: " + first,
      "Created 1970-01-01 00:01Z by Ada; last activity 1970-01-01 00:08Z; " +
      "2 comments; 1 link.",
      "",
      "Apple Pie",
      "",
      "## Links",
      "",
      "- [pr] Fix <https://example.org/> (Tom)",
      "",
      "## Mentions",
      "",
      "- " + second,
      "",
      "## Comments",
      "",
      "1 of 2 shown.",
      "",
      "### 2. Bob, 1970-01-01 00:08Z",
      "",
      "Warm",
    ]);
    const listed = {
      ...t,
      comments: 1,
      lastActivityAt: 10 * 60_000,
    };
    const at = (minutes: number) => ({
      now: 10 * 60_000 + minutes * 60_000,
      timeZone: "UTC",
    });
    expect(formatTopicLine(listed, at(0))).toBe(
      "top/7  just now    Pastry  [1 comment]",
    );
    expect(formatTopicLine(listed, at(5))).toBe(
      "top/7  5m ago      Pastry  [1 comment]",
    );
    expect(formatTopicLine({ ...listed, comments: 2 }, at(120))).toBe(
      "top/7  2h ago      Pastry  [2 comments]",
    );
    expect(formatTopicLine({ ...listed, comments: 0 }, at(48 * 60))).toBe(
      "top/7  1970-01-01  Pastry",
    );
    expect(formatTopicLine({ ...listed, lastActivityAt: 0 }, at(0))).toBe(
      "top/7  -           Pastry  [1 comment]",
    );
  });

  it("keeps thread numbering, timestamps and continued text when filtering", () => {
    const topics = board();
    const t = topics[1];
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
  });
  it("reports changed comment text once under its original row identity", () => {
    const topics = board();
    const before = topics[1];
    const after = structuredClone(before);
    after.comments[0].body = "Revised";
    expect(changes(before, after, topics)).toEqual([{
      kind: "edited",
      text: "Revised",
    }]);
  });
  it("reports only the removed row when the first comment is retracted", () => {
    const topics = board();
    const before = topics[1];
    const after = { ...before, comments: before.comments.slice(1) };
    expect(changes(before, after, topics)).toEqual([{
      kind: "retracted",
      text: "Cold",
      author: undefined,
    }]);
  });
  it("keeps private baselines and prevents a different signer from consuming the watch", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const client = {
        address: first,
        viewer: "did:key:alice",
        env: {},
        scope: "Alice",
        path: dir + "/board",
      };
      const topics = board();
      const path = dir + "/seen";
      await record(client, path, topics, () => true);
      const original = await load(path);
      await expect(
        record({ ...client, scope: "Bob" }, path, topics, () => true),
      ).rejects.toThrow("records Topics for another signer");
      expect(await load(path)).toEqual(original);
      const mode = (await Deno.stat(path)).mode;
      if (mode !== null) expect(mode & 0o077).toBe(0);
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
  it("keeps a surrogate pair intact at the codec boundary", () => {
    const text = "a".repeat(32767) + "🍎" + "b".repeat(32768);
    const { first, rest } = split(text);
    expect(first.length).toBe(32767);
    expect(rest[0].startsWith("🍎")).toBe(true);
    expect(first + rest.join("")).toBe(text);
  });
});
