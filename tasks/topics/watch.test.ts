import { expect } from "@std/expect";
import { beforeEach, describe, it } from "@commonfabric/test-support/test";

import { Channel } from "./test/channel.ts";
import type { Listing, Topic } from "./topic.ts";
import { stripAnsi } from "./tui/ansi.ts";
import { Watcher, type WatchFeed } from "./watch.ts";

const NOW = Date.UTC(2026, 9, 26, 12, 0, 0);
const HOUR = 3_600_000;
const SPACE = "cf://localhost:8090/did:peer:example/cfrow1:";

function address(n: number): string {
  return SPACE + n.toString(16).padStart(64, "0");
}

function topic(number: number, fields: Partial<Topic> = {}): Topic {
  return {
    address: address(number),
    number: String(number),
    title: `Topic ${number}`,
    body: "",
    createdAt: NOW - 48 * HOUR,
    createdBy: "Sol (agent)",
    lastActivityAt: NOW - 48 * HOUR,
    comments: [],
    links: [],
    mentions: [],
    edges: {},
    ...fields,
  };
}

function listing(t: Topic): Listing {
  return {
    address: t.address,
    number: t.number,
    title: t.title,
    createdAt: t.createdAt,
    createdBy: t.createdBy,
    lastActivityAt: t.lastActivityAt,
    comments: t.comments.length,
  };
}

/** A stream whose next value fails with `error`. */
function failing<T>(error: Error): AsyncIterable<T> {
  return {
    [Symbol.asyncIterator]: () => ({ next: () => Promise.reject(error) }),
  };
}

/** What wakes a test waiting for the watcher. */
let wake = Promise.withResolvers<void>();

/** The board as the test changes it. */
class FakeFeed implements WatchFeed {
  board = new Map<string, Topic>();
  page: Channel<Listing[]> | undefined;
  followed = new Map<string, Channel<Topic>>();
  unreadable = new Set<string>();
  tries: string[] = [];
  failure: Error | undefined;

  activity(signal: AbortSignal): AsyncIterable<Listing[]> {
    if (this.failure !== undefined) return failing(this.failure);
    this.page = new Channel(signal);
    return this.page;
  }

  observe(number: number, signal: AbortSignal): AsyncIterable<Topic> {
    const key = String(number);
    this.tries.push(key);
    if (this.unreadable.has(key)) {
      return failing(new Error(`No top/${number}.`));
    }
    const channel = new Channel<Topic>(signal);
    this.followed.set(key, channel);
    const found = this.board.get(key);
    if (found !== undefined) channel.push(found);
    wake.resolve();
    return channel;
  }

  /** Changes `topics` on the board, as following them shows. */
  update(...topics: Topic[]): void {
    for (const t of topics) {
      this.board.set(t.number, t);
      this.followed.get(t.number)?.push(t);
    }
  }

  /** Has the activity view list what the board holds, newest first. */
  list(): void {
    this.page!.push(
      [...this.board.values()].sort((a, b) =>
        b.lastActivityAt - a.lastActivityAt
      ).map(listing),
    );
  }
}

