/** Owns the local document, unconfirmed changes and volatile sibling positions. */

import {
  type EditorAddress,
  type EditorEnd,
  type EditorRequest,
  type EditorUpdate,
  maxEditors,
  type Peer,
  type Replacement,
  type TextEdit,
} from "../protocol/collaborative.ts";
import { didFromDigest } from "@commonfabric/identity/peer";
import { MAX_TEXT_UNITS } from "../protocol/binary.ts";
import type { EventOutcome } from "../protocol/messages.ts";
import type { DomElement } from "../render/mod.ts";
import type { CoreBridge } from "../worker/mod.ts";

import { apply, batch, mapEdit, splice } from "./edit.ts";
import {
  type Highlight,
  highlights,
  profileNames,
  surface,
} from "./surface.ts";

/** One confirmed document in a field's version stream. */
interface DocumentVersion {
  /** Version after the last committed edit. */
  readonly version: bigint;

  /** Value before any unconfirmed changes. */
  readonly text: string;
}

/** An invocation awaiting its own committed edit. */
interface InFlight {
  /** Retry identity assigned before the first send. */
  readonly id: string;

  /** Its current replacements after crossing any subsequent deliveries. */
  readonly changes: readonly Replacement[];
}

/** A change of the text that the server sent. */
type TextUpdate = Extract<EditorUpdate, { kind: "snapshot" | "edit" }>;

/** Something that an editor takes in the order in which it arrived. */
type Arrival =
  | TextUpdate
  | EventOutcome
  | { readonly kind: "highlights"; readonly marks: readonly Highlight[] };

/** How many changes of the text can wait for a composition. */
const maxArrivals = 256;

const isText = (item: Arrival): item is TextUpdate =>
  item.kind === "snapshot" || item.kind === "edit";

/** Returns how much text a change holds, in UTF-16 code units. */
function units(item: TextUpdate): number {
  if (item.kind === "snapshot") return item.text.length;
  return item.changes.reduce((sum, { insert }) => sum + insert.length, 0);
}

/** What a person typed into an editor that the server has not confirmed. */
export interface UnsavedText {
  /** The last confirmed version, and the length of its text. */
  readonly version: bigint;
  readonly length: number;

  /** The edit whose answer has not arrived. */
  readonly sent?: InFlight;

  /** What was typed after `sent`, relative to the text with that edit. */
  readonly waiting: readonly Replacement[];

  /** Identifies the event of `waiting`, so that two pages store it once. */
  readonly next: string;
}

/** Actions on the two independent host paths used by an editor. */
export interface EditorHost {
  /** Shared DATA-82 mapping in the browser worker. */
  readonly core: CoreBridge;

  /** Includes asynchronous selection painting in view settlement. */
  trackPaint?(paint: Promise<void>): void;

  /** Sends a transient control message. */
  send(message: EditorRequest): boolean;

  /** Queues a durable edit as the event `id`. */
  submit(edit: TextEdit, id: string): void;

  /**
   * Called when nothing that a person typed waits any more. Without `saved`,
   * the editor has reported text that was not saved.
   */
  settled?(saved: boolean): void;

  /** Stops retrying an edit whose text is now in a report. */
  reported?(id: string): void;

  /**
   * Whether the page goes now and the next one sends what was typed. The
   * editor then does not ask the person to stay.
   */
  handsOver?(): boolean;

  /** Shows a notice of unsaved text after the page has removed its editor. */
  unsaved?(notice: HTMLElement): void;
}

/** Names an event that can be sent again. */
const eventId = () => crypto.getRandomValues(new Uint8Array(32)).toHex();

/** Takes the values that the template gives to an editor's element. */
type Properties = Pick<CollaborativeEditor, "property">;

const mounted = new WeakMap<DomElement, Properties>();

/** Routes component properties to a mounted editor, if any. */
export function editorProperty(element: DomElement, property: string) {
  const editor = mounted.get(element);
  if (editor) return (value: unknown) => editor.property(property, value);
}

/** What a person reads next to a text that has no stream. */
const ends: Record<EditorEnd, string> = {
  withheld: "This text is not shown to you, or it does not exist any more.",
  limit:
    `You have ${maxEditors} texts open for editing, which is the most. This text cannot be edited, and it does not show later changes.`,
  changed: "This page has changed. Reload it to edit this text.",
  unsupported:
    "Editing this text here does not work yet. If the text has a page of its own, open that page to edit it.",
  unavailable:
    "The server cannot open this text now. Reload the page to try again.",
  unknown: "This text cannot be edited here.",
};

