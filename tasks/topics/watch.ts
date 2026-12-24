/**
 * `deno task topics watch`: the board, live, on the whole terminal. The
 * board's most recently active Topics stand beside a feed of what is
 * happening to them. The feed opens on what the listed Topics record, as
 * dimmed cards. The watcher follows each listed Topic live, so each change
 * to one arrives as a card that types itself in, glowing, and the Topic
 * lights up in the list, the highlight fading.
 */

import { maxOf } from "@commonfabric/collections/math";

import { type Board, messageOf } from "./board.ts";
import { changes, since, type TopicEvent } from "./events.ts";
import { Connection } from "./connection.ts";
import { Session } from "./session.ts";
import { show, type View } from "./terminal.ts";
import { type Listing, type Topic, topicLink } from "./topic.ts";
import type { Rgb, Style } from "./tui/ansi.ts";
import { Canvas } from "./tui/canvas.ts";
import { prose } from "./tui/prose.ts";
import {
  center,
  clip,
  clock,
  columns,
  darken,
  day,
  fade,
  fit,
  graphemes,
  mix,
  type Row,
  rowColumns,
  type Span,
  span,
} from "./tui/text.ts";
import { palette as C } from "./tui/theme.ts";
import { FRAME_MS, GLOW_MS, livePill } from "./tui/widgets.ts";
import { activity, observe } from "./views.ts";

/** How each kind of event is labeled, and the color it is drawn in. */
const KINDS: Record<TopicEvent["kind"], { label: string; color: Rgb }> = {
  filed: { label: "new topic", color: C.green },
  comment: { label: "comment", color: C.blue },
  edited: { label: "comment edited", color: C.cyan },
  retracted: { label: "comment retracted", color: C.red },
  retitled: { label: "renamed", color: C.yellow },
  body: { label: "body rewritten", color: C.purple },
  link: { label: "link", color: C.cyan },
  unlinked: { label: "link removed", color: C.red },
  mention: { label: "mention", color: C.orange },
  unmentioned: { label: "mention removed", color: C.red },
};

/** The widest a card is drawn, so that its lines stay readable. */
const CARD_WIDTH = 100;

/** The longest a new card takes to type its content in. */
const TYPE_MS = 1600;

/** The fewest characters a new card types in per millisecond. */
const TYPE_RATE = 0.12;

/** How many cards the feed keeps. */
const FEED_LENGTH = 60;

/**
 * How many Topics may be waiting for their first reading at once. The
 * server takes a session's requests one at a time, and ends a session that
 * sends many more than that before they are answered. It also holds at most
 * 64 subscriptions for a session: the activity view and one for each Topic
 * of its page of 50 stay under that.
 */
const STARTING = 8;

/** The keys that end the view, `q` and Control-C, typed alone. */
const QUIT_KEYS = new Set([0x71, 0x03]);

/**
 * How following a Topic began, which its first reading is measured against:
 * whether it was in the opening list, whose Topics' pasts open the feed;
 * the listing its timestamps count from, if any; and the last title it was
 * shown with that no reading has told a change from.
 */
interface Start {
  opening: boolean;
  was?: Listing;
  title: string;
}

/**
 * One card of the feed: an event, and, for one that arrived while the view
 * was running, which animates it, when it arrived.
 */
interface FeedItem {
  event: TopicEvent;
  arrived?: number;
}

/** The board's views, as the watcher reads them. */
export interface WatchFeed {
  /** The most recently active Topics, each time that changes. */
  activity(signal: AbortSignal): AsyncIterable<Listing[]>;

  /** Topic `number`, whole, each time it changes. */
  observe(number: number, signal: AbortSignal): AsyncIterable<Topic>;
}

/** The live view of a board. */
export class Watcher implements View {
  readonly #feed: WatchFeed;
  readonly #where: string;
  readonly #redraw: () => void;
  readonly #now: () => number;
  readonly #abort = new AbortController();

  #topics: Listing[] = [];
  #cards: FeedItem[] = [];
  #touched = new Map<string, { at: number; color: Rgb }>();
  #live = false;
  #liveSince = 0;

  /** Why the board's activity is no longer followed. */
  #failed: string | undefined;

  /** Why there is no connection to the board, until it is back. */
  #offline: string | undefined;

