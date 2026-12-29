/** Mirrors the core's committed room image on one authenticated transport. */

import type { RoomSnapshot } from "../host/core-codec.ts";
import { type Bytes, FrameReader, FrameWriter } from "../protocol/binary.ts";
import type { EditorRequest, Peer } from "../protocol/collaborative.ts";
import {
  decodePresence,
  encodePresence,
  encodeRoom,
} from "../protocol/presence.ts";
import type { Welcome } from "../protocol/session.ts";
import { PresenceStore } from "./mod.ts";

function equal(a: Bytes | undefined, b: Bytes | undefined) {
  return a === b ||
    !!a && !!b && a.length === b.length && a.every((v, i) => v === b[i]);
}

/**
 * The caret room of a page with one shared text. The editors of a page with
 * more than one use the text stream's own rooms, because a room does not name
 * the editors of its text.
 */
function caretRoom(
  rooms: ReadonlyMap<string, RoomSnapshot>,
): RoomSnapshot | undefined {
  const carets = Array.from(rooms.values()).filter((m) =>
    m.room.channel === "caret"
  );
  return carets.length === 1 ? carets[0] : undefined;
}

/** Keeps publication and incoming snapshots outside the event transcript. */
export class PresenceBridge {
  readonly #enabled: boolean;
  readonly #store: PresenceStore;
  readonly #rooms = new Map<number, Map<string, RoomSnapshot>>();
  readonly #deliver: (bytes: Bytes) => void;
  readonly #carets: (sub: number, peers: Peer[]) => void;

  constructor(
    welcome: Welcome,
    send: (bytes: Bytes) => boolean,
    deliver: (bytes: Bytes) => void,
    carets: (sub: number, peers: Peer[]) => void,
    schedule?: (callback: (time: number) => void) => void,
  ) {
    this.#enabled = welcome.offers?.includes("presence") === true;
    this.#deliver = deliver;
    this.#carets = carets;
    this.#store = new PresenceStore(
      welcome.principal,
      welcome.limits.presence!,
      (message) => {
        try {
          // The authenticated channel adds its own session route and
          // rejects frames that already carry a nonzero route.
          send(encodePresence(message));
        } catch { /* A publication has no retry or outcome. */ }
      },
      schedule,
    );
  }

  /** Reconciles all subscriptions. The core supplies fresh local state on reentry. */
  update(publications: readonly RoomSnapshot[]) {
    if (!this.#enabled) return;
    const groups = new Map<number, Map<string, RoomSnapshot>>();
    for (const m of publications) {
      const rooms = groups.get(m.subId) ?? new Map<string, RoomSnapshot>();
      rooms.set(encodeRoom(m.room).toHex(), m);
      groups.set(m.subId, rooms);
    }
    for (const id of this.#rooms.keys()) {
      if (!groups.has(id)) this.remove(id);
    }
    for (const [id, next] of groups) {
      const prior = this.#rooms.get(id);
      this.#rooms.set(id, next);
      this.#store.replaceSubscription(
        id,
        Array.from(next.values(), (m) => m.room),
        "discard",
      );
      for (const [key, m] of next) {
        if (!("label" in m)) {
          this.#store.suppress(m.room);
          continue;
        }
        if (m.room.channel === "caret") continue;
        const before = prior?.get(key);
        if (
          !before && !m.value ||
          before && "label" in before && equal(before.value, m.value) &&
            equal(before.label, m.label)
        ) continue;
        this.#store.write(m.room, m.value, m.label);
      }
    }
  }

  /** Releases all rooms of an unmounted view. */
  remove(id: number) {
    this.#rooms.delete(id);
    this.#store.replaceSubscription(id, [], "discard");
  }

  /** Clears remote images without disturbing the core's local overlay. */
  disconnect() {
    this.#store.disconnect();
    for (const [id, rooms] of this.#rooms) {
      for (const m of rooms.values()) this.#snapshot(id, m);
    }
    this.#rooms.clear();
  }

  /** Intercepts only caret traffic. Text edits keep their durable route. */
  editor(message: EditorRequest): boolean {
    if (
      !this.#enabled || message.action === "snapshot" ||
      message.action === "resume"
    ) {
      return false;
    }
    const rooms = this.#rooms.get(message.subId);
    if (!rooms) return false;
    const m = caretRoom(rooms);
    if (!m) return false;
    if (message.action === "join") this.#snapshot(message.subId, m);
    if (!("label" in m)) return true;
    if (message.action === "leave") {
      this.#store.write(m.room, undefined, m.label);
    }
    if (message.action === "publish") {
      const w = new FrameWriter("payload");
      w.u64(message.version);
      w.u32(message.from);
      w.u32(message.to);
      this.#store.write(m.room, w.finish(), m.label);
    }
    return true;
  }

  /** Applies a coalesced delta only to current subscriptions. */
  receive(bytes: Bytes) {
    try {
      const message = decodePresence(bytes);
      if (message.kind !== "presence") return;
      this.#store.receive(message);
      const key = encodeRoom(message.room).toHex();
      for (const [id, rooms] of this.#rooms) {
        const room = rooms.get(key);
        if (room) this.#snapshot(id, room);
      }
    } catch {
      /* Discard an invalid transient image independently of frames. */
    }
  }

  #snapshot(id: number, m: RoomSnapshot) {
    const entries = this.#store.entries(m.room).filter((e) => !e.own);
    if (m.room.channel === "caret") {
      const rooms = this.#rooms.get(id);
      if (!rooms || !caretRoom(rooms)) return;
      const peers: Peer[] = [];
      for (const e of entries) {
        if (e.value.length !== 16) continue;
        const r = new FrameReader(e.value, "payload");
        const version = r.u64(), from = r.u32(), to = r.u32();
        if (from <= to) {
          peers.push({
            member: e.number,
            principal: e.principal,
            version,
            from,
            to,
            name: "",
          });
        }
      }
      this.#carets(id, peers);
      return;
    }
    const w = new FrameWriter();
    w.messageKind(0x46);
    w.u32(id);
    w.u32(m.room.field);
    w.list(entries, (e) => {
      w.u64(e.number);
      w.bytes(Uint8Array.fromHex(e.principal));
      w.blob(e.value);
    });
    this.#deliver(w.finishMessage());
  }
}
