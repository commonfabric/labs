/**
 * `deno task topics browse`: the Topics board for a person to read and write,
 * in the manner of Turbo Vision. A menu bar runs along the top and a status
 * line of keys along the bottom; between them a window lists the board's
 * Topics, by recent activity or as a search finds them, beside a window
 * reading one Topic whole: its body, links, the Topics it mentions, the
 * Topics most like it, and its thread. Everything a person can click runs
 * when clicked, and a link opens where it points.
 *
 * The view stays live: the board's views push each change, a Topic that
 * changes lights up in the list, and the one being read is drawn again as it
 * stands. What a person writes is kept as a draft until it is saved,
 * whatever happens to the Topic meanwhile, and survives quitting; saving a
 * body or a title someone else has changed since asks first. Which Topics
 * have activity the person has not seen is remembered between runs.
 */

import { dirname } from "@std/path/dirname";
import { z } from "zod";

import { maxOf, minOf } from "@commonfabric/collections/math";

import { type Board, load, messageOf, save } from "./board.ts";
import { Connection } from "./connection.ts";
import { Session } from "./session.ts";
import { requireTerminal, show } from "./terminal.ts";
import {
  type Listing,
  presentComments,
  type Topic,
  TOPIC_LINK,
  topicLink,
} from "./topic.ts";
import type { Style } from "./tui/ansi.ts";
import { Canvas, inside, type Rect } from "./tui/canvas.ts";
import { Field } from "./tui/field.ts";
import { decodeKeys, type Key, type MouseButton } from "./tui/keys.ts";
import { CITATION_STYLE, prose } from "./tui/prose.ts";
import {
  center,
  clip,
  columns,
  darken,
  day,
  fade,
  graphemes,
  linkable,
  mix,
  type Row,
  rowColumns,
  type Span,
  span,
  wrap,
} from "./tui/text.ts";
import { palette as C } from "./tui/theme.ts";
import {
  button,
  dialogBox,
  frame,
  FRAME_MS,
  GLOW_MS,
  type Hint,
  livePill,
  type Menu,
  menuBar,
  menuColumn,
  pullDown,
  type Scroll,
  scrollBar,
  statusLine,
} from "./tui/widgets.ts";
import { activity, numberOf, observe, search, watchSearch } from "./views.ts";
import { type Request, write, WriteFailure } from "./write.ts";

//
// What the browser remembers
//

/**
 * A draft of what a person is writing, kept until a write of it is known to
 * have landed. Once a write of it is dispatched, it carries the invocation
 * and the exact request, so that naming the invocation again settles that
 * write rather than making another.
 */
const draft = z.object({
  /** The editor's text; for a new Topic, its title, a line break, its body. */
  text: z.string(),

  /** What the board held when the draft began, for a body or a title. */
  base: z.string().optional(),

  /** The invocation of a write of this draft that may have landed. */
  invocation: z.string().optional(),

  /** The arguments, signer, and link kind of the write of it. */
  args: z.array(z.string()).optional(),
  agent: z.string().optional(),
  kind: z.string().optional(),

  /** What went wrong with that write, when it may have landed. */
  failure: z.string().optional(),
});
export type Draft = z.infer<typeof draft>;

/**
 * What the browser remembers between runs, in a file of the person's own
 * beside the board's other state. Every field but `read` and `drafts` is
 * optional, so a file an earlier browser wrote reads as it was.
 */
const personal = z.object({
  /** When the browser was first run, before which nothing is unread. */
  since: z.number().optional(),

  /** The last activity each Topic had when the person last read it. */
  read: z.record(z.string(), z.number()),

  /**
   * Drafts and the writes made of them, by what they are drafts of:
   * `comment/<address>`, `body/<address>`, `new/`, `link/<address>`.
   */
  drafts: z.record(z.string(), draft),

  /** The name the person's writes are signed with. */
  agentName: z.string().optional(),

  /** Whether settled Topics are left out of the list. */
  hideSettled: z.boolean().optional(),
});
export type Personal = z.infer<typeof personal>;

//
// What the browser asks of the world
//

/** The board's live views, as the browser reads and writes them. */
export interface Feed {
  /** The page of recent activity after the Topic `after` names, as it changes. */
  activity(signal: AbortSignal, after?: string): AsyncIterable<Listing[]>;

  /** The Topics `query` finds, given to `receive` as they change. */
  search(
    query: string,
    signal: AbortSignal,
    receive: (hits: Listing[]) => void,
  ): Promise<void>;

  /** Topic `number`, whole, each time it changes. */
  observe(number: number, signal: AbortSignal): AsyncIterable<Topic>;

  /** The number of the Topic `ref` names, in any way the commands take one. */
  numberOf(ref: string): Promise<number>;

  /** The Topics whose titles and bodies are most like `text`. */
  related(text: string): Promise<Listing[]>;

  /** Makes `request`, telling `report` its invocation before dispatching it. */
  write(
    request: Request,
    report: (invocation: string) => Promise<void>,
  ): Promise<Topic>;
}

/** What the browser needs from outside the board. */
export interface Host {
  /** Opens `url` in a web browser. */
  open(url: string): Promise<void>;

  /** Puts `text` on the clipboard. */
  copy(text: string): Promise<void>;

  /** Keeps `state` for the next run, once the saves before it are kept. */
  save(state: Personal): Promise<void>;
}

/** The board a browser shows, and who is looking. */
export interface BrowserBoard {
  /** The board's address. */
  address: string;

  /** The DID of the person viewing, who reads and writes as that identity. */
  viewer: string;
}

//
// Commands
//

/** The two windows. */
type Pane = "list" | "reader";

/** What a person can write in an editor. */
const COMPOSE = ["comment", "body", "title", "new"] as const;
type ComposeKind = typeof COMPOSE[number];

/** Something a key, a click, or a menu item does. */
type Command =
  | { do: "quit" }
  | { do: "help" }
  | { do: "about" }
  | { do: "menu"; index: number }
  | { do: "focus"; pane: Pane }
  | { do: "zoom"; pane?: Pane }
  | { do: "swap" }
  | { do: "open"; number: string }
  | { do: "row"; index: number }
  | { do: "back" }
  | { do: "forward" }
  | { do: "compose"; kind: ComposeKind }
  | { do: "link" }
  | { do: "mention" }
  | { do: "unlink"; url: string }
  | { do: "unmention"; number: string }
  | { do: "copy" }
  | { do: "goto" }
  | { do: "search" }
  | { do: "filter"; query: string }
  | { do: "settled" }
  | { do: "step"; by: 1 | -1 }
  | { do: "readAll" }
  | { do: "unread" }
  | { do: "scroll"; pane: Pane | "dialog"; by: number }
  | {
    do: "thumb";
    pane: Pane | "dialog";

    /** The row of what it scrolls shown at the top as the thumb was drawn. */
    top: number;
  }
  | {
    do: "field";
    id: number;

    /** Where the field starts on the screen. */
    x: number;
    y: number;
  }
  | { do: "button"; index: number }
  | { do: "next" }
  | { do: "unfinished" };

//
// Dialogs
//

/** What submitting a form does. */
type Purpose =
  | {
    to: "compose";
    kind: ComposeKind;
    topic?: { number: string; address: string };

    /** What the board held when the editing began, for a body or a title. */
    base: string;
  }
  | { to: "link"; number: string; address: string }
  | { to: "mention"; number: string; address: string }
  | { to: "goto" }
  | { to: "agent"; then: () => void }
  | { to: "confirm"; then: () => void }
  | { to: "unfinished"; key: string };

/** A button of a form, and what pressing it does. */
interface FormButton {
  label: string;

  /**
   * The letter that presses it, drawn highlighted in its label: alone
   * where no field has the keys, and with Alt anywhere.
   */
  hotkey: string;
  act: "submit" | "alternate" | "cancel" | "discard" | "theirs" | "forget";
}

/** A dialog of fields and buttons. */
interface Form {
  kind: "form";
  title: string;
  purpose: Purpose;

  /** Lines the form says above its fields. */
  message: string[];
  fields: { label: string; field: Field; multiline: boolean }[];
  buttons: FormButton[];

  /** The field or button keys go to: fields first, then buttons. */
  focus: number;
}

/** A dialog of text to read. */
interface Reading {
  kind: "text";
  title: string;
  rows: (width: number) => Row<Command>[];
  top: number;

  /**
   * The most rows it has been drawn with, which it keeps while open, so
   * that what it shows shrinking never moves its button from the pointer.
   */
  tallest: number;
}

type Dialog = Form | Reading;

//
// The browser
//

/** The menus of the menu bar. */
const MENUS: Menu<Command>[] = [
  {
    label: "File",
    hotkey: "F",
    items: [
      {
        label: "New topic…",
        hotkey: "N",
        shortcut: "Ctrl-N",
        act: { do: "compose", kind: "new" },
      },
      {
        label: "Go to topic…",
        hotkey: "G",
        shortcut: "Ctrl-G",
        act: { do: "goto" },
      },
      {
        label: "Unfinished writes…",
        hotkey: "U",
        act: { do: "unfinished" },
      },
      "-",
      { label: "Exit", hotkey: "x", shortcut: "Alt-X", act: { do: "quit" } },
    ],
  },
  {
    label: "Topic",
    hotkey: "T",
    items: [
      {
        label: "Comment…",
        hotkey: "C",
        shortcut: "F2",
        act: { do: "compose", kind: "comment" },
      },
      {
        label: "Edit body…",
        hotkey: "E",
        shortcut: "F4",
        act: { do: "compose", kind: "body" },
      },
      {
        label: "Rename…",
        hotkey: "R",
        shortcut: "R",
        act: { do: "compose", kind: "title" },
      },
      { label: "Add link…", hotkey: "L", shortcut: "L", act: { do: "link" } },
      {
        label: "Mention a topic…",
        hotkey: "M",
        shortcut: "M",
        act: { do: "mention" },
      },
      "-",
      {
        label: "Copy reference",
        hotkey: "y",
        shortcut: "Y",
        act: { do: "copy" },
      },
    ],
  },
  {
    label: "View",
    hotkey: "V",
    items: [
      {
        // `#menus()` says "Show" here while settled Topics are hidden.
        label: "Hide settled topics",
        hotkey: "H",
        shortcut: "Ctrl-T",
        act: { do: "settled" },
      },
      { label: "Mark all read…", hotkey: "M", act: { do: "readAll" } },
      "-",
      {
        label: "Zoom",
        hotkey: "Z",
        shortcut: "F5",
        act: { do: "zoom" },
      },
      {
        label: "Next window",
        hotkey: "w",
        shortcut: "F6",
        act: { do: "swap" },
      },
    ],
  },
  {
    label: "Go",
    hotkey: "G",
    items: [
      { label: "Back", hotkey: "B", shortcut: "Alt-←", act: { do: "back" } },
      {
        label: "Forward",
        hotkey: "F",
        shortcut: "Alt-→",
        act: { do: "forward" },
      },
      {
        label: "Next topic",
        hotkey: "T",
        shortcut: "Alt-↓",
        act: { do: "step", by: 1 },
      },
      {
        label: "Previous topic",
        hotkey: "P",
        shortcut: "Alt-↑",
        act: { do: "step", by: -1 },
      },
      {
        label: "Next unread",
        hotkey: "N",
        shortcut: "N",
        act: { do: "unread" },
      },
      { label: "Search", hotkey: "S", shortcut: "F3", act: { do: "search" } },
    ],
  },
  {
    label: "Help",
    hotkey: "H",
    items: [
      {
        label: "Keys and search…",
        hotkey: "K",
        shortcut: "F1",
        act: { do: "help" },
      },
      { label: "About…", hotkey: "A", act: { do: "about" } },
    ],
  },
];

/** How many Topics a page of the activity view holds. */
const PAGE = 50;

/** How far a wheel step scrolls. */
const WHEEL = 3;

/** How many Topics most like the one being read it lists. */
const SIMILAR = 5;

/** How long a note in the status line stays. */
const NOTE_MS = 6000;

/** How long the spinner shows each of its turns. */
const SPIN_MS = 150;

/** The colors authors are drawn in, one for each name. */
const AUTHOR_COLORS = [C.blue, C.cyan, C.purple, C.orange, C.yellow];

/** The kinds of activity a Topic lighting up tells apart, by its color. */
const GLOW = {
  filed: C.green,
  comment: C.blue,
  renamed: C.yellow,
  changed: C.purple,
};

/** A page of the activity view, following the page before it. */
interface Page {
  /** The row ID of the last Topic of the page before, which this one follows. */
  after?: string;
  list: Listing[];
  loaded: boolean;
  abort: AbortController;
}

/** The Topics browser. */
export class Browser {
  readonly #feed: Feed;
  readonly #host: Host;
  readonly #board: BrowserBoard;
  readonly #state: Personal;
  readonly #redraw: () => void;
  readonly #now: () => number;
  readonly #agent: string | undefined;
  readonly #initial: string | undefined;

  /** The pages of recent activity, each following the last Topic of the one before. */
  #pages: Page[] = [];

  /** What the search finds, or `undefined` while the list shows activity. */
  #results: Listing[] | undefined;
  #searching = new AbortController();
  #pending = true;

  /** Whether the board's activity view has answered, and still follows it. */
  #live = false;

  /** Whether the board's activity can no longer be followed. */
  #failed = false;

  /** Why there is no connection to the board, until it is back. */
  #offline: string | undefined;
  #lastChange: number | undefined;
  #liveSince = 0;

  /** The newest activity the board has sent, in the board's time. */
  #newest = 0;

  /** The last state of each Topic the list has shown, to see what changed. */
  #known = new Map<string, Listing>();
  #touched = new Map<string, { at: number; color: Style["fg"] }>();

  #search = new Field("");
  #hits: Listing[] = [];
  #hidden = 0;
  #selected = 0;
  #listTop = 0;

  #reading: string | undefined;
  #topic: Topic | undefined;
  #readError: string | undefined;
  #detail = new AbortController();
  #similar: Listing[] = [];
  #readerTop = 0;
  #target = -1;
  #newSince = 0;
  #back: string[] = [];
  #forward: string[] = [];

  #focus: Pane = "list";
  #zoom: Pane | undefined;
  #menu: { index: number; item: number } | undefined;
  #dialogs: Dialog[] = [];
  #note: { text: string; at: number; error: boolean } | undefined;

  /** Whether the selection moved since the list was last drawn. */
  #moved = false;

  /** The writes under way, one at a time, by the drafts they save. */
  #writing: Promise<void> = Promise.resolve();
  #inFlight = new Set<string>();

  /** What the browser remembers, as last asked to be saved. */
  #saving: Promise<void> = Promise.resolve();

  /** Set once the view has ended and is finishing its writes. */
  #closing = false;

