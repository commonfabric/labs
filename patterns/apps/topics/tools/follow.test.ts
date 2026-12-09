import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  BOARD,
  type BoardServer,
  boardServer,
  INPUT_1,
  link,
  SPACE,
} from "./board-fixture.ts";
import type { Opening } from "./browser.ts";
import type { TopicEvent } from "./events.ts";
import {
  describeEvent,
  type FollowFilter,
  followTopics,
  recordSeen,
  reported,
} from "./follow.ts";
import type { Topic, TopicComment, TopicLink } from "./mirror.ts";

/** A Topic with every field defaulted except those given. */
function topic(fields: Partial<Topic>): Topic {
  return {
    number: "1",
    address: "of:fid1:entry-1",
    piece: "of:fid1:piece-1",
    title: "Fryer",
    body: "Body.",
    createdAt: 100,
    updatedAt: 100,
    createdBy: "Sol (agent)",
    lastActivityAt: 100,
    comments: [],
    links: [],
    mentions: [],
    ...fields,
  };
}

/** A comment with every field defaulted except those given. */
function comment(fields: Partial<TopicComment>): TopicComment {
  return {
    author: "Ada (person)",
    body: "Hi.",
    sentAt: Date.UTC(2026, 11, 8, 14, 3),
    removed: false,
    ...fields,
  };
}

/** A link with every field defaulted except those given. */
function weblink(fields: Partial<TopicLink>): TopicLink {
  return {
    kind: "pr",
    url: "https://example.com/pull/7",
    label: "Fix",
    addedBy: "Bo (agent)",
    removed: false,
    ...fields,
  };
}

/** The Topic numbered `number` on the board, found by its number. */
function numbered(number: string): Opening {
  return {
    name: `top/${number}`,
    find: (topics) => topics.find((topic) => topic.number === number),
  };
}