  /**
   * Why each Topic that could not be followed could not be, with its
   * listing then, since it is followed again once its listing changes, and
   * how its following began, which it begins from again while it stays
   * listed.
   */
  #failures = new Map<
    string,
    { listing: Listing; start: Start; message: string }
  >();
  #lastChange: number | undefined;

  /** Each Topic as the list last showed it. */
  #known = new Map<string, Listing>();

  /** Each Topic the list shows, as the watcher last read it whole. */
  #read = new Map<string, Topic>();

  /** What follows each Topic the list shows. */
  #follows = new Map<string, AbortController>();

  /** The Topics the list shows waiting to be followed, most active first. */
  #queued: { listing: Listing; start: Start }[] = [];

  /** How many followed Topics are waiting for their first reading. */
  #starting = 0;

  /**
   * A watcher of the board at `where`, read through `feed`, calling
   * `redraw` when what it shows changes, reading the time from `now`.
   */
  constructor(options: {
    feed: WatchFeed;
    where: string;
    redraw: () => void;
    now: () => number;
  }) {
    this.#feed = options.feed;
    this.#where = options.where;
    this.#redraw = options.redraw;
    this.#now = options.now;
  }

  /** Starts following the board's activity, and each Topic it lists. */
  start(): void {
    const signal = this.#abort.signal;
    (async () => {
      for await (const list of this.#feed.activity(signal)) {
        if (signal.aborted) return;
        const opening = !this.#live;
        if (opening) {
          // Times are the board's, as the Topics it lists carry them.
          this.#live = true;
          this.#liveSince = maxOf([0, ...list.map((t) => t.lastActivityAt)]);
        }
        this.#topics = list;
        this.#listed(list, opening);
        this.#redraw();
      }
      throw new Error("The board stopped sending its activity.");
    })().catch((error) => {
      if (signal.aborted) return;
      this.#live = false;
      this.#failed = messageOf(error);
      this.#redraw();
    });
  }

  input(bytes: Uint8Array): boolean {
    return bytes.length > 0 && bytes.every((b) => QUIT_KEYS.has(b));
  }

  /**
   * Shows that the connection to the board is lost, saying `problem`, or, with
   * no `problem`, that it is back.
   */
  connection(problem?: string): void {
    this.#offline = problem;
    this.#redraw();
  }