  /** Set once the person stops waiting for the writes under way. */
  #abandoned = false;
  #quit = false;
  #rest: Uint8Array = new Uint8Array();

  /** What the last frame drew, for clicks to be found in. */
  #canvas: Canvas<Command> | undefined;
  #rects = new Map<string, Rect>();
  #scrolls = new Map<string, Scroll>();

  /**
   * The scroll bar whose thumb is held, where the pointer took it, and
   * where it showed then.
   */
  #dragging: { pane: Pane | "dialog"; y: number; top: number } | undefined;

  /** Where the pointer last went down. */
  #pressedAt = 0;

  /**
   * What the pointer went down on and where, which a release over the same
   * thing does, where the pointer is while held, and the dialog and menu
   * on top then, without which the press means nothing.
   */
  #pointer:
    | {
      click?: Command;
      href?: string;
      from: { x: number; y: number };
      at: { x: number; y: number };
      dialog: Dialog | undefined;
      menu: number | undefined;
    }
    | undefined;

  /** Whether the held pointer is still over what it went down on. */
  #armed = false;

  /**
   * What the pointer went down on that has a selection of its own, an
   * item of the open menu or a row of the list, and the dialog on top then:
   * the selection follows the pointer while it is held, as the keys move
   * it, and a release on an item runs it.
   */
  #selecting:
    | { kind: "menu" | "row"; dialog: Dialog | undefined }
    | undefined;

  /** Whether a button drew itself pushed down, as being pressed, this frame. */
  #pushed = false;

  /** The reader's content as last laid out, and what it was laid out for. */
  #content: { key: unknown[]; rows: Row<Command>[] } | undefined;

  /**
   * A browser of `board`, read and written through `feed`, reaching outside
   * through `host`, remembering `state` between runs, calling `redraw` when
   * something it did of its own accord changes what it shows, reading the
   * time from `now`, and signing its writes as `agent` when one is given.
   */
  constructor(options: {
    feed: Feed;
    host: Host;
    board: BrowserBoard;
    state: Personal;
    redraw: () => void;
    now: () => number;
    agent?: string;
    initial?: string;
  }) {
    this.#feed = options.feed;
    this.#host = options.host;
    this.#board = options.board;
    this.#state = options.state;
    this.#redraw = options.redraw;
    this.#now = options.now;
    this.#agent = options.agent;
    this.#initial = options.initial;
  }

