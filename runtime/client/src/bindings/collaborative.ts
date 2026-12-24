/** Owns the local document, unconfirmed changes and volatile sibling positions. */

import type {
  EditorAddress,
  EditorDelivery,
  EditorRequest,
  Peer,
  Replacement,
  TextEdit,
} from "../protocol/collaborative.ts";
import { didFromDigest } from "@commonfabric/identity/peer";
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

/** Actions on the two independent host paths used by an editor. */
export interface EditorHost {
  /** Shared DATA-82 mapping in the browser worker. */
  readonly core: CoreBridge;

  /** Includes asynchronous selection painting in view settlement. */
  trackPaint?(paint: Promise<void>): void;

  /** Sends a transient control message. */
  send(message: EditorRequest): boolean;

  /** Queues a durable edit and returns its event identifier. */
  submit(edit: TextEdit): string;
}

/** Takes the values that the template gives to an editor's element. */
type Properties = Pick<CollaborativeEditor, "property">;

const mounted = new WeakMap<DomElement, Properties>();

/** Routes component properties to a mounted editor, if any. */
export function editorProperty(element: DomElement, property: string) {
  const editor = mounted.get(element);
  if (editor) return (value: unknown) => editor.property(property, value);
}

/**
 * Shows the text of an instance inside the page, if the page has it, and does
 * not let a person change it. An editor's address names a view and a hole of
 * the page's subscription, but no instance. The server would look for them in
 * the page's own plan, and could store the change in a field of the page.
 */
export function embeddedEditor(element: HTMLElement) {
  const { input, note, paint, dispose } = surface(element);
  note.textContent =
    "This text cannot be edited here. If it has a page of its own, open that page to edit it.";
  let marks: readonly Highlight[] = [];
  mounted.set(element, {
    property(key, value) {
      const text = typeof value === "string" ? value : "";
      switch (key) {
        case "value":
          input.value = text;
          paint(marks, []);
          break;
        case "highlights":
          marks = highlights(value);
          paint(marks, []);
          break;
        case "title":
          element.title = text;
          break;
        case "placeholder":
          input.placeholder = text;
          break;
        case "disabled":
          input.disabled = value === true;
          break;
      }
    },
  });
  return () => {
    mounted.delete(element);
    dispose();
  };
}