/** Returns what a person typed and `lost` says about it, so it can be copied. */
function unsaved(document: Document, text: string, lost: string) {
  const notice = document.createElement("div");
  if (!text) {
    notice.textContent = `Your last changes ${lost}.`;
    return notice;
  }
  const typed = document.createElement("p");
  typed.style.cssText =
    "max-height:12rem;overflow:auto;white-space:pre-wrap;overflow-wrap:anywhere";
  typed.textContent = text;
  notice.append(`This text ${lost}:`, typed);
  return notice;
}

/**
 * A component-local editor with at most one unconfirmed invocation. It shows
 * the text that the template passes, read-only, until the host connects it.
 */
export class CollaborativeEditor {
  readonly #element: HTMLElement;
  #address?: EditorAddress;
  readonly #host: EditorHost;
  readonly #surface: ReturnType<typeof surface>;
  #confirmed?: DocumentVersion;
  #display = "";
  #sent?: InFlight;
  #waiting: readonly Replacement[] = [];
  #peers: readonly Peer[] = [];
  #profiles?: Map<string, string>;
  #admitted = false;
  #marks: readonly Highlight[] = [];
  #paint = 0;
  #closed = false;
  #offline = false;
  /** Called when nothing that a person typed waits for the server any more. */
  #released?: () => void;
  /** The event of the next edit, once a kept text has named it. */
  #next?: string;
  /** The text that the template passes. */
  #value = "";

  /** The last report of unsaved text, which outlives the editor. */
  #notice?: HTMLElement;

  #composing = false;

  /** What has arrived and is not applied yet, the oldest first. */
  #arrivals: Arrival[] = [];

  /** Whether the editor needs the saved text and has not received it yet. */
  #requested = false;