  /** Stops following the board; nothing is left to wait for. */
  close(): Promise<void> {
    this.#abort.abort();
    for (const follow of this.#follows.values()) follow.abort();
    return Promise.resolve();
  }

  /**
   * Follows each Topic `list` shows, and stops following those it no longer
   * does; what the Topics of the `opening` list record opens the feed.
   */
  #listed(list: Listing[], opening: boolean): void {
    const listed = new Set(list.map((t) => t.address));
    // What the list no longer shows is forgotten.
    for (const [address, follow] of this.#follows) {
      if (listed.has(address)) continue;
      follow.abort();
      this.#follows.delete(address);
    }
    for (const known of [this.#read, this.#failures]) {
      for (const address of known.keys()) {
        if (!listed.has(address)) known.delete(address);
      }
    }
    this.#queued = this.#queued.filter((q) => listed.has(q.listing.address));
    for (const listing of list) {
      const failed = this.#failures.get(listing.address);
      const known = this.#known.get(listing.address);
      // A Topic of the opening list is known by that list from the start.
      const start = failed?.start ?? {
        opening,
        was: opening ? listing : known,
        title: (known ?? listing).title,
      };
      this.#known.set(listing.address, listing);
      if (
        !this.#follows.has(listing.address) &&
        !this.#queued.some((q) => q.listing.address === listing.address) &&
        (failed === undefined || !sameListing(failed.listing, listing))
      ) {
        this.#queued.push({ listing, start });
      }
    }
    this.#startFollowing();
  }

  /** Follows the queued Topics, a few at a time. */
  #startFollowing(): void {
    while (this.#starting < STARTING) {
      const next = this.#queued.shift();
      if (next === undefined) return;
      this.#starting++;
      let started = false;
      this.#follow(next.listing, next.start, () => {
        if (started) return;
        started = true;
        this.#starting--;
        this.#startFollowing();
      });
    }
  }

  /**
   * Follows `listing`'s Topic, putting what happens to it on the feed: what
   * changed since the last reading, or, at the first, what changed since
   * following began as `start` says; calls `started` once the first reading
   * arrives or following fails. A first reading cannot tell what changed
   * that a listing does not show, such as a body.
   */
  #follow(listing: Listing, start: Start, started: () => void): void {
    const follow = new AbortController();
    this.#follows.set(listing.address, follow);
    const signal = AbortSignal.any([this.#abort.signal, follow.signal]);
    (async () => {
      const readings = this.#feed.observe(Number(listing.number), signal);
      for await (const topic of readings) {
        if (signal.aborted) return;
        const now = this.#now();
        const last = this.#read.get(topic.address);
        this.#read.set(topic.address, topic);
        this.#failures.delete(topic.address);
        if (last !== undefined) this.#arrive(changes(last, topic, now), now);
        else {
          // A Topic not read whole before is known only by its listing.
          const recorded = since(topic, 0).sort((a, b) => a.at - b.at);
          const after = start.was?.lastActivityAt ?? this.#liveSince;
          if (start.opening) {
            this.#recall(recorded.filter((e) => e.at <= after));
          }
          this.#arrive([
            ...(start.title !== topic.title
              ? [{
                kind: "retitled" as const,
                topic,
                before: start.title,
                at: now,
              }]
              : []),
            ...recorded.filter((e) => e.at > after),
          ], now);
        }
        started();
        this.#redraw();
      }
      throw new Error(`The board stopped sending top/${listing.number}.`);
    })().catch((error) => {
      if (signal.aborted) return;
      // It is followed again once its listing changes, from its last
      // reading.
      if (this.#follows.get(listing.address) === follow) {
        this.#follows.delete(listing.address);
      }
      const at = this.#known.get(listing.address);
      if (at !== undefined) {
        // The newest failure is the last, which the status bar shows.
        this.#failures.delete(listing.address);
        this.#failures.set(listing.address, {
          listing: at,
          start,
          message: messageOf(error),
        });
      }
      this.#redraw();
    }).finally(started);
  }

  /** Puts `events`, which happened before the view ran, among the feed's past. */
  #recall(events: readonly TopicEvent[]): void {
    const live = this.#cards.filter((item) => item.arrived !== undefined);
    const past = [
      ...this.#cards.filter((item) => item.arrived === undefined),
      ...events.map((event) => ({ event })),
    ].sort((a, b) => b.event.at - a.event.at);
    this.#cards = [...live, ...past].slice(0, FEED_LENGTH);
  }

  /** Puts `events`, which arrived at `now`, at the top of the feed. */
  #arrive(events: readonly TopicEvent[], now: number): void {
    if (events.length === 0) return;
    for (const [address, { at }] of this.#touched) {
      if (now - at >= GLOW_MS) this.#touched.delete(address);
    }
    const arrived = events.toReversed().map((event) => ({
      event,
      arrived: now,
    }));
    this.#cards = [...arrived, ...this.#cards].slice(0, FEED_LENGTH);
    for (const event of events) {
      this.#touched.set(event.topic.address, {
        at: now,
        color: KINDS[event.kind].color,
      });
    }
    this.#lastChange = now;
  }

  nextFrame(now: number): number | undefined {
    // A card arrives lighting its Topic, and types itself in sooner than
    // that light fades, so it moves only while some Topic is lit.
    return [...this.#touched.values()].some(({ at }) => now - at < GLOW_MS)
      ? FRAME_MS
      : undefined;
  }

  frame(width: number, height: number, now: number): string[] {
    const canvas = new Canvas<never>(width, height, C.editorBg);
    if (width < 60 || height < 12) {
      canvas.put(0, Math.floor(height / 2), [
        span(
          center(
            "Make the terminal at least 60 by 12 to watch the board.",
            width,
          ),
          { fg: C.fg },
        ),
      ]);
      return canvas.paint();
    }
    const body = height - 2;
    const listWidth = Math.min(56, Math.floor(width * 0.38));
    const feedWidth = width - listWidth - 1;
    const list = this.#listRows(listWidth, body, now);
    const feed = this.#feedRows(feedWidth, body, now);
    const offline = this.#failed ?? this.#offline;
    bar(canvas, 0, [
      span(" ◆ ", { fg: C.cyan, bold: true }),
      span("Topics", { fg: C.fgBright, bold: true }),
      span(`  ${this.#where}`, { fg: C.fgDim }),
    ], [
      livePill(
        offline !== undefined ? "offline" : this.#live ? "live" : "connecting",
        this.#lastChange,
        now,
      ),
      span(" "),
    ]);
    for (let row = 0; row < body; row++) {
      canvas.put(0, row + 1, list[row] ?? [], listWidth);
      canvas.put(listWidth, row + 1, [span("│", { fg: C.panelHi })], 1);
      canvas.put(listWidth + 1, row + 1, feed[row] ?? [], feedWidth);
    }
    const problem = offline ??
      [...this.#failures.values()].at(-1)?.message;
    bar(
      canvas,
      height - 1,
      [
        span(" q ", { fg: C.red, bold: true }),
        span("Quit", { fg: C.fg }),
        ...(problem === undefined
          ? []
          : [span(`   ${problem}`, { fg: C.red, bold: true })]),
      ],
      this.#lastChange === undefined
        ? [span("waiting for changes ", { fg: C.fgDim })]
        : [
          span("last change ", { fg: C.fgDim }),
          span(`${clock(this.#lastChange)} `, { fg: C.fg }),
        ],
    );
    return canvas.paint();
  }

  #listRows(width: number, height: number, now: number): Row[] {
    const rows = heading("RECENT ACTIVITY", width);
    for (const topic of this.#topics.slice(0, height - rows.length)) {
      const touched = this.#touched.get(topic.address);
      const glow = touched === undefined ? 0 : fade(now - touched.at, GLOW_MS);
      const bg = touched === undefined
        ? C.editorBg
        : mix(C.editorBg, darken(touched.color, 0.35), glow);
      const when = day(topic.lastActivityAt, now);
      const pad = " ".repeat(Math.max(0, 5 - topic.number.length));
      const titleWidth = width - 2 - (pad.length + topic.number.length) - 1 -
        when.length - 2;
      rows.push([
        span(glow > 0 ? "▌" : " ", { fg: touched?.color ?? C.editorBg, bg }),
        span(` ${pad}`, { bg }),
        span(
          topic.number,
          { fg: glow > 0 ? C.yellow : darken(C.yellow, 0.75), bg },
          topicLink(topic.number),
        ),
        span(" ", { bg }),
        ...fit(
          [
            span(clip(topic.title, titleWidth), {
              fg: glow > 0 ? C.fgBright : C.fg,
              bold: glow > 0,
              bg,
            }),
          ],
          titleWidth,
          bg,
        ),
        span(` ${when} `, { fg: C.fgDim, bg }),
      ]);
    }
    return rows;
  }

  #feedRows(width: number, height: number, now: number): Row[] {
    const rows = heading("AS IT HAPPENS", width);
    if (this.#cards.length === 0) {
      rows.push([
        span(
          center(
            this.#live
              ? "Nothing has happened on the board yet."
              : "Reading the board…",
            width,
          ),
          { fg: C.fgDim },
        ),
      ]);
    }
    for (const item of this.#cards) {
      if (rows.length >= height) break;
      for (const row of card(item, Math.min(width - 1, CARD_WIDTH), now)) {
        rows.push([span(" "), ...row]);
      }
    }
    return rows.slice(0, height);
  }
}

