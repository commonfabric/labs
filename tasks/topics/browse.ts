/** Full-screen Topics reader. The list and the open discussion have independent lifetimes. */

import { dirname } from "@std/path/dirname";
import { z } from "zod";

import { load, save } from "./board.ts";
import type { Session } from "./session.ts";
import { type Listing, minute, type Topic } from "./topic.ts";
import { CSI, RESET, term } from "./tui/ansi.ts";
import { Field } from "./tui/field.ts";
import { decodeKeys, type Key } from "./tui/keys.ts";
import { clip, fit, paintRows, type Row, span, wrap } from "./tui/text.ts";
import { palette as C } from "./tui/theme.ts";
import { activity, numberOf, observe, watchSearch } from "./views.ts";
import { write } from "./write.ts";

const personal = z.object({
  read: z.record(z.string(), z.number()),
  drafts: z.record(
    z.string(),
    z.object({
      text: z.string(),
      base: z.string().optional(),
      invocation: z.string().optional(),
    }),
  ),
});
type Personal = z.infer<typeof personal>;
const prompts = {
  new: "New Topic · title on first line, body below",
  comment: "Comment",
  body: "Replace body",
  title: "Rename",
  link: "Link · URL followed by optional label",
  mention: "Mention Topic number",
  goto: "Open Topic number",
};
type Command = keyof typeof prompts;
interface Editor {
  field: Field;
  command: Command;
  target?: Topic;
  key: string;
  confirm: boolean;
}
const cursor = { fg: C.ink, bg: C.cyan };
const help = [
  "TOPICS   ·   Keyboard shortcuts",
  "",
  "Type in the list to search. Esc clears the query.",
  "↑ ↓ select   Enter opens   Tab or F6 switches panes",
  "PgUp PgDn scroll   ← → activity pages   F5 zoom",
  "Ctrl-G opens a number   Ctrl-N files a new Topic",
  "F2 comment   F3 search   F4 edit body   Ctrl-C quit",
  "",
  "In the reader",
  "c comment   e edit body   r rename   l link   m mention",
  "n next unread on page   [ ] previous or next Topic",
  "j k scroll   Home End jump   / return to search",
  "",
  "In the editor",
  "Ctrl-S review   Enter confirm   Esc keep draft",
  "Ctrl-Z undo   Ctrl-R redo   Ctrl-D discard draft",
  "",
  "Press F1 or Esc to return.",
];

function append<T>(target: T[], items: T[]) {
  for (const item of items) target.push(item);
}

/** Converts board content to terminal-safe, width-aware lines. */
export function reader(topic: Topic, width: number) {
  const rows: Row[] = [];
  function prose(text: string) {
    for (const line of text.split("\n")) {
      const parts = line.split(/(https?:\/\/[^\s<>]+)/gi);
      const wrapped = wrap(
        parts.map((part, i) =>
          i % 2
            ? span(part, { fg: C.blue, underline: true }, part)
            : span(part, { fg: C.fg })
        ),
        width,
      );
      if (!wrapped.length) rows.push([]);
      append(rows, wrapped);
    }
  }
  append(
    rows,
    wrap([
      span("top/" + topic.number + "  " + topic.title, {
        fg: C.fgBright,
        bold: true,
      }),
    ], width),
  );
  rows.push([
    span(topic.createdBy + "  ·  " + minute(topic.createdAt), { fg: C.cyan }),
  ], []);
  prose(topic.body);
  for (const link of topic.links) {
    append(
      rows,
      wrap([
        span(
          "↗ " + (link.label || link.url) + "  " + link.url,
          { fg: C.blue },
          link.url,
        ),
      ], width),
    );
  }
  for (const mention of topic.mentions) {
    rows.push([
      span("→ " + (topic.mentionLabels?.[mention] ?? mention.slice(-12)), {
        fg: C.purple,
      }),
    ]);
  }
  for (const [i, comment] of topic.comments.entries()) {
    rows.push([], [
      span(
        "#" + (i + 1) + "  " + comment.author + "  ·  " +
          minute(comment.sentAt),
        { fg: C.cyan, bold: true },
      ),
    ]);
    prose(comment.body);
  }
  return rows;
}

