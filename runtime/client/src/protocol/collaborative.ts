/** Carries a verified editor's version stream and its independent presence room. */

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  type Session,
} from "./binary.ts";

/** The feature of a server that reads the `at` of an address. */
export const editorOccurrence = "editor-occurrence";

/** The server resolves these coordinates in a plan that it has verified. */
export interface EditorAddress {
  /** Mount lifetime. */
  readonly subId: number;

  /** View containing the editor. */
  readonly view: number;

  /** The editor's value property. */
  readonly hole: number;

  /**
   * What the view and the hole belong to. An address without it names an editor
   * of the instance that the subscription shows.
   */
  readonly at?: EditorOccurrence;
}

/** Which of the editors with one number in a page an address means. */
export interface EditorOccurrence {
  readonly space: string;

  /** The page's own instance, or one that the page shows. */
  readonly instance: string;

  /**
   * The nested patterns of the instance that contain the editor, from the
   * outside.
   */
  readonly path: readonly PatternStep[];

  /** The plan that has the view. */
  readonly planHash: string;

  /** The template that has the hole. */
  readonly template: number;

  /** The row that the template shows. */
  readonly row?: string;

  /** The client's number for one mounted element. */
  readonly mount: number;
}

/** The place of a nested pattern: a slot of a template that shows a row. */
export interface PatternStep {
  readonly template: number;
  readonly row: string;
  readonly slot: number;
}

/** Why an editor gets no text and no changes. */
export type EditorEnd =
  /** The text is not there, or the person may not read it. */
  | "withheld"
  /** The session has `maxEditors` open editors in this space. */
  | "limit"
  /** The page does not have this editor any more. */
  | "changed"
  | "unsupported"
  /** The server cannot open the text now. */
  | "unavailable"
  /** A reason that this client does not know. */
  | "unknown";

/** The most editors that a session can have open in one space. */
export const maxEditors = 1024;

/** The protocol list limit also applies to the groups in a delivery. */
const maxGroups = 65_536;

/** The most nested patterns around an editor that an address can have. */
export const maxPath = 32;

/** A half-open replacement in UTF-16 code units. */
export interface Replacement {
  /** First replaced unit. */
  readonly from: number;

  /** Exclusive end of the replaced range. */
  readonly to: number;

  /** Replacement units, including unpaired surrogates. */
  readonly insert: string;
}

/** A durable edit submitted through the ordinary event queue. */
export interface TextEdit extends EditorAddress {
  /** Last confirmed field version. */
  readonly base: bigint;

  /** Disjoint replacements in the same document. */
  readonly changes: readonly Replacement[];
}

/** A session's latest ephemeral position. */
export interface Presence {
  /** Confirmed document on which the range is based. */
  readonly version: bigint;

  /** First selected offset. */
  readonly from: number;

  /** Exclusive selection end, equal to the start for a caret. */
  readonly to: number;

  /** Display label supplied by the viewer. */
  readonly name: string;
}

/** A position with its server-stamped identity. */
export interface Peer extends Presence {
  /** Opaque room member identifier. */
  readonly member: bigint;

  /** Authenticated principal digest. */
  readonly principal: string;
}

/** Control traffic addressed to the host, independent of durable edits. */
export type EditorRequest =
  & Session
  & EditorAddress
  & {
    readonly kind: "editor";
  }
  & (
    | { readonly action: "join" | "leave" | "snapshot" }
    | {
      readonly action: "resume";
      readonly base: bigint;
      readonly clientEventId?: string;
    }
    | ({ readonly action: "publish" } & Presence)
  );

/** Text version advances and complete replacements of the sibling list. */
export type EditorUpdate =
  | {
    readonly kind: "snapshot";
    readonly version: bigint;
    readonly text: string;
  }
  | {
    readonly kind: "edit";
    readonly version: bigint;
    readonly clientEventId?: string;
    readonly changes: readonly Replacement[];
  }
  | { readonly kind: "editorClosed"; readonly reason: EditorEnd }
  | {
    readonly kind: "presence";
    readonly admitted: boolean;
    readonly peers: readonly Peer[];
  };

/** An update of one editor whose address has no `at`. */
export type EditorDelivery =
  & Session
  & Omit<EditorAddress, "at">
  & { readonly seq: bigint }
  & EditorUpdate;

/** Everything that the server has for the editors whose addresses have `at`. */
export interface EditorDeliveries extends Session {
  readonly kind: "editors";
  readonly seq: bigint;

  /** The updates of an editor are in their order. */
  readonly updates: readonly {
    readonly update: EditorUpdate;
    readonly editors: readonly Required<EditorAddress>[];
  }[];
}

/** Reserved handler number for authenticated edits. */
export const textHandler = 0xffff_fffe;

function address(r: FrameReader): EditorAddress {
  return { subId: r.u32(), view: r.u32(), hole: r.u32() };
}

function writeAddress(w: FrameWriter, a: EditorAddress) {
  w.u32(a.subId);
  w.u32(a.view);
  w.u32(a.hole);
}