/** Whether `a` and `b` list a Topic alike. */
function sameListing(a: Listing, b: Listing): boolean {
  return a.address === b.address && a.number === b.number &&
    a.title === b.title && a.createdAt === b.createdAt &&
    a.createdBy === b.createdBy && a.lastActivityAt === b.lastActivityAt &&
    a.comments === b.comments;
}

/** A column's heading: a blank row, its label, and a rule `width` wide. */
function heading(label: string, width: number): Row[] {
  return [
    [],
    [span(`  ${label}`, { fg: C.fgDim, bold: true })],
    [span(`  ${"─".repeat(width - 4)}`, { fg: C.panelHi })],
  ];
}

/** A bar across the row `y`: `left` at its start, `right` at its end. */
function bar(canvas: Canvas<never>, y: number, left: Row, right: Row): void {
  const room = Math.max(0, canvas.width - rowColumns(right));
  canvas.put(0, y, left, room, C.panel);
  canvas.put(room, y, right, canvas.width - room, C.panel);
}

/**
 * The card for `item`, `width` columns wide with its shadow: a frame naming
 * what happened and when, the Topic it happened to and who did it, and what
 * it says.
 */
function card(item: FeedItem, width: number, now: number): Row[] {
  const { event, arrived } = item;
  const live = arrived !== undefined;
  const kind = KINDS[event.kind];
  const age = live ? now - arrived : 0;
  const glow = live ? fade(age, GLOW_MS) : 0;
  const inner = width - 3;
  const bg = mix(C.panel, C.panelHi, glow);
  const border: Style = {
    fg: live ? mix(C.fg, kind.color, glow) : C.fgDim,
    bold: live,
    bg,
  };
  const textWidth = inner - 2;
  const content = details(event, textWidth, live ? 8 : 3);
  const shown = live
    ? typeIn(
      content,
      Math.floor(
        Math.max(TYPE_RATE, characters(content) / TYPE_MS) * Math.max(0, age),
      ),
      kind.color,
    )
    : content;
  const badge = ` ● ${kind.label} `;
  const time = ` ${clock(event.at)} `;
  const rule = Math.max(0, inner - 2 - columns(badge) - columns(time));
  const line = (content: Row): Row => [
    span("║ ", border),
    ...fit(content, textWidth, bg),
    span(" ║", border),
  ];
  const shadow = span(" ", { bg: C.shadow });
  const rows: Row[] = [
    [
      span("╔═", border),
      span(badge, {
        fg: glow > 0.5 ? C.white : kind.color,
        bg: glow > 0 ? mix(bg, kind.color, glow * 0.8) : bg,
        bold: true,
      }),
      span("═".repeat(rule), border),
      span(time, { fg: C.fgDim }),
      span("═╗", border),
      span(" ", { bg: C.editorBg }),
    ],
    [
      ...line([
        span(
          `top/${event.topic.number}`,
          { fg: C.yellow, bold: true },
          topicLink(event.topic.number),
        ),
        span("  "),
        span(event.topic.title, { fg: C.fgBright, bold: true }),
      ]),
      shadow,
    ],
    [...line(byline(event)), shadow],
    ...(shown.length === 0 ? [] : [[...line([]), shadow]]),
    ...shown.map((row) => [...line(row), shadow]),
    [span(`╚${"═".repeat(inner)}╝`, border), shadow],
    [
      span(" ", { bg: C.editorBg }),
      span(" ".repeat(width - 1), { bg: C.shadow }),
    ],
  ];
  return rows.map((row) =>
    row.map((s) => ({
      ...s,
      style: {
        bg,
        ...s.style,
        // An earlier event recedes, so that what arrives live stands out.
        ...(live || s.style.fg === undefined
          ? {}
          : { fg: mix(s.style.fg, bg, 0.3), bold: false }),
      },
    }))
  );
}

