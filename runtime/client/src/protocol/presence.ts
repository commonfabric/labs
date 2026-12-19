/** Unsequenced publications and room deltas on the session transport. */

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  MAX_FRAME_BYTES,
  readEnvelope,
  type Session,
} from "./binary.ts";
import { writeHash } from "./source.ts";

/** Maximum encoded policy label in CRAB. */
export const MAX_PRESENCE_LABEL_BYTES = 65_536;

/** Negotiated as one optional field on welcome. */
export interface PresenceLimits {
  readonly maxPresenceBytes: number;
  readonly maxPresenceRatePerSec: number;
  readonly maxRoomEntries: number;
  readonly maxPrincipalRoomEntries: number;
  readonly presenceFlushIntervalMs: number;
}

/** Checks that a full replacement and all preceding removals fit in one message. */
export function checkPresenceLimits(p: PresenceLimits): PresenceLimits {
  const bounds = [
    p.maxPresenceBytes,
    p.maxPresenceRatePerSec,
    p.maxRoomEntries,
    p.maxPrincipalRoomEntries,
    p.presenceFlushIntervalMs,
  ];
  if (
    bounds.some((n) => !Number.isInteger(n) || n < 1 || n > 0xffff_ffff) ||
    p.maxPresenceBytes > MAX_FRAME_BYTES - 128 - MAX_PRESENCE_LABEL_BYTES ||
    p.maxRoomEntries > 65536 ||
    128 + p.maxRoomEntries * (52 + p.maxPresenceBytes) > MAX_FRAME_BYTES
  ) throw new RangeError("Invalid presence limits");
  return p;
}

/** Space and owner are lowercase hex digests. */
export interface PresenceRoom {
  readonly space: string;
  readonly ownerKind: "instance" | "row";
  readonly owner: string;
  readonly field: number;
  readonly channel: "field" | "caret";
}

/** Omission clears an entry. An empty byte string is a value. */
export interface PresentMessage extends Session {
  readonly kind: "present";
  readonly room: PresenceRoom;
  readonly subId: number;
  readonly label: Bytes;
  readonly value?: Bytes;
}

/** A server-assigned number and acting principal digest valid in this room. */
export interface PresenceEntry {
  readonly number: bigint;
  readonly principal: string;
  readonly value: Bytes;
}

/** A room update has no delivery sequence or event outcome. */
export type PresenceMessage =
  & Session
  & { readonly kind: "presence"; readonly room: PresenceRoom }
  & (
    | {
      readonly status: "delta";
      readonly changed: readonly PresenceEntry[];
      readonly removed: readonly bigint[];
    }
    | { readonly status: "refused" | "notRelayed" }
  );

const present = 37;
const presence = 38;

/** Canonical room bytes also serve as a key across subscriptions. */
export function encodeRoom(room: PresenceRoom): Bytes {
  const w = new FrameWriter("payload");
  writeHash(w, room.space);
  w.u8(["instance", "row"].indexOf(room.ownerKind));
  writeHash(w, room.owner);
  w.u32(room.field);
  w.u8(["field", "caret"].indexOf(room.channel));
  return w.finish();
}

function readRoom(bytes: Bytes): PresenceRoom {
  const r = new FrameReader(bytes, "payload");
  const space = r.bytes(32).toHex();
  const ownerKind = r.bool() ? "row" : "instance";
  const owner = r.bytes(32).toHex();
  const field = r.u32();
  const channel = r.bool() ? "caret" : "field";
  r.end();
  return { space, ownerKind, owner, field, channel };
}

function unique(seen: Set<bigint>, n: bigint) {
  if (!n || seen.has(n)) throw new TypeError("Invalid presence entry number");
  seen.add(n);
  return n;
}

/** Encodes one message including any multiplexed session route. */
export function encodePresence(m: PresentMessage | PresenceMessage): Bytes {
  const frame = new FrameWriter();
  const w = new FrameWriter("payload");
  const fields: [number, Bytes][] = [[1, encodeRoom(m.room)]];
  if (m.kind === "present") {
    if (m.label.length > MAX_PRESENCE_LABEL_BYTES) {
      throw new RangeError("Oversized presence label");
    }
    frame.messageKind(present);
    w.u32(m.subId);
    fields.push([2, w.finish()], [3, m.label]);
    if (m.value !== undefined) fields.push([4, m.value]);
  } else {
    frame.messageKind(presence);
    w.u8(["delta", "refused", "notRelayed"].indexOf(m.status));
    if (m.status === "delta") {
      const seen = new Set<bigint>();
      w.list(m.changed, (e) => {
        w.u64(unique(seen, e.number));
        writeHash(w, e.principal);
        w.blob(e.value);
      });
      w.list(m.removed, (n) => w.u64(unique(seen, n)));
    }
    fields.push([2, w.finish()]);
  }
  return frame.finishMessage(fields, m.session);
}

/** Reads the complete extension list before releasing any entry. */
export function decodePresence(bytes: Bytes): PresentMessage | PresenceMessage {
  const { kind, body } = readEnvelope(bytes);
  if (kind !== present && kind !== presence) {
    throw new TypeError("Expected presence message");
  }
  const fields = new Map<number, Bytes>();
  const route = new FrameReader(body, "payload").endMessage((tag, value) => {
    if (tag < 1 || tag > (kind === present ? 4 : 2)) return;
    if (fields.has(tag)) throw new TypeError("Duplicate presence field");
    fields.set(tag, value);
  });
  const required = (tag: number) => {
    const field = fields.get(tag);
    if (!field) throw new TypeError("Missing presence field");
    return field;
  };
  const room = readRoom(required(1));
  const r = new FrameReader(required(2), "payload");
  if (kind === present) {
    if (required(3).length > MAX_PRESENCE_LABEL_BYTES) {
      throw new RangeError("Oversized presence label");
    }
    const subId = r.u32();
    r.end();
    return {
      ...route,
      kind: "present",
      room,
      subId,
      label: required(3),
      ...(fields.has(4) && { value: required(4) }),
    };
  }
  const status = (["delta", "refused", "notRelayed"] as const)[r.u8()];
  if (!status) throw new TypeError("Invalid presence status");
  if (status !== "delta") {
    r.end();
    return { ...route, kind: "presence", room, status };
  }
  const seen = new Set<bigint>();
  const changed = r.list(() => ({
    number: unique(seen, r.u64()),
    principal: r.bytes(32).toHex(),
    value: r.blob(),
  }));
  const removed = r.list(() => unique(seen, r.u64()));
  r.end();
  return { ...route, kind: "presence", room, status, changed, removed };
}