/** Keeps the previous results visible until the current request completes. */
export class Browser {
  #list: Listing[] = [];
  #query = new Field("");
  #pending = false;
  #selected = 0;
  #top = 0;
  #scroll = 0;
  #readerRows: Row[] = [];
  #readerWidth = 0;
  #reading = false;
  #zoom = false;
  #topic?: Topic;
  #number?: number;
  #editor?: Editor;
  #help = false;
  #busy = false;
  #submitting?: Promise<void>;
  #message = "";
  #pages: string[] = [];
  #results = new AbortController();
  #detail = new AbortController();
  #timer?: ReturnType<typeof setTimeout>;
  #saveTimer?: ReturnType<typeof setTimeout>;
  #saving = Promise.resolve();
  #closed = false;
  #left = 0;
  #height = 0;
  #session: Session;
  #state: Personal;
  #agent?: string;
  #paint: () => void;

  constructor(
    session: Session,
    state: Personal,
    paint: () => void,
    agent?: string,
  ) {
    this.#session = session;
    this.#state = state;
    this.#paint = paint;
    this.#agent = agent;
  }

  start(initial?: string) {
    this.#listening();
    if (initial) this.#goto(initial);
  }

  #report(error: unknown) {
    this.#message = error instanceof Error ? error.message : String(error);
    this.#paint();
  }

  #save() {
    clearTimeout(this.#saveTimer);
    this.#saveTimer = setTimeout(() => this.#flush(), 250);
  }

  #flush() {
    this.#saving = this.#saving.then(() =>
      save(this.#session.board.path + ".personal", this.#state)
    ).catch((error) => this.#report(error));
  }

  async close() {
    this.#closed = true;
    clearTimeout(this.#timer);
    clearTimeout(this.#saveTimer);
    this.#results.abort();
    this.#detail.abort();
    await this.#submitting;
    clearTimeout(this.#saveTimer);
    await this.#saving;
    await save(this.#session.board.path + ".personal", this.#state);
  }

  #listening(debounce = false) {
    clearTimeout(this.#timer);
    this.#results.abort();
    this.#results = new AbortController();
    const signal = this.#results.signal;
    const query = this.#query.text.trim();
    this.#pending = true;
    const receive = (list: Listing[]) => {
      if (signal.aborted) return;
      const address = this.#pending
        ? undefined
        : this.#list[this.#selected]?.address;
      this.#selected = Math.max(
        0,
        list.findIndex((t) => t.address === address),
      );
      this.#list = list;
      this.#pending = false;
      this.#paint();
    };
    this.#timer = setTimeout(async () => {
      try {
        if (query) await watchSearch(this.#session, query, signal, receive);
        else {
          for await (
            const list of activity(this.#session, signal, this.#pages.at(-1))
          ) receive(list);
        }
      } catch (error) {
        if (!signal.aborted) {
          this.#pending = false;
          this.#list = [];
          this.#report(error);
        }
      }
    }, debounce ? 100 : 0);
  }

  async #goto(ref: string) {
    this.#detail.abort();
    this.#detail = new AbortController();
    const signal = this.#detail.signal;
    this.#reading = true;
    this.#topic = undefined;
    this.#number = undefined;
    this.#scroll = 0;
    try {
      const number = await numberOf(this.#session, ref);
      if (signal.aborted) return;
      this.#number = number;
      for await (const topic of observe(this.#session, number, signal)) {
        if (signal.aborted) return;
        this.#topic = topic;
        this.#readerWidth = 0;
        if (this.#reading && !this.#editor && !this.#help) this.#mark();
        this.#paint();
      }
    } catch (error) {
      if (!signal.aborted) this.#report(error);
    }
  }

  #mark() {
    if (!this.#topic) return;
    this.#state.read[this.#topic.address] = this.#topic.lastActivityAt;
    this.#save();
  }

  #open(index: number) {
    const item = this.#list[index];
    if (!item || this.#pending) return;
    this.#selected = index;
    this.#goto(item.number);
  }

  #edit(command: Command) {
    const target = command === "goto" || command === "new"
      ? undefined
      : this.#topic;
    if (command !== "goto" && command !== "new" && !target) {
      return this.#report("Open a discussion first.");
    }
    if (command !== "goto" && command !== "mention" && !this.#agent) {
      return this.#report("Supply --agent-name or CF_AGENT_NAME to write.");
    }
    const key = command + "/" + (target?.address ?? "");
    const draft = this.#state.drafts[key];
    const base = command === "body" || command === "title"
      ? target?.[command]
      : undefined;
    const field = new Field(
      draft?.text ?? base ?? "",
      ["new", "comment", "body"].includes(command),
    );
    this.#editor = { command, key, field, target, confirm: false };
    if (command !== "goto" && !draft) {
      this.#state.drafts[key] = { text: field.text, base };
    }
  }

  async #submit(editor: Editor) {
    const { command, field, target, key } = editor;
    const text = field.text.trim();
    if (!text) return this.#report("Enter text first.");
    if (command === "goto") {
      this.#editor = undefined;
      this.#goto(text);
      return;
    }
    const draft = this.#state.drafts[key];
    const args = [target?.number ?? "", field.text];
    if (command === "new") {
      const [title, ...lines] = field.text.split("\n");
      args.splice(0, 2, title, lines.join("\n"));
    } else if (command === "link") {
      const [url, ...words] = text.split(/\s+/);
      args.splice(1, 1, url, words.join(" "));
    } else if (command === "mention") args[1] = text;
    this.#busy = true;
    let invocation = "";
    try {
      const result = await write(this.#session, {
        command,
        args,
        agent: this.#agent,
        expected: draft.invocation ? undefined : draft.base,
        invocation: draft.invocation,
      }, async (id) => {
        invocation = id;
        clearTimeout(this.#saveTimer);
        await this.#saving;
        draft.invocation = id;
        await save(this.#session.board.path + ".personal", this.#state);
      });
      delete this.#state.drafts[key];
      this.#save();
      this.#editor = undefined;
      this.#message = "Confirmed top/" + result.number;
      if (!this.#closed) this.#goto(result.number);
    } catch (error) {
      editor.confirm = false;
      this.#report(
        (invocation
          ? "Check invocation " + invocation + " before retrying. "
          : "") + String(error),
      );
    } finally {
      this.#busy = false;
      this.#paint();
    }
  }

  key(key: Key) {
    const k = key.name;
    if (this.#busy) return;
    this.#message = "";
    if (this.#help) {
      this.#help = false;
      return;
    }
    const e = this.#editor;
    if (e) {
      if (k === "escape") {
        if (e.confirm) e.confirm = false;
        else this.#editor = undefined;
      } else if (e.confirm) {
        if (k === "enter") this.#submitting = this.#submit(e);
      } else if (k === "ctrl-d") {
        delete this.#state.drafts[e.key];
        this.#save();
        this.#editor = undefined;
      } else if (k === "enter" && e.command === "goto") this.#submit(e);
      else if (k === "ctrl-s") e.confirm = true;
      else if (this.#state.drafts[e.key]?.invocation) {
        this.#report("Check outcome with Ctrl-S or discard with Ctrl-D.");
      } else if (key.mouse?.down) {
        e.field.place(key.mouse.x, key.mouse.y - 1);
      } else if (e.field.key(key) && e.command !== "goto") {
        this.#state.drafts[e.key].text = e.field.text;
        this.#save();
      }
      return;
    }
    if (k === "f1" || k === "f10") {
      this.#help = true;
      return;
    }
    if (k === "ctrl-n") return this.#edit("new");
    if (k === "ctrl-g") return this.#edit("goto");
    if (k === "f2") return this.#edit("comment");
    if (k === "f4") return this.#edit("body");
    if (k === "f5") {
      this.#zoom = !this.#zoom;
      return;
    }
    if (k === "f3" || (this.#reading && (k === "/" || k === "escape"))) {
      this.#reading = false;
      return;
    }
    if (k === "tab" || k === "f6") {
      if (!this.#reading && !this.#topic) return this.#open(this.#selected);
      this.#reading = !this.#reading;
      if (this.#reading) this.#mark();
      return;
    }
    if (key.mouse?.down) {
      const { x, y } = key.mouse;
      if (x < this.#left) {
        this.#reading = false;
        if (y === 1) this.#query.place(x - 2, 0);
        if (y >= 2 && y < this.#height + 2) this.#open(this.#top + y - 2);
      } else if (this.#topic) {
        this.#reading = true;
        this.#mark();
      }
      return;
    }
    const step: Record<string, number> = {
      up: -1,
      down: 1,
      "wheel-up": -3,
      "wheel-down": 3,
      pageup: -this.#height,
      pagedown: this.#height,
    };
    if (this.#reading) {
      const actions: Record<string, Command> = {
        c: "comment",
        r: "title",
        e: "body",
        l: "link",
        m: "mention",
      };
      if (actions[k]) return this.#edit(actions[k]);
      if (k === "]" || k === "[") {
        return this.#open(this.#selected + (k === "]" ? 1 : -1));
      }
      if (k === "n") {
        for (let i = 1; i <= this.#list.length; i++) {
          const index = (this.#selected + i) % this.#list.length;
          if (this.#unread(this.#list[index])) return this.#open(index);
        }
        return this.#report("No unread Topics on this page.");
      }
      this.#scroll = k === "home"
        ? 0
        : k === "end"
        ? this.#readerRows.length
        : this.#scroll + (step[k] ?? (k === "j" ? 1 : k === "k" ? -1 : 0));
      return;
    }
    if (k === "enter") return this.#open(this.#selected);
    if (step[k] !== undefined) {
      this.#selected = Math.max(
        0,
        Math.min(this.#list.length - 1, this.#selected + step[k]),
      );
      return;
    }
    if (!this.#query.text && !this.#pending) {
      if (k === "left" && this.#pages.length) {
        this.#pages.pop();
        this.#listening();
        return;
      }
      if (k === "right" && this.#list.length === 50) {
        this.#pages.push(this.#list[49].address.slice(-64));
        this.#listening();
        return;
      }
      if (k === "home" || k === "end") {
        this.#selected = k === "home" ? 0 : Math.max(0, this.#list.length - 1);
        return;
      }
    }
    const before = this.#query.text;
    if (k === "escape") this.#query.text = "";
    else this.#query.key(key);
    if (this.#query.text !== before) {
      this.#pages = [];
      this.#listening(true);
    }
  }

  #unread(t: Listing) {
    return (this.#state.read[t.address] ?? -1) < t.lastActivityAt;
  }

  frame(width: number, height: number) {
    const rows: Row[] = [];
    const h = this.#height = Math.max(1, height - 4);
    const split = width >= 80 && !this.#zoom;
    const left = this.#left = split
      ? Math.floor(width * 0.39)
      : this.#reading
      ? 0
      : width;
    const right = width - left;
    const bar = (text: string) =>
      fit(
        [span(" " + text, { fg: C.fgBright, bg: C.panel, bold: true })],
        width,
        C.panel,
      );
    if (this.#help) {
      for (const line of help) rows.push(bar(line));
    } else if (this.#editor) {
      const e = this.#editor;
      rows.push(
        bar(
          prompts[e.command] + (e.target ? "  ·  top/" + e.target.number : ""),
        ),
      );
      append(rows, e.field.draw(width, h + 1, { fg: C.fgBright }, cursor));
    } else {
      rows.push(
        bar(
          "TOPICS   /   " + (this.#query.text
            ? "Search"
            : "Recent activity  ·  " + (this.#pages.length + 1)) +
            (this.#pending ? "   …" : "   ·   " + this.#list.length + " shown"),
        ),
      );
      const header: Row = [];
      if (left) {
        append(
          header,
          fit(
            [
              span("› ", { fg: C.green }),
              ...this.#query.draw(
                Math.max(1, left - 2),
                1,
                { fg: C.fgBright },
                this.#reading ? undefined : cursor,
              )[0],
            ],
            left,
            C.editorBg,
          ),
        );
      }
      if (right) {
        header.push(span(
          "  " + (this.#topic
            ? this.#topic.comments.length + " comments   ·   " +
              minute(this.#topic.lastActivityAt)
            : this.#number
            ? "Loading…"
            : "Enter opens the selected Topic"),
          { fg: C.blue },
        ));
      }
      rows.push(header);
      this.#top = Math.max(
        0,
        Math.min(
          this.#selected,
          Math.max(this.#top, this.#selected - h + 1),
          this.#list.length - h,
        ),
      );
      if (right && this.#topic && this.#readerWidth !== right) {
        this.#readerWidth = right;
        this.#readerRows = reader(this.#topic, Math.max(1, right - 3));
      }
      this.#scroll = Math.max(
        0,
        Math.min(this.#scroll, this.#readerRows.length - h),
      );
      for (let i = 0; i < h; i++) {
        const row: Row = [];
        if (left) {
          const index = this.#top + i;
          const item = this.#list[index];
          const bg = index === this.#selected ? C.selectionBg : C.editorBg;
          const label = item
            ? (this.#unread(item) ? "● " : "  ") + item.number + " " +
              item.title
            : !i && !this.#pending
            ? "  No results"
            : "";
          append(
            row,
            fit(
              [span(clip(label, left - 1), {
                fg: index === this.#selected ? C.cyan : C.fg,
                bg,
                bold: index === this.#selected,
              })],
              left,
              bg,
            ),
          );
        }
        if (right) {
          row.push(span("│ ", { fg: C.fgDim }));
          if (this.#topic) {
            append(row, this.#readerRows[this.#scroll + i] ?? []);
          }
        }
        rows.push(row);
      }
    }
    while (rows.length < height - 2) rows.push([]);
    rows.length = Math.max(0, height - 2);
    const status = this.#busy
      ? "Waiting for signed receipt…"
      : this.#message || (this.#editor?.confirm
        ? this.#state.drafts[this.#editor.key]?.invocation
          ? "Check previous outcome?  Enter confirms   Esc cancels"
          : this.#editor.command === "mention"
          ? "Add mention?  Enter confirms   Esc edits"
          : "Submit as " + this.#agent + "?  Enter confirms   Esc edits"
        : this.#editor
        ? "Ctrl-S review   Esc keep draft   Ctrl-D discard"
        : this.#reading
        ? "Reader   c comment   e edit   n next unread   / search"
        : "Type to search   Enter open   ← → pages   ● unread");
    rows.push(
      [span(" " + status, { fg: C.yellow })],
      bar(
        "F1 Help   F2 Reply   F3 Search   F5 Zoom   Tab Switch   ^N New   ^G Go   ^C Quit",
      ),
    );
    return paintRows(rows.slice(0, height), width, C.editorBg);
  }
}

/** Restores the terminal on EOF, interruption, errors and normal exit. */
export async function browse(
  session: Session,
  initial?: string,
  agent?: string,
) {
  if (!Deno.stdin.isTerminal() || !Deno.stdout.isTerminal()) {
    throw new Error("Run browse in a terminal.");
  }
  const path = session.board.path + ".personal";
  await Deno.mkdir(dirname(path), { recursive: true, mode: 0o700 });
  using lock = await Deno.open(path + ".lock", {
    create: true,
    write: true,
    mode: 0o600,
  });
  if (!await lock.tryLock(true)) {
    throw new Error("Topics is already open for this board and signer.");
  }
  const state =
    personal.optional().parse(await load(session.board.path + ".personal")) ??
      { read: {}, drafts: {} };
  const encoder = new TextEncoder();
  function output(text: string) {
    const bytes = encoder.encode(text);
    for (let i = 0; i < bytes.length;) {
      i += Deno.stdout.writeSync(bytes.subarray(i));
    }
  }
  let previous: string[] = [];
  let active = true;
  const paint = () => {
    if (!active) return;
    const { columns, rows } = Deno.consoleSize();
    const frame = browser.frame(columns, rows);
    output(frame.filter((line, i) => line !== previous[i]).join(""));
    previous = frame;
  };
  const browser = new Browser(session, state, paint, agent);
  const input = Deno.stdin.readable.getReader();
  const stop = () => {
    input.cancel().catch(() => {});
  };
  Deno.stdin.setRaw(true);
  try {
    Deno.addSignalListener("SIGWINCH", paint);
    Deno.addSignalListener("SIGTERM", stop);
    output(
      term.enterAltScreen + term.hideCursor + CSI + "?2004h" + CSI + "?1000h" +
        CSI + "?1006h",
    );
    browser.start(initial);
    paint();
    let rest: Uint8Array = new Uint8Array();
    for (;;) {
      const { done, value } = await input.read();
      if (done) break;
      const decoded = decodeKeys(
        rest.length ? new Uint8Array([...rest, ...value]) : value,
      );
      rest = decoded.rest;
      for (const key of decoded.keys) {
        if (key.name === "ctrl-c" || key.name === "ctrl-q") return;
        browser.key(key);
      }
      paint();
    }
  } finally {
    active = false;
    Deno.removeSignalListener("SIGWINCH", paint);
    Deno.removeSignalListener("SIGTERM", stop);
    input.releaseLock();
    Deno.stdin.setRaw(false);
    output(
      CSI + "?1006l" + CSI + "?1000l" + CSI + "?2004l" + RESET +
        term.showCursor + term.leaveAltScreen,
    );
    await browser.close();
  }
}