/** Who did what to the Topic, under its title. */
function byline(event: TopicEvent): Row {
  const dim: Style = { fg: C.fgDim };
  switch (event.kind) {
    case "comment":
    case "edited":
    case "retracted":
      return [span(event.comment.author || "someone", dim)];
    case "filed":
      return [span(`filed by ${event.topic.createdBy || "someone"}`, dim)];
    case "link":
      return [
        span(`${event.link.kind} link`, dim),
        ...(event.link.addedBy === ""
          ? []
          : [span(` added by ${event.link.addedBy}`, dim)]),
      ];
    case "unlinked":
      return [span(`${event.link.kind} link taken back`, dim)];
    case "mention":
      return [span("now references", dim)];
    case "unmentioned":
      return [span("no longer references", dim)];
    case "retitled":
      return [
        span("was ", dim),
        span(event.before, { ...dim, strikethrough: true }),
      ];
    case "body":
      return [span("the body was replaced", dim)];
  }
}

/** The kinds of event that take something back, which a card strikes out. */
const TAKEN_BACK = new Set<TopicEvent["kind"]>([
  "retracted",
  "unlinked",
  "unmentioned",
]);

/** What each event's card says, laid out once for the width it was drawn at. */
const laidOut = new WeakMap<TopicEvent, { key: string; rows: Row[] }>();

/** What a card says about `event`, at most `lines` rows `width` wide. */
function details(event: TopicEvent, width: number, lines: number): Row[] {
  const key = `${width} ${lines}`;
  let done = laidOut.get(event);
  if (done?.key !== key) {
    const rows = layOut(event, width);
    done = {
      key,
      rows: clipRows(
        TAKEN_BACK.has(event.kind) ? rows.map(struck) : rows,
        lines,
      ),
    };
    laidOut.set(event, done);
  }
  return done.rows;
}