  #applying?: Promise<void>;
  #selectionPending = false;
  #selected = false;
  #lastSelection?: string;
  #mappedSelection?: string;
  readonly #focusSelection = () => {
    if (this.#element.ownerDocument.activeElement === this.#element) {
      this.#selection();
    }
  };
  readonly #warn = (event: BeforeUnloadEvent) => {
    if (!this.#host.handsOver?.()) event.preventDefault();
  };
  #name = "";
  #lastPresence?: string;

  /** Constructs an instance for the value of one editor in a template. */
  constructor(element: HTMLElement, host: EditorHost) {
    this.#host = host;
    this.#element = element;
    this.#surface = surface(element);
    mounted.set(element, this);
    const { input } = this.#surface;
    input.addEventListener("compositionstart", () => {
      this.#composing = true;
    });
    input.addEventListener("compositionend", () => this.#endComposition());
    // Not every input method ends its composition when the field loses focus.
    input.addEventListener("blur", () => this.#endComposition());
    input.addEventListener("input", () => this.#input());
    input.addEventListener("select", this.#focusSelection);
    // In a shadow tree Chrome fires selectionchange on the owner document.
    element.ownerDocument.addEventListener(
      "selectionchange",
      this.#focusSelection,
    );
    input.addEventListener("focus", () => this.#publish());
  }

  /** Matches only this editor and its subscription lifetime. */
  matches(address: EditorAddress) {
    const own = this.#address;
    return own?.subId === address.subId && own.view === address.view &&
      own.hole === address.hole && own.at?.mount === address.at?.mount;
  }

  /** Supplies the document-independent component properties. */
  property(key: string, value: unknown) {
    const { input } = this.#surface;
    switch (key) {
      case "value":
        // The stream replaces this text once it is open.
        this.#value = typeof value === "string" ? value : "";
        if (!this.#confirmed) this.#show(this.#value);
        break;
      case "profiles":
        this.#profiles = profileNames(value);
        this.#draw();
        break;
      case "highlights": {
        const marks = highlights(value);
        // The ranges belong to the text after the edits that still wait.
        if (!this.#arrivals.length) this.#mark(marks);
        else {
          // Later ranges for the same text replace the earlier ones.
          if (this.#arrivals.at(-1)?.kind === "highlights") {
            this.#arrivals.pop();
          }
          this.#arrivals.push({ kind: "highlights", marks });
        }
        break;
      }
      case "title":
        this.#name = typeof value === "string" ? value.slice(0, 128) : "";
        this.#element.title = this.#name;
        this.#publish();
        break;
      case "placeholder":
        input.placeholder = typeof value === "string" ? value : "";
        break;
      case "disabled":
        // A browser can disable a field without a `blur`.
        if (value === true) this.#endComposition();
        input.disabled = value === true;
        break;
      case "readonly":
        if (value === true) this.#endComposition();
        this.#element.toggleAttribute("readonly", value === true);
        input.readOnly = !this.#confirmed || value === true;
        break;
    }
  }

  /**
   * Opens the edit stream, or opens it again before any pending edit is
   * replayed.
   */
  connect(address: EditorAddress) {
    if (this.#closed) return;
    this.#offline = false;
    this.#guardBuffer();
    this.#address = address;
    const target = { kind: "editor", ...address } as const;
    // Edits that still wait have arrived, so the server need not repeat them.
    const latest = this.#arrivals.findLast(isText) ?? this.#confirmed;
    this.#host.send(
      latest && !this.#requested
        ? {
          ...target,
          action: "resume",
          base: latest.version,
          clientEventId: this.#sent?.id,
        }
        : { ...target, action: "snapshot" },
    );
    // An editor that nobody sees has no caret to show to others.
    if (!this.#released) this.#room({ ...target, action: "join" });
  }

  /** Keeps pending edits for the next connection. */
  disconnect() {
    this.#offline = true;
    this.#guardBuffer();
    this.#leaveRoom();
  }

  /** Removes all ephemeral records without disturbing pending edits. */
  #leaveRoom() {
    this.#peers = [];
    this.#admitted = false;
    this.#lastPresence = undefined;
    // Clear synchronously even when highlight mapping needs a worker reply.
    this.#surface.paint([], []);
    this.#draw();
  }

  /**
   * Drops both document and presence and says why. The editor then shows the
   * template's text. At the limit it keeps the text that the server has sent.
   */
  close(reason: EditorEnd) {
    const kept = reason === "limit" ? this.#received()?.text : undefined;
    this.#end(kept ?? this.#value, ends[reason]);
  }

  /** Returns the saved text with every change that has arrived. */
  #received(): DocumentVersion | undefined {
    let latest = this.#confirmed;
    for (const item of this.#arrivals.filter(isText)) {
      const { version } = item;
      if (item.kind === "snapshot") latest = { version, text: item.text };
      else if (latest && version === latest.version + 1n) {
        latest = { version, text: apply(latest.text, item.changes) };
      }
    }
    return latest;
  }

  #end(text: string, reason: string) {
    if (this.#closed) return;
    this.#composing = false;
    this.#collect();
    this.#report();
    this.#closed = true;
    this.#arrivals = [];
    this.#confirmed = undefined;
    this.#surface.input.readOnly = true;
    this.#surface.note.textContent = reason;
    this.#show(text);
    this.#label();
    delete this.#element.dataset.version;
    delete this.#element.dataset.pending;
    this.#leaveRoom();
    this.#released?.();
  }

  /**
   * Forgets the session record when the template is retired. With `released`,
   * the record stays until the server has confirmed what the person typed.
   */
  dispose(released?: () => void) {
    this.#element.ownerDocument.removeEventListener(
      "selectionchange",
      this.#focusSelection,
    );
    if (this.#composing) this.#endComposition();
    mounted.delete(this.#element);
    this.#surface.dispose();
    if (this.#notice) this.#host.unsaved?.(this.#notice);
    this.#released = released;
    if (!released || !this.#sent && !this.#waiting.length) this.#leave();
  }

  /** Whether anything that a person typed waits for the server. */
  get waits(): boolean {
    return !!(this.#sent || this.#waiting.length || this.#composing);
  }

  /** Returns what a later page has to send, or nothing if all is saved. */
  unsaved(): UnsavedText | undefined {
    if (this.#composing) this.#endComposition();
    const confirmed = this.#confirmed;
    if (!confirmed || !this.waits) return;
    return {
      version: confirmed.version,
      length: confirmed.text.length,
      sent: this.#sent,
      waiting: this.#waiting,
      next: this.#next ??= eventId(),
    };
  }

  /**
   * Sends what a person typed into an editor that no page shows any more, and
   * calls `released` when the server has confirmed it.
   */
  finish(typed: UnsavedText, address: EditorAddress, released: () => void) {
    const { version, sent } = typed;
    this.#restoreText(typed);
    this.dispose(released);
    this.connect(address);
    if (sent) {
      const { id, changes } = sent;
      this.#host.submit({ ...address, base: version, changes }, id);
    } else this.#advance();
  }

  /** Reports typed text that belongs to another history of the space. */
  lose(typed: UnsavedText, released: () => void) {
    this.#restoreText(typed);
    this.dispose(released);
    this.#report();
    this.#leave();
  }

  #restoreText({ version, length, sent, waiting, next }: UnsavedText) {
    // Only the positions count, because nobody sees this editor.
    const text = " ".repeat(length);
    this.#confirmed = { version, text };
    this.#sent = sent;
    this.#waiting = waiting;
    this.#next = next;
    this.#display = apply(apply(text, sent?.changes ?? []), waiting);
  }

  /** Ends the editor of a host that closes, with all that it still holds. */
  drop() {
    this.#leave();
  }

  /** Ends the record of an editor that nobody sees. */
  #leave() {
    const released = this.#released;
    this.#released = undefined;
    if (!this.#closed && this.#address) {
      this.#room({ kind: "editor", ...this.#address, action: "leave" });
    }
    this.#sent = undefined;
    this.#waiting = [];
    this.#guardBuffer();
    this.#end("", "");
    released?.();
  }

  /** Shows text that no stream keeps current. */
  #show(text: string) {
    this.#surface.input.value = this.#display = text;
    this.#draw();
  }

  #label() {
    this.#surface.input.setAttribute(
      "aria-label",
      this.#element.getAttribute("aria-label") ?? "Document",
    );
  }

  /** What the person typed that the server has not confirmed. */
  #typed(confirmed: DocumentVersion): string {
    let marks = "0".repeat(confirmed.text.length);
    for (const changes of [this.#sent?.changes ?? [], this.#waiting]) {
      marks = apply(
        marks,
        changes.map((c) => ({ ...c, insert: "1".repeat(c.insert.length) })),
      );
    }
    // The display runs ahead while a change of another person is applied.
    if (marks.length !== this.#display.length) return this.#display;
    return Array.from(
      marks.matchAll(/1+/g),
      ({ 0: run, index }) => this.#display.slice(index, index + run.length),
    ).join("\n");
  }

  /** Receives a complete caret room from the negotiated relay. */
  carets(peers: readonly Peer[]) {
    if (!this.#address) return;
    this.presence({ kind: "presence", admitted: true, peers });
  }

  /** Applies membership changes immediately, including during composition. */
  presence(message: Extract<EditorUpdate, { kind: "presence" }>) {
    if (this.#closed) return;
    if (!message.admitted) return this.#leaveRoom();
    this.#admitted = true;
    const current = this.#confirmed;
    const prior = new Map(this.#peers.map((p) => [p.member, p]));
    this.#peers = message.peers.flatMap((peer) => {
      if (!current || peer.version >= current.version) return [peer];
      const mapped = prior.get(peer.member);
      return mapped?.version === current.version &&
          mapped.principal === peer.principal
        ? [mapped]
        : [];
    });
    this.#draw();
    this.#publish();
  }

  /**
   * Takes a change from the ordered host stream. While a person composes text,
   * the change waits and the returned promise does not, so that the host goes
   * on with the rest of the page.
   */
  async receive(message: TextUpdate) {
    if (this.#closed) return;
    this.#arrivals.push(message);
    // A composition that somebody leaves open must not collect without limit.
    const texts = this.#arrivals.filter(isText);
    if (
      this.#composing &&
      (texts.length > maxArrivals ||
        texts.reduce((sum, item) => sum + units(item), 0) > MAX_TEXT_UNITS)
    ) this.#endComposition();
    await this.#apply();
  }

  /** Applies what has arrived, until the person composes text. */
  #apply(): Promise<void> {
    if (this.#composing || !this.#arrivals.length) return Promise.resolve();
    return this.#applying ??= this.#applyArrivals();
  }

  async #applyArrivals() {
    try {
      let next: Arrival | undefined;
      while (!this.#composing && (next = this.#arrivals[0])) {
        // The arrival stays the first one while it is applied, so that
        // everything after it waits for its turn.
        if (await this.#take(next) && this.#arrivals[0] === next) {
          this.#arrivals.shift();
        }
      }
    } finally {
      this.#applying = undefined;
    }
  }

  /** Returns whether an arrival is done with. A composition can prevent it. */
  async #take(item: Arrival): Promise<boolean> {
    switch (item.kind) {
      case "snapshot":
      case "edit":
        return await this.#change(item);
      case "highlights":
        this.#mark(item.marks);
        return true;
      default:
        this.#refuse(item);
        return true;
    }
  }

  /**
   * Reports the composed text and then applies what has waited for it. If the
   * input method goes on after this, its text counts like that of a keyboard.
   */
  #endComposition() {
    this.#composing = false;
    this.#input();
    const applied = this.#apply();
    this.#host.trackPaint?.(applied);
  }

  #mark(marks: readonly Highlight[]) {
    this.#marks = marks;
    this.#draw();
  }

  /** Applies a change to the text, or nothing of it during a composition. */
  async #change(message: TextUpdate): Promise<boolean> {
    if (message.kind === "snapshot") {
      // The server sends the text after a refusal and again when it is asked.
      // The person may have typed since the first one. A restored server
      // can send an earlier version when the editor resumes.
      if (!this.#requested && message.version === this.#confirmed?.version) {
        return true;
      }
      this.#requested = false;
      this.#report();
      this.#selected = false;
      this.#lastSelection = undefined;
      this.#mappedSelection = undefined;
      this.#selectionPending = false;
      this.#confirmed = { version: message.version, text: message.text };
      this.#surface.input.value = this.#display = message.text;
      this.#surface.input.readOnly = this.#element.hasAttribute("readonly");
      this.#surface.input.setSelectionRange(0, 0);
      this.#label();
    } else {
      // The text that comes contains this edit. The editor may still show a
      // refused one, for which these offsets are wrong.
      if (this.#requested) return true;
      const current = this.#confirmed;
      if (!current || message.version !== current.version + 1n) {
        this.#request();
        return true;
      }
      const text = apply(current.text, message.changes);
      // Ordinary view holes can follow the edit by one worker paint. Keep
      // their current positions and the latest sibling positions in step.
      const peers = this.#peers;
      const known = peers.filter((p) =>
        p.version === current.version && p.to <= current.text.length
      );
      const mapped = await this.#project(current, known, [message.changes]);
      if (this.#closed) return true;
      if (this.#sent && message.clientEventId === this.#sent.id) {
        this.#sent = undefined;
      } else if (!await this.#rebase(current, message.changes)) return false;
      this.#marks = mapped.marks;
      if (peers === this.#peers) {
        this.#peers = [
          ...peers.filter((p) => p.version >= message.version),
          ...mapped.peers.map((p) => ({ ...p, version: message.version })),
        ];
      }
      this.#confirmed = { version: message.version, text };
    }
    this.#advance();
    if (this.#selectionPending && !this.#sent) {
      this.#mappedSelection = undefined;
      this.#selection();
    }
    return true;
  }

  /** Requests an authoritative replacement on a refusal or an unknown answer. */
  settle(outcome: EventOutcome) {
    if (outcome.clientEventId !== this.#sent?.id || outcome.kind === "busy") {
      return;
    }
    if (outcome.kind === "committed") {
      // The stream, which confirms the text to others, can have ended with the
      // page of an editor that nobody sees.
      if (this.#released && !this.#waiting.length) this.#leave();
      return;
    }
    if (this.#composing || this.#arrivals.length) this.#arrivals.push(outcome);
    else this.#refuse(outcome);
  }

  #refuse(outcome: EventOutcome) {
    if (outcome.clientEventId !== this.#sent?.id) return;
    this.#report(outcome.kind === "unknown" ? undefined : "refused");
    if (this.#released) this.#leave();
    else this.#request();
  }

  /** Asks for the saved text, and again after a lost connection. */
  #request() {
    this.#requested = true;
    this.#host.send({ kind: "editor", ...this.#address!, action: "snapshot" });
  }

  /**
   * Retains a visible copy of changes that cannot be recovered. The server may
   * have stored an edit whose answer has not arrived or is unknown.
   */
  #report(answer?: "refused") {
    const current = this.#confirmed;
    if (!current || !this.#sent && !this.#waiting.length) return;
    const notice = unsaved(
      this.#element.ownerDocument,
      this.#typed(current),
      this.#sent && !answer ? "may not have been saved" : "was not saved",
    );
    if (this.#released) this.#host.unsaved?.(notice);
    else this.#surface.alert.replaceChildren(this.#notice = notice);
    if (this.#sent) this.#host.reported?.(this.#sent.id);
    this.#sent = undefined;
    this.#next = undefined;
    this.#waiting = [];
    this.#guardBuffer(false);
    this.#surface.input.readOnly = true;
  }

  /** Submits what the person entered. */
  #input() {
    if (this.#collect()) this.#advance();
    else if (!this.#composing) this.#guardBuffer();
  }

  /** Captures the entire completed composition as a single replacement. */
  #collect(): boolean {
    const { input } = this.#surface;
    if (
      !this.#confirmed || this.#composing || input.readOnly ||
      input.value === this.#display
    ) return false;
    const change = splice(this.#display, input.value, input.selectionEnd);
    this.#waiting = batch(this.#waiting, change);
    this.#display = input.value;
    return true;
  }

  /** Submits at most one batch against the last confirmed field version. */
  #advance() {
    const { version } = this.#confirmed!;
    if (!this.#sent && this.#waiting.length) {
      const changes = this.#waiting;
      this.#waiting = [];
      const id = this.#next ?? eventId();
      this.#next = undefined;
      this.#sent = { changes, id };
      this.#host.submit({ ...this.#address!, base: version, changes }, id);
    }
    if (this.#released && !this.#sent) return this.#leave();
    this.#guardBuffer();
    this.#element.dataset.version = String(version);
    this.#element.dataset.pending = String(!!this.#sent);
    this.#draw();
    this.#publish();
  }

  /**
   * Asks a person who leaves the page to stay while it holds text that it has
   * not sent: input after an edit whose answer has not arrived, and that edit
   * too while there is no connection.
   */
  #guardBuffer(saved = true) {
    const page = this.#element.ownerDocument.defaultView;
    if (this.#waiting.length || this.#sent && this.#offline) {
      page?.addEventListener("beforeunload", this.#warn);
    } else page?.removeEventListener("beforeunload", this.#warn);
    if (!this.#sent && !this.#waiting.length) this.#host.settled?.(saved);
  }

  /**
   * Carries the committed edit across both local batches in the core. Returns
   * `false` if a composition or the end of the editor prevents it.
   */
  async #rebase(current: DocumentVersion, changes: readonly Replacement[]) {
    const { input } = this.#surface;
    // The worker can yield to more native input. Only install a result on
    // the document and selection for which its offsets were computed.
    while (!this.#closed && !this.#composing) {
      const sent = this.#sent, waiting = this.#waiting;
      const from = input.selectionStart, to = input.selectionEnd;
      const direction = input.selectionDirection;
      const first = await mapEdit(
        this.#host.core,
        current.text.length,
        changes,
        sent?.changes ?? [],
        waiting.length ? [] : [from, to],
      );
      const next = waiting.length
        ? await mapEdit(
          this.#host.core,
          apply(current.text, sent?.changes ?? []).length,
          first.remote,
          waiting,
          [from, to],
        )
        : first;
      if (this.#closed) break;
      if (
        sent !== this.#sent || waiting !== this.#waiting || this.#composing ||
        from !== input.selectionStart || to !== input.selectionEnd
      ) continue;
      if (sent) this.#sent = { ...sent, changes: first.local };
      if (waiting.length) this.#waiting = next.local;
      this.#display = apply(this.#display, next.remote);
      if (input.value !== this.#display) {
        const scroll = input.scrollTop;
        input.value = this.#display;
        // A programmatic selection move publishes fresh presence, while
        // the handler retains the original version for anchor creation.
        this.#mappedSelection = next.offsets.join("/");
        input.setSelectionRange(next.offsets[0]!, next.offsets[1]!, direction);
        input.scrollTop = scroll;
      }
      return true;
    }
    return false;
  }

  /** Emits selection metadata, keeping ordinary caret motion ephemeral. */
  #selection() {
    if (this.#composing || !this.#confirmed) return;
    this.#publish();
    const { selectionStart: from, selectionEnd: to } = this.#surface.input;
    if (this.#mappedSelection === [from, to].join("/")) return;
    this.#mappedSelection = undefined;
    if (!this.#selected && from === to) return;
    this.#selected = from !== to;
    const hasUnconfirmedBefore = this.#selected &&
      [this.#sent?.changes, this.#waiting].some(
        (set) => set?.some((c) => c.from < to),
      );
    const key = [this.#confirmed.version, from, to, hasUnconfirmedBefore].join(
      "/",
    );
    if (key === this.#lastSelection) return;
    this.#lastSelection = key;
    this.#selectionPending = hasUnconfirmedBefore;
    const detail = {
      from,
      to,
      version: Number(this.#confirmed.version),
      hasUnconfirmedBefore,
    };
    this.#element.dispatchEvent(
      new CustomEvent("cf-selection-change", { detail }),
    );
    this.#element.dispatchEvent(new CustomEvent("cf-change", { detail }));
  }

  /** Publishes only offsets valid for the indicated confirmed version. */
  #publish() {
    if (
      !this.#confirmed || this.#sent || this.#composing || !this.#admitted ||
      this.#released
    ) return;
    const { selectionStart: from, selectionEnd: to } = this.#surface.input;
    const { version } = this.#confirmed;
    const key = [version, from, to, this.#name].join("/");
    if (key === this.#lastPresence) return;
    this.#lastPresence = key;
    this.#room({
      kind: "editor",
      action: "publish",
      ...this.#address!,
      version,
      from,
      to,
      name: this.#name,
    });
  }

  /** Presence traffic never interrupts a durable edit or a render batch. */
  #room(message: EditorRequest) {
    try {
      if (this.#host.send(message)) return;
    } catch {
      // Losing the room is independent of the version stream.
    }
    this.#leaveRoom();
  }

  /** Projects authoritative ranges over local or committed edits in the core. */
  async #project(
    current: DocumentVersion,
    peers: readonly Peer[],
    sets: readonly (readonly Replacement[])[],
  ) {
    const marks = this.#marks.filter((m) => m.to <= current.text.length);
    let offsets = [...marks, ...peers].flatMap((item) => [item.from, item.to]);
    let length = current.text.length;
    if (offsets.length) {
      for (const changes of sets) {
        if (!changes.length) continue;
        offsets = (await mapEdit(this.#host.core, length, changes, [], offsets))
          .offsets;
        for (const c of changes) length += c.insert.length - (c.to - c.from);
      }
    }
    let i = 0;
    const project = <T extends Highlight | Peer>(item: T) => ({
      ...item,
      from: offsets[i++]!,
      to: offsets[i++]!,
    });
    return { marks: marks.map(project), peers: peers.map(project) };
  }

  /** Discards stale paint results when native input advances before a worker reply. */
  #draw() {
    const stamp = ++this.#paint;
    const current = this.#confirmed;
    if (!current) {
      const { length } = this.#display;
      return this.#surface.paint(
        this.#marks.filter((m) => m.to <= length),
        [],
      );
    }
    const peers = this.#peers.filter((p) =>
      p.version === current.version && p.to <= current.text.length
    ).map((peer) =>
      this.#profiles
        ? {
          ...peer,
          name: this.#profiles.get(
            didFromDigest(Uint8Array.fromHex(peer.principal)),
          ) ?? "",
        }
        : peer
    );
    if (!this.#sent || !this.#marks.length && !peers.length) {
      return this.#surface.paint(
        this.#marks.filter((m) => m.to <= current.text.length),
        peers,
      );
    }
    const draw = async () => {
      const mapped = await this.#project(current, peers, [
        this.#sent!.changes,
        this.#waiting,
      ]);
      if (stamp === this.#paint) {
        this.#surface.paint(mapped.marks, mapped.peers);
      }
    };
    const paint = draw().catch(() => {
      if (stamp === this.#paint) this.#surface.paint([], []);
    });
    this.#host.trackPaint?.(paint);
  }
}
