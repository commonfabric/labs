/** Carries a verified editor's version stream and its independent presence room. */

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  type Session,
} from "./binary.ts";

/** The server resolves these coordinates against the session's verified view. */
export interface EditorAddress {
  /** Mount lifetime. */
  readonly subId: number;

  /** View containing the editor. */
  readonly view: number;

  /** The editor's value property. */
  readonly hole: number;
}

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
export type EditorDelivery =
  & Session
  & EditorAddress
  & { readonly seq: bigint }
  & (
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
    | { readonly kind: "editorClosed" }
    | {
      readonly kind: "presence";
      readonly admitted: boolean;
      readonly peers: readonly Peer[];
    }
  );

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
  w.u8(33);
  writeAddress(w, edit);
  w.u64(edit.base);
  writeChanges(w, edit.changes);
  return w.finish();
}

/** Reads a versioned edit event's argument. */
export function decodeTextEdit(bytes: Bytes): TextEdit {
  const r = new FrameReader(bytes, "payload");
  if (r.u8() !== 33) throw new TypeError("Invalid text event");
  const event = { ...address(r), base: r.u64(), changes: readChanges(r) };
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
export function writeEditor(w: FrameWriter, m: EditorRequest | EditorDelivery) {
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
  w.messageKind(m.kind === "presence" ? 36 : 34);
  if (m.seq === 0n) throw new RangeError("Invalid editor sequence");
  w.u64(m.seq);
  writeAddress(w, m);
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
    case "editorClosed":
      w.u8(2);
      break;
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
  tag: 34 | 35 | 36,
): EditorRequest | EditorDelivery {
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
  const target = { seq, ...address(r) };
  if (tag === 36) {
    const admitted = r.bool();
    const peers = r.list(() => ({
      member: r.u64(),
      principal: r.bytes(32).toHex(),
      ...presence(r),
    }));
    if (!admitted && peers.length) throw new TypeError("Unadmitted presence");
    return { kind: "presence", ...target, admitted, peers };
  }
  switch (r.u8()) {
    case 0:
      return { kind: "snapshot", ...target, version: r.u64(), text: r.text() };
    case 1:
      return {
        kind: "edit",
        ...target,
        version: r.u64(),
        ...(r.bool() ? { clientEventId: r.identifier() } : {}),
        changes: readChanges(r),
      };
    case 2:
      return { kind: "editorClosed", ...target };
    default:
      throw new TypeError("Invalid editor delivery");
  }
}