describe("watch", () => {
  let feed: FakeFeed;
  let watcher: Watcher;
  let now: number;

  beforeEach(() => {
    feed = new FakeFeed();
    now = NOW;
    watcher = new Watcher({
      feed,
      where: "board.example",
      redraw: () => wake.resolve(),
      now: () => now,
    });
  });

  async function until(ready: () => boolean): Promise<void> {
    while (!ready()) {
      await wake.promise;
      wake = Promise.withResolvers();
    }
  }

  function screen(width = 150, height = 80, at = now): string {
    return watcher.frame(width, height, at).map(stripAnsi).join("\n");
  }

  const ada = topic(1, {
    title: "Flaky fryer test",
    body: "The fryer fails.",
    lastActivityAt: NOW - 2 * HOUR,
    comments: [{
      address: SPACE + "c".repeat(64),
      author: "Ada (person)",
      body: "Reproduced with cold oil.",
      sentAt: NOW - 2 * HOUR,
    }],
  });

  /** Starts the watcher on a board holding `topics`. */
  async function started(...topics: Topic[]): Promise<void> {
    watcher.start();
    feed.update(...topics);
    feed.list();
    await until(() =>
      feed.followed.size === topics.length && screen().includes("● LIVE") &&
      !screen().includes("Nothing has happened")
    );
  }

  it("opens on what the listed Topics record, beside the list", async () => {
    expect(screen()).toContain("○ connecting");
    expect(screen()).toContain("Reading the board…");
    await started(
      ada,
      topic(2, {
        title: "Oven timing",
        createdAt: NOW - 5 * HOUR,
        lastActivityAt: NOW - 5 * HOUR,
      }),
    );
    const text = screen();
    expect(text).toContain("◆ Topics  board.example");
    expect(text).toContain("RECENT ACTIVITY");
    expect(text).toContain("1 Flaky fryer test");
    expect(text).toContain("2 Oven timing");
    expect(text).toContain("● comment");
    expect(text).toContain("Ada (person)");
    expect(text).toContain("Reproduced with cold oil.");
    expect(text).toContain("● new topic");
    expect(text).toContain("filed by Sol (agent)");
    expect(text).toContain("waiting for changes");
    // The newest of what the feed opens on comes first.
    expect(text.indexOf("Reproduced")).toBeLessThan(text.indexOf("filed by"));
    // What the feed opens on is not animated.
    expect(watcher.nextFrame(now)).toBeUndefined();
  });

  it("types in a comment that arrives, lighting up its Topic", async () => {
    await started(ada);
    now = NOW + 1000;
    feed.update({
      ...ada,
      lastActivityAt: now,
      comments: [...ada.comments, {
        address: SPACE + "d".repeat(64),
        author: "Bo (person)",
        body: "Hot oil works much better than cold oil does.",
        sentAt: now,
      }],
    });
    await until(() => screen().includes("Bo (person)"));
    expect(watcher.nextFrame(now)).toBe(33);
    // At first it is being typed in, with a cursor after what is typed.
    expect(screen(150, 80, now)).not.toContain("Hot oil works much better");
    expect(screen(150, 80, now + 400)).toContain("▌");
    expect(screen(150, 80, now + 2000)).toContain(
      "Hot oil works much better than cold oil does.",
    );
    expect(screen(150, 80, now + 2000)).toContain("last change");
    expect(watcher.nextFrame(now + 5000)).toBeUndefined();
  });

  it("names each change to a Topic it follows, mentions included", async () => {
    await started(ada);
    // A mention changes no activity time, and still arrives.
    feed.update({
      ...ada,
      mentions: [address(2)],
      mentionLabels: { [address(2)]: "top/2 Oven timing" },
    });
    await until(() => screen().includes("● mention"));
    expect(screen(150, 80, now + 2000)).toContain("top/2  Oven timing");
    feed.update({
      ...ada,
      title: "Fryer test fixed",
      body: "The fryer passes.",
      lastActivityAt: NOW,
      comments: [],
      links: [{
        address: SPACE + "e".repeat(64),
        kind: "pr",
        label: "Fix fryer",
        url: "https://github.example/pull/9",
        addedBy: "Sol (agent)",
        addedAt: NOW,
      }],
    });
    await until(() => screen().includes("● renamed"));
    const text = screen(150, 120, NOW + 10_000);
    expect(text).toContain("was Flaky fryer test");
    expect(text).toContain("● body rewritten");
    expect(text).toContain("+ The fryer passes.");
    expect(text).toContain("− The fryer fails.");
    expect(text).toContain("● comment retracted");
    expect(text).toContain("● link");
    expect(text).toContain("pr link added by Sol (agent)");
    expect(text).toContain("● mention removed");
  });

  it("shows each copy of a line that a body has gained", async () => {
    await started(ada);
    feed.update({
      ...ada,
      body: "The fryer fails.\nThe fryer fails.\nThe fryer fails.",
      lastActivityAt: NOW,
    });
    await until(() => screen().includes("● body rewritten"));
    const text = screen(150, 80, NOW + 10_000);
    expect(text.split("+ The fryer fails.").length - 1).toBe(2);
    expect(text).not.toContain("− The fryer fails.");
  });

  it("tells of a Topic that comes into the list, by what its timestamps place after it was last listed", async () => {
    await started(ada);
    feed.update(
      topic(30, {
        title: "Grill",
        body: "Gets hot.",
        createdAt: NOW,
        lastActivityAt: NOW,
      }),
    );
    feed.list();
    await until(() => screen().includes("top/30  Grill"));
    expect(screen().indexOf("top/30  Grill")).toBeLessThan(
      screen().indexOf("top/1  Flaky fryer test"),
    );
    expect(screen(150, 80, now + 2000)).toContain("Gets hot.");
    // A Topic no longer listed is no longer followed.
    feed.board.delete("1");
    feed.list();
    await until(() => feed.followed.get("1")!.aborted);
  });

  it("follows again a Topic it could not read, telling what it missed", async () => {
    feed.unreadable.add("1");
    await started(topic(2));
    feed.update(ada);
    feed.list();
    await until(() => screen().includes("No top/1."));
    expect(screen()).toContain("● LIVE");
    feed.unreadable.delete("1");
    const comment = {
      address: SPACE + "d".repeat(64),
      author: "Bo (person)",
      body: "Missed while unreadable.",
      sentAt: NOW,
    };
    feed.update({
      ...ada,
      title: "Renamed meanwhile",
      lastActivityAt: NOW,
      comments: [...ada.comments, comment],
    });
    feed.list();
    await until(() =>
      screen(150, 80, NOW + 10_000).includes("Missed while unreadable.")
    );
    const text = screen(150, 80, NOW + 10_000);
    // It joined the list after the view went live, so all its activity
    // since then arrives, once, the comment made before it failed included,
    // and so does its rename since the list last showed it.
    expect(text.split("Reproduced with cold oil.").length).toBe(2);
    expect(text).toContain("was Flaky fryer test");
    expect(text.split("Missed while unreadable.").length).toBe(2);
    expect(text).not.toContain("No top/1.");
  });

  it("waits for a few Topics' first readings before following more", async () => {
    const many = Array.from(
      { length: 20 },
      (_, i) => topic(i + 10, { lastActivityAt: NOW - (i + 3) * HOUR }),
    );
    // Each first reading waits until the test sends it.
    feed.update(...many);
    const held = new Map(feed.board);
    feed.board.clear();
    watcher.start();
    feed.page!.push([...held.values()].map(listing));
    await until(() => feed.followed.size === 8);
    // The most active come first.
    expect([...feed.followed.keys()]).toEqual(
      Array.from({ length: 8 }, (_, i) => String(i + 10)),
    );
    feed.update(held.get("10")!);
    await until(() => feed.followed.size === 9);
    expect(feed.followed.has("18")).toBe(true);
  });

  it("keeps saying why a Topic cannot be followed until it can, and follows it again only once it changes", async () => {
    feed.unreadable.add("1");
    await started(topic(2));
    feed.update(ada);
    feed.list();
    await until(() => screen().includes("No top/1."));
    const tries = () => feed.tries.filter((n) => n === "1").length;
    expect(tries()).toBe(1);
    // A change to another Topic neither hides the problem nor follows it again.
    feed.update({ ...topic(2), title: "Topic two", lastActivityAt: NOW });
    feed.list();
    await until(() => screen().includes("● renamed"));
    expect(screen()).toContain("No top/1.");
    expect(tries()).toBe(1);
    // Once its own listing changes, even only in its count of comments, it
    // is followed again, and what its timestamps place after the view went
    // live arrives, since it was not listed before then.
    feed.unreadable.delete("1");
    feed.update({
      ...ada,
      comments: [...ada.comments, {
        address: SPACE + "d".repeat(64),
        author: "Bo (person)",
        body: "Counted, not timed.",
        sentAt: NOW - HOUR,
      }],
    });
    feed.list();
    await until(() => !screen().includes("No top/1."));
    expect(tries()).toBe(2);
    await until(() =>
      screen(150, 80, NOW + 10_000).includes("Counted, not timed.")
    );
  });

  it("tells of a rename made while a Topic of the opening list waited to be followed", async () => {
    const many = Array.from(
      { length: 10 },
      (_, i) => topic(i + 10, { lastActivityAt: NOW - (i + 3) * HOUR }),
    );
    feed.update(...many);
    const held = new Map(feed.board);
    feed.board.clear();
    watcher.start();
    feed.page!.push([...held.values()].map(listing));
    await until(() => feed.followed.size === 8);
    held.set("19", { ...held.get("19")!, title: "Renamed while waiting" });
    feed.board = held;
    for (const [number, channel] of feed.followed) {
      channel.push(held.get(number)!);
    }
    await until(() => screen().includes("● renamed"));
    expect(screen()).toContain("was Topic 19");
  });

  it("tells a change a Topic awaiting its first reading already holds as it arrives", async () => {
    const many = Array.from(
      { length: 10 },
      (_, i) => topic(i + 10, { lastActivityAt: NOW - (i + 3) * HOUR }),
    );
    feed.update(...many);
    const held = new Map(feed.board);
    feed.board.clear();
    watcher.start();
    feed.page!.push([...held.values()].map(listing));
    await until(() => feed.followed.size === 8);
    // top/19, still waiting to be followed, gains a comment.
    held.set("19", {
      ...held.get("19")!,
      lastActivityAt: NOW,
      comments: [{
        address: SPACE + "d".repeat(64),
        author: "Bo (person)",
        body: "Arrived while waiting.",
        sentAt: NOW,
      }],
    });
    feed.board = held;
    for (const [number, channel] of feed.followed) {
      channel.push(held.get(number)!);
    }
    await until(() =>
      feed.followed.has("19") && screen().includes("Bo (person)")
    );
    expect(watcher.nextFrame(now)).toBe(33);
    expect(screen()).toContain("last change");
  });

  it("tells of a rename made while a Topic that joined the list waited to be followed", async () => {
    await started(ada);
    feed.followed.get("1")!.push(ada);
    // top/2 joins the list, but its first reading waits.
    feed.update(topic(2, { title: "Oven timing", lastActivityAt: NOW - HOUR }));
    const oven = feed.board.get("2")!;
    feed.board.delete("2");
    feed.page!.push([listing(oven), listing(ada)]);
    await until(() => feed.followed.has("2"));
    feed.followed.get("2")!.push({ ...oven, title: "Oven timing fixed" });
    await until(() => screen().includes("was Oven timing"));
  });

  it("forgets a failed Topic once it leaves the list, and reads it afresh when it comes back", async () => {
    await started(ada, topic(2));
    feed.unreadable.add("1");
    feed.followed.get("1")!.end();
    await until(() => screen().includes("stopped sending top/1"));
    // top/1 leaves the list, then comes back with a new comment.
    feed.page!.push([listing(topic(2))]);
    await until(() => !screen().includes("stopped sending top/1"));
    feed.unreadable.delete("1");
    feed.update({
      ...ada,
      body: "Rewritten while away.",
      lastActivityAt: NOW,
      comments: [...ada.comments, {
        address: SPACE + "d".repeat(64),
        author: "Bo (person)",
        body: "Back again.",
        sentAt: NOW,
      }],
    });
    feed.list();
    await until(() => screen(150, 80, NOW + 10_000).includes("Back again."));
    // Its reading from before it left is not compared with.
    expect(screen(150, 80, NOW + 10_000)).not.toContain("● body rewritten");
  });

  it("begins again as it began when a Topic of the opening list fails before its first reading", async () => {
    watcher.start();
    feed.update(ada);
    const held = feed.board.get("1")!;
    feed.board.clear();
    feed.page!.push([listing(held)]);
    await until(() => feed.followed.has("1"));
    // The list shows it renamed, and its reading never comes.
    feed.page!.push([listing({ ...held, title: "Fryer renamed" })]);
    feed.unreadable.add("1");
    feed.followed.get("1")!.end();
    await until(() => screen().includes("stopped sending top/1"));
    feed.unreadable.delete("1");
    const latest = { ...held, title: "Fryer renamed", lastActivityAt: NOW };
    feed.board.set("1", latest);
    feed.page!.push([listing(latest)]);
    await until(() => screen().includes("● renamed"));
    const text = screen(150, 80, NOW + 10_000);
    expect(text.split("was Flaky fryer test").length).toBe(2);
    // Its past opens the feed once, as it would have the first time.
    expect(text.split("Reproduced with cold oil.").length).toBe(2);
  });

  it("ends on q or Control-C, and on nothing else", () => {
    expect(watcher.input(new TextEncoder().encode("q"))).toBe(true);
    expect(watcher.input(new Uint8Array([3]))).toBe(true);
    expect(watcher.input(new TextEncoder().encode("x"))).toBe(false);
    expect(watcher.input(new TextEncoder().encode("\x1b[A"))).toBe(false);
  });

  it("says when the board cannot be followed", async () => {
    feed.failure = new Error("Gone.");
    watcher.start();
    await until(() => screen().includes("Gone."));
    expect(screen()).toContain("○ offline");
  });

  it("says when the board stops sending its activity after going live", async () => {
    await started(ada);
    feed.page!.end();
    await until(() => screen().includes("stopped sending its activity"));
    expect(screen()).toContain("○ offline");
    // The list stays as it was, even if the connection comes back.
    watcher.connection("Cannot reach it.");
    watcher.connection();
    expect(screen()).toContain("○ offline");
    expect(screen()).toContain("stopped sending its activity");
  });

  it("says that the board is offline until its connection is back, still showing it", async () => {
    await started(ada);
    watcher.connection("Cannot reach it.");
    expect(screen()).toContain("○ offline");
    expect(screen()).toContain("Cannot reach it.");
    expect(screen()).toContain("Flaky fryer test");
    watcher.connection();
    expect(screen()).toContain("● LIVE");
    expect(screen()).not.toContain("Cannot reach it.");
  });

  it("asks for a larger terminal when it is too small", () => {
    expect(screen(50, 10)).toContain("at least 60 by 12");
  });

  it("stops following the board and its Topics once closed", async () => {
    await started(ada);
    await watcher.close();
    expect(feed.page!.aborted).toBe(true);
    expect(feed.followed.get("1")!.aborted).toBe(true);
  });
});