describe("follow", () => {
  describe("followTopics()", () => {
    let board: BoardServer;
    let dir: string;
    let comments: ReturnType<typeof link>[];

    beforeEach(async () => {
      board = await boardServer();
      dir = await Deno.makeTempDir({ prefix: "topics-tool-follow-" });
      comments = [...INPUT_1.comments];
    });

    afterEach(async () => {
      await board.close();
      await Deno.remove(dir, { recursive: true });
    });

    /** Adds a comment by `author` to Topic 1, in a commit of its own. */
    async function addComment(author: string, body: string): Promise<void> {
      const id = `of:fid1:comment-${comments.length + 1}`;
      const sentAt = Date.UTC(2026, 11, 8, 14, comments.length);
      comments = [...comments, link(id)];
      await board.write({
        [id]: {
          value: { author: { kind: "agent", name: author }, body, sentAt },
        },
        "of:fid1:input-1": { value: { ...INPUT_1, comments } },
      });
    }

    /**
     * Follows the Topics numbered `numbers` until a change is reported,
     * running `act` once the follow says it is waiting, and returns what was
     * written and noted. With `cut`, the session ends once the follow says it
     * is waiting instead, as when a run is cut short, and the run fails; with
     * `fail`, writing what it reports fails, and so does the run.
     */
    async function follow(
      numbers: readonly string[],
      filter: FollowFilter = {},
      act: () => Promise<void> = () => Promise.resolve(),
      { cut = false, fail = false } = {},
    ): Promise<{ written: string[]; notes: string[] }> {
      const written: string[] = [];
      const notes: string[] = [];
      let acting = Promise.resolve();
      let close = () => Promise.resolve();
      const running = followTopics(
        {
          board: BOARD,
          mirror: join(dir, "copy.json"),
          seen: join(dir, "seen.json"),
        },
        numbers.map(numbered),
        filter,
        {
          async connect() {
            const { client, session } = await board.mount();
            close = () => client.close();
            return { space: SPACE, session, close };
          },
          now: () => 5000,
          write(text) {
            if (fail) throw new Error("Writing failed.");
            written.push(text);
          },
          note(text) {
            notes.push(text);
            acting = cut ? close() : act();
          },
        },
      );
      if (cut) await expect(running).rejects.toThrow("memory session closed");
      else if (fail) await expect(running).rejects.toThrow("Writing failed.");
      else await running;
      await acting;
      return { written, notes };
    }

    it("prints a comment made on a followed Topic once it waits, and not one on another Topic", async () => {
      const run = await follow(["1"], {}, async () => {
        await board.write({
          "of:fid1:input-2": {
            value: {
              title: "Donut glaze",
              comments: [{ body: "Elsewhere.", sentAt: 4000 }],
            },
          },
        });
        await addComment("Bo", "Live.");
      });

      expect(run).toEqual({
        written: [
          "top/1: comment 2 by Bo (agent), 2026-12-08 14:01Z:\n\nLive.",
        ],
        notes: ["Following top/1; waiting for a change."],
      });
    });

    it("prints at once a change made while nothing followed, and only once", async () => {
      await follow(["1", "2"], {}, () => addComment("Bo", "First."));
      await board.write({
        "of:fid1:input-2": {
          value: { title: "Glaze", body: "Glaze ratios.", comments: [] },
        },
      });

      // A comment once it waits ends the run should the rename go unprinted.
      const missed = await follow(["1", "2"], {}, () => addComment("Bo", "2."));
      const next = await follow(
        ["1", "2"],
        {},
        () => addComment("Bo", "Next."),
      );

      expect(missed).toEqual({
        written: ['top/2 was renamed from "Donut glaze" to "Glaze".'],
        notes: [],
      });
      expect(next.written).toEqual([
        "top/1: comment 3 by Bo (agent), 2026-12-08 14:02Z:\n\nNext.",
      ]);
    });

    it("takes a Topic newly named as seen as it stands", async () => {
      await follow(["1"], {}, () => addComment("Bo", "First."));

      const run = await follow(
        ["1", "2"],
        {},
        () => addComment("Bo", "Second."),
      );

      expect(run).toEqual({
        written: [
          "top/1: comment 3 by Bo (agent), 2026-12-08 14:02Z:\n\nSecond.",
        ],
        notes: ["Following top/1, top/2; waiting for a change."],
      });
    });

    it("keeps what it saw of a Topic a run leaves out, and prints a change to it once it is named again", async () => {
      await follow(["1", "2"], {}, () => addComment("Bo", "First."));
      const without = await follow(["1"], {}, async () => {
        await board.write({
          "of:fid1:input-2": {
            value: { title: "Glaze", body: "Glaze ratios.", comments: [] },
          },
        });
        await addComment("Bo", "Second.");
      });
      // A comment once it waits ends the run should the rename go unprinted.
      const again = await follow(["1", "2"], {}, () => addComment("Bo", "3."));

      expect(without.written).toEqual([
        "top/1: comment 3 by Bo (agent), 2026-12-08 14:02Z:\n\nSecond.",
      ]);
      expect(again.written).toEqual([
        'top/2 was renamed from "Donut glaze" to "Glaze".',
      ]);
    });

    it("takes as seen what the filter left out in a run cut short", async () => {
      await follow(["1"], {}, () => addComment("Bo", "First."));
      await addComment("Sol", "Mine.");
      await follow(["1"], { agentName: "Sol" }, undefined, { cut: true });

      const next = await follow(["1"], {}, () => addComment("Bo", "Next."));

      expect(next.written).toEqual([
        "top/1: comment 4 by Bo (agent), 2026-12-08 14:03Z:\n\nNext.",
      ]);
    });

    it("keeps a Topic first named in a run cut short, and prints a change to it on the next run", async () => {
      await follow(["1"], {}, () => addComment("Bo", "First."));
      await follow(["1", "2"], {}, undefined, { cut: true });
      await board.write({
        "of:fid1:input-2": {
          value: { title: "Glaze", body: "Glaze ratios.", comments: [] },
        },
      });

      // A comment once it waits ends the run should the rename go unprinted.
      const next = await follow(["1", "2"], {}, () => addComment("Bo", "2."));

      expect(next.written).toEqual([
        'top/2 was renamed from "Donut glaze" to "Glaze".',
      ]);
    });

    it("lets a Topic be recorded in its file while it follows, and keeps a record already there", async () => {
      const seen = join(dir, "seen.json");
      const glaze = topic({
        number: "2",
        address: "of:fid1:topic-piece-2",
        piece: "of:fid1:topic-piece-2",
        title: "Donut glaze",
        body: "Glaze ratios.",
      });
      const first = await follow(["1"], {}, async () => {
        await recordSeen(seen, BOARD, [glaze], [], (_, was) => !was);
        await board.write({
          "of:fid1:input-2": {
            value: { title: "Glaze", body: "Glaze ratios.", comments: [] },
          },
        });
        await recordSeen(
          seen,
          BOARD,
          [{ ...glaze, title: "Glaze" }],
          [],
          (_, was) => !was,
        );
        await addComment("Bo", "First.");
      });
      // A comment once it waits ends the run should the rename go unprinted.
      const second = await follow(["1", "2"], {}, () => addComment("Bo", "2."));

      expect(first.written).toEqual([
        "top/1: comment 2 by Bo (agent), 2026-12-08 14:01Z:\n\nFirst.",
      ]);
      expect(second.written).toEqual([
        'top/2 was renamed from "Donut glaze" to "Glaze".',
      ]);
    });

    it("prints again a change it failed to write", async () => {
      await follow(["1"], {}, () => addComment("Bo", "First."));
      await follow(["1"], {}, () => addComment("Bo", "Lost?"), { fail: true });

      // A comment once it waits ends the run should the first go unprinted.
      const next = await follow(["1"], {}, () => addComment("Bo", "Next."));

      expect(next.written).toEqual([
        "top/1: comment 3 by Bo (agent), 2026-12-08 14:02Z:\n\nLost?",
      ]);
    });

    it("prints a reference to a Topic once that Topic is on the board", async () => {
      const run = await follow(["1"], {}, async () => {
        await board.write({
          "of:fid1:input-1": {
            value: { ...INPUT_1, mentioned: [link("of:fid1:topic-piece-3")] },
          },
        });
        await board.write({
          "of:fid1:topic-piece-3": {
            value: {},
            argument: link("of:fid1:input-3"),
          },
          "of:fid1:input-3": {
            value: { title: "Third", comments: [], links: [] },
          },
          "of:fid1:board-input": {
            value: {
              names: {
                "1": link("of:fid1:topic-alias-1"),
                "2": link("of:fid1:topic-piece-2"),
                "3": link("of:fid1:topic-piece-3"),
              },
            },
          },
        });
        // Ends the run should the reference go unprinted.
        await addComment("Bo", "Done.");
      });

      expect(run.written.join("\n\n")).toContain(
        "top/1 now mentions top/3: Third",
      );
    });

    it("prints a reference once, though the Topic it names leaves the board for a while", async () => {
      const names = (numbers: string[]) => ({
        "of:fid1:board-input": {
          value: {
            names: Object.fromEntries(
              numbers.map((number) => [
                number,
                link(
                  number === "1"
                    ? "of:fid1:topic-alias-1"
                    : `of:fid1:topic-piece-${number}`,
                ),
              ]),
            ),
          },
        },
      });
      const mentioning = {
        ...INPUT_1,
        mentioned: [link("of:fid1:topic-piece-2")],
      };
      const mentioned = await follow(["1"], {}, async () => {
        await board.write({ "of:fid1:input-1": { value: mentioning } });
      });
      await board.write(names(["1"]));
      await follow(["1"], {}, undefined, { cut: true });
      await board.write(names(["1", "2"]));

      // A comment once it waits ends the run should the reference be printed
      // again or not.
      const back = await follow(["1"], {}, async () => {
        await board.write({
          "of:fid1:done": {
            value: {
              author: { kind: "agent", name: "Bo" },
              body: "Done.",
              sentAt: 9000,
            },
          },
          "of:fid1:input-1": {
            value: {
              ...mentioning,
              comments: [...INPUT_1.comments, link("of:fid1:done")],
            },
          },
        });
      });

      expect(mentioned.written).toEqual([
        "top/1 now mentions top/2: Donut glaze",
      ]);
      expect(back.written).toEqual([
        "top/1: comment 2 by Bo (agent), 1970-01-01 00:00Z:\n\nDone.",
      ]);
    });

    it("goes on following when a Topic named stops being on the board", async () => {
      const run = await follow(["1", "2"], {}, async () => {
        await board.write({
          "of:fid1:board-input": {
            value: { names: { "1": link("of:fid1:topic-alias-1") } },
          },
        });
        await addComment("Bo", "Still here.");
      });

      expect(run.written).toEqual([
        "top/1: comment 2 by Bo (agent), 2026-12-08 14:01Z:\n\nStill here.",
      ]);
    });

    it("leaves out what the filter leaves out, and takes it as seen", async () => {
      const filter = { agentName: "Sol", match: /oil/ };
      const run = await follow(["1"], filter, async () => {
        await addComment("Sol", "My own oil.");
        await addComment("Bo", "Not about frying.");
        await addComment("Bo", "Hot oil.");
      });
      const later = await follow(["1"], {}, () => addComment("Ada", "Done."));

      expect(run.written).toEqual([
        "top/1: comment 4 by Bo (agent), 2026-12-08 14:03Z:\n\nHot oil.",
      ]);
      expect(later.written).toEqual([
        "top/1: comment 5 by Ada (agent), 2026-12-08 14:04Z:\n\nDone.",
      ]);
    });

    it("throws naming a Topic the board does not have", async () => {
      await expect(follow(["1", "9"])).rejects.toThrow(
        "The board has no Topic top/9.",
      );
    });

    it("throws for a seen file it did not write, or wrote for another board", async () => {
      const seen = join(dir, "seen.json");
      await Deno.writeTextFile(seen, "not JSON");
      await expect(follow(["1"])).rejects.toThrow(
        "is not a file `follow` wrote",
      );

      await Deno.writeTextFile(
        seen,
        JSON.stringify({ board: BOARD, topics: { "1": { number: "1" } } }),
      );
      await expect(follow(["1"])).rejects.toThrow(
        "is not a file `follow` wrote",
      );

      // A file whose record is not under its Topic's address.
      await Deno.remove(seen);
      await follow(["1"], {}, () => addComment("Bo", "First."));
      const written = JSON.parse(await Deno.readTextFile(seen));
      await Deno.writeTextFile(
        seen,
        JSON.stringify({
          ...written,
          topics: {
            "of:fid1:elsewhere": written.topics["of:fid1:topic-alias-1"],
          },
        }),
      );
      await expect(follow(["1"])).rejects.toThrow(
        "is not a file `follow` wrote",
      );

      await Deno.writeTextFile(
        seen,
        JSON.stringify({ board: "of:fid1:other", topics: {} }),
      );
      await expect(follow(["1"])).rejects.toThrow(
        'records Topics of the board `"of:fid1:other"`',
      );

      await Deno.remove(seen);
      await Deno.mkdir(seen);
      await expect(follow(["1"])).rejects.toThrow(Deno.errors.IsADirectory);
    });

    it("throws when the session ends before anything is reported", async () => {
      const run = await follow(["1"], {}, undefined, { cut: true });

      expect(run.written).toEqual([]);
    });
  });

  describe("reported()", () => {
    const own = comment({ author: "Egory Z0 (agent)" });
    const by = (event: TopicEvent) => (filter: FollowFilter) =>
      reported(event, filter);

    it("returns `false` for a comment or link signed with the agent name, and `true` for another author's", () => {
      const ownComment = by({
        kind: "comment",
        topic: topic({}),
        comment: own,
        at: 1,
      });
      const ownLink = by({
        kind: "link",
        topic: topic({}),
        link: weblink({ addedBy: "Egory Z0" }),
        at: 1,
      });

      const person = by({
        kind: "comment",
        topic: topic({}),
        comment: comment({ author: "Egory Z0 (person)" }),
        at: 1,
      });

      expect(ownComment({ agentName: "Egory Z0" })).toBe(false);
      expect(ownLink({ agentName: "Egory Z0" })).toBe(false);
      expect(ownComment({ agentName: "Egory" })).toBe(true);
      expect(ownComment({ agentName: "Egory Z0 (agent" })).toBe(true);
      expect(person({ agentName: "Egory Z0" })).toBe(true);
      expect(ownComment({})).toBe(true);
    });

    it("returns `true` for a change no author is recorded for, whatever the agent name", () => {
      const renamed = by({
        kind: "retitled",
        topic: topic({}),
        before: "Old",
        at: 1,
      });
      // Whoever retracted it, or took it back, the board does not record.
      const retracted = by({
        kind: "retracted",
        topic: topic({}),
        comment: { ...own, removed: true },
        at: 1,
      });
      const unlinked = by({
        kind: "unlinked",
        topic: topic({}),
        link: weblink({ addedBy: "Egory Z0 (agent)", removed: true }),
        at: 1,
      });

      expect(renamed({ agentName: "Egory Z0" })).toBe(true);
      expect(retracted({ agentName: "Egory Z0" })).toBe(true);
      expect(unlinked({ agentName: "Egory Z0" })).toBe(true);
    });

    it("returns whether the kind is among those named", () => {
      const event = by({ kind: "body", topic: topic({}), before: "", at: 1 });

      expect(event({ only: new Set(["body", "link"]) })).toBe(true);
      expect(event({ only: new Set(["comment"]) })).toBe(false);
    });

    it("returns whether the change's text matches", () => {
      const mention = by({
        kind: "mention",
        topic: topic({}),
        other: topic({ number: "7", title: "Glaze" }),
        at: 1,
      });
      const linked = by({
        kind: "unlinked",
        topic: topic({}),
        link: weblink({}),
        at: 1,
      });
      const filed = by({ kind: "filed", topic: topic({}), at: 1 });
      const renamed = by({
        kind: "retitled",
        topic: topic({ title: "Fryer fixed" }),
        before: "Fryer",
        at: 1,
      });
      const rewritten = by({
        kind: "body",
        topic: topic({ body: "Cold oil." }),
        before: "Body.",
        at: 1,
      });

      expect(mention({ match: /top\/7 Glaze/ })).toBe(true);
      expect(mention({ match: /Fryer/ })).toBe(false);
      expect(linked({ match: /pull\/7 Fix/ })).toBe(true);
      expect(linked({ match: /Fryer/ })).toBe(false);
      expect(filed({ match: /Fryer/ })).toBe(true);
      expect(filed({ match: /Glaze/ })).toBe(false);
      expect(renamed({ match: /fixed/ })).toBe(true);
      expect(renamed({ match: /Cold/ })).toBe(false);
      expect(rewritten({ match: /Cold/ })).toBe(true);
      expect(rewritten({ match: /fixed/ })).toBe(false);
    });
  });

  describe("describeEvent()", () => {
    const sent = comment({});
    const thread = topic({
      comments: [comment({ body: "Earlier.", sentAt: 1 }), sent],
    });

    it("returns each kind of change as a line naming the Topic, with any text after it", () => {
      const other = topic({ number: "7", title: "Glaze" });
      const at = Date.UTC(2026, 11, 8, 15, 30);

      const events: TopicEvent[] = [
        { kind: "filed", topic: thread, at },
        { kind: "comment", topic: thread, comment: sent, at },
        { kind: "edited", topic: thread, comment: sent, at },
        {
          kind: "retracted",
          topic: thread,
          comment: comment({ author: "", removed: true }),
          at,
        },
        { kind: "retitled", topic: thread, before: 'Old "name"', at },
        { kind: "body", topic: topic({ body: "New body.\n" }), before: "", at },
        { kind: "link", topic: thread, link: weblink({}), at },
        {
          kind: "link",
          topic: thread,
          link: weblink({ kind: "web", label: "", addedBy: "" }),
          at,
        },
        { kind: "unlinked", topic: thread, link: weblink({ label: "" }), at },
        { kind: "mention", topic: thread, other, at },
        { kind: "unmentioned", topic: thread, other, at },
      ];

      expect(events.map(describeEvent)).toEqual([
        "top/1 was filed: Fryer",
        "top/1: comment 2 by Ada (person), 2026-12-08 14:03Z:\n\nHi.",
        "top/1: comment 2 by Ada (person), edited 2026-12-08 15:30Z:\n\nHi.",
        "top/1: the comment sent 2026-12-08 14:03Z was retracted.",
        'top/1 was renamed from "Old \\"name\\"" to "Fryer".',
        "top/1 has a new body:\n\nNew body.",
        "top/1: the pr link https://example.com/pull/7 (Fix) was added by Bo (agent).",
        "top/1: the web link https://example.com/pull/7 was added.",
        "top/1: the pr link https://example.com/pull/7 was taken back.",
        "top/1 now mentions top/7: Glaze",
        "top/1 no longer mentions top/7: Glaze",
      ]);
    });
  });
});
