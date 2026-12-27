import { expect } from "@std/expect";
import { beforeEach, describe, it } from "@commonfabric/test-support/test";

import { Browser, type Feed, type Host, type Personal } from "./browse.ts";
import type { Listing, Topic } from "./topic.ts";
import { stripAnsi } from "./tui/ansi.ts";
import { columns } from "./tui/text.ts";
import { Channel } from "./test/channel.ts";
import { type Request, WriteFailure } from "./write.ts";

const NOW = Date.UTC(2026, 9, 26, 12, 0, 0);
const HOUR = 3_600_000;
const SPACE = "cf://localhost:8090/did:peer:example/cfrow1:";

/** The row address of Topic `number`. */
function address(number: number): string {
  return SPACE + number.toString(16).padStart(64, "0");
}

/** A Topic with every field defaulted except those given. */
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

/** What the list shows of `topic`. */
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

/** What wakes a test waiting for the browser: a redraw, or a call it makes. */
let wake = Promise.withResolvers<void>();

/** Wakes the test waiting for the browser. */
function woken() {
  wake.resolve();
}

/** The board's views, as the test pushes them. */
class FakeFeed implements Feed {
  pages: { after?: string; channel: Channel<Listing[]> }[] = [];
  searches: {
    query: string;
    signal: AbortSignal;
    receive: (hits: Listing[]) => void;
  }[] = [];
  topics = new Map<number, Channel<Topic>>();
  writes: Request[] = [];
  answer: (request: Request) => Promise<Topic> = (request) =>
    Promise.resolve(topic(Number(request.args[0]) || 99));
  /** Whether a write is told its invocation before it is answered. */
  dispatches = true;
  related: (text: string) => Promise<Listing[]> = () => Promise.resolve([]);

  /** What following the activity view fails with, if anything. */
  failure: Error | undefined;

  activity(signal: AbortSignal, after?: string): AsyncIterable<Listing[]> {
    const failure = this.failure;
    if (failure !== undefined) {
      return {
        [Symbol.asyncIterator]: () => ({ next: () => Promise.reject(failure) }),
      };
    }
    const channel = new Channel<Listing[]>(signal);
    this.pages.push({ after, channel });
    woken();
    return channel;
  }
  search(
    query: string,
    signal: AbortSignal,
    receive: (hits: Listing[]) => void,
  ) {
    this.searches.push({ query, signal, receive });
    woken();
    return new Promise<void>((resolve) =>
      signal.addEventListener("abort", () => resolve())
    );
  }
  observe(number: number, signal: AbortSignal) {
    const channel = new Channel<Topic>(signal);
    this.topics.set(number, channel);
    woken();
    return channel;
  }
  numberOf(ref: string) {
    const number = /(\d+)$/.exec(ref)?.[1];
    return number === undefined
      ? Promise.reject(new Error("Invalid Topic reference."))
      : Promise.resolve(Number(number));
  }
  async write(request: Request, report: (id: string) => Promise<void>) {
    this.writes.push(request);
    woken();
    if (this.dispatches) await report(request.invocation ?? "f".repeat(64));
    return await this.answer(request);
  }
}

/** A host keeping what is saved, and what is opened and copied. */
class FakeHost implements Host {
  saved: Personal[] = [];
  opened: string[] = [];
  copied: string[] = [];
  open(url: string) {
    this.opened.push(url);
    woken();
    return Promise.resolve();
  }
  copy(text: string) {
    this.copied.push(text);
    woken();
    return Promise.resolve();
  }
  save(state: Personal) {
    this.saved.push(structuredClone(state));
    woken();
    return Promise.resolve();
  }
}