/** A component-local editor with at most one unconfirmed invocation. */
export class CollaborativeEditor {
  readonly #element: HTMLElement;
  readonly #address: EditorAddress;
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
  #composition?: PromiseWithResolvers<void>;
  #selectionPending = false;
  #selected = false;
  #lastSelection?: string;
  #mappedSelection?: string;
  readonly #focusSelection = () => {
    if (this.#element.ownerDocument.activeElement === this.#element) {
      this.#selection();
    }
  };
  readonly #warn = (event: BeforeUnloadEvent) => event.preventDefault();
  #name = "";
  #lastPresence?: string;

  /** Constructs an instance for one verified editor hole. */
  constructor(element: HTMLElement, address: EditorAddress, host: EditorHost) {
    this.#address = address;
    this.#host = host;
    this.#element = element;
    this.#surface = surface(element);
    mounted.set(element, this);
    const { input } = this.#surface;
    input.addEventListener("compositionstart", () => {
      this.#composition ??= Promise.withResolvers<void>();
    });
    input.addEventListener("compositionend", () => {
      this.#composition?.resolve();
      this.#composition = undefined;
      this.#input();
    });
    input.addEventListener("input", () => this.#input());
    input.addEventListener("select", this.#focusSelection);
    // In a shadow tree Chrome fires selectionchange on the owner document.
    element.ownerDocument.addEventListener(
      "selectionchange",
      this.#focusSelection,
    );
    input.addEventListener("focus", () => this.#publish());
    this.connect();
  }

  /** Matches only this editor and its subscription lifetime. */
  matches(address: EditorAddress) {
    return this.#address.subId === address.subId &&
      this.#address.view === address.view &&
      this.#address.hole === address.hole;
  }

  /** Supplies the document-independent component properties. */
  property(key: string, value: unknown) {
    const { input } = this.#surface;
    switch (key) {
      case "profiles":
        this.#profiles = profileNames(value);
        this.#draw();
        break;
      case "highlights":
        this.#marks = highlights(value);
        this.#draw();
        break;
      case "title":
        this.#name = typeof value === "string" ? value.slice(0, 128) : "";
        this.#element.title = this.#name;
        this.#publish();
        break;
      case "placeholder":
        input.placeholder = typeof value === "string" ? value : "";
        break;
      case "disabled":
        input.disabled = value === true;
        break;
      case "readonly":
        this.#element.toggleAttribute("readonly", value === true);
        input.readOnly = !this.#confirmed || value === true;
        break;
    }
  }

  /** Reestablishes the edit stream before any pending invocation is replayed. */
  connect() {
    if (this.#closed) return;
    const target = { kind: "editor", ...this.#address } as const;
    this.#host.send(
      this.#confirmed
        ? {
          ...target,
          action: "resume",
          base: this.#confirmed.version,
          clientEventId: this.#sent?.id,
        }
        : { ...target, action: "snapshot" },
    );
    this.#room({ ...target, action: "join" });
  }

  /** Removes all ephemeral records without disturbing pending edits. */
  disconnect() {
    this.#peers = [];
    this.#admitted = false;
    this.#lastPresence = undefined;
    // Clear synchronously even when highlight mapping needs a worker reply.
    this.#surface.paint([], []);
    this.#draw();
  }

  /** Drops both document and presence on loss of field access. */
  close() {
    this.#closed = true;
    this.#composition?.resolve();
    this.#confirmed = undefined;
    this.#sent = undefined;
    this.#waiting = [];
    this.#guardBuffer();
    this.#marks = [];
    this.#surface.input.readOnly = true;
    this.#surface.input.value = this.#display = "";
    delete this.#element.dataset.version;
    delete this.#element.dataset.pending;
    this.disconnect();
  }

  /** Forgets the session record when the template is retired. */
  dispose() {
    if (!this.#closed) {
      this.#room({ kind: "editor", ...this.#address, action: "leave" });
    }
    this.close();
    this.#element.ownerDocument.removeEventListener(
      "selectionchange",
      this.#focusSelection,
    );
    mounted.delete(this.#element);
    this.#surface.dispose();
  }

  /** Receives a complete caret room from the negotiated relay. */
  carets(sub: number, peers: readonly Peer[]) {
    if (this.#address.subId === sub) {
      this.presence({
        kind: "presence",
        seq: 0n,
        ...this.#address,
        admitted: true,
        peers,
      });
    }
  }

  /** Applies membership changes immediately, including during composition. */
  presence(message: Extract<EditorDelivery, { kind: "presence" }>) {
    if (this.#closed) return;
    if (!message.admitted) return this.disconnect();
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

  /** Processes the ordered host stream separately from ordinary render batches. */
  async receive(
    message: Extract<EditorDelivery, { kind: "snapshot" | "edit" }>,
  ) {
    if (this.#closed) return;
    if (this.#composition) await this.#composition.promise;
    if (this.#closed) return;
    if (message.kind === "snapshot") {
      if (this.#sent || this.#waiting.length) this.#report();
      this.#selected = false;
      this.#lastSelection = undefined;
      this.#mappedSelection = undefined;
      this.#selectionPending = false;
      this.#confirmed = { version: message.version, text: message.text };
      this.#surface.input.value = this.#display = message.text;
      this.#surface.input.readOnly = this.#element.hasAttribute("readonly");
      this.#surface.input.setSelectionRange(0, 0);
      this.#surface.input.setAttribute(
        "aria-label",
        this.#element.getAttribute("aria-label") ?? "Document",
      );
    } else {
      const current = this.#confirmed;
      if (!current || message.version !== current.version + 1n) {
        this.#host.send({
          kind: "editor",
          ...this.#address,
          action: "snapshot",
        });
        return;
      }
      const text = apply(current.text, message.changes);
      // Ordinary view holes can follow the edit by one worker paint. Keep
      // their current positions and the latest sibling positions in step.
      const peers = this.#peers;
      const known = peers.filter((p) =>
        p.version === current.version && p.to <= current.text.length
      );
      const mapped = await this.#project(current, known, [message.changes]);
      if (this.#closed) return;
      if (this.#sent && message.clientEventId === this.#sent.id) {
        this.#sent = undefined;
      } else {
        await this.#rebase(current, message.changes);
        if (this.#closed) return;
      }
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
  }

  /** Requests an authoritative replacement on a terminal refusal. */
  settle(outcome: EventOutcome) {
    if (
      outcome.clientEventId !== this.#sent?.id || outcome.kind === "busy" ||
      outcome.kind === "committed"
    ) return;
    this.#report();
    this.#host.send({ kind: "editor", ...this.#address, action: "snapshot" });
  }

  /** Retains a visible refusal report when current changes cannot be recovered. */
  #report() {
    this.#surface.alert.textContent =
      "Your unconfirmed edits could not be applied. The editor is loading the saved text.";
    this.#sent = undefined;
    this.#waiting = [];
    this.#guardBuffer();
    this.#surface.input.readOnly = true;
  }

  /** Captures the entire completed composition as a single replacement. */
  #input() {
    const { input } = this.#surface;
    if (
      !this.#confirmed || this.#composition || input.readOnly ||
      input.value === this.#display
    ) return;
    const change = splice(this.#display, input.value, input.selectionEnd);
    this.#waiting = batch(this.#waiting, change);
    this.#display = input.value;
    this.#advance();
  }

  /** Submits at most one batch against the last confirmed field version. */
  #advance() {
    const { version } = this.#confirmed!;
    if (!this.#sent && this.#waiting.length) {
      const changes = this.#waiting;
      this.#waiting = [];
      this.#sent = {
        changes,
        id: this.#host.submit({ ...this.#address, base: version, changes }),
      };
    }
    this.#guardBuffer();
    this.#element.dataset.version = String(version);
    this.#element.dataset.pending = String(!!this.#sent);
    this.#draw();
    this.#publish();
  }

  /** The retry journal can save only submitted events. Warn before losing
   * more recent input that still needs its predecessor's confirmed version. */
  #guardBuffer() {
    const page = this.#element.ownerDocument.defaultView;
    if (this.#waiting.length) {
      page?.addEventListener("beforeunload", this.#warn);
    } else page?.removeEventListener("beforeunload", this.#warn);
  }

  /** Carries the committed edit across both local batches in the core. */
  async #rebase(current: DocumentVersion, changes: readonly Replacement[]) {
    const { input } = this.#surface;
    // The worker can yield to more native input. Only install a result on
    // the document and selection for which its offsets were computed.
    while (!this.#closed) {
      if (this.#composition) await this.#composition.promise;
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
      if (this.#closed) return;
      if (
        sent !== this.#sent || waiting !== this.#waiting || this.#composition ||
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
      return;
    }
  }

  /** Emits selection metadata, keeping ordinary caret motion ephemeral. */
  #selection() {
    if (this.#composition || !this.#confirmed) return;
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
      !this.#confirmed || this.#sent || this.#composition || !this.#admitted
    ) return;
    const { selectionStart: from, selectionEnd: to } = this.#surface.input;
    const { version } = this.#confirmed;
    const key = [version, from, to, this.#name].join("/");
    if (key === this.#lastPresence) return;
    this.#lastPresence = key;
    this.#room({
      kind: "editor",
      action: "publish",
      ...this.#address,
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
    this.disconnect();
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
    if (!current) return this.#surface.paint([], []);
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