function readOccurrence(r: FrameReader): EditorOccurrence {
  const id = () => r.bytes(32).toHex();
  return {
    space: id(),
    instance: id(),
    path: r.list(
      () => ({ template: r.u32(), row: id(), slot: r.u32() }),
      maxPath,
    ),
    planHash: id(),
    template: r.u32(),
    ...(r.bool() && { row: id() }),
    mount: r.u32(),
  };
}

function writeId(w: FrameWriter, value: string) {
  if (!/^[0-9a-f]{64}$/.test(value)) {
    throw new TypeError("Invalid editor address");
  }
  w.bytes(Uint8Array.fromHex(value));
}

/** Editors and presses use the same path through applied patterns. */
export function writePatternPath(w: FrameWriter, path: readonly PatternStep[]) {
  if (path.length > maxPath) throw new RangeError("Too many patterns");
  w.list(path, (step) => {
    w.u32(step.template);
    writeId(w, step.row);
    w.u32(step.slot);
  });
}

function writeOccurrence(w: FrameWriter, at: EditorOccurrence) {
  writeId(w, at.space);
  writeId(w, at.instance);
  writePatternPath(w, at.path);
  writeId(w, at.planHash);
  w.u32(at.template);
  w.bool(at.row !== undefined);
  if (at.row !== undefined) writeId(w, at.row);
  w.u32(at.mount);
}

/** An editor without `at` receives only the first. */
const reasons: readonly EditorEnd[] = [
  "withheld",
  "limit",
  "changed",
  "unsupported",
  "unavailable",
];

const occurrenceTag = 1;

/** The tagged fields of an editor message. */
export function editorFields(
  { at }: EditorAddress,
): [number, Bytes][] {
  if (!at) return [];
  const w = new FrameWriter("payload");
  writeOccurrence(w, at);
  return [[occurrenceTag, w.finish()]];
}

/** Adds a tagged field of an editor message to its address. */
export function editorField(
  tag: number,
  bytes: Bytes,
): Pick<EditorAddress, "at"> {
  if (tag !== occurrenceTag) return {};
  const r = new FrameReader(bytes, "payload");
  const at = readOccurrence(r);
  r.end();
  return { at };
}

/** Reads the ordered edit format shared with the browser mapping ABI. */
export function readChanges(r: FrameReader): Replacement[] {
  let last = 0;
  return r.list(() => {
    const from = r.u32(), to = r.u32();
    if (from < last || to < from) {
      throw new TypeError("Overlapping text changes");
    }
    last = to;
    return { from, to, insert: r.text() };
  });
}

/** Writes an edit in the common wire and mapping format. */
export function writeChanges(w: FrameWriter, changes: readonly Replacement[]) {
  let last = 0;
  w.list(changes, ({ from, to, insert }) => {
    if (from < last || to < from) {
      throw new TypeError("Overlapping text changes");
    }
    last = to;
    w.u32(from);
    w.u32(to);
    w.text(insert);
  });
}

/** Encodes the argument of a versioned edit event. */
export function encodeTextEdit(edit: TextEdit): Bytes {
  const w = new FrameWriter("payload");
  if (!edit.changes.length) throw new TypeError("Empty text event");
  w.u8(edit.at ? 39 : 33);
  writeAddress(w, edit);
  if (edit.at) writeOccurrence(w, edit.at);
  w.u64(edit.base);
  writeChanges(w, edit.changes);
  return w.finish();
}

/** Reads a versioned edit event's argument. */
export function decodeTextEdit(bytes: Bytes): TextEdit {
  const r = new FrameReader(bytes, "payload");
  const kind = r.u8();
  if (kind !== 33 && kind !== 39) throw new TypeError("Invalid text event");
  const event = {
    ...address(r),
    ...(kind === 39 && { at: readOccurrence(r) }),
    base: r.u64(),
    changes: readChanges(r),
  };
  r.end();
  if (!event.changes.length) throw new TypeError("Empty text event");
  return event;
}

function presence(r: FrameReader): Presence {
  const version = r.u64(), from = r.u32(), to = r.u32();
  if (from > to) throw new TypeError("Invalid presence range");
  const name = r.text();
  if (name.length > 128) throw new TypeError("Invalid presence label");
  return { version, from, to, name };
}

function writePresence(w: FrameWriter, p: Presence) {
  if (p.from > p.to) throw new TypeError("Invalid presence range");
  if (p.name.length > 128) throw new TypeError("Invalid presence label");
  w.u64(p.version);
  w.u32(p.from);
  w.u32(p.to);
  w.text(p.name);
}

const actions = ["join", "publish", "leave", "snapshot", "resume"] as const;