  /** Starts following the board, opening the Topic `initial` names. */
  start(): void {
    const initial = this.#initial;
    // A link or a mention kept with no invocation was never made.
    for (const [key, kept] of Object.entries(this.#state.drafts)) {
      if (!isCompose(key) && kept.invocation === undefined) {
        delete this.#state.drafts[key];
      }
    }
    this.#pages = [{ list: [], loaded: false, abort: new AbortController() }];
    this.#followPage(0);
    if (initial !== undefined) this.#goto(initial);
    // Writes the last run left unfinished are offered for settling.
    if (this.#unsettled().length > 0) this.#unfinished();
  }

  readonly modes = {
    // Mouse presses, drags, and the wheel, reported as SGR, and pastes
    // bracketed.
    take: "\x1b[?1000h\x1b[?1002h\x1b[?1006h\x1b[?2004h",
    give: "\x1b[?2004l\x1b[?1006l\x1b[?1002l\x1b[?1000l",
  };

  /**
   * Takes `bytes` typed, and says whether the person asked to quit; while
   * the browser finishes, only asking to quit again does anything.
   */
  input(bytes: Uint8Array): boolean {
    const joined = new Uint8Array(this.#rest.length + bytes.length);
    joined.set(this.#rest);
    joined.set(bytes, this.#rest.length);
    const decoded = decodeKeys(joined);
    this.#rest = decoded.rest;
    if (this.#closing) {
      return decoded.keys.some((key) =>
        QUIT.has(keyName(this.#optionAsAlt(key)))
      );
    }
    // Each key is read as what it is once the keys before it have acted.
    for (const typed of decoded.keys) {
      const key = this.#optionAsAlt(typed);
      if (key.at !== undefined) this.#pointerAt(key.name, key.at);
      else if (key.mouse !== undefined) this.#click(key.mouse);
      else this.#key(key);
      if (this.#quit) return true;
    }
    // The list may have moved near the end of what it holds.
    this.#extend();
    return false;
  }

  /**
   * `key` as Alt and a letter, when it is a character a Mac's Option key
   * types with that letter and nothing is being typed: into a field, or a
   * search begun in the list. A terminal that leaves Option as Option, as
   * Terminal and iTerm2 do unless told otherwise, sends the character
   * rather than Alt.
   */
  #optionAsAlt(key: Key): Key {
    const letter = key.char === undefined
      ? undefined
      : OPTION_LETTERS[key.char];
    const top = this.#dialogs.at(-1);
    const typing = top === undefined
      ? this.#focus === "list" && this.#search.text !== ""
      : top.kind === "form" && top.focus < top.fields.length;
    return letter === undefined || typing
      ? key
      : { name: letter, char: letter, alt: true };
  }

  /** The screen, `columns` by `rows`, as it stands at `now`. */
  frame(columns: number, rows: number, now: number): string[] {
    this.#armed = this.#over();
    this.#pushed = false;
    const canvas = new Canvas<Command>(columns, rows, C.editorBg);
    this.#canvas = canvas;
    this.#rects.clear();
    this.#scrolls.clear();
    if (columns < 60 || rows < 15) {
      canvas.put(0, Math.floor(rows / 2), [
        span(
          center(
            "Make the terminal at least 60 by 15 to browse the board.",
            columns,
          ),
          { fg: C.fg },
        ),
      ]);
      return canvas.paint();
    }
    this.#drawWindows(canvas, now);
    menuBar(
      canvas,
      this.#menus(),
      this.#menu?.index,
      (index): Command => ({ do: "menu", index }),
      this.#pill(now),
    );
    statusLine(canvas, this.#hints(), this.#statusRight(now));
    for (const dialog of this.#dialogs) this.#drawDialog(canvas, dialog);
    if (this.#menu !== undefined) {
      const menu = this.#menus()[this.#menu.index];
      this.#rects.set(
        "menu",
        pullDown(
          canvas,
          menuColumn(this.#menus(), this.#menu.index),
          1,
          menu,
          this.#menu.item,
        ),
      );
    }
    // What has no pushed look of its own shows pressed in turned colors.
    const pointer = this.#pointer;
    if (this.#armed && !this.#pushed && pointer !== undefined) {
      canvas.press(canvas.reach(pointer.from.x, pointer.from.y, doing), C.fg);
    }
    return canvas.paint();
  }

  /** How long after `now` the screen next changes of its own accord. */
  nextFrame(now: number): number | undefined {
    const glowing =
      [...this.#touched.values()].some(({ at }) => now - at < GLOW_MS) ||
      (this.#lastChange !== undefined && now - this.#lastChange < GLOW_MS);
    const noted = this.#note !== undefined && now - this.#note.at < NOTE_MS;
    // A glow fades smoothly; the spinner turns, and a note goes, only now
    // and then.
    const waits = [
      ...(glowing ? [FRAME_MS] : []),
      ...(this.#inFlight.size > 0 ? [SPIN_MS - now % SPIN_MS] : []),
      ...(noted && this.#note !== undefined
        ? [NOTE_MS - (now - this.#note.at)]
        : []),
    ];
    return waits.length === 0 ? undefined : minOf(waits);
  }

  /**
   * Shows that the connection to the board is lost, saying `problem`, or, with
   * no `problem`, that it is back.
   */
  connection(problem?: string): void {
    if (problem !== undefined) this.#say(problem, true);
    else if (this.#note?.text === this.#offline) this.#note = undefined;
    this.#offline = problem;
    this.#redraw();
  }

  /**
   * Finishes the writes under way, saying so while it waits, unless
   * `abandon` settles first, stops following the board, and keeps what is
   * to be remembered; fails naming every write still to settle, which the
   * next run offers to settle.
   */
  async close(abandon: Promise<void>): Promise<void> {
    this.#closing = true;
    // What the mouse held goes, since nothing it held can act now.
    this.#pointer = undefined;
    this.#selecting = undefined;
    const busy = this.#inFlight.size;
    if (busy > 0) {
      this.#say(
        `Finishing ${busy} ${busy === 1 ? "write" : "writes"}… ` +
          "Alt-X again leaves them to the next run.",
      );
      this.#redraw();
    }
    await Promise.race([
      this.#writing.catch(() => {}),
      abandon.then(() => {
        this.#abandoned = true;
      }),
    ]);
    for (const page of this.#pages) page.abort.abort();
    this.#searching.abort();
    this.#detail.abort();
    const writes = Object.entries(this.#state.drafts);
    const list = (entries: [string, Draft][]) =>
      entries.map(([key, kept]) => `\n- ${describe(key, kept.args?.[0])}`)
        .join("");
    const left = list(
      writes.filter(([, kept]) => kept.invocation !== undefined),
    );
    // A write still waiting its turn was not made; an editor's text stays
    // a draft.
    const waiting = writes.filter(([key, kept]) =>
      kept.invocation === undefined &&
      (this.#inFlight.has(key) || !isCompose(key))
    );
    const unmade = list(waiting);
    for (const [, kept] of waiting) forgetWrite(kept);
    await this.#keep();
    if (left !== "" || unmade !== "") {
      throw new Error(
        (left === ""
          ? ""
          : "These writes may not have finished; run `deno task -q topics " +
            `browse\` again to settle them:${left}`) +
          (left !== "" && unmade !== "" ? "\n" : "") +
          (unmade === "" ? "" : `These writes were not made:${unmade}`),
      );
    }
  }

  //
  // Following the board
  //

  /** Follows the activity page `index`, from where the page before ends. */
  #followPage(index: number): void {
    const page = this.#pages[index];
    page.abort.abort();
    const abort = new AbortController();
    page.abort = abort;
    (async () => {
      for await (const list of this.#feed.activity(abort.signal, page.after)) {
        if (abort.signal.aborted) return;
        this.#pageChanged(page, list);
        this.#redraw();
      }
    })().catch((error) => {
      if (abort.signal.aborted) return;
      if (index === 0) this.#failed = true;
      this.#say(messageOf(error), true);
      this.#redraw();
    });
  }

  /**
   * Takes in `list`, what activity page `page` now holds; the page after it
   * follows from its new last Topic, and goes when this one is no longer
   * full.
   */
  #pageChanged(page: Page, list: Listing[]): void {
    const index = this.#pages.indexOf(page);
    if (index < 0) return;
    const before = page.list.at(-1)?.address;
    page.list = list;
    page.loaded = true;
    // Activity counts toward what Mark all read marks, whatever is listed;
    // `#listChanged` counts what a search finds.
    this.#newest = maxOf([this.#newest, ...list.map((t) => t.lastActivityAt)]);
    if (index === 0 && !this.#live) {
      // Times are the board's, as the Topics it lists carry them.
      this.#live = true;
      this.#liveSince = maxOf([0, ...list.map((t) => t.lastActivityAt)]);
      if (this.#state.since === undefined) {
        this.#state.since = this.#liveSince;
        this.#save();
      }
    }
    if (list.length < PAGE) {
      for (const later of this.#pages.splice(index + 1)) later.abort.abort();
    } else if (
      index + 1 < this.#pages.length && list.at(-1)?.address !== before
    ) {
      this.#pages[index + 1].after = cursor(list);
      this.#followPage(index + 1);
    }
    if (this.#results === undefined) this.#listChanged(this.#activityList());
  }

  /** The Topics the activity pages hold, in order, each once. */
  #activityList(): Listing[] {
    const seen = new Set<string>();
    const list: Listing[] = [];
    for (const page of this.#pages) {
      for (const listing of page.list) {
        if (!seen.has(listing.address)) {
          seen.add(listing.address);
          list.push(listing);
        }
      }
    }
    return list;
  }

  /**
   * Follows another page of activity once the list is scrolled near the end
   * of what it holds, when the board has more.
   */
  #extend(): void {
    if (this.#results !== undefined) return;
    const last = this.#pages.at(-1);
    const rows = this.#rects.get("rows")?.height ?? 0;
    if (
      last === undefined || !last.loaded || last.list.length < PAGE ||
      Math.max(this.#listTop + rows, this.#selected + 1) < this.#hits.length - 5
    ) {
      return;
    }
    this.#pages.push({
      after: cursor(last.list),
      list: [],
      loaded: false,
      abort: new AbortController(),
    });
    this.#followPage(this.#pages.length - 1);
  }

  /**
   * Takes in what the list now shows, lighting up each Topic that changed
   * since it last showed it.
   */
  #listChanged(list: Listing[]): void {
    const now = this.#now();
    for (const listing of list) {
      const was = this.#known.get(listing.address);
      const color = was === undefined
        ? (listing.lastActivityAt > this.#liveSince
          ? (listing.createdAt >= listing.lastActivityAt
            ? GLOW.filed
            : GLOW.comment)
          : undefined)
        : listing.lastActivityAt > was.lastActivityAt
        ? (listing.comments > was.comments
          ? GLOW.comment
          : listing.title !== was.title
          ? GLOW.renamed
          : GLOW.changed)
        : undefined;
      if (color !== undefined && this.#live) {
        this.#touched.set(listing.address, { at: now, color });
        this.#lastChange = now;
      }
      this.#known.set(listing.address, listing);
      this.#newest = Math.max(this.#newest, listing.lastActivityAt);
    }
    this.#pending = false;
    this.#answer(list);
    this.#extend();
  }

  /** Lists `list`, less settled Topics when they are hidden, keeping the selection. */
  #answer(list: Listing[] = this.#source()): void {
    const chosen = this.#hits[this.#selected]?.address;
    const hide = this.#state.hideSettled ?? true;
    this.#hits = hide ? list.filter((t) => !settled(t)) : list;
    this.#hidden = list.length - this.#hits.length;
    const kept = this.#hits.findIndex((hit) => hit.address === chosen);
    this.#selected = Math.max(0, kept);
  }

  /** What the list lists: what the search found, or the recent activity. */
  #source(): Listing[] {
    return this.#results ?? this.#activityList();
  }

  /** Searches for what the search field holds, or lists activity again. */
  #searchChanged(): void {
    this.#searching.abort();
    this.#searching = new AbortController();
    const signal = this.#searching.signal;
    const query = this.#search.text.trim();
    this.#selected = 0;
    this.#listTop = 0;
    if (query === "") {
      this.#results = undefined;
      this.#pending = !this.#pages[0]?.loaded;
      this.#answer();
      return;
    }
    // The last search's results stay until this one's arrive.
    this.#pending = true;
    this.#feed.search(query, signal, (hits) => {
      if (signal.aborted) return;
      this.#results = hits;
      this.#listChanged(hits);
      this.#redraw();
    }).catch((error) => {
      if (signal.aborted) return;
      this.#pending = false;
      this.#say(messageOf(error), true);
      this.#redraw();
    });
  }

  /** Whether `topic` has activity the person has not seen. */
  #unread(topic: Listing): boolean {
    return topic.lastActivityAt >
      Math.max(this.#state.since ?? 0, this.#state.read[topic.address] ?? 0);
  }

  /** Records that the person has seen `topic` as it stands. */
  #see(topic: Topic): void {
    if (this.#state.read[topic.address] === topic.lastActivityAt) return;
    this.#state.read[topic.address] = topic.lastActivityAt;
    this.#save();
  }

  /** Keeps what the browser remembers, saying so when that fails. */
  #save(): void {
    this.#keep().catch((error) => {
      this.#say(
        `Could not save drafts and what you have read: ${messageOf(error)}`,
        true,
      );
      this.#redraw();
    });
  }

  /** Keeps what the browser remembers once the saves before have been kept. */
  #keep(): Promise<void> {
    const state = structuredClone(this.#state);
    const saving = this.#saving.catch(() => {}).then(() =>
      this.#host.save(state)
    );
    this.#saving = saving;
    return saving;
  }

  //
  // Keys
  //

  #key(key: Key): void {
    const name = keyName(key);
    // Quitting works from anywhere; an editor's text is kept as a draft as
    // it is typed.
    if (QUIT.has(name)) return this.#run({ do: "quit" });
    if (this.#menu !== undefined) return this.#menuKey(this.#menu, key);
    const top = this.#dialogs.at(-1);
    if (top !== undefined) return this.#dialogKey(top, key);
    const global: Record<string, Command> = {
      "f10": { do: "menu", index: 0 },
      "f1": { do: "help" },
      "f2": { do: "compose", kind: "comment" },
      "f3": { do: "search" },
      "f4": { do: "compose", kind: "body" },
      "f5": { do: "zoom" },
      "f6": { do: "swap" },
      "alt-left": { do: "back" },
      "alt-right": { do: "forward" },
      "alt-down": { do: "step", by: 1 },
      "alt-up": { do: "step", by: -1 },
      "ctrl-g": { do: "goto" },
      "ctrl-n": { do: "compose", kind: "new" },
      "ctrl-t": { do: "settled" },
      "alt-1": { do: "focus", pane: "list" },
      "alt-2": { do: "focus", pane: "reader" },
    };
    const command = global[name];
    if (command !== undefined) return this.#run(command);
    if (key.alt && key.name.length === 1) {
      const index = MENUS.findIndex((m) =>
        m.hotkey.toLowerCase() === key.name.toLowerCase()
      );
      if (index >= 0) return this.#run({ do: "menu", index });
    }
    if (this.#focus === "list") this.#listKey(key);
    else this.#readerKey(key);
  }

  #listKey(key: Key): void {
    const page = Math.max(1, (this.#rects.get("rows")?.height ?? 10) - 1);
    const move = (to: number) => {
      this.#selected = Math.max(0, Math.min(this.#hits.length - 1, to));
      this.#moved = true;
    };
    switch (key.name) {
      case "up":
        return move(this.#selected - 1);
      case "down":
        return move(this.#selected + 1);
      case "pageup":
        return move(this.#selected - page);
      case "pagedown":
        return move(this.#selected + page);
      // Home and End go to the top and bottom here as in every view that
      // scrolls, but move in a search begun, where Control-Home and
      // Control-End still go to the ends of the list.
      case "home":
        if (key.ctrl || this.#search.text === "") return move(0);
        break;
      case "end":
        if (key.ctrl || this.#search.text === "") {
          return move(this.#hits.length - 1);
        }
        break;
      case "enter": {
        const hit = this.#hits[this.#selected];
        if (hit === undefined) return;
        this.#open(hit.number);
        this.#toReader();
        return;
      }
      case "tab":
        this.#toReader();
        return;
      case "escape":
        if (this.#search.text !== "") this.#filter("");
        return;
    }
    const before = this.#search.text;
    if (this.#search.key(key) && this.#search.text !== before) {
      this.#searchChanged();
    }
  }

  #readerKey(key: Key): void {
    const height = this.#rects.get("content")?.height ?? 10;
    const letters: Record<string, Command> = {
      c: { do: "compose", kind: "comment" },
      e: { do: "compose", kind: "body" },
      r: { do: "compose", kind: "title" },
      l: { do: "link" },
      m: { do: "mention" },
      y: { do: "copy" },
      n: { do: "unread" },
      "]": { do: "step", by: 1 },
      "[": { do: "step", by: -1 },
      "/": { do: "search" },
    };
    const letter = key.char === undefined
      ? undefined
      : letters[key.char.toLowerCase()];
    if (letter !== undefined && !key.ctrl && !key.alt) {
      return this.#run(letter);
    }
    switch (key.name) {
      case "up":
      case "k":
        return this.#scroll("reader", -1);
      case "down":
      case "j":
        return this.#scroll("reader", 1);
      case "pageup":
        return this.#scroll("reader", -(height - 1));
      case "pagedown":
      case "space":
        return this.#scroll("reader", height - 1);
      case "home":
        this.#readerTop = 0;
        return;
      case "end":
        this.#readerTop = Number.MAX_SAFE_INTEGER;
        return;
      case "tab":
        return this.#step(1);
      case "shift-tab":
        return this.#step(-1);
      case "enter":
        return this.#activate();
      case "backspace":
        return this.#run({ do: "back" });
      case "escape":
        if (this.#target >= 0) this.#target = -1;
        else this.#focus = "list";
        return;
    }
  }

  /**
   * Whether the held pointer is over what it went down on, the same dialog
   * and menu still on top, as the screen last showed it.
   */
  #over(): boolean {
    const pointer = this.#pointer;
    const canvas = this.#canvas;
    if (pointer === undefined || canvas === undefined) return false;
    const { from, at } = pointer;
    return this.#dialogs.at(-1) === pointer.dialog &&
      this.#menu?.index === pointer.menu &&
      doing(canvas.at(from.x, from.y)) === doing(pointer) &&
      canvas.reach(from.x, from.y, doing).has(at.y * canvas.width + at.x);
  }

  /**
   * Whether the pointer is held down on the button running `act` whose
   * row is `y` and which starts at `x`, `label` wide.
   */
  #pressing(act: Command, x: number, y: number, label: string): boolean {
    const from = this.#pointer?.from;
    const pressing = this.#armed && from !== undefined &&
      doing(this.#pointer) === doing({ click: act }) && from.y === y &&
      from.x >= x && from.x <= x + columns(` ${label} `);
    if (pressing) this.#pushed = true;
    return pressing;
  }

  /**
   * Moves the selection of what the pointer is held on to the item at the
   * cell `x`, `y`, when one of the same kind is there.
   */
  #selectAt(x: number, y: number): void {
    const selecting = this.#selecting;
    if (selecting === undefined) return;
    if (selecting.kind === "menu") {
      this.#menu = this.#menuItemAt(x, y) ?? this.#menu;
      return;
    }
    const hit = this.#canvas?.at(x, y).click;
    if (hit?.do === "row") {
      this.#selected = hit.index;
      this.#moved = true;
    }
  }

  /** Closes the open menu and runs the item `item` of the menu `index`. */
  #runMenuItem({ index, item }: { index: number; item: number }): void {
    const chosen = this.#menus()[index].items[item];
    this.#menu = undefined;
    if (chosen !== undefined && chosen !== "-") this.#run(chosen.act);
  }

  /** The item of the open menu at the cell `x`, `y`, if one is there. */
  #menuItemAt(
    x: number,
    y: number,
  ): { index: number; item: number } | undefined {
    const menu = this.#menu;
    const rect = this.#rects.get("menu");
    if (menu === undefined || rect === undefined || !inside(rect, x, y)) {
      return undefined;
    }
    const index = y - rect.y - 1;
    const item = this.#menus()[menu.index].items[index];
    return item === undefined || item === "-"
      ? undefined
      : { index: menu.index, item: index };
  }

  /** The menus, each item saying what it does now. */
  #menus(): Menu<Command>[] {
    const hidden = this.#state.hideSettled ?? true;
    return MENUS.map((menu) => ({
      ...menu,
      items: menu.items.map((item) =>
        item !== "-" && item.act.do === "settled" && hidden
          ? { ...item, label: "Show settled topics" }
          : item
      ),
    }));
  }

  /** Acts on `key` with `menu` open. */
  #menuKey(menu: { index: number; item: number }, key: Key): void {
    const items = this.#menus()[menu.index].items;
    const step = (by: number) => {
      let item = menu.item;
      do {
        item = (item + by + items.length) % items.length;
      } while (items[item] === "-");
      this.#menu = { ...menu, item };
    };
    const runItem = (item: number) =>
      this.#runMenuItem({ index: menu.index, item });
    switch (key.name) {
      case "escape":
      case "f10":
        this.#menu = undefined;
        return;
      case "left":
        this.#menu = {
          index: (menu.index + MENUS.length - 1) % MENUS.length,
          item: 0,
        };
        return;
      case "right":
        this.#menu = { index: (menu.index + 1) % MENUS.length, item: 0 };
        return;
      case "up":
        return step(-1);
      case "down":
        return step(1);
      case "enter":
        return runItem(menu.item);
    }
    const char = (key.char ?? key.name).toLowerCase();
    const index = items.findIndex((item) =>
      item !== "-" && item.hotkey?.toLowerCase() === char
    );
    if (index >= 0) runItem(index);
  }

  #dialogKey(dialog: Dialog, key: Key): void {
    if (dialog.kind === "text") {
      const height = this.#rects.get("dialog-content")?.height ?? 10;
      switch (key.name) {
        case "up":
          return this.#scroll("dialog", -1);
        case "down":
          return this.#scroll("dialog", 1);
        case "pageup":
          return this.#scroll("dialog", -(height - 1));
        case "pagedown":
        case "space":
          return this.#scroll("dialog", height - 1);
        case "home":
          dialog.top = 0;
          return;
        case "end":
          dialog.top = Number.MAX_SAFE_INTEGER;
          return;
        case "escape":
        case "enter":
          this.#dialogs.pop();
          return;
      }
      // Its one button, Close, is pressed by its letter too.
      if ((key.char ?? key.name).toLowerCase() === "c" && !key.ctrl) {
        this.#dialogs.pop();
      }
      return;
    }
    const count = dialog.fields.length + dialog.buttons.length;
    const field = dialog.fields[dialog.focus];
    // A button's letter presses it: alone where no field has the keys, and
    // with Alt anywhere.
    const letter = (key.char ?? key.name).toLowerCase();
    const hot = !key.ctrl && (key.alt || field === undefined)
      ? dialog.buttons.find((b) => b.hotkey === letter)
      : undefined;
    if (hot !== undefined) return this.#press(dialog, hot.act);
    switch (key.name) {
      case "escape":
        return this.#press(dialog, "cancel");
      case "tab":
        dialog.focus = (dialog.focus + 1) % count;
        return;
      case "shift-tab":
        dialog.focus = (dialog.focus + count - 1) % count;
        return;
      case "left":
      case "right":
        // The buttons are in a row, which the arrows move along.
        if (field === undefined) {
          dialog.focus = Math.max(
            dialog.fields.length,
            Math.min(count - 1, dialog.focus + (key.name === "left" ? -1 : 1)),
          );
          return;
        }
        break;
      case "ctrl-s":
        return this.#press(dialog, "submit");
      case "enter":
        if (field === undefined) {
          const pressed = dialog.buttons[dialog.focus - dialog.fields.length];
          if (pressed !== undefined) this.#press(dialog, pressed.act);
          return;
        }
        if (!field.multiline) {
          const next = dialog.focus + 1;
          if (next < dialog.fields.length) dialog.focus = next;
          else this.#press(dialog, "submit");
          return;
        }
        break;
    }
    if (field !== undefined && field.field.key(key)) this.#keepDraft(dialog);
  }

  //
  // The mouse
  //

  /** Acts on the pointer dragged, or the wheel turned, as `name` says, at `at`. */
  #pointerAt(name: string, { x, y }: { x: number; y: number }): void {
    if (name === "drag") {
      if (this.#dragging !== undefined) this.#drag(this.#dragging, y);
      if (this.#pointer !== undefined) {
        this.#pointer = { ...this.#pointer, at: { x, y } };
      }
      this.#selectAt(x, y);
      return;
    }
    const by = name === "wheel-up" ? -WHEEL : WHEEL;
    const top = this.#dialogs.at(-1);
    const field = top?.kind === "form" ? top.fields[top.focus] : undefined;
    if (field?.multiline) {
      // The wheel over an editor moves through its text.
      for (let step = 0; step < Math.abs(by); step++) {
        field.field.key({ name: by < 0 ? "up" : "down" });
      }
      return;
    }
    if (this.#dialogs.length > 0) return this.#scroll("dialog", by);
    for (const pane of ["list", "reader"] as const) {
      if (inside(this.#rects.get(pane) ?? NOWHERE, x, y)) {
        this.#scroll(pane, by);
      }
    }
  }

  /** Acts on the primary button going down or coming up, as `mouse` says. */
  #click(mouse: MouseButton): void {
    const { x, y } = mouse;
    if (!mouse.down) {
      // A press does what it went down on once released over it, and
      // nothing when the pointer left it first.
      this.#dragging = undefined;
      const selecting = this.#selecting;
      this.#selecting = undefined;
      if (selecting !== undefined) {
        if (selecting.kind === "menu") {
          const at = this.#menuItemAt(x, y);
          if (at !== undefined) this.#runMenuItem(at);
          return;
        }
        // A release on a row runs the row the selection is on, which is
        // the one that shows it, however the rows moved meanwhile.
        const hit = this.#canvas?.at(x, y).click;
        if (
          hit?.do === "row" && this.#dialogs.at(-1) === selecting.dialog &&
          this.#menu === undefined
        ) {
          this.#run({ do: "row", index: this.#selected });
        }
        return;
      }
      if (this.#pointer !== undefined) {
        this.#pointer = { ...this.#pointer, at: { x, y } };
      }
      const held = this.#over() ? this.#pointer : undefined;
      this.#pointer = undefined;
      if (held === undefined) return;
      if (held.click !== undefined) {
        if (
          held.click.do === "menu" && this.#menu?.index === held.click.index
        ) {
          this.#menu = undefined;
          return;
        }
        this.#menu = held.click.do === "menu" ? this.#menu : undefined;
        return this.#run(held.click);
      }
      if (held.href !== undefined) this.#follow(held.href);
      return;
    }
    // A press starts afresh, whatever became of the last one's release.
    this.#pointer = undefined;
    this.#dragging = undefined;
    this.#selecting = undefined;
    this.#pressedAt = y;
    // On a menu's item, the press moves the menu's selection there.
    if (this.#menuItemAt(x, y) !== undefined) {
      this.#selecting = { kind: "menu", dialog: this.#dialogs.at(-1) };
      this.#selectAt(x, y);
      return;
    }
    const hit = this.#canvas?.at(x, y) ?? {};
    const menuRect = this.#rects.get("menu");
    if (
      this.#menu !== undefined &&
      (menuRect === undefined || !inside(menuRect, x, y))
    ) {
      if (hit.click?.do !== "menu") this.#menu = undefined;
    }
    // With a dialog open, only it and the status line, whose keys are the
    // dialog's, take clicks.
    const dialog = this.#rects.get("dialog");
    const status = y === (this.#canvas?.height ?? 0) - 1;
    if (
      this.#dialogs.length > 0 && dialog !== undefined &&
      !inside(dialog, x, y) && !status
    ) {
      return;
    }
    // Placing a cursor and taking a scroll bar's thumb act at once; the
    // rest waits for the release.
    if (hit.click?.do === "field") return this.#placeIn(hit.click, x, y);
    if (hit.click?.do === "thumb") return this.#run(hit.click);
    // On a list's row, the press moves the list's selection there, and the
    // keys with it.
    if (hit.click?.do === "row") {
      this.#focus = "list";
      this.#selecting = { kind: "row", dialog: this.#dialogs.at(-1) };
      this.#selectAt(x, y);
      return;
    }
    if (hit.click !== undefined || hit.href !== undefined) {
      this.#pointer = {
        ...hit,
        from: { x, y },
        at: { x, y },
        dialog: this.#dialogs.at(-1),
        menu: this.#menu?.index,
      };
      return;
    }
    if (this.#dialogs.length > 0) return;
    for (const pane of ["list", "reader"] as const) {
      if (inside(this.#rects.get(pane) ?? NOWHERE, x, y)) this.#focus = pane;
    }
  }

  /** Places the cursor of `field` where the cell `x`, `y` shows. */
  #placeIn(
    field: Extract<Command, { do: "field" }>,
    x: number,
    y: number,
  ): void {
    if (field.id < 0) {
      this.#focus = "list";
      this.#search.place(x - field.x, y - field.y);
      return;
    }
    const dialog = this.#dialogs.at(-1);
    if (dialog?.kind === "form") {
      dialog.focus = field.id;
      dialog.fields[field.id]?.field.place(x - field.x, y - field.y);
    }
  }

  /** Moves the scroll bar's thumb `dragging` holds to the row `y`. */
  #drag(
    dragging: { pane: Pane | "dialog"; y: number; top: number },
    y: number,
  ): void {
    const { pane } = dragging;
    const scroll = this.#scrolls.get(pane);
    if (scroll === undefined) return;
    // The thumb keeps the point the pointer took it by: each row it moves
    // is as many rows of what it scrolls as the track holds of the whole.
    // The bar is as tall as the rows it scrolls.
    const track = scroll.visible - 2;
    const thumb = Math.max(
      1,
      Math.round(track * scroll.visible / scroll.total),
    );
    const each = (scroll.total - scroll.visible) / Math.max(1, track - thumb);
    const top = Math.max(
      0,
      Math.min(
        scroll.total - scroll.visible,
        Math.round(dragging.top + (y - dragging.y) * each),
      ),
    );
    this.#setTop(pane, top);
  }

  /** The first row `pane` shows. */
  #top(pane: Pane | "dialog"): number {
    const dialog = this.#dialogs.at(-1);
    return pane === "list"
      ? this.#listTop
      : pane === "reader"
      ? this.#readerTop
      : dialog?.kind === "text"
      ? dialog.top
      : 0;
  }

  /** Has `pane` show `top` as its first row. */
  #setTop(pane: Pane | "dialog", top: number): void {
    const dialog = this.#dialogs.at(-1);
    if (pane === "list") this.#listTop = top;
    else if (pane === "reader") this.#readerTop = top;
    else if (dialog?.kind === "text") dialog.top = top;
  }

  //
  // Commands
  //

  #run(command: Command): void {
    const topic = this.#topic;
    switch (command.do) {
      case "quit":
        this.#quit = true;
        return;
      case "help":
        return this.#read("Keys and search", (width) => helpRows(width));
      case "about":
        return this.#read("About", (width) => this.#aboutRows(width));
      case "menu":
        this.#menu = {
          index: command.index,
          item: 0,
        };
        return;
      case "focus":
        this.#focus = command.pane;
        return;
      case "zoom": {
        const pane = command.pane ?? this.#focus;
        this.#zoom = this.#zoom === undefined ? pane : undefined;
        this.#focus = pane;
        return;
      }
      case "swap":
        this.#focus = this.#focus === "list" ? "reader" : "list";
        if (this.#zoom !== undefined) this.#zoom = this.#focus;
        return;
      case "open":
        this.#open(command.number);
        this.#toReader();
        return;
      case "row": {
        this.#selected = command.index;
        this.#focus = "list";
        const hit = this.#hits[command.index];
        if (hit !== undefined) this.#open(hit.number, false);
        return;
      }
      case "back":
      case "forward": {
        const from = command.do === "back" ? this.#back : this.#forward;
        const to = command.do === "back" ? this.#forward : this.#back;
        const number = from.pop();
        if (number === undefined) return;
        if (this.#reading !== undefined) to.push(this.#reading);
        this.#show(number);
        return;
      }
      case "compose":
        return this.#compose(command.kind);
      case "link":
        if (topic === undefined) {
          return this.#say("Open a Topic to link from.", true);
        }
        return this.#ask(
          `Add a link to top/${topic.number}`,
          { to: "link", number: topic.number, address: topic.address },
          ["A pull request link is listed among the Topic's pull requests."],
          ["Address", "Label (optional)"],
          [
            { label: "Add web link", hotkey: "w", act: "submit" },
            { label: "Add PR link", hotkey: "p", act: "alternate" },
          ],
        );
      case "mention":
        if (topic === undefined) {
          return this.#say("Open a Topic to mention from.", true);
        }
        return this.#ask(
          `top/${topic.number} mentions…`,
          { to: "mention", number: topic.number, address: topic.address },
          ["Record that this Topic refers to another, by its number."],
          ["Topic"],
          [{ label: "Mention", hotkey: "m", act: "submit" }],
        );
      case "unlink":
        if (topic === undefined) return;
        return this.#confirm(
          `Take back the link to ${command.url}? The link stays recorded as taken back.`,
          ["Take back", "t"],
          ["Keep link", "k"],
          () =>
            this.#write(
              `unlink/${topic.address}/${command.url}`,
              { command: "unlink", args: [topic.number, command.url] },
              () => this.#run(command),
            ),
        );
      case "unmention":
        if (topic === undefined) return;
        return this.#confirm(
          `Remove top/${topic.number}'s mention of top/${command.number}?`,
          ["Remove mention", "r"],
          ["Keep it", "k"],
          () =>
            this.#write(
              `unmention/${topic.address}/${command.number}`,
              { command: "unmention", args: [topic.number, command.number] },
              () => this.#run(command),
            ),
        );
      case "copy":
        if (topic === undefined) return;
        this.#outside(
          this.#host.copy(`top/${topic.number}`),
          `Copied top/${topic.number}.`,
        );
        return;
      case "goto":
        return this.#ask("Go to topic", { to: "goto" }, [], ["Number"], [
          { label: "Go", hotkey: "g", act: "submit" },
        ]);
      case "search":
        this.#focus = "list";
        if (this.#zoom !== undefined) this.#zoom = "list";
        return;
      case "filter":
        this.#filter(command.query);
        this.#focus = "list";
        return;
      case "settled":
        this.#state.hideSettled = !(this.#state.hideSettled ?? true);
        this.#save();
        this.#answer();
        return this.#say(
          this.#state.hideSettled
            ? "Settled Topics are hidden."
            : "Settled Topics are shown.",
        );
      case "step": {
        // Where the list stands: at the Topic being read, unless it is not
        // listed or the list's own selection has moved off it, when the
        // selection is where it stands.
        if (this.#hits.length === 0) return this.#say("No Topic is listed.");
        const at = this.#hits.findIndex((hit) => hit.number === this.#reading);
        const from = at < 0 || (this.#focus === "list" && at !== this.#selected)
          ? this.#selected
          : at;
        // With nothing open yet, the selection itself is the next.
        const next =
          this.#hits[this.#reading === undefined ? from : from + command.by];
        if (next === undefined) {
          return this.#say(
            `This is the ${command.by > 0 ? "last" : "first"} Topic listed.`,
          );
        }
        return this.#open(next.number, false);
      }
      case "readAll":
        // What is read is measured by the board's recent activity, so
        // nothing is marked before that arrives.
        if (!this.#live) {
          return this.#say("The board's activity has not arrived yet.", true);
        }
        return this.#confirm(
          "Mark every Topic read, as it stands now?",
          ["Mark read", "m"],
          ["Keep unread", "k"],
          () => {
            // Nothing before the newest activity sent is unread, so what
            // was read before that is moot. It never moves back, as it
            // would with nothing shown yet.
            const since = Math.max(this.#state.since ?? 0, this.#newest);
            this.#state.since = since;
            this.#state.read = Object.fromEntries(
              Object.entries(this.#state.read).filter(([, at]) => at > since),
            );
            this.#save();
            this.#say("Everything is read.");
          },
        );
      case "unread": {
        const next = this.#hits.find((t) =>
          this.#unread(t) && t.number !== this.#reading
        );
        if (next === undefined) return this.#say("Nothing listed is unread.");
        this.#open(next.number);
        return;
      }
      case "scroll":
        return this.#scroll(command.pane, command.by);
      case "thumb":
        this.#dragging = {
          pane: command.pane,
          y: this.#pressedAt,
          top: command.top,
        };
        return;
      case "button": {
        const dialog = this.#dialogs.at(-1);
        if (dialog?.kind !== "form") {
          this.#dialogs.pop();
          return;
        }
        const pressed = dialog.buttons[command.index];
        if (pressed !== undefined) this.#press(dialog, pressed.act);
        return;
      }
      case "next": {
        const dialog = this.#dialogs.at(-1);
        if (dialog?.kind === "form") {
          dialog.focus = (dialog.focus + 1) %
            (dialog.fields.length + dialog.buttons.length);
        }
        return;
      }
      case "unfinished":
        return this.#unfinished();
    }
  }

  /** Sets the search to `query`. */
  #filter(query: string): void {
    this.#search.text = query;
    this.#searchChanged();
  }

  /** Opens the Topic `ref` names, once the board says which it is. */
  #goto(ref: string): void {
    this.#feed.numberOf(ref).then(
      (number) => this.#run({ do: "open", number: String(number) }),
      (error) => this.#say(messageOf(error), true),
    ).finally(this.#redraw);
  }

  /** Opens Topic `number` in the reader, recording where it came from. */
  #open(number: string, focus = true): void {
    if (number === this.#reading) return;
    if (this.#reading !== undefined) this.#back.push(this.#reading);
    this.#forward = [];
    this.#show(number);
    if (focus) this.#toReader();
  }

  /** Gives the reader the keys, and the screen when the list has it. */
  #toReader(): void {
    this.#focus = "reader";
    if (this.#zoom === "list") this.#zoom = "reader";
  }

  /** Shows Topic `number` in the reader from its top, following it live. */
  #show(number: string): void {
    this.#detail.abort();
    const abort = new AbortController();
    this.#detail = abort;
    this.#reading = number;
    this.#topic = undefined;
    this.#readError = undefined;
    this.#similar = [];
    this.#readerTop = 0;
    this.#target = -1;
    this.#content = undefined;
    const index = this.#hits.findIndex((hit) => hit.number === number);
    if (index >= 0) {
      this.#selected = index;
      this.#moved = true;
    }
    (async () => {
      for await (
        const topic of this.#feed.observe(Number(number), abort.signal)
      ) {
        if (abort.signal.aborted) return;
        if (this.#topic === undefined) this.#opened(topic, abort.signal);
        this.#topic = topic;
        // A Topic is read once the reader shows it, as it stands.
        this.#see(topic);
        this.#newest = Math.max(this.#newest, topic.lastActivityAt);
        this.#content = undefined;
        this.#redraw();
      }
    })().catch((error) => {
      if (abort.signal.aborted) return;
      this.#readError = messageOf(error);
      this.#redraw();
    });
  }

  /**
   * Takes in `topic` as the reader first shows it: what in its thread is
   * new, and the Topics most like it.
   */
  #opened(topic: Topic, signal: AbortSignal): void {
    this.#newSince = Math.max(
      this.#state.since ?? 0,
      this.#state.read[topic.address] ?? 0,
    );
    this.#feed.related(`${topic.title}\n${topic.body}`).then((hits) => {
      if (signal.aborted) return;
      this.#similar = hits.filter((hit) => hit.address !== topic.address)
        .slice(0, SIMILAR);
      this.#content = undefined;
      this.#redraw();
    }, (error) => {
      if (!signal.aborted) this.#say(messageOf(error), true);
    });
  }

  /** Follows the link `href`: a Topic cited by number opens here. */
  #follow(href: string): void {
    if (href.startsWith(TOPIC_LINK)) {
      const number = href.slice(TOPIC_LINK.length);
      if (/^\d+$/.test(number)) return this.#run({ do: "open", number });
    }
    if (linkable(href)) this.#outside(this.#host.open(href));
  }

  /**
   * Waits for `done`, something done outside the browser, saying `report`
   * once it is done or what went wrong when it fails.
   */
  #outside(done: Promise<void>, report?: string): void {
    done.then(
      () => {
        if (report !== undefined) this.#say(report);
      },
      (error) => {
        this.#say(messageOf(error), true);
      },
    ).finally(this.#redraw);
  }

  /**
   * `top` for `pane`, no further down than where it shows its last row at
   * the bottom, as last drawn: End goes past it, and a frame draws it back.
   */
  #clamped(pane: Pane | "dialog", top: number): number {
    const scroll = this.#scrolls.get(pane);
    return scroll === undefined
      ? top
      : Math.min(top, Math.max(0, scroll.total - scroll.visible));
  }

  #scroll(pane: Pane | "dialog", by: number): void {
    // A scroll after End counts from the bottom, though no frame drew it.
    this.#setTop(pane, Math.max(0, this.#clamped(pane, this.#top(pane)) + by));
  }

  /** Moves the reader's focus `by` links, scrolling it into view. */
  #step(by: number): void {
    const targets = this.#targets();
    if (targets.length === 0) return;
    this.#target = this.#target < 0
      ? (by > 0 ? 0 : targets.length - 1)
      : (this.#target + by + targets.length) % targets.length;
    const row = targets[this.#target].row;
    const height = this.#rects.get("content")?.height ?? 10;
    if (row < this.#readerTop) this.#readerTop = row;
    if (row >= this.#readerTop + height) this.#readerTop = row - height + 1;
  }

  /** Follows or runs the reader's focused link. */
  #activate(): void {
    const target = this.#targets()[this.#target];
    if (target === undefined) return;
    if (target.span.click !== undefined) this.#run(target.span.click);
    else if (target.span.href !== undefined) {
      this.#follow(target.span.href);
    }
  }

  /**
   * The reader's links and buttons, in order: each run of spans doing the
   * same thing counts once, by its first span.
   */
  #targets(): { row: number; index: number; span: Span<Command> }[] {
    const topic = this.#topic;
    const width = this.#rects.get("content")?.width;
    const rows = topic === undefined || width === undefined
      ? []
      : this.#readerRows(topic, width, this.#now());
    return rows.flatMap((row, at) =>
      row.flatMap((s, index) =>
        (s.click !== undefined || s.href !== undefined) &&
          doing(s) !== doing(row[index - 1])
          ? [{ row: at, index, span: s }]
          : []
      )
    );
  }

  /** Shows `text` in the status line. */
  #say(text: string, error = false): void {
    this.#note = { text, at: this.#now(), error };
  }

  /** Opens a dialog of text to read. */
  #read(title: string, rows: (width: number) => Row<Command>[]): void {
    this.#dialogs.push({ kind: "text", title, rows, top: 0, tallest: 0 });
  }

  /**
   * Asks for what fields labeled `labels` hold, saying `message` above them,
   * with `buttons` and Cancel to press.
   */
  #ask(
    title: string,
    purpose: Purpose,
    message: string[],
    labels: string[],
    buttons: FormButton[],
  ): void {
    this.#dialogs.push({
      kind: "form",
      title,
      purpose,
      message,
      fields: labels.map((label) => ({
        label,
        field: new Field(""),
        multiline: false,
      })),
      buttons: [...buttons, { label: "Cancel", hotkey: "c", act: "cancel" }],
      focus: 0,
    });
  }

  /**
   * Asks `question`, its buttons saying in a few words what doing it and
   * not doing it do, each with the letter that presses it, and runs `then`
   * once it is done.
   */
  #confirm(
    question: string,
    [proceed, proceedKey]: [string, string],
    [refrain, refrainKey]: [string, string],
    then: () => void,
  ): void {
    this.#dialogs.push({
      kind: "form",
      title: "Are you sure?",
      purpose: { to: "confirm", then },
      message: [question],
      fields: [],
      buttons: [
        { label: proceed, hotkey: proceedKey, act: "submit" },
        { label: refrain, hotkey: refrainKey, act: "cancel" },
      ],
      focus: 1,
    });
  }

  //
  // Writing
  //

  /** Opens the editor for `kind`, resuming its draft when there is one. */
  #compose(kind: ComposeKind): void {
    const topic = kind === "new" ? undefined : this.#topic;
    if (kind !== "new" && topic === undefined) {
      return this.#say("Open a Topic first.", true);
    }
    const key = draftKey(kind, topic?.address);
    const kept = this.#state.drafts[key];
    if (this.#inFlight.has(key)) {
      return this.#say(`Still ${describe(key, topic?.number)}.`, true);
    }
    if (kept?.invocation !== undefined) return this.#unfinished(key);
    const server = kind === "body"
      ? topic?.body ?? ""
      : kind === "title"
      ? topic?.title ?? ""
      : "";
    const text = kept?.text ?? server;
    const fields = kind === "new"
      ? [
        {
          label: "Title",
          field: new Field(text.split("\n")[0]),
          multiline: false,
        },
        {
          label: "Body (Markdown)",
          field: new Field(text.split("\n").slice(1).join("\n"), true),
          multiline: true,
        },
      ]
      : kind === "title"
      ? [{ label: "Title", field: new Field(text), multiline: false }]
      : [{
        label: kind === "comment" ? "Comment (Markdown)" : "Body (Markdown)",
        field: new Field(text, true),
        multiline: true,
      }];
    const where = topic === undefined ? "" : ` top/${topic.number}`;
    const titles: Record<ComposeKind, string> = {
      comment: `Comment on${where}`,
      body: `Edit the body of${where}`,
      title: `Rename${where}`,
      new: "File a new topic",
    };
    this.#dialogs.push({
      kind: "form",
      title: titles[kind],
      // A body or a title remembers what it began from, so that a change
      // the board makes meanwhile is noticed.
      purpose: {
        to: "compose",
        kind,
        topic: topic && { number: topic.number, address: topic.address },
        base: kept?.base ?? server,
      },
      message: kept === undefined ? [] : ["Resumed your draft."],
      fields,
      buttons: [
        kind === "new"
          ? { label: "File", hotkey: "i", act: "submit" }
          : kind === "comment"
          ? { label: "Post", hotkey: "p", act: "submit" }
          : { label: "Save", hotkey: "s", act: "submit" },
        { label: "Close", hotkey: "c", act: "cancel" },
        // Not D, nor F for File, which an editor takes, with Alt, to
        // delete a word and move by one.
        { label: "Discard", hotkey: "a", act: "discard" },
        ...(kind === "body" || kind === "title"
          ? [{ label: "Theirs", hotkey: "t", act: "theirs" as const }]
          : []),
      ],
      focus: 0,
    });
  }

  /** The text of `form`'s fields, as a draft of it holds them. */
  #draftText(form: Form): string {
    return form.fields.map((f) => f.field.text).join("\n");
  }

  /**
   * Keeps the text of `dialog`'s fields as its draft, once it says
   * something other than the draft, or what the editor began with.
   */
  #keepDraft(dialog: Dialog | undefined): void {
    if (dialog?.kind !== "form" || dialog.purpose.to !== "compose") return;
    const { kind, topic, base } = dialog.purpose;
    const key = draftKey(kind, topic?.address);
    const text = this.#draftText(dialog);
    const kept = this.#state.drafts[key];
    if (text === (kept?.text ?? (kind === "new" ? "\n" : base))) return;
    this.#state.drafts[key] = {
      text,
      ...(kind === "body" || kind === "title" ? { base } : {}),
    };
    this.#save();
  }

  /**
   * Whether `unlink` of `link`'s address takes back `link`: the newest
   * present link to that address.
   */
  #unlinkable(topic: Topic, link: Topic["links"][number]): boolean {
    return topic.links.findLast((l) => l.url === link.url) === link;
  }

  /** What pressing `act` in the form `dialog` does. */
  #press(dialog: Form, act: FormButton["act"]): void {
    const purpose = dialog.purpose;
    const again = () => this.#press(dialog, act);
    const text = (index: number) => dialog.fields[index]?.field.text ?? "";
    const close = () => {
      this.#dialogs = this.#dialogs.filter((d) => d !== dialog);
    };
    if (act === "cancel") {
      close();
      if (purpose.to === "compose") this.#closeDraft(purpose);
      return;
    }
    if (act === "discard" && purpose.to === "compose") {
      return this.#confirm(
        "Throw this draft away?",
        ["Throw away", "t"],
        ["Keep draft", "k"],
        () => {
          delete this.#state
            .drafts[draftKey(purpose.kind, purpose.topic?.address)];
          this.#save();
          close();
        },
      );
    }
    if (act === "theirs" && purpose.to === "compose") {
      const number = purpose.topic?.number ?? "";
      // Read as the board holds it when drawn, which a live change moves.
      return this.#read(`What top/${number} holds now`, (width) => {
        const topic = this.#topic;
        const theirs = topic?.number !== number
          ? gone(number)
          : purpose.kind === "title"
          ? topic.title
          : topic.body;
        return prose(theirs, width, topicLink);
      });
    }
    if (act === "forget" && purpose.to === "unfinished") {
      return this.#confirm(
        "Forget this write? It may or may not have landed, and its text " +
          "goes with it.",
        ["Forget write", "f"],
        ["Keep it", "k"],
        () => {
          delete this.#state.drafts[purpose.key];
          this.#save();
          close();
        },
      );
    }
    switch (purpose.to) {
      case "compose": {
        const kind = purpose.kind;
        const key = draftKey(kind, purpose.topic?.address);
        if (
          this.#inFlight.has(key) ||
          this.#state.drafts[key]?.invocation !== undefined
        ) {
          return this.#say(
            `Already ${describe(key, purpose.topic?.number)}.`,
            true,
          );
        }
        if (kind === "new") {
          if (text(0).trim() === "" || text(1).trim() === "") {
            return this.#say("A topic needs a title and a body.", true);
          }
          this.#state.drafts[key] = { text: this.#draftText(dialog) };
          if (
            this.#write(
              key,
              { command: "new", args: [text(0), text(1)] },
              again,
            )
          ) {
            close();
          }
          return;
        }
        const topic = this.#topic;
        if (topic === undefined || topic.number !== purpose.topic?.number) {
          return this.#say(gone(purpose.topic?.number ?? ""), true);
        }
        if (text(0).trim() === "") {
          return this.#say("There is nothing to save.", true);
        }
        const current = kind === "title"
          ? topic.title
          : kind === "body"
          ? topic.body
          : "";
        if (kind !== "comment" && purpose.base !== current) {
          // Once answered, everything is asked again of the board as it
          // stands then, now taken as what the edit began from.
          return this.#confirm(
            `Someone changed the ${kind} of top/${topic.number} after you ` +
              "began. Replace their version with yours?",
            ["Replace theirs", "r"],
            ["Keep editing", "k"],
            () => {
              dialog.purpose = { ...purpose, base: current };
              again();
            },
          );
        }
        this.#state.drafts[key] = {
          text: this.#draftText(dialog),
          ...(kind === "comment" ? {} : { base: purpose.base }),
        };
        if (
          this.#write(
            key,
            { command: kind, args: [topic.number, text(0)] },
            again,
          )
        ) {
          close();
        }
        return;
      }
      case "link": {
        if (text(0).trim() === "") {
          return this.#say("A link needs an address.", true);
        }
        const url = text(0).trim();
        const request = {
          command: "link",
          args: [purpose.number, url, text(1)],
          kind: act === "alternate" ? "pr" : "web",
        };
        if (this.#write(`link/${purpose.address}/${url}`, request, again)) {
          close();
        }
        return;
      }
      case "mention": {
        const other = /(\d+)\s*$/.exec(text(0))?.[1];
        if (other === undefined) {
          return this.#say("Name a Topic on the board by its number.", true);
        }
        const request = { command: "mention", args: [purpose.number, other] };
        if (
          this.#write(`mention/${purpose.address}/${other}`, request, again)
        ) {
          close();
        }
        return;
      }
      case "goto": {
        if (text(0).trim() === "") return this.#say("Name a Topic.", true);
        close();
        return this.#goto(text(0).trim());
      }
      case "agent": {
        const name = text(0).trim();
        if (name === "") {
          return this.#say("Writes are signed with a name.", true);
        }
        this.#state.agentName = name;
        this.#save();
        close();
        return purpose.then();
      }
      case "confirm":
        close();
        return purpose.then();
      case "unfinished": {
        close();
        const kept = this.#state.drafts[purpose.key];
        if (kept?.invocation === undefined) return;
        const command = purpose.key.split("/")[0];
        const settle = (args: string[], agent: string | undefined) =>
          this.#send(purpose.key, { command, args, kind: kept.kind }, agent);
        // A write the browser before this one made recorded no arguments,
        // only the text they came from, and was signed as named at the start.
        if (kept.args !== undefined) return settle(kept.args, kept.agent);
        legacyArgs(this.#feed, purpose.key, kept.text).then(
          (args) => settle(args, this.#agent),
          (error) => this.#say(messageOf(error), true),
        ).finally(this.#redraw);
        return;
      }
    }
  }

  /**
   * Keeps the draft of an editor that closed without saving, unless it
   * says nothing beyond what it began from.
   */
  #closeDraft(purpose: Extract<Purpose, { to: "compose" }>): void {
    const key = draftKey(purpose.kind, purpose.topic?.address);
    const kept = this.#state.drafts[key];
    if (kept === undefined) return;
    if (kept.text.trim() === "" || kept.text === purpose.base) {
      delete this.#state.drafts[key];
      this.#save();
      return;
    }
    this.#say("Your draft is kept; open the editor again to finish it.");
  }

  /** The name writes are signed with, if there is one yet. */
  #signer(): string | undefined {
    return this.#agent ?? this.#state.agentName;
  }

  /**
   * Makes `request`, signed with the person's name, asked for first when
   * there is none, saving the draft `key` names; says whether it was made.
   */
  #write(
    key: string,
    request: Pick<Request, "command" | "args" | "kind">,
    again: () => void,
  ): boolean {
    if (this.#inFlight.has(key)) {
      this.#say(`Already ${describe(key, request.args[0])}.`, true);
      return false;
    }
    const signed = request.command !== "mention" &&
      request.command !== "unmention";
    const agent = this.#signer();
    if (signed && agent === undefined) {
      this.#ask(
        "Sign your writes",
        { to: "agent", then: again },
        [
          "Every write to the board is signed with a name, as the agent or " +
          "person making it. It is remembered for later writes.",
        ],
        ["Name"],
        [{ label: "Sign", hotkey: "s", act: "submit" }],
      );
      return false;
    }
    this.#send(key, request, signed ? agent : undefined);
    return true;
  }

  /**
   * Makes `request`, once the writes before it are done, saving the draft
   * `key` names: under the invocation the draft holds when it holds one,
   * which settles that write rather than making another. While it is under
   * way, nothing else edits or writes that draft.
   */
  #send(
    key: string,
    request: Pick<Request, "command" | "args" | "kind">,
    agent: string | undefined,
  ): void {
    this.#inFlight.add(key);
    // A write of no draft, such as a link, keeps one while it is made, so
    // that one that may have landed can be settled.
    const kept = this.#state.drafts[key] ??= { text: "" };
    kept.args = request.args;
    // A write that may have landed is offered for settling once it is no
    // longer under way.
    let offer = false;
    const run = async () => {
      // A write not yet begun when the person stops waiting is not made.
      if (this.#abandoned) return;
      // Settling a write that may have landed asks how it went, under the
      // invocation already recorded, which nothing here may forget.
      const settling = kept.invocation !== undefined;
      // What a settle cut short throws, which the catch below tells apart
      // from what the board said by being this very error.
      const ended = new WriteFailure(
        "unknown",
        "The browser ended before it asked how it went.",
      );
      try {
        const topic = await this.#feed.write({
          ...request,
          agent,
          invocation: kept.invocation,
          expected: settling ? undefined : kept.base,
        }, async (invocation) => {
          if (settling) {
            if (this.#abandoned) throw ended;
            return;
          }
          if (this.#abandoned) {
            throw new WriteFailure(
              "uncommitted",
              "The browser ended before the write was made.",
            );
          }
          // The write is recorded before it is made, or not made.
          Object.assign(kept, { invocation, kind: request.kind, agent });
          delete kept.failure;
          try {
            await this.#keep();
          } catch (error) {
            forgetWrite(kept);
            throw new WriteFailure(
              "uncommitted",
              `The write was not made, since it could not be recorded first: ${
                messageOf(error)
              }`,
            );
          }
        });
        delete this.#state.drafts[key];
        this.#save();
        this.#say(
          `${
            request.command === "new" ? "Filed" : "Confirmed"
          } top/${topic.number}.`,
        );
        if (request.command === "new" && !this.#closing) {
          this.#run({ do: "open", number: topic.number });
        }
      } catch (error) {
        const outcome = error instanceof WriteFailure
          ? error.outcome
          : kept.invocation === undefined
          ? "uncommitted"
          : "unknown";
        if (outcome === "unknown") {
          // It may have landed: it is kept to be settled, with what was
          // last learned of how it went.
          if (error !== ended) kept.failure = messageOf(error);
        } else if (outcome === "committed" || !isCompose(key)) {
          delete this.#state.drafts[key];
        } else {
          // It certainly did not land: its text is a draft again.
          forgetWrite(kept);
        }
        this.#save();
        this.#say(messageOf(error), true);
        offer = outcome === "unknown";
      }
    };
    // One write failing to draw what became of it holds up none after it.
    this.#writing = this.#writing.then(run, run).finally(() => {
      this.#inFlight.delete(key);
      if (offer && this.#dialogs.length === 0 && !this.#closing) {
        this.#unfinished(key);
      }
      this.#redraw();
    });
  }

  /** The writes that may have landed and are not under way, by their drafts. */
  #unsettled(): [string, Draft][] {
    return Object.entries(this.#state.drafts).filter(([key, kept]) =>
      kept.invocation !== undefined && !this.#inFlight.has(key)
    );
  }

  /**
   * Opens the dialog settling the unfinished write of the draft `key`
   * names, or the first one not under way.
   */
  #unfinished(key?: string): void {
    const [chosen, kept] =
      (key === undefined
        ? this.#unsettled()[0]
        : this.#unsettled().find(([k]) => k === key)) ?? [];
    if (chosen === undefined || kept === undefined) {
      return this.#say("No write is unfinished.");
    }
    const text = kept.text.trim();
    this.#dialogs.push({
      kind: "form",
      title: "An unfinished write",
      purpose: { to: "unfinished", key: chosen },
      message: [
        `${
          describe(chosen, kept.args?.[0]).replace(/^./, (c) => c.toUpperCase())
        } may or may not have landed:`,
        kept.failure === undefined
          ? "the browser made it and stopped before it heard how it went."
          : kept.failure.split("\n")[0],
        "Settling it finishes it without writing it twice.",
        ...(text === "" ? [] : ["", ...text.split("\n")]),
      ],
      fields: [],
      buttons: [
        { label: "Settle it", hotkey: "s", act: "submit" },
        { label: "Later", hotkey: "l", act: "cancel" },
        { label: "Forget it", hotkey: "f", act: "forget" },
      ],
      focus: 1,
    });
  }

  //
  // Drawing
  //

  #drawWindows(canvas: Canvas<Command>, now: number): void {
    const top = 1;
    const height = canvas.height - 2;
    const narrow = canvas.width < 100;
    const zoomed = this.#zoom ?? (narrow ? this.#focus : undefined);
    const listWidth = zoomed !== undefined
      ? canvas.width
      : Math.max(40, Math.min(72, Math.round(canvas.width * 0.38)));
    const list = { x: 0, y: top, width: listWidth, height };
    const reader = zoomed !== undefined
      ? { x: 0, y: top, width: canvas.width, height }
      : { x: listWidth, y: top, width: canvas.width - listWidth, height };
    if (zoomed !== "reader") {
      this.#drawList(canvas, list, now, zoomed !== undefined);
    }
    if (zoomed !== "list") {
      this.#drawReader(canvas, reader, now, zoomed !== undefined);
    }
  }

  #drawList(
    canvas: Canvas<Command>,
    rect: Rect,
    now: number,
    zoomed: boolean,
  ): void {
    const active = this.#focus === "list" && this.#dialogs.length === 0;
    this.#rects.set("list", rect);
    canvas.fill(rect, " ", { bg: C.editorBg }, { do: "focus", pane: "list" });
    frame(canvas, rect, {
      title: "Topics",
      active,
      bg: C.editorBg,
      number: 1,
      zoom: { zoomed, act: { do: "zoom", pane: "list" } },
      focus: { do: "focus", pane: "list" },
    });
    const x = rect.x + 2;
    const width = rect.width - 4;
    // The search field.
    const label = " Find ";
    canvas.put(
      x,
      rect.y + 1,
      [span(label, { fg: C.cyan, bold: true })],
      columns(label),
    );
    const fieldX = x + columns(label);
    const fieldWidth = width - columns(label);
    const search: Command = { do: "field", id: -1, x: fieldX, y: rect.y + 1 };
    const fieldRow = this.#search.draw(
      fieldWidth,
      1,
      { bg: C.panelHi, fg: C.fgBright },
      active ? { bg: C.fgBright, fg: C.ink } : undefined,
    )[0].map((s) => ({
      ...s,
      click: search,
    }));
    canvas.put(fieldX, rect.y + 1, fieldRow, fieldWidth);
    if (this.#search.text === "") {
      canvas.put(
        fieldX + 1,
        rect.y + 1,
        [{
          ...span("words and names; Ctrl-G opens a number", {
            bg: C.panelHi,
            fg: C.fgDim,
          }),
          click: search,
        }],
        fieldWidth - 1,
      );
    }
    // The chips.
    const chip = (text: string, act: Command): Span<Command> => ({
      ...span(text, { fg: C.fg, bg: C.editorBg }),
      click: act,
    });
    const count = (n: number) => n.toLocaleString("en-US");
    const hidden = this.#state.hideSettled ?? true;
    const left: Row<Command> = [
      chip(hidden ? "[■] open only" : "[ ] open only", { do: "settled" }),
      span("  "),
      span(
        this.#results === undefined ? "↕ activity" : "↕ relevance",
        { fg: C.fgDim },
      ),
    ];
    const right: Row<Command> = [
      span(
        this.#pending ? "…" : `${count(this.#hits.length)}`,
        { fg: C.fgDim },
      ),
      ...(this.#hidden > 0 && hidden
        ? [{
          ...span(` +${count(this.#hidden)}`, { fg: C.fgDim }),
          click: { do: "settled" } satisfies Command,
        }]
        : []),
    ];
    const rightWidth = rowColumns(right);
    canvas.put(x, rect.y + 2, left, width - rightWidth);
    canvas.put(x + width - rightWidth, rect.y + 2, right, rightWidth);
    canvas.put(
      x,
      rect.y + 3,
      [span("─".repeat(width), { fg: C.panelHi })],
      width,
    );
    // The rows.
    const rows = {
      x: rect.x + 1,
      y: rect.y + 4,
      width: rect.width - 2,
      height: rect.height - 5,
    };
    this.#rects.set("rows", rows);
    // The list follows the selection when it moves, and is otherwise
    // left where the wheel or the scroll bar put it.
    if (this.#moved) {
      this.#moved = false;
      if (this.#selected < this.#listTop) this.#listTop = this.#selected;
      if (this.#selected >= this.#listTop + rows.height) {
        this.#listTop = this.#selected - rows.height + 1;
      }
    }
    this.#listTop = Math.max(
      0,
      Math.min(this.#listTop, this.#hits.length - rows.height),
    );
    const terms = this.#search.text.split(/\s+/).filter((t) => t !== "").map(
      (t) => new RegExp(RegExp.escape(t), "i"),
    );
    for (let row = 0; row < rows.height; row++) {
      const index = this.#listTop + row;
      const hit = this.#hits[index];
      if (hit === undefined) {
        if (index === 0) {
          canvas.put(rows.x, rows.y, [
            span(
              center(
                this.#pending
                  ? (this.#results === undefined && !this.#live
                    ? "Reading the board…"
                    : "Searching…")
                  : "No Topic matches.",
                rows.width,
              ),
              { fg: C.fgDim },
            ),
          ], rows.width);
        }
        continue;
      }
      canvas.put(
        rows.x,
        rows.y + row,
        this.#listRow(hit, index, rows.width, terms, now, active),
        rows.width,
      );
    }
    this.#scrollBar(canvas, "list", rect.x + rect.width - 1, rows, {
      total: this.#hits.length,
      top: this.#listTop,
    }, C.editorBg);
  }

  /**
   * The scroll bar of `pane` at column `x`, beside the rows `of` shows, how
   * many there are and the first shown saying where it stands.
   */
  #scrollBar(
    canvas: Canvas<Command>,
    pane: Pane | "dialog",
    x: number,
    of: { y: number; height: number },
    { total, top }: { total: number; top: number },
    bg: Style["bg"],
  ): void {
    const scroll = { total, top, visible: of.height };
    this.#scrolls.set(pane, scroll);
    const page = of.height;
    scrollBar(canvas, x, of.y, of.height, scroll, {
      up: { do: "scroll", pane, by: -1 },
      down: { do: "scroll", pane, by: 1 },
      pageUp: { do: "scroll", pane, by: -page },
      pageDown: { do: "scroll", pane, by: page },
      thumb: { do: "thumb", pane, top },
    }, bg);
  }

  /** One row of the list. */
  #listRow(
    topic: Listing,
    index: number,
    width: number,
    terms: readonly RegExp[],
    now: number,
    active: boolean,
  ): Row<Command> {
    const click: Command = { do: "row", index };
    const touched = this.#touched.get(topic.address);
    const glow = touched === undefined ? 0 : fade(now - touched.at, GLOW_MS);
    const picked = index === this.#selected;
    const base = picked
      ? (active ? mix(C.editorBg, C.blue, 0.35) : C.selectionBg)
      : topic.number === this.#reading
      ? C.selectionBg
      : C.editorBg;
    const bg = glow > 0 && touched?.color !== undefined
      ? mix(base, darken(touched.color, 0.4), glow)
      : base;
    const unread = this.#unread(topic);
    const drafted = Object.keys(this.#state.drafts).some((key) =>
      isCompose(key) && key.endsWith(`/${topic.address}`)
    );
    const mark = drafted
      ? span("✎", { fg: C.orange, bg })
      : unread
      ? span("●", { fg: C.blue, bg })
      : span(" ", { bg });
    const count = topic.comments;
    const when = day(topic.lastActivityAt, now);
    const tail = `${when} ${count === 0 ? "   " : String(count).padStart(3)}`;
    const numberText = topic.number.padStart(5);
    const titleWidth = Math.max(4, width - 2 - 6 - 2 - columns(tail) - 1);
    const dim = settled(topic);
    const titleStyle: Style = {
      bg,
      fg: dim ? C.fgDim : unread || picked ? C.fgBright : C.fg,
      bold: unread,
    };
    const title = highlight(clip(topic.title, titleWidth), terms, titleStyle);
    return [
      { ...mark, click },
      { ...span(" ", { bg }), click },
      {
        ...span(numberText, {
          fg: picked ? C.yellow : darken(C.yellow, 0.75),
          bg,
          bold: picked,
        }),
        click,
      },
      { ...span(" ", { bg }), click },
      ...title.map((s) => ({ ...s, click })),
      {
        ...span(
          " ".repeat(Math.max(
            1,
            titleWidth - rowColumns(title) + 1,
          )),
          { bg },
        ),
        click,
      },
      { ...span(tail, { fg: C.fgDim, bg }), click },
      { ...span(" ".repeat(width), { bg }), click },
    ];
  }

  #drawReader(
    canvas: Canvas<Command>,
    rect: Rect,
    now: number,
    zoomed: boolean,
  ): void {
    const active = this.#focus === "reader" && this.#dialogs.length === 0;
    this.#rects.set("reader", rect);
    canvas.fill(rect, " ", { bg: C.editorBg }, { do: "focus", pane: "reader" });
    const topic = this.#topic;
    frame(canvas, rect, {
      title: this.#reading === undefined ? "Reader" : `top/${this.#reading}`,
      active,
      bg: C.editorBg,
      number: 2,
      zoom: { zoomed, act: { do: "zoom", pane: "reader" } },
      focus: { do: "focus", pane: "reader" },
    });
    const navStyle = (enabled: boolean): Style => ({
      bg: C.editorBg,
      fg: enabled ? C.cyan : C.panelHi,
      bold: enabled,
    });
    canvas.put(rect.x + 2, rect.y, [
      { ...span(" ◄", navStyle(this.#back.length > 0)), click: { do: "back" } },
      {
        ...span(" ► ", navStyle(this.#forward.length > 0)),
        click: { do: "forward" },
      },
    ], 6);
    const content = {
      x: rect.x + 2,
      y: rect.y + 1,
      width: rect.width - 5,
      height: rect.height - 2,
    };
    this.#rects.set("content", content);
    if (topic === undefined) {
      const lines = this.#reading === undefined
        ? [
          "Pick a Topic from the list to read it here.",
          "",
          "F3 searches · F1 lists every key · F10 opens the menus",
        ]
        : this.#readError === undefined
        ? [`Reading top/${this.#reading}…`]
        : [`Could not read top/${this.#reading}.`, "", this.#readError];
      lines.forEach((line, index) =>
        canvas.put(
          content.x,
          content.y + Math.floor(content.height / 2) - 1 + index,
          [span(center(line, content.width), { fg: C.fgDim })],
          content.width,
        )
      );
      return;
    }
    const rows = this.#readerRows(topic, content.width, now);
    const maxTop = Math.max(0, rows.length - content.height);
    this.#readerTop = Math.min(this.#readerTop, maxTop);
    const targets = this.#targets();
    const focused = active ? targets[this.#target] : undefined;
    for (let row = 0; row < content.height; row++) {
      const at = this.#readerTop + row;
      const line = rows[at];
      if (line === undefined) break;
      const shown = focused?.row === at
        ? line.map((s, index) =>
          index === focused.index
            ? { ...s, style: { ...s.style, bg: C.fgBright, fg: C.ink } }
            : s
        )
        : line;
      canvas.put(content.x, content.y + row, shown, content.width);
    }
    this.#scrollBar(canvas, "reader", rect.x + rect.width - 1, content, {
      total: rows.length,
      top: this.#readerTop,
    }, C.editorBg);
  }

  /** The reader's content for `topic`, `width` columns wide. */
  #readerRows(topic: Topic, width: number, now: number): Row<Command>[] {
    const key = [
      topic,
      width,
      this.#newSince,
      this.#similar,
      // Which editors of this Topic hold drafts, which its buttons mark.
      COMPOSE.map((kind) =>
        this.#state.drafts[draftKey(kind, topic.address)] !== undefined
      ).join(),
      // What the reader says of times, such as `active 5m ago`, moves on
      // by the minute.
      Math.floor(now / 60_000),
    ];
    const cached = this.#content;
    if (
      cached !== undefined &&
      cached.key.every((part, index) => part === key[index])
    ) {
      return cached.rows;
    }
    const rows = this.#layOut(topic, width, now);
    this.#content = { key, rows };
    return rows;
  }

  #layOut(topic: Topic, width: number, now: number): Row<Command>[] {
    const rows: Row<Command>[] = [];
    const push = (more: readonly Row<Command>[]) => {
      for (const row of more) rows.push(row);
    };
    const heading = (text: string) => {
      rows.push([]);
      rows.push([
        span("── ", { fg: C.panelHi }),
        span(text, { fg: C.cyan, bold: true }),
        span(` ${"─".repeat(Math.max(0, width - columns(text) - 4))}`, {
          fg: C.panelHi,
        }),
      ]);
    };
    const topicLine = (
      mark: string,
      number: string,
      title: string,
      extra: Row<Command> = [],
    ): Row<Command> => {
      const open: Command = { do: "open", number };
      const room = width - columns(`${mark} top/${number}  `) -
        rowColumns(extra);
      return [
        { ...span(`${mark} `, { fg: C.fgDim }), click: open },
        {
          ...span(`top/${number}`, CITATION_STYLE, topicLink(number)),
          click: open,
        },
        { ...span("  "), click: open },
        {
          ...span(clip(title, Math.max(8, room)), {
            fg: SETTLED.test(title) ? C.fgDim : C.fg,
          }),
          click: open,
        },
        ...extra,
      ];
    };
    // The title and what is known of the Topic.
    push(wrap([
      span(
        `top/${topic.number}  `,
        { ...CITATION_STYLE },
        topicLink(topic.number),
      ),
      span(topic.title, { fg: C.fgBright, bold: true }),
    ], width));
    push(wrap([
      span("filed by ", { fg: C.fgDim }),
      this.#byline(topic.createdBy),
      span(
        ` · ${stamp(topic.createdAt)} · active ${
          ago(topic.lastActivityAt, now)
        }`,
        { fg: C.fgDim },
      ),
    ], width));
    // The buttons.
    const buttons: [string, Command][] = [
      ["Comment", { do: "compose", kind: "comment" }],
      ["Edit", { do: "compose", kind: "body" }],
      ["Rename", { do: "compose", kind: "title" }],
      ["Link", { do: "link" }],
      ["Mention", { do: "mention" }],
      ["Copy", { do: "copy" }],
    ];
    rows.push([]);
    let row: Row<Command> = [];
    let used = 0;
    for (const [label, act] of buttons) {
      const drafted = act.do === "compose" &&
          this.#state.drafts[draftKey(act.kind, topic.address)] !== undefined
        ? "✎"
        : "";
      const text = ` ${label}${drafted} `;
      if (used + columns(text) + 1 > width) {
        rows.push(row);
        row = [];
        used = 0;
      }
      row.push(
        { ...span(text, { bg: C.button, fg: C.ink, bold: true }), click: act },
        span(" "),
      );
      used += columns(text) + 1;
    }
    rows.push(row);
    // The body.
    rows.push([]);
    if (topic.body.trim() === "") {
      rows.push([span("(no body)", { fg: C.fgDim, italic: true })]);
    } else {
      push(prose(topic.body, width, topicLink));
    }
    // The links.
    if (topic.links.length > 0) {
      heading(`Links (${topic.links.length})`);
      // Only a link `unlink` would take back offers to be taken back.
      for (const link of topic.links) {
        const label = link.label === "" || link.label === link.url
          ? link.url
          : link.label;
        push(wrap(
          [
            span(link.kind === "pr" ? "⇄ " : "↗ ", {
              fg: link.kind === "pr" ? C.green : C.blue,
            }),
            span(label, { fg: C.blue, underline: true }, link.url),
            ...(label === link.url
              ? []
              : [span(`  ${link.url}`, { fg: C.fgDim }, link.url)]),
            ...(link.addedBy === ""
              ? []
              : [span("  ", {}), this.#byline(link.addedBy, true)]),
            ...(this.#unlinkable(topic, link)
              ? [span("  "), {
                ...span("✕", { fg: C.red }),
                click: { do: "unlink", url: link.url } satisfies Command,
              }]
              : []),
          ],
          width,
          [span("  ")],
        ));
      }
    }
    // The Topics it mentions.
    const mentions = topic.mentions.flatMap((address) => {
      const cited = /^top\/(\d+) ([^]*)$/.exec(
        topic.mentionLabels?.[address] ?? "",
      );
      return cited === null ? [] : [{ number: cited[1], title: cited[2] }];
    });
    if (mentions.length > 0) {
      heading(`References (${mentions.length} out)`);
      for (const { number, title } of mentions) {
        rows.push(topicLine("→", number, title, [span("  "), {
          ...span("✕", { fg: C.red }),
          click: { do: "unmention", number },
        }]));
      }
    }
    // The Topics most like this one.
    if (this.#similar.length > 0) {
      heading("Most like this");
      for (const other of this.#similar) {
        rows.push(topicLine("≈", other.number, other.title));
      }
    }
    // The thread.
    const comments = presentComments(topic);
    heading(
      comments.length === 1 ? "1 comment" : `${comments.length} comments`,
    );
    if (comments.length === 0) {
      rows.push([
        span("No comments yet. Press C to write one.", {
          fg: C.fgDim,
          italic: true,
        }),
      ]);
    }
    comments.forEach((comment, index) => {
      rows.push([]);
      const fresh = comment.sentAt > this.#newSince;
      push(wrap([
        span(`${index + 1}. `, { fg: C.fgDim }),
        this.#byline(comment.author),
        span(` · ${stamp(comment.sentAt)}`, { fg: C.fgDim }),
        ...(fresh
          ? [
            span("  "),
            // Padded with spaces that wrapping keeps, so the badge is whole.
            span("\u00a0NEW\u00a0", { bg: C.blue, fg: C.ink, bold: true }),
          ]
          : []),
      ], width));
      for (const line of prose(comment.body, width - 2, topicLink)) {
        rows.push([span("  ", {}), ...line]);
      }
    });
    rows.push([]);
    return rows;
  }

  /**
   * The name a writer typed, colored for them, clicking it searching for
   * what they wrote.
   */
  #byline(name: string, small = false): Span<Command> {
    const shown = name === "" ? "someone" : name;
    return {
      ...span(shown, { fg: authorColor(shown), bold: !small }),
      ...(name === "" ? {} : { click: { do: "filter", query: name } }),
    };
  }

  #drawDialog(canvas: Canvas<Command>, dialog: Dialog): void {
    const top = dialog === this.#dialogs.at(-1);
    if (dialog.kind === "form") return this.#drawForm(canvas, dialog, top);
    const width = Math.min(canvas.width - 6, 84);
    const rows = dialog.rows(width - 5);
    // As tall as what it shows, up to the screen's height.
    const height = Math.min(
      canvas.height - 4,
      Math.max(dialog.tallest, rows.length + 5),
    );
    dialog.tallest = height;
    const rect = centered(canvas, width, height);
    if (top) this.#rects.set("dialog", rect);
    dialogBox(canvas, rect, dialog.title);
    const content = {
      x: rect.x + 2,
      y: rect.y + 1,
      width: rect.width - 5,
      height: rect.height - 5,
    };
    if (top) this.#rects.set("dialog-content", content);
    dialog.top = Math.max(
      0,
      Math.min(dialog.top, rows.length - content.height),
    );
    for (let row = 0; row < content.height; row++) {
      const line = rows[dialog.top + row];
      if (line !== undefined) {
        canvas.put(content.x, content.y + row, line, content.width, C.panel);
      }
    }
    // Only the dialog on top scrolls, and shows that it does.
    if (top) {
      this.#scrollBar(canvas, "dialog", rect.x + rect.width - 2, content, {
        total: rows.length,
        top: dialog.top,
      }, C.panel);
    }
    const label = "Close";
    const buttonX = rect.x + rect.width - columns(label) - 6;
    const close: Command = { do: "button", index: 0 };
    button(
      canvas,
      buttonX,
      rect.y + rect.height - 3,
      label,
      true,
      close,
      C.panel,
      this.#pressing(close, buttonX, rect.y + rect.height - 3, label),
      "c",
    );
  }

  #drawForm(canvas: Canvas<Command>, form: Form, top: boolean): void {
    const editor = form.fields.some((f) => f.multiline);
    // A form of no fields is a message box: as wide as what it says, its
    // text set off from its frame and its buttons centered beneath.
    const box = form.fields.length === 0;
    // Each button is its label, its shadow, and a column apart.
    const buttonsWidth = form.buttons.reduce(
      (total, b) => total + columns(` ${b.label} `) + 2,
      -1,
    );
    const widest = editor
      ? Math.min(canvas.width - 4, 132)
      : Math.min(canvas.width - 6, 72);
    const conflict = this.#conflict(form);
    const single = form.fields.filter((f) => !f.multiline).length;
    // What the form says has the room its fields and buttons leave, an
    // editor keeping a few rows to edit in.
    const room = Math.max(
      1,
      canvas.height - 2 - (2 + 1 + single * 3 + 3 + (editor ? 4 : 0)),
    );
    // A blank line is kept, to set apart what it separates.
    const wrapped = form.message.flatMap((line) => {
      const rows = wrap(
        [span(line, { fg: C.fg, bg: C.panel })],
        widest - (box ? 8 : 4),
      );
      return rows.length > 0 ? rows : [[]];
    });
    const messageRows = wrapped.length <= room ? wrapped : [
      ...wrapped.slice(0, room - 1),
      [span("…", { fg: C.fgDim, bg: C.panel })],
    ];
    // A message box is as wide as the rows it draws need.
    const width = box
      ? Math.min(
        widest,
        maxOf([
          36,
          columns(form.title) + 10,
          buttonsWidth + 8,
          ...messageRows.map((row) => rowColumns(row) + 8),
        ]),
      )
      : widest;
    const height = editor
      ? canvas.height - 2
      : box
      ? 6 + messageRows.length
      : 2 + messageRows.length + (messageRows.length > 0 ? 1 : 0) + single * 3 +
        3;
    const rect = centered(canvas, width, height);
    if (top) this.#rects.set("dialog", rect);
    dialogBox(canvas, rect, form.title);
    const x = rect.x + 2;
    const inner = rect.width - 4;
    let y = rect.y + (box ? 2 : 1);
    // A message box's text is centered as a block.
    const textX = box
      ? rect.x +
        Math.floor(
          (rect.width - maxOf([0, ...messageRows.map(rowColumns)])) / 2,
        )
      : x;
    for (const row of messageRows) {
      canvas.put(textX, y++, row, rect.x + rect.width - 2 - textX, C.panel);
    }
    if (conflict !== undefined) {
      canvas.put(
        x,
        y++,
        [
          span(` ⚠ ${conflict} `, { bg: C.delBg, fg: C.yellow, bold: true }),
        ],
        inner,
        C.panel,
      );
    }
    if (messageRows.length > 0 || conflict !== undefined) y++;
    const buttonsY = rect.y + rect.height - 3;
    form.fields.forEach((entry, index) => {
      const focused = top && form.focus === index;
      canvas.put(x, y++, hotLabelRow(entry.label, focused), inner, C.panel);
      const rows = entry.multiline ? Math.max(3, buttonsY - 1 - y) : 1;
      const preview = entry.multiline && inner >= 100;
      const fieldWidth = preview ? Math.floor((inner - 1) / 2) : inner;
      const drawn = entry.field.draw(
        fieldWidth,
        rows,
        { bg: C.editorBg, fg: C.fgBright },
        focused ? { bg: C.fgBright, fg: C.ink } : undefined,
      );
      const click: Command = { do: "field", id: index, x, y };
      drawn.forEach((row, at) =>
        canvas.put(
          x,
          y + at,
          row.map((s) => ({
            ...s,
            click,
          })),
          fieldWidth,
        )
      );
      if (preview) {
        const previewX = x + fieldWidth + 1;
        const previewWidth = inner - fieldWidth - 1;
        canvas.put(
          previewX - 1,
          y - 1,
          [span(" Preview", { fg: C.cyan, bold: true })],
          previewWidth,
          C.panel,
        );
        const shown = prose(entry.field.text, previewWidth - 2, topicLink);
        for (let at = 0; at < rows; at++) {
          canvas.put(
            previewX,
            y + at,
            [span(" "), ...(shown[at] ?? [])],
            previewWidth,
            C.editorBg,
          );
        }
      }
      y += rows + 1;
    });
    let bx = box
      ? Math.max(x, rect.x + Math.floor((rect.width - buttonsWidth) / 2))
      : x;
    form.buttons.forEach((b, index) => {
      const act: Command = { do: "button", index };
      bx += button(
        canvas,
        bx,
        buttonsY,
        b.label,
        top && form.focus === form.fields.length + index,
        act,
        C.panel,
        this.#pressing(act, bx, buttonsY, b.label),
        b.hotkey,
      ) + 1;
    });
    if (editor) {
      canvas.put(
        bx + 1,
        buttonsY,
        [span("Ctrl-S saves · Esc closes, keeping a draft · Tab moves", {
          fg: C.fgDim,
          bg: C.panel,
        })],
        rect.x + rect.width - bx - 3,
        C.panel,
      );
    }
  }

  /** What changed on the board under a draft of a body or a title. */
  #conflict(form: Form): string | undefined {
    const purpose = form.purpose;
    if (
      purpose.to !== "compose" ||
      (purpose.kind !== "body" && purpose.kind !== "title")
    ) {
      return undefined;
    }
    const topic = this.#topic;
    if (topic === undefined || topic.number !== purpose.topic?.number) {
      return gone(purpose.topic?.number ?? "");
    }
    const current = purpose.kind === "body" ? topic.body : topic.title;
    return current === purpose.base
      ? undefined
      : `The ${purpose.kind} changed on the board after you began; Theirs shows it, and saving replaces it.`;
  }

  /** The live pill and what is being written, at the menu bar's right. */
  #pill(now: number): Row<Command> {
    const out: Row<Command> = [];
    if (this.#inFlight.size > 0) {
      const spin = "◐◓◑◒"[Math.floor(now / SPIN_MS) % 4];
      out.push(
        span(` ${spin} writing `, { bg: C.panel, fg: C.orange, bold: true }),
      );
    }
    out.push(
      livePill(
        this.#failed || this.#offline !== undefined
          ? "offline"
          : this.#live
          ? "live"
          : "connecting",
        this.#lastChange,
        now,
      ),
      span(" ", { bg: C.panel }),
    );
    return out;
  }

  #hints(): Hint<Command>[] {
    const top = this.#dialogs.at(-1);
    if (top !== undefined) {
      // A dialog's buttons are listed with the keys that press them, with
      // Alt where a field has the keys and a letter alone would be typed.
      if (top.kind === "text") {
        return [{ key: "C", label: "Close", act: { do: "button", index: 0 } }];
      }
      const typing = top.focus < top.fields.length;
      return [
        ...top.buttons.map((b, index): Hint<Command> => ({
          key: `${typing ? "Alt-" : ""}${b.hotkey.toUpperCase()}`,
          label: b.label,
          act: { do: "button", index },
        })),
        { key: "Tab", label: "Next", act: { do: "next" } },
      ];
    }
    return [
      { key: "F1", label: "Help", act: { do: "help" } },
      { key: "F2", label: "Comment", act: { do: "compose", kind: "comment" } },
      { key: "F3", label: "Search", act: { do: "search" } },
      { key: "F4", label: "Edit", act: { do: "compose", kind: "body" } },
      { key: "F5", label: "Zoom", act: { do: "zoom" } },
      { key: "F6", label: "Window", act: { do: "swap" } },
      { key: "Alt-←", label: "Back", act: { do: "back" } },
      { key: "F10", label: "Menu", act: { do: "menu", index: 0 } },
      { key: "Alt-X", label: "Exit", act: { do: "quit" } },
    ];
  }

  #statusRight(now: number): Row<Command> {
    const note = this.#note;
    if (note !== undefined && now - note.at < NOTE_MS) {
      return [span(` ${note.text} `, {
        bg: C.panel,
        fg: note.error ? C.red : C.fgBright,
        bold: note.error,
      })];
    }
    // A dialog's keys have the room the name would take.
    if (this.#dialogs.length > 0) return [];
    const name = this.#signer();
    return name === undefined
      ? []
      : [span(`writing as ${name} `, { bg: C.panel, fg: C.fgDim })];
  }

  #aboutRows(width: number): Row<Command>[] {
    const lines = [
      "# Topics",
      "",
      "The Common Fabric team's Topics board, read and written from the terminal.",
      "",
      `- Board: \`${this.#board.address}\``,
      `- You: \`${this.#board.viewer}\``,
      `- Writes signed as: ${this.#signer() ?? "(asked at the first write)"}`,
    ];
    return prose(lines.join("\n"), width, topicLink);
  }
}