describe("browse", () => {
  let feed: FakeFeed;
  let host: FakeHost;
  let state: Personal;
  let browser: Browser;
  const board = [
    topic(1, {
      title: "Flaky fryer test",
      body:
        "The fryer fails; see [the log](https://ci.example/run/7) and top/2.",
      lastActivityAt: NOW - 2 * HOUR,
      comments: [{
        address: SPACE + "c".repeat(64),
        author: "Ada (person)",
        body: "Reproduced with cold oil.",
        sentAt: NOW - 2 * HOUR,
      }],
      links: [{
        address: SPACE + "d".repeat(64),
        kind: "pr",
        label: "Fix fryer",
        url: "https://github.example/pull/9",
        addedBy: "Sol (agent)",
        addedAt: NOW - 3 * HOUR,
      }],
      mentions: [address(2)],
      mentionLabels: { [address(2)]: "top/2 Oven timing" },
      edges: { [address(2)]: SPACE + "e".repeat(64) },
    }),
    topic(2, { title: "Oven timing", lastActivityAt: NOW - 5 * HOUR }),
    topic(3, {
      title: "[RESOLVED] Old toaster",
      lastActivityAt: NOW - 6 * HOUR,
    }),
  ];

  beforeEach(() => {
    feed = new FakeFeed();
    host = new FakeHost();
    state = {
      since: NOW - 24 * HOUR,
      read: {},
      drafts: {},
      agentName: "Tester (person)",
    };
    browser = make();
  });

  function make(agent?: string, initial?: string): Browser {
    const made = new Browser({
      feed,
      host,
      board: { address: SPACE + "0".repeat(64), viewer: "did:key:me" },
      state,
      redraw: woken,
      now: () => NOW,
      agent,
      initial,
    });
    return made;
  }

  /**
   * Waits until `ready` holds, asking again each time the browser draws of
   * its own accord or calls the feed or the host.
   */
  async function until(ready: () => boolean): Promise<void> {
    while (!ready()) {
      await wake.promise;
      wake = Promise.withResolvers();
    }
  }

  /** Starts the browser and gives it the board's first page of activity. */
  async function started(): Promise<void> {
    browser.start();
    feed.pages[0].channel.push(board.map(listing));
    await until(() => shows("Flaky fryer test"));
  }

  /** Opens Topic `number` in the reader and gives it the Topic. */
  async function reading(number: number): Promise<void> {
    type("\x07");
    type(`${number}\r`);
    await until(() => feed.topics.has(number));
    feed.topics.get(number)!.push(board[number - 1]);
    await until(() => shows(`top/${number} ${board[number - 1].title}`));
  }

  function screen(width = 140, height = 40): string[] {
    return browser.frame(width, height, NOW).map((row) => stripAnsi(row));
  }

  function shows(text: string): boolean {
    return screen().some((row) => row.includes(text));
  }

  function type(text: string): boolean {
    return browser.input(new TextEncoder().encode(text));
  }

  function find(text: string): { x: number; y: number } {
    const rows = screen();
    const y = rows.findIndex((row) => row.includes(text));
    if (y < 0) throw new Error(`The screen does not show ${text}.`);
    return { x: columns(rows[y].slice(0, rows[y].indexOf(text))), y };
  }

  /** Presses the button at the zero-based cell `x`, `y`, as SGR reports it. */
  function press({ x, y }: { x: number; y: number }): void {
    type(`\x1b[<0;${x + 1};${y + 1}M`);
  }

  /** Moves the pointer, the button held, to the cell `x`, `y`. */
  function dragTo({ x, y }: { x: number; y: number }): void {
    type(`\x1b[<32;${x + 1};${y + 1}M`);
  }

  /** Lets the button up at the cell `x`, `y`. */
  function release({ x, y }: { x: number; y: number }): void {
    type(`\x1b[<0;${x + 1};${y + 1}m`);
  }

  /** The Topic the reader's frame names. */
  function readerTitle(): string | undefined {
    return /═ (top\/\d+) ═/.exec(screen()[1])?.[1];
  }

  function click(text: string): void {
    const { x, y } = find(text);
    type(`\x1b[<0;${x + 1};${y + 1}M\x1b[<0;${x + 1};${y + 1}m`);
  }

  it("draws the menu bar, both windows, and the keys", async () => {
    await started();
    const rows = screen();
    expect(rows[0]).toContain("File");
    expect(rows[0]).toContain("Topic");
    expect(rows[0]).toContain("● LIVE");
    expect(rows.at(-1)).toContain("F1 Help");
    expect(shows("Topics")).toBe(true);
    expect(shows("Pick a Topic from the list")).toBe(true);
    expect(screen(50, 10).join("")).toContain("at least 60 by 15");
  });

  it("hides settled Topics until asked, and counts them", async () => {
    await started();
    expect(shows("Old toaster")).toBe(false);
    expect(shows("+1")).toBe(true);
    type("\x14");
    expect(shows("[RESOLVED] Old toaster")).toBe(true);
    expect(state.hideSettled).toBe(false);
  });

  it("marks unread Topics, and reads them once the reader shows them", async () => {
    await started();
    expect(find("Flaky fryer test").x).toBeGreaterThan(0);
    expect(screen().find((r) => r.includes("Flaky fryer"))).toContain("●");
    await reading(1);
    expect(state.read[address(1)]).toBe(board[0].lastActivityAt);
    expect(screen().find((r) => r.includes("Flaky fryer"))).not.toContain("●");
  });

  it("reads a Topic whole: byline, buttons, body, links, mentions, thread", async () => {
    feed.related = () =>
      Promise.resolve([listing(board[0]), listing(board[1])]);
    await started();
    await reading(1);
    await until(() => shows("Most like this"));
    const text = screen().join("\n");
    expect(text).toContain("filed by Sol (agent)");
    expect(text).toContain(" Comment ");
    expect(text).toContain("Links (1)");
    expect(text).toContain("⇄ Fix fryer");
    expect(text).toContain("References (1 out)");
    expect(text).toContain("→ top/2  Oven timing");
    expect(text).toContain("≈ top/2  Oven timing");
    expect(text).not.toContain("≈ top/1");
    expect(text).toContain("1 comment");
    expect(text).toContain("Ada (person)");
    expect(text).toContain("NEW");
    expect(text).toContain("Reproduced with cold oil.");
  });

  it("never draws the control characters a Topic holds", async () => {
    await started();
    type("\x07");
    type("1\r");
    await until(() => feed.topics.has(1));
    feed.topics.get(1)!.push(
      topic(1, { createdBy: "Ada\x1b[31m", body: "\x1b]0;title\x07" }),
    );
    await until(() => shows("filed by"));
    // What is left once the hyperlinks the browser draws, each opened and
    // closed by `ESC ] 8 ; ; <address> BEL`, are taken out.
    const drawn = browser.frame(140, 40, NOW).join("").split("\x1b]8;;")
      .map((part, index) =>
        index === 0 ? part : part.slice(part.indexOf("\x07") + 1)
      ).join("");
    expect(drawn).not.toContain("\x1b]0;");
    expect(drawn).not.toContain("\x07");
    expect(screen().join("")).toContain("Ada␛[31m");
    expect(screen().join("")).toContain("␛]0;title␇");
  });

  it("opens a cited Topic in the reader, and goes back", async () => {
    await started();
    await reading(1);
    click("→ top/2");
    await until(() => feed.topics.has(2));
    feed.topics.get(2)!.push(board[1]);
    await until(() => shows("top/2 Oven timing"));
    type("\x1b[1;3D");
    await until(() => feed.topics.get(1)!.aborted === false);
    expect(feed.topics.get(2)!.aborted).toBe(true);
  });

  it("opens a link elsewhere in a web browser", async () => {
    await started();
    await reading(1);
    click("Fix fryer");
    await until(() => host.opened.length > 0);
    expect(host.opened).toEqual(["https://github.example/pull/9"]);
  });

  it("searches as words are typed, and lists activity again on Escape", async () => {
    await started();
    type("ove");
    expect(feed.searches.map((s) => s.query)).toEqual(["o", "ov", "ove"]);
    expect(feed.searches[0].signal.aborted).toBe(true);
    expect(feed.searches[2].signal.aborted).toBe(false);
    // The last list stays until the search answers.
    expect(shows("Flaky fryer test")).toBe(true);
    feed.searches[2].receive([listing(board[1])]);
    expect(shows("Flaky fryer test")).toBe(false);
    expect(shows("Oven timing")).toBe(true);
    expect(shows("↕ relevance")).toBe(true);
    type("\x1b");
    expect(feed.searches[2].signal.aborted).toBe(true);
    expect(shows("Flaky fryer test")).toBe(true);
  });

  it("searches for what someone wrote when their name is clicked", async () => {
    await started();
    await reading(1);
    click("Ada (person)");
    expect(feed.searches.at(-1)?.query).toBe("Ada (person)");
  });

  it("follows another page of activity once the list reaches its end", async () => {
    const many = Array.from(
      { length: 50 },
      (_, i) => listing(topic(i + 10, { lastActivityAt: NOW - i * HOUR })),
    );
    browser.start();
    feed.pages[0].channel.push(many);
    await until(() => shows("Topic 10"));
    expect(feed.pages.length).toBe(1);
    type("\x1b[F");
    screen();
    expect(feed.pages.length).toBe(2);
    expect(feed.pages[1].after).toBe(many[49].address.slice(-64));
    feed.pages[1].channel.push([listing(topic(70))]);
    await until(() => {
      type("\x1b[F");
      return shows("Topic 70");
    });
    // When the first page's last Topic changes, the second follows anew.
    feed.pages[0].channel.push([listing(topic(9)), ...many.slice(0, 49)]);
    await until(() => feed.pages.length === 3);
    expect(feed.pages[1].channel.aborted).toBe(true);
    expect(feed.pages[2].after).toBe(many[48].address.slice(-64));
  });

  it("lights up a Topic that changes while live", async () => {
    await started();
    expect(browser.nextFrame(NOW)).toBeUndefined();
    feed.pages[0].channel.push([
      listing({ ...board[1], lastActivityAt: NOW, comments: [] }),
      listing(board[0]),
    ]);
    await until(() => browser.nextFrame(NOW) !== undefined);
    expect(browser.nextFrame(NOW)).toBe(33);
  });

  it("posts a comment, keeping its draft until the write lands", async () => {
    await started();
    await reading(1);
    type("c");
    expect(shows("Comment on top/1")).toBe(true);
    type("Hot oil works.");
    expect(state.drafts[`comment/${address(1)}`]?.text).toBe("Hot oil works.");
    const landing = Promise.withResolvers<Topic>();
    feed.answer = () => landing.promise;
    type("\x13");
    await until(() => feed.writes.length === 1);
    expect(feed.writes[0]).toMatchObject({
      command: "comment",
      args: ["1", "Hot oil works."],
      agent: "Tester (person)",
    });
    // The write is recorded before it is made.
    await until(() =>
      host.saved.some((s) =>
        s.drafts[`comment/${address(1)}`]?.invocation === "f".repeat(64)
      )
    );
    expect(shows("writing")).toBe(true);
    landing.resolve(board[0]);
    await until(() => shows("Confirmed top/1."));
    expect(state.drafts).toEqual({});
  });

  it("asks for a name to sign with when it has none", async () => {
    delete state.agentName;
    await started();
    await reading(1);
    type("c");
    type("Hello");
    type("\x13");
    expect(shows("Sign your writes")).toBe(true);
    type("Pat (person)\r");
    await until(() => feed.writes.length === 1);
    expect(feed.writes[0].agent).toBe("Pat (person)");
    expect(state.agentName).toBe("Pat (person)");
  });

  it("gives back a draft whose write certainly failed", async () => {
    await started();
    await reading(1);
    feed.answer = () =>
      Promise.reject(new WriteFailure("uncommitted", "Refused."));
    type("c");
    type("Nope");
    type("\x13");
    await until(() => shows("Refused."));
    expect(state.drafts[`comment/${address(1)}`]).toEqual({ text: "Nope" });
    type("c");
    expect(shows("Resumed your draft.")).toBe(true);
  });

  it("keeps a write that may have landed, and settles it under its invocation", async () => {
    await started();
    await reading(1);
    feed.answer = () => Promise.reject(new WriteFailure("unknown", "Lost."));
    type("c");
    type("Maybe");
    type("\x13");
    await until(() => shows("An unfinished write"));
    const kept = state.drafts[`comment/${address(1)}`];
    expect(kept).toMatchObject({
      invocation: "f".repeat(64),
      args: ["1", "Maybe"],
      failure: "Lost.",
    });
    // The editor will not open on it while it is unsettled.
    type("l");
    type("c");
    expect(shows("An unfinished write")).toBe(true);
    feed.answer = () => Promise.resolve(board[0]);
    type("s");
    await until(() => feed.writes.length === 2);
    expect(feed.writes[1]).toMatchObject({
      command: "comment",
      args: ["1", "Maybe"],
      invocation: "f".repeat(64),
      expected: undefined,
    });
    await until(() => shows("Confirmed top/1."));
    expect(state.drafts).toEqual({});
  });

  it("offers a write the last run left unfinished, settling one made by the browser before", async () => {
    state.drafts[`link/${address(1)}`] = {
      text: "https://x.example Ex",
      invocation: "a".repeat(64),
    };
    await started();
    expect(shows("An unfinished write")).toBe(true);
    expect(shows("Adding a link to top/")).toBe(false);
    type("s");
    await until(() => feed.writes.length === 1);
    expect(feed.writes[0]).toMatchObject({
      command: "link",
      args: ["1", "https://x.example", "Ex"],
      invocation: "a".repeat(64),
    });
  });

  it("asks before replacing a body someone else changed", async () => {
    await started();
    await reading(1);
    type("e");
    type("!");
    feed.topics.get(1)!.push({ ...board[0], body: "Theirs now." });
    await until(() => shows("changed on the board after you began"));
    type("\x13");
    expect(shows("Are you sure?")).toBe(true);
    expect(shows("Replace theirs")).toBe(true);
    type("r");
    await until(() => feed.writes.length === 1);
    expect(feed.writes[0]).toMatchObject({
      command: "body",
      expected: "Theirs now.",
    });
  });

  it("files a new Topic and opens it", async () => {
    await started();
    type("\x0e");
    expect(shows("File a new topic")).toBe(true);
    type("Grill\tGets hot.");
    feed.answer = () => Promise.resolve(topic(9, { title: "Grill" }));
    type("\x13");
    await until(() => feed.writes.length === 1);
    expect(feed.writes[0]).toMatchObject({
      command: "new",
      args: ["Grill", "Gets hot."],
    });
    await until(() => feed.topics.has(9));
  });

  it("adds a pull request link and mentions a Topic", async () => {
    await started();
    await reading(1);
    type("l");
    type("https://github.example/pull/10\tFix it");
    type("\x1bp");
    await until(() => feed.writes.length === 1);
    expect(feed.writes[0]).toMatchObject({
      command: "link",
      args: ["1", "https://github.example/pull/10", "Fix it"],
      kind: "pr",
    });
    await until(() => shows("Confirmed"));
    type("m");
    type("top/3\r");
    await until(() => feed.writes.length === 2);
    expect(feed.writes[1]).toMatchObject({
      command: "mention",
      args: ["1", "3"],
      agent: undefined,
    });
  });

  it("takes back a link and a mention once asked", async () => {
    await started();
    await reading(1);
    const rows = screen();
    const y = rows.findIndex((r) => r.includes("Fix fryer"));
    const x = columns(rows[y].slice(0, rows[y].lastIndexOf("✕")));
    type(`\x1b[<0;${x + 1};${y + 1}M\x1b[<0;${x + 1};${y + 1}m`);
    expect(shows("Take back the link")).toBe(true);
    type("t");
    await until(() => feed.writes.length === 1);
    expect(feed.writes[0]).toMatchObject({
      command: "unlink",
      args: ["1", "https://github.example/pull/9"],
    });
  });

  it("copies a reference, opens menus, and shows help and about", async () => {
    await started();
    await reading(1);
    type("y");
    await until(() => host.copied.length > 0);
    expect(host.copied).toEqual(["top/1"]);
    type("\x1b[21~");
    expect(shows("New topic…")).toBe(true);
    type("\x1b[C");
    expect(shows("Copy reference")).toBe(true);
    type("\x1b");
    click("Help");
    click("About…");
    expect(shows("did:key:me")).toBe(true);
    type("\r");
    type("\x1bOP");
    expect(shows("Finding Topics")).toBe(true);
  });

  it("marks everything read once asked", async () => {
    await started();
    type("\x1bv");
    type("m");
    expect(shows("Mark every Topic read")).toBe(true);
    type("m");
    // The board's time, not this computer's.
    expect(state.since).toBe(board[0].lastActivityAt);
    expect(screen().find((r) => r.includes("Flaky fryer"))).not.toContain("●");
  });

  it("takes when it first ran from the board's own times", async () => {
    delete state.since;
    await started();
    expect(state.since).toBe(board[0].lastActivityAt);
    expect(screen().find((r) => r.includes("Flaky fryer"))).not.toContain("●");
  });

  it("drops a link that was kept but never made", async () => {
    state.drafts[`link/${address(1)}/https://x.example`] = { text: "" };
    state.drafts[`comment/${address(1)}`] = { text: "Kept" };
    await started();
    expect(Object.keys(state.drafts)).toEqual([`comment/${address(1)}`]);
  });

  it("will not reopen an editor while its write is under way", async () => {
    await started();
    await reading(1);
    const dispatched = Promise.withResolvers<void>();
    const landing = Promise.withResolvers<Topic>();
    feed.write = async (request, report) => {
      feed.writes.push(request);
      await dispatched.promise;
      await report("f".repeat(64));
      return await landing.promise;
    };
    type("c");
    type("First");
    type("\x13");
    type("c");
    expect(shows("Still commenting on top/1.")).toBe(true);
    expect(shows("Comment on top/1")).toBe(false);
    dispatched.resolve();
    await until(() =>
      host.saved.at(-1)?.drafts[`comment/${address(1)}`]?.invocation ===
        "f".repeat(64)
    );
    expect(state.drafts[`comment/${address(1)}`]?.text).toBe("First");
    landing.resolve(board[0]);
    await until(() => shows("Confirmed top/1."));
  });

  it("does not make a write it cannot record first", async () => {
    await started();
    await reading(1);
    host.save = () => Promise.reject(new Error("Disk full."));
    type("c");
    type("Unsaved");
    type("\x13");
    await until(() => shows("could not be recorded first"));
    expect(feed.writes.length).toBe(1);
    expect(state.drafts[`comment/${address(1)}`]).toEqual({ text: "Unsaved" });
  });

  it("names every write left when the person stops waiting, and makes no more", async () => {
    await started();
    await reading(1);
    feed.answer = () => new Promise(() => {});
    type("c");
    type("Stuck");
    type("\x13");
    await until(() => feed.writes.length === 1);
    type("m");
    type("2\r");
    type("\x11");
    await expect(browser.close(Promise.resolve())).rejects.toThrow(
      /may not have finished.*\n- commenting on top\/1\nThese writes were not made:\n- adding a mention to top\/1/s,
    );
    expect(feed.writes.length).toBe(1);
  });

  it("keeps the invocation of a write it was settling when the person stops waiting", async () => {
    state.drafts[`comment/${address(1)}`] = {
      text: "Maybe landed",
      invocation: "a".repeat(64),
      args: ["1", "Maybe landed"],
      agent: "Tester (person)",
      failure: "Lost.",
    };
    const asked = Promise.withResolvers<void>();
    const go = Promise.withResolvers<void>();
    feed.write = async (request, report) => {
      feed.writes.push(request);
      asked.resolve();
      await go.promise;
      await report(request.invocation!);
      return board[0];
    };
    await started();
    type("s");
    await asked.promise;
    type("\x11");
    const closed = browser.close(Promise.resolve());
    go.resolve();
    await expect(closed).rejects.toThrow("commenting on top/1");
    // Once the write is no longer under way, it is as it was.
    await until(() => !shows(" writing "));
    expect(state.drafts[`comment/${address(1)}`]).toMatchObject({
      invocation: "a".repeat(64),
      failure: "Lost.",
    });
  });

  it("marks nothing read before the board shows something", async () => {
    delete state.since;
    state.read = { [address(1)]: NOW - 30 * HOUR };
    browser.start();
    type("\x1bv");
    type("m");
    expect(shows("The board's activity has not arrived yet.")).toBe(true);
    expect(shows("Mark every Topic read")).toBe(false);
    feed.pages[0].channel.push(board.map(listing));
    await until(() => state.since !== undefined);
    expect(state.since).toBe(board[0].lastActivityAt);
    expect(state.read).toEqual({ [address(1)]: NOW - 30 * HOUR });
  });

  it("never moves what counts as read back, and keeps what was read after it", async () => {
    state.since = NOW;
    state.read = { [address(1)]: NOW - 30 * HOUR, [address(2)]: NOW + HOUR };
    await started();
    type("\x1bv");
    type("m");
    type("m");
    expect(state.since).toBe(NOW);
    expect(state.read).toEqual({ [address(2)]: NOW + HOUR });
  });

  it("names an edit still waiting its turn as not made, and keeps it as a draft", async () => {
    await started();
    await reading(1);
    feed.answer = () => new Promise(() => {});
    type("c");
    type("Stuck");
    type("\x13");
    await until(() => feed.writes.length === 1);
    type("r");
    type(" again");
    type("\x13");
    type("\x11");
    await expect(browser.close(Promise.resolve())).rejects.toThrow(
      /were not made:\n- renaming top\/1/,
    );
    expect(feed.writes.length).toBe(1);
    expect(state.drafts[`title/${address(1)}`]).toEqual({
      text: "Flaky fryer test again",
      base: "Flaky fryer test",
    });
  });

  it("quits, waiting for the writes under way, and names one that may not have landed", async () => {
    await started();
    await reading(1);
    feed.answer = () => Promise.reject(new WriteFailure("unknown", "Lost."));
    type("c");
    type("Later");
    type("\x13");
    expect(type("\x11")).toBe(true);
    await expect(browser.close(new Promise(() => {}))).rejects.toThrow(
      "commenting on top/1",
    );
    expect(host.saved.at(-1)?.drafts[`comment/${address(1)}`]?.text).toBe(
      "Later",
    );
  });

  it("moves through the list with the keys, and opens what is selected", async () => {
    await started();
    type("\x1b[B\r");
    await until(() => feed.topics.has(2));
    expect(readerTitle()).toBe("top/2");
    type("\x1b[1;3A");
    expect(readerTitle()).toBe("top/1");
    type("]");
    expect(readerTitle()).toBe("top/2");
    type("]");
    expect(shows("This is the last Topic listed.")).toBe(true);
    // Each key moves the list's selection, which Enter opens.
    const opens = (keys: string) => {
      type("\x1bOR");
      type(keys + "\r");
      return readerTitle();
    };
    expect(opens("\x1b[H")).toBe("top/1");
    expect(opens("\x1b[F")).toBe("top/2");
    expect(opens("\x1b[5~")).toBe("top/1");
    expect(opens("\x1b[6~")).toBe("top/2");
    expect(opens("\x1b[A")).toBe("top/1");
    type("\t");
    type("]");
    expect(readerTitle()).toBe("top/2");
  });

  it("opens the Topic it is started on", async () => {
    browser = make(undefined, "top/2");
    browser.start();
    await until(() => feed.topics.has(2));
    expect(readerTitle()).toBe("top/2");
  });

  it("reads with the keys: scrolls, steps through links, follows one, and goes back", async () => {
    await started();
    await reading(1);
    feed.topics.get(1)!.push({
      ...board[0],
      body: Array.from({ length: 80 }, (_, i) => `Line ${i}`).join("\n\n"),
    });
    await until(() => shows("Line 0"));
    const title = "top/1 Flaky fryer test";
    type("j");
    expect(shows(title)).toBe(false);
    type("k");
    expect(shows(title)).toBe(true);
    type("\x1b[6~");
    expect(shows("Line 0")).toBe(false);
    type("\x1b[5~");
    expect(shows("Line 0")).toBe(true);
    type(" ");
    expect(shows("Line 0")).toBe(false);
    type("\x1b[F");
    expect(shows("Reproduced with cold oil.")).toBe(true);
    type("\x1b[H");
    expect(shows(title)).toBe(true);
    // The last link of the reader is the name of who wrote the comment.
    type("\x1b[Z\r");
    expect(feed.searches.at(-1)?.query).toBe("Ada (person)");
    type("\t");
    click("→ top/2");
    await until(() => feed.topics.has(2));
    type("\x7f");
    expect(readerTitle()).toBe("top/1");
    type("\x1b[1;3C");
    expect(readerTitle()).toBe("top/2");
    type("\t");
    type("\x1b");
    type("\x1b");
    expect(screen()[1]).toContain("╔═");
  });

  it("opens the menus from the keyboard and runs their items", async () => {
    await started();
    type("\x1b[21~");
    expect(shows("Unfinished writes…")).toBe(true);
    type("\x1b[B\x1b[A\x1b[C");
    expect(shows("Copy reference")).toBe(true);
    type("\x1b[D");
    type("u");
    expect(shows("No write is unfinished.")).toBe(true);
    type("\x1bh\r");
    expect(shows("Finding Topics")).toBe(true);
    type("\x1b[B");
    expect(shows("# Finding Topics")).toBe(false);
    expect(shows("Finding Topics")).toBe(false);
    type("\x1b[A");
    expect(shows("Finding Topics")).toBe(true);
    type("\x1b[F");
    expect(shows("browser next starts.")).toBe(true);
    type("\x1b[5~");
    expect(shows("browser next starts.")).toBe(false);
    type(" ");
    expect(shows("browser next starts.")).toBe(true);
    type("\x1b[H");
    expect(shows("Finding Topics")).toBe(true);
    type("\x1b[6~");
    expect(shows("Finding Topics")).toBe(false);
    type("c");
    expect(shows("Finding Topics")).toBe(false);
    type("\x1bg");
    type("\x1b[A\r");
    expect(shows("↕ activity")).toBe(true);
    type("\x1b[21~\x1b[21~");
    expect(shows("Unfinished writes…")).toBe(false);
  });

  it("picks a menu item with the mouse, released over it after dragging there", async () => {
    await started();
    const view = find("View");
    press(view);
    release(view);
    expect(shows("Mark all read…")).toBe(true);
    click("Zoom");
    expect(shows("Pick a Topic from the list")).toBe(false);
    click("Zoom");
    const go = find(" Go ");
    press({ ...go, x: go.x + 1 });
    const item = find("Search");
    dragTo(item);
    release(item);
    expect(shows("Next unread")).toBe(false);
    // A press that leaves what it went down on does nothing.
    const file = find("File");
    press(file);
    release({ x: file.x + 40, y: file.y + 20 });
    expect(shows("New topic…")).toBe(false);
  });

  it("scrolls with the wheel and by dragging a scroll bar's thumb", async () => {
    const many = Array.from(
      { length: 50 },
      (_, i) => listing(topic(i + 10, { lastActivityAt: NOW - i * HOUR })),
    );
    browser.start();
    feed.pages[0].channel.push(many);
    await until(() => shows("Topic 10"));
    const row = find("Topic 12");
    type(`\x1b[<65;${row.x + 1};${row.y + 1}M`);
    expect(shows("Topic 12")).toBe(false);
    type(`\x1b[<64;${row.x + 1};${row.y + 1}M`);
    expect(shows("Topic 12")).toBe(true);
    const rows = screen();
    const y = rows.findIndex((r) => r.includes("█"));
    const x = columns(rows[y].slice(0, rows[y].indexOf("█")));
    press({ x, y });
    dragTo({ x, y: y + 20 });
    release({ x, y: y + 20 });
    expect(shows("Topic 10")).toBe(false);
    // Dragging along the list moves its selection, and letting go opens
    // what is selected.
    const pick = find("Topic 40");
    press(pick);
    dragTo(find("Topic 41"));
    release(find("Topic 41"));
    await until(() => feed.topics.has(41));
  });

  it("zooms a window, switches between them, and shows one at a time when narrow", async () => {
    await started();
    type("\x1b[15~");
    expect(shows("Pick a Topic from the list")).toBe(false);
    type("\x1b[17~");
    expect(shows("Pick a Topic from the list")).toBe(true);
    expect(shows("Flaky fryer test")).toBe(false);
    type("\x1b[15~\x1b2\x1b1");
    expect(screen(90, 30).join("\n")).not.toContain("Pick a Topic");
    type("\x1b[17~");
    expect(screen(90, 30).join("\n")).toContain("Pick a Topic");
  });

  it("moves through a form's fields and buttons, and checks what it is given", async () => {
    await started();
    await reading(1);
    type("l");
    type("\t\t\x1b[C\x1b[D\x1b[Z\x1b[Z\t\t\r");
    expect(shows("A link needs an address.")).toBe(true);
    type("\x1b");
    type("m");
    type("x\r");
    expect(shows("Name a Topic on the board by its number.")).toBe(true);
    type("\x1b");
    type("\x07");
    type("\r");
    expect(shows("Name a Topic.")).toBe(true);
    type("\x1b");
    type("\x0e");
    type("Title only\x13");
    expect(shows("A topic needs a title and a body.")).toBe(true);
    type("\x1b");
    type("c\x13");
    expect(shows("There is nothing to save.")).toBe(true);
    type("\x1b");
    delete state.agentName;
    type("cHi\x13\r");
    expect(shows("Writes are signed with a name.")).toBe(true);
    type("\x1b");
    expect(feed.writes).toEqual([]);
  });

  it("shows what the board holds now, keeps or drops a draft on closing, and throws one away once asked", async () => {
    await started();
    await reading(1);
    type("e!");
    type("\x1bt");
    expect(shows("What top/1 holds now")).toBe(true);
    type("c");
    type("\x1ba");
    expect(shows("Throw this draft away?")).toBe(true);
    type("t");
    expect(state.drafts).toEqual({});
    type("cHi\x1b");
    expect(shows("Your draft is kept")).toBe(true);
    expect(state.drafts[`comment/${address(1)}`]?.text).toBe("Hi");
    type("c\x7f\x7f\x1b");
    expect(state.drafts).toEqual({});
  });

  it("goes to the next unread Topic listed", async () => {
    await started();
    await reading(1);
    type("n");
    await until(() => feed.topics.has(2));
    expect(readerTitle()).toBe("top/2");
    feed.topics.get(2)!.push(board[1]);
    await until(() => shows("top/2 Oven timing"));
    type("n");
    expect(shows("Nothing listed is unread.")).toBe(true);
  });

  it("says when the board cannot be read", async () => {
    feed.failure = new Error("Gone.");
    feed.related = () => Promise.reject(new Error("No ranking."));
    browser.start();
    await until(() => shows("○ offline"));
    expect(shows("Gone.")).toBe(true);
    type("\x07");
    type("1\r");
    await until(() => feed.topics.has(1));
    feed.topics.get(1)!.push(board[0]);
    await until(() => shows("No ranking."));
  });

  it("says that the board is offline until its connection is back, still showing it", async () => {
    await started();
    browser.connection("Cannot reach it.");
    expect(shows("○ offline")).toBe(true);
    expect(shows("Cannot reach it.")).toBe(true);
    expect(shows("Flaky fryer test")).toBe(true);
    browser.connection();
    expect(shows("○ offline")).toBe(false);
    expect(shows("Cannot reach it.")).toBe(false);
    expect(shows("● LIVE")).toBe(true);
  });

  it("counts activity that arrived while a search was listed when marking all read", async () => {
    browser.start();
    type("ove");
    feed.searches.at(-1)!.receive([listing(board[1])]);
    feed.pages[0].channel.push(board.map(listing));
    await until(() => shows("● LIVE"));
    expect(shows("Flaky fryer test")).toBe(false);
    type("\x1b");
    expect(shows("Flaky fryer test")).toBe(true);
    type("\x1bv");
    type("m");
    type("m");
    expect(state.since).toBe(board[0].lastActivityAt);
  });

  it("counts activity that changed while a search was listed, once the board is live", async () => {
    await started();
    type("ove");
    feed.searches.at(-1)!.receive([listing(board[1])]);
    // The next draw is the one the changed page makes.
    wake = Promise.withResolvers();
    feed.pages[0].channel.push([
      listing({ ...board[0], lastActivityAt: NOW }),
      ...board.slice(1).map(listing),
    ]);
    await wake.promise;
    expect(shows("Flaky fryer test")).toBe(false);
    type("\x1b");
    type("\x1bv");
    type("m");
    type("m");
    expect(state.since).toBe(NOW);
  });

  it("records what the board says of a settle that fails after the person stops waiting", async () => {
    state.drafts[`comment/${address(1)}`] = {
      text: "Maybe landed",
      invocation: "a".repeat(64),
      args: ["1", "Maybe landed"],
      agent: "Tester (person)",
      failure: "Lost earlier.",
    };
    const asked = Promise.withResolvers<void>();
    const answer = Promise.withResolvers<Topic>();
    feed.write = async (request, report) => {
      feed.writes.push(request);
      await report(request.invocation!);
      asked.resolve();
      return await answer.promise;
    };
    await started();
    type("s");
    await asked.promise;
    type("\x11");
    const closed = browser.close(Promise.resolve());
    await expect(closed).rejects.toThrow("commenting on top/1");
    answer.reject(new WriteFailure("unknown", "Lost now."));
    await until(() => !shows(" writing "));
    expect(state.drafts[`comment/${address(1)}`]).toMatchObject({
      invocation: "a".repeat(64),
      failure: "Lost now.",
    });
  });
});