/** Writes a host message, leaving its extension list to the session codec. */
export function writeEditor(
  w: FrameWriter,
  m: EditorRequest | EditorDelivery | EditorDeliveries,
) {
  if (m.kind === "editor") {
    w.messageKind(35);
    writeAddress(w, m);
    w.u8(actions.indexOf(m.action));
    if (m.action === "publish") writePresence(w, m);
    if (m.action === "resume") {
      w.u64(m.base);
      w.bool(m.clientEventId !== undefined);
      if (m.clientEventId !== undefined) w.identifier(m.clientEventId);
    }
    return;
  }
  w.messageKind(m.kind === "editors" ? 45 : updateKind(m));
  if (m.seq === 0n) throw new RangeError("Invalid editor sequence");
  w.u64(m.seq);
  if (m.kind !== "editors") {
    writeAddress(w, m);
    // Without `at`, the message does not say why an editor is closed.
    writeUpdate(
      w,
      m.kind === "editorClosed" ? { kind: m.kind, reason: "withheld" } : m,
    );
    return;
  }
  if (m.updates.length > maxGroups) {
    throw new RangeError("Too many editor groups");
  }
  const groups = new FrameWriter("payload");
  for (const { update, editors } of m.updates) {
    if (!editors.length || editors.length > maxEditors) {
      throw new RangeError("Invalid editor group size");
    }
    groups.u8(updateKind(update));
    writeUpdate(groups, update);
    groups.list(editors, (editor) => {
      writeAddress(groups, editor);
      writeOccurrence(groups, editor.at);
    });
  }
  w.blob(groups.finish());
}

function updateKind(update: EditorUpdate): 34 | 36 {
  return update.kind === "presence" ? 36 : 34;
}

function writeUpdate(w: FrameWriter, m: EditorUpdate) {
  switch (m.kind) {
    case "snapshot":
      w.u8(0);
      w.u64(m.version);
      w.text(m.text);
      break;
    case "edit":
      w.u8(1);
      w.u64(m.version);
      w.bool(m.clientEventId !== undefined);
      if (m.clientEventId !== undefined) w.identifier(m.clientEventId);
      writeChanges(w, m.changes);
      break;
    case "editorClosed": {
      const reason = reasons.indexOf(m.reason);
      if (reason < 0) throw new TypeError("Invalid editor reason");
      w.u8(reason ? 3 : 2);
      if (reason) w.u8(reason);
      break;
    }
    case "presence":
      if (!m.admitted && m.peers.length) {
        throw new TypeError("Unadmitted presence");
      }
      w.bool(m.admitted);
      w.list(m.peers, (peer) => {
        w.u64(peer.member);
        if (!/^[0-9a-f]{64}$/.test(peer.principal)) {
          throw new TypeError("Invalid principal");
        }
        w.bytes(Uint8Array.fromHex(peer.principal));
        writePresence(w, peer);
      });
  }
}

/** Reads a bounded editor message body, preserving the outer session sequence. */
export function readEditor(
  r: FrameReader,
  tag: 34 | 35 | 36 | 45,
): EditorRequest | EditorDelivery | EditorDeliveries {
  if (tag === 35) {
    const target = address(r);
    const action = actions[r.u8()];
    if (!action) throw new TypeError("Invalid editor action");
    if (action === "resume") {
      return {
        kind: "editor",
        ...target,
        action,
        base: r.u64(),
        ...(r.bool() ? { clientEventId: r.identifier() } : {}),
      };
    }
    return action === "publish"
      ? { kind: "editor", ...target, action, ...presence(r) }
      : { kind: "editor", ...target, action };
  }
  const seq = r.u64();
  if (!seq) throw new TypeError("Invalid editor sequence");
  if (tag !== 45) return { seq, ...address(r), ...readUpdate(r, tag) };
  const groups = new FrameReader(r.blob(), "payload");
  const updates = [];
  while (!groups.done) {
    if (updates.length === maxGroups) {
      throw new RangeError("Too many editor groups");
    }
    const update = readUpdate(groups, groups.u8());
    const editors = groups.list(
      () => ({ ...address(groups), at: readOccurrence(groups) }),
      maxEditors,
    );
    if (!editors.length) throw new TypeError("Empty editor group");
    updates.push({ update, editors });
  }
  return { kind: "editors", seq, updates };
}

function readUpdate(r: FrameReader, tag: number): EditorUpdate {
  if (tag === 36) {
    const admitted = r.bool();
    const peers = r.list(() => ({
      member: r.u64(),
      principal: r.bytes(32).toHex(),
      ...presence(r),
    }));
    if (!admitted && peers.length) throw new TypeError("Unadmitted presence");
    return { kind: "presence", admitted, peers };
  }
  if (tag !== 34) throw new TypeError("Invalid editor delivery");
  switch (r.u8()) {
    case 0:
      return { kind: "snapshot", version: r.u64(), text: r.text() };
    case 1:
      return {
        kind: "edit",
        version: r.u64(),
        ...(r.bool() ? { clientEventId: r.identifier() } : {}),
        changes: readChanges(r),
      };
    case 2:
      return { kind: "editorClosed", reason: "withheld" };
    case 3: {
      const reason = r.u8();
      if (!reason) throw new TypeError("Invalid editor close reason");
      return { kind: "editorClosed", reason: reasons[reason] ?? "unknown" };
    }
    default:
      throw new TypeError("Invalid editor delivery");
  }
}