//
// Helpers
//

const NOWHERE: Rect = { x: -1, y: -1, width: 0, height: 0 };

/** The keys that quit. */
const QUIT = new Set(["alt-x", "ctrl-q", "ctrl-c"]);

/**
 * What a Mac's Option key types, on the US and ABC layouts, with the keys
 * whose Alt bindings work from anywhere: the menus' letters, Exit's, and
 * the two windows' numbers. A dialog's buttons need no Alt where no field
 * has the keys, and where one does, Option types.
 */
const OPTION_LETTERS: Readonly<Record<string, string>> = {
  "ƒ": "f",
  "†": "t",
  "√": "v",
  "©": "g",
  "˙": "h",
  "≈": "x",
  "¡": "1",
  "™": "2",
};

/** A title that marks its Topic as settled, such as `[RESOLVED] …`. */
const SETTLED =
  /^\s*\[(RESOLVED|OBSOLETE|DUPLICATE|DUP|LANDED|DONE|CLOSED|FIXED|WONTFIX|SUPERSEDED|MERGED|ABANDONED)\b/i;

/** Whether `topic`'s title marks it as settled. */
function settled(topic: Pick<Listing, "title">): boolean {
  return SETTLED.test(topic.title);
}

/** Where the activity page after one holding `list` starts. */
function cursor(list: readonly Listing[]): string | undefined {
  return list.at(-1)?.address.slice(-64);
}

/** Why Topic `number` cannot be written to from here now. */
function gone(number: string): string {
  return `top/${number} is no longer open in the reader.`;
}

/** `key` named with its modifiers: `alt-x`, `ctrl-home`, `f2`. */
function keyName(key: Key): string {
  return `${key.ctrl && !key.name.startsWith("ctrl-") ? "ctrl-" : ""}${
    key.alt ? "alt-" : ""
  }${key.name}`;
}

/** Where a draft of `kind` for the Topic at `address` is kept. */
function draftKey(kind: ComposeKind, address: string | undefined): string {
  return `${kind}/${address ?? ""}`;
}

/** Whether the draft `key` names is one an editor writes. */
function isCompose(key: string): boolean {
  return COMPOSE.some((kind) => key.startsWith(`${kind}/`));
}

/**
 * The arguments the browser before this one wrote the draft `key` names
 * with, from its text, as it made them: the Topic by number, then the text,
 * a new Topic's title being its first line, and a link's label following
 * its address.
 */
async function legacyArgs(
  feed: Pick<Feed, "numberOf">,
  key: string,
  text: string,
): Promise<string[]> {
  // A key the browser before this one made is its command, a slash, and
  // the Topic's address, which holds slashes of its own.
  const command = key.slice(0, key.indexOf("/"));
  const address = key.slice(key.indexOf("/") + 1);
  if (command === "new") {
    const [title, ...lines] = text.split("\n");
    return [title, lines.join("\n")];
  }
  const number = String(await feed.numberOf(address));
  if (command === "link") {
    const [url, ...words] = text.trim().split(/\s+/);
    return [number, url, words.join(" ")];
  }
  return [number, command === "mention" ? text.trim() : text];
}

/** What the write of the draft `key` does, as `commenting on top/42`. */
function describe(key: string, number?: string): string {
  const where = number === undefined ? "" : ` top/${number}`;
  const doing: Record<string, string> = {
    new: "filing a new Topic",
    comment: `commenting on${where || " a Topic"}`,
    body: `editing the body of${where || " a Topic"}`,
    title: `renaming${where || " a Topic"}`,
    link: `adding a link to${where || " a Topic"}`,
    unlink: `taking back a link from${where || " a Topic"}`,
    mention: `adding a mention to${where || " a Topic"}`,
    unmention: `removing a mention from${where || " a Topic"}`,
  };
  return doing[key.split("/")[0]] ?? "writing";
}

/** `kept` as a draft again, its write certainly not made. */
function forgetWrite(kept: Draft): void {
  delete kept.invocation;
  delete kept.args;
  delete kept.kind;
  delete kept.agent;
  delete kept.failure;
}

/** A rectangle `width` by `height` in the middle of `canvas`. */
function centered<C>(canvas: Canvas<C>, width: number, height: number): Rect {
  return {
    x: Math.max(0, Math.floor((canvas.width - width) / 2)),
    y: Math.max(1, Math.floor((canvas.height - height) / 2)),
    width,
    height: Math.min(height, canvas.height - 2),
  };
}

/** A field's label, bright when the field has the keys. */
function hotLabelRow(label: string, focused: boolean): Row<Command> {
  return [
    span(label, {
      fg: focused ? C.fgBright : C.fg,
      bold: focused,
      bg: C.panel,
    }),
  ];
}

/** `text` with what `terms` match in it highlighted. */
function highlight(
  text: string,
  terms: readonly RegExp[],
  style: Style,
): Row<Command> {
  // A match is widened to whole characters, so that none is drawn apart.
  const bounds = [0];
  let offset = 0;
  for (const char of graphemes(text)) bounds.push(offset += char.length);
  const ranges: [number, number][] = [];
  for (const term of terms) {
    const global = new RegExp(term.source, `${term.flags.replace("g", "")}g`);
    for (const match of text.matchAll(global)) {
      if (match[0] !== "") {
        const end = match.index + match[0].length;
        ranges.push([
          maxOf(bounds.filter((at) => at <= match.index)),
          minOf(bounds.filter((at) => at >= end)),
        ]);
      }
    }
  }
  if (ranges.length === 0) return [span(text, style)];
  ranges.sort((a, b) => a[0] - b[0]);
  const out: Row<Command> = [];
  let at = 0;
  for (const [start, end] of ranges) {
    if (end <= at) continue;
    const from = Math.max(start, at);
    if (from > at) out.push(span(text.slice(at, from), style));
    out.push(
      span(text.slice(from, end), { ...style, fg: C.yellow, underline: true }),
    );
    at = end;
  }
  if (at < text.length) out.push(span(text.slice(at), style));
  return out;
}

/** The color `name` is drawn in, the same every time. */
function authorColor(name: string): Style["fg"] {
  let hash = 0;
  for (const char of name.replace(/\s*\(.*\)$/, "")) {
    hash = (hash * 31 + (char.codePointAt(0) ?? 0)) >>> 0;
  }
  return AUTHOR_COLORS[hash % AUTHOR_COLORS.length];
}

/** What clicking `s` does, as a key: where it links, or what it runs. */
function doing(
  s: { click?: Command; href?: string } | undefined,
): string {
  return s === undefined ? "" : JSON.stringify([s.click, s.href]);
}

/** `2026-10-18 14:31`, in local time; `-` for no time. */
function stamp(at: number): string {
  if (at <= 0) return "-";
  const date = new Date(at);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${
    two(date.getDate())
  } ` +
    `${two(date.getHours())}:${two(date.getMinutes())}`;
}

/** How long before `now` the time `at` was: `just now`, `5m ago`, `3d ago`. */
function ago(at: number, now: number): string {
  if (at <= 0) return "never";
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes}m ago`;
  if (minutes < 48 * 60) return `${Math.floor(minutes / 60)}h ago`;
  return `${Math.floor(minutes / (24 * 60))}d ago`;
}

/** The help dialog's rows. */
function helpRows(width: number): Row<Command>[] {
  const text = `# Finding Topics

The list shows the Topics with the most recent activity first, and more as
it is scrolled. Type in the **Find** box to search instead: a Topic is listed
when every word matches its filing, one of its comments, or one of its links,
the last word matching as a prefix. A writer's name matches what they wrote.
Topics matched by their filing come first.

Click an author's name anywhere to search for what they wrote.

# Keys

Letters act in the reader; in the list they type into the search.

| Key | Does |
| --- | --- |
| F1 | this help |
| F2 or C | comment on the Topic being read |
| F3 or / | search |
| F4 or E | edit the body |
| R | rename |
| L | add a link |
| M | mention another Topic |
| Y | copy its reference |
| N | the next unread Topic listed |
| F5 | zoom the window that has the keys |
| F6 | the other window; Tab too, from the list |
| Alt-← and Alt-→, Backspace | back and forward |
| Alt-↓ and Alt-↑, ] and [ | the next and previous Topic listed |
| Home and End | the top and bottom; in a search, Ctrl too |
| Tab and Enter in the reader | step through links and follow one |
| Ctrl-G | go to a Topic by its number |
| Ctrl-N | file a new Topic |
| Ctrl-T | hide or show settled Topics |
| F10, Alt and a letter | the menus |
| Alt-X, Ctrl-Q | quit |

In an editor, Ctrl-S saves, Esc closes keeping a draft, Ctrl-Z undoes,
and the cursor moves as in a shell. A draft is kept across quitting, and
an edit someone else made meanwhile is shown before it is replaced.

A dialog's button is pressed by its highlighted letter, alone where no
field has the keys and with Alt anywhere; the status line lists them.
Tab moves between a dialog's fields and buttons, and, while a button has
the focus, Left and Right move along its buttons.

# Marks

- ● the Topic has activity you have not seen; ✎ you have a draft for it.
- Settled Topics, those whose titles begin with a mark such as
  \`[RESOLVED]\`, are hidden until **open only** is turned off.
- In the reader, → a Topic this one mentions, ≈ one like it, and ⇄ a pull
  request.

# Writes

A write is kept until it is known to have landed. One that may have
landed, its answer lost, is settled from **File ▸ Unfinished writes**,
which finishes it without writing it twice, and is offered again when the
browser next starts.
`;
  return prose(text, width, () => "");
}

//
// The terminal
//

/** The programs that open an address and fill the clipboard here. */
function systemPrograms(): { open: string[]; copy: string[] } {
  return Deno.build.os === "darwin"
    ? { open: ["open"], copy: ["pbcopy"] }
    : { open: ["xdg-open"], copy: ["xclip", "-selection", "clipboard"] };
}

/**
 * Runs `argv` with `input` on its standard input and its output thrown
 * away, so that nothing it says reaches the terminal the browser draws on.
 * A program that is missing, or fails, is reported as such.
 */
async function runQuietly(argv: readonly string[], input = ""): Promise<void> {
  const [program, ...args] = argv;
  const child = new Deno.Command(program, {
    args,
    stdin: "piped",
    stdout: "null",
    stderr: "null",
  }).spawn();
  const writer = child.stdin.getWriter();
  await writer.write(new TextEncoder().encode(input));
  await writer.close();
  const { code } = await child.status;
  if (code !== 0) throw new Error(`\`${program}\` exited with status ${code}.`);
}

/** The board's live views, as `session` reads and writes them. */
function feedOf(session: Connection): Feed {
  return {
    activity: (signal, after) => activity(session, signal, after),
    search: (query, signal, receive) =>
      watchSearch(session, query, signal, receive),
    observe: (number, signal) => observe(session, number, signal),
    numberOf: (ref) => numberOf(session, ref),
    related: (text) => search(session, text, true),
    write: (request, report) => write(session, request, report),
  };
}

/**
 * Shows `board` in the browser on the whole terminal, opening the Topic
 * `initial` names, signing writes as `agent` when one is given; returns once
 * the person quits, the input ends, or the process is asked to end, and the
 * writes under way have finished. The terminal is given back however it ends.
 */
export async function browse(
  board: Board,
  initial?: string,
  agent?: string,
) {
  requireTerminal("browse");
  const path = board.path + ".personal";
  await Deno.mkdir(dirname(path), { recursive: true, mode: 0o700 });
  using lock = await Deno.open(path + ".lock", {
    create: true,
    write: true,
    mode: 0o600,
  });
  if (!await lock.tryLock(true)) {
    throw new Error("Topics is already open for this board and signer.");
  }
  // Nothing the board held before the browser first ran is unread; a file an
  // earlier browser wrote, which says nothing of when that was, leaves
  // everything it did not record as read unread.
  const kept = personal.optional().parse(await load(path));
  const state = kept === undefined
    ? { read: {}, drafts: {} }
    : { since: 0, ...kept };
  const programs = systemPrograms();
  let browser: Browser | undefined;
  await using connection = new Connection(
    () => new Session(board),
    (problem) => browser?.connection(problem),
  );
  await show("browse", (redraw) =>
    browser = new Browser({
      feed: feedOf(connection),
      host: {
        open: (url) => runQuietly([...programs.open, url]),
        copy: (text) => runQuietly(programs.copy, text),
        save: (kept) => save(path, kept),
      },
      board: { address: board.address, viewer: board.viewer },
      state,
      redraw,
      now: Date.now,
      agent,
      initial,
    }));
}