/** Helper for {@link details}, which lays the card's content out. */
function layOut(event: TopicEvent, width: number): Row[] {
  switch (event.kind) {
    case "comment":
    case "edited":
    case "retracted":
      return prose(event.comment.body, width, topicLink);
    case "filed":
      return prose(event.topic.body, width, topicLink);
    case "link":
    case "unlinked":
      return [[
        span(event.link.label || event.link.url, { fg: C.fgBright }),
        ...(event.link.label === "" || event.link.label === event.link.url
          ? []
          : [
            span("  "),
            span(event.link.url, { fg: C.blue, underline: true }),
          ]),
      ]];
    case "mention":
    case "unmentioned": {
      const cited = /^top\/(\d+) ([^]*)$/.exec(event.other.label ?? "");
      return [
        cited === null
          ? [span(event.other.label ?? event.other.address, { fg: C.fgBright })]
          : [
            span(
              `top/${cited[1]}`,
              { fg: C.yellow, bold: true },
              topicLink(cited[1]),
            ),
            span("  "),
            span(cited[2], { fg: C.fgBright }),
          ],
      ];
    }
    case "retitled":
      return [[span(event.topic.title, { fg: C.green, bold: true })]];
    case "body":
      return bodyChange(event.before, event.topic.body, width);
  }
}

/** `row` dimmed and struck through, as what was taken back is. */
function struck(row: Row): Row {
  return row.map((s) => ({
    ...s,
    style: { ...s.style, fg: C.fgDim, strikethrough: true },
  }));
}

/** The lines a body gained and lost, tinted as a diff is. */
function bodyChange(before: string, after: string, width: number): Row[] {
  const sides = [
    { from: after, other: before, mark: "+", fg: C.green, bg: C.addBg },
    { from: before, other: after, mark: "−", fg: C.red, bg: C.delBg },
  ];
  return sides.flatMap(({ from, other, mark, fg, bg }) => {
    // Each line of the other side matches one line of this side, so a line
    // the body has more or fewer copies of is shown too.
    const kept = new Map<string, number>();
    for (const line of other.split("\n")) {
      kept.set(line, (kept.get(line) ?? 0) + 1);
    }
    return from.split("\n").filter((line) => {
      const left = kept.get(line) ?? 0;
      if (left === 0) return line.trim() !== "";
      kept.set(line, left - 1);
      return false;
    }).map((line): Row => [
      span(`${mark} `, { fg, bg, bold: true }),
      span(clip(line, width - 2), { fg: C.fg, bg }),
    ]);
  });
}

/** `rows`, at most `count` of them, the last saying so when some were cut. */
function clipRows(rows: Row[], count: number): Row[] {
  if (rows.length <= count) return rows;
  return [...rows.slice(0, count - 1), [span("…", { fg: C.fgDim })]];
}

/** The characters `rows` hold. */
function characters(rows: readonly Row[]): number {
  return rows.reduce(
    (sum, row) => sum + row.reduce((n, s) => n + graphemes(s.text).length, 0),
    0,
  );
}

/**
 * The first `count` characters of `rows`, as typed so far, with a cursor in
 * `color` after the last while some are still to come; the rows still to
 * come are kept, empty, so that the card keeps its height.
 */
function typeIn(rows: readonly Row[], count: number, color: Rgb): Row[] {
  // Characters still to type, or -1 once the cursor is placed.
  let left = count;
  return rows.map((row) =>
    row.flatMap((s): Span[] => {
      if (left < 0) return [];
      const chars = graphemes(s.text);
      if (left >= chars.length) {
        left -= chars.length;
        return [s];
      }
      const cut = { ...s, text: chars.slice(0, left).join("") };
      left = -1;
      return [cut, span("▌", { fg: color, bold: true })];
    })
  );
}

/**
 * Shows `board`, live, on the whole terminal, until `q` or Control-C is
 * typed, the input ends, or the process is asked to end.
 */
export async function watch(board: Board): Promise<void> {
  let watcher: Watcher | undefined;
  await using connection = new Connection(
    () => new Session(board),
    (problem) => watcher?.connection(problem),
  );
  await show("watch", (redraw) =>
    watcher = new Watcher({
      feed: {
        activity: (signal) => activity(connection, signal),
        observe: (number, signal) => observe(connection, number, signal),
      },
      where: new URL(board.address).host,
      redraw,
      now: Date.now,
    }));
}
