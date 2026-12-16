/** Session-local room entries, event predictions and publication scheduling. */

import type { Bytes } from "../protocol/binary.ts";
import {
  checkPresenceLimits,
  encodeRoom,
  MAX_PRESENCE_LABEL_BYTES,
  type PresenceEntry,
  type PresenceLimits,
  type PresenceMessage,
  type PresenceRoom,
  type PresentMessage,
} from "../protocol/presence.ts";

/** The client can display its own value before the host assigns a number. */
export type LocalEntry =
  | { readonly own: true; readonly principal: string; readonly value: Bytes }
  | (PresenceEntry & { readonly own: false });

/** A budget failure leaves both the prediction and confirmed value intact. */
export type WriteResult = { ok: true } | {
  ok: false;
  reason: "budget";
  bound: "maxPresenceBytes" | "labelBytes";
  limit: number;
  actual: number;
};

interface Write {
  label: Bytes;
  value: Bytes | undefined;
}

class State {
  readonly room: PresenceRoom;
  readonly subscriptions = new Set<number>();
  readonly remote = new Map<bigint, PresenceEntry>();
  readonly pending = new Map<string, Write>();
  confirmed?: Write;
  dirty = false;
  refused = false;
  last = -Infinity;

  constructor(room: PresenceRoom) {
    this.room = { ...room };
  }

  leave() {
    this.remote.clear();
    this.refused = false;
    this.dirty = false;
  }
}

type Schedule = (callback: (timeMs: number) => void) => void;

/** One store per authenticated principal and session. The host supplies a
 * best-effort sender and the animation frame clock for the rendering surface.
 */
export class PresenceStore {
  readonly #rooms = new Map<string, State>();
  readonly #principal: string;
  readonly #send: (message: PresentMessage) => void;
  readonly #schedule: Schedule;
  #limits: PresenceLimits;
  #scheduled = false;
  #online = true;

  /** Starts with the bounds from the session's welcome. */
  constructor(
    principal: string,
    limits: PresenceLimits,
    send: (message: PresentMessage) => void,
    schedule: Schedule = (callback) => requestAnimationFrame(callback),
  ) {
    this.#principal = principal;
    this.#limits = checkPresenceLimits(limits);
    this.#send = send;
    this.#schedule = schedule;
  }

  /** Replaces the rooms of one subscription after first or a window move. */
  replaceSubscription(
    subId: number,
    rooms: readonly PresenceRoom[],
    onLeave: "retain" | "discard" = "retain",
  ): void {
    if (!this.#online) return;
    const next = new Set(rooms.map((room) => this.#state(room)));
    for (const [key, s] of this.#rooms) {
      if (next.has(s)) {
        if (!s.subscriptions.size) s.dirty = s.confirmed?.value !== undefined;
        s.subscriptions.add(subId);
      } else if (s.subscriptions.delete(subId) && !s.subscriptions.size) {
        s.leave();
        if (
          onLeave === "discard" ||
          (!s.pending.size && s.confirmed?.value === undefined)
        ) {
          this.#rooms.delete(key);
        }
      }
    }
    this.#request();
  }

  /** Applies an encoded write now. An event identifier stages it until settlement. */
  write(
    room: PresenceRoom,
    value: Bytes | undefined,
    label: Bytes,
    event?: string,
  ): WriteResult {
    if (label.length > MAX_PRESENCE_LABEL_BYTES) {
      return {
        ok: false,
        reason: "budget",
        bound: "labelBytes",
        actual: label.length,
        limit: MAX_PRESENCE_LABEL_BYTES,
      };
    }
    const limit = this.#limits.maxPresenceBytes;
    if (value && value.length > limit) {
      return {
        ok: false,
        reason: "budget",
        bound: "maxPresenceBytes",
        limit,
        actual: value.length,
      };
    }
    const s = this.#state(room);
    const write = { value: value?.slice(), label: label.slice() };
    if (event !== undefined) {
      s.pending.set(event, write);
    } else {
      s.pending.clear();
      s.confirmed = write;
      s.dirty = true;
      this.#request();
    }
    return { ok: true };
  }

  /** Cancels a scheduled write while retaining remote entries and membership. */
  suppress(room: PresenceRoom): void {
    const state = this.#rooms.get(encodeRoom(room).toHex());
    if (!state) return;
    state.dirty = false;
    state.confirmed = undefined;
  }

  /** Confirms all writes of an event, superseding older predictions in each room. */
  commit(event: string): void {
    for (const s of this.#rooms.values()) {
      const write = s.pending.get(event);
      if (!write) continue;
      s.confirmed = write;
      for (const id of s.pending.keys()) {
        s.pending.delete(id);
        if (id === event) break;
      }
      s.dirty = true;
    }
    this.#request();
  }

  /** Rolls back only this prediction and reveals the latest surviving write. */
  refuse(event: string): void {
    for (const s of this.#rooms.values()) s.pending.delete(event);
    this.#request();
  }

  /** Returns a snapshot isolated from the caller's mutable buffers. */
  entries(room: PresenceRoom): LocalEntry[] {
    const s = this.#rooms.get(encodeRoom(room).toHex());
    if (!s) return [];
    const entries: LocalEntry[] = [];
    let own = s.confirmed;
    for (const write of s.pending.values()) own = write;
    if (own?.value !== undefined) {
      entries.push({
        own: true,
        principal: this.#principal,
        value: own.value.slice(),
      });
    }
    for (const e of s.remote.values()) {
      entries.push({ ...e, own: false, value: e.value.slice() });
    }
    return entries;
  }

  /** Ignores late messages for rooms outside the current windows. */
  receive(m: PresenceMessage): void {
    const s = this.#rooms.get(encodeRoom(m.room).toHex());
    if (!s?.subscriptions.size) return;
    if (m.status === "refused") {
      s.remote.clear();
      s.refused = true;
    } else if (m.status === "delta") {
      let count = s.remote.size;
      for (const n of m.removed) if (s.remote.has(n)) count--;
      for (const e of m.changed) {
        if (e.value.length > this.#limits.maxPresenceBytes) return;
        if (!s.remote.has(e.number)) count++;
      }
      if (count > this.#limits.maxRoomEntries) return;
      for (const n of m.removed) s.remote.delete(n);
      for (const e of m.changed) {
        s.remote.set(e.number, { ...e, value: e.value.slice() });
      }
      if (s.refused) {
        s.refused = false;
        s.dirty = s.confirmed?.value !== undefined;
        this.#request();
      }
    }
  }

  /** Keeps local writes and predictions until their outcomes are known. */
  disconnect(): void {
    this.#online = false;
    for (const s of this.#rooms.values()) {
      s.leave();
      s.subscriptions.clear();
      s.last = -Infinity;
    }
  }

  /** The next subscription baseline triggers republication under the new limits. */
  reconnect(limits: PresenceLimits): void {
    this.#limits = checkPresenceLimits(limits);
    this.#online = true;
  }

  /** Discards old typed values before the host applies a new plan's defaults. */
  resetRoom(room: PresenceRoom): void {
    const key = encodeRoom(room).toHex();
    const old = this.#rooms.get(key);
    if (!old) return;
    const s = new State(room);
    for (const id of old.subscriptions) s.subscriptions.add(id);
    this.#rooms.set(key, s);
  }

  #state(room: PresenceRoom): State {
    const key = encodeRoom(room).toHex();
    let s = this.#rooms.get(key);
    if (!s) {
      s = new State(room);
      this.#rooms.set(key, s);
    }
    return s;
  }

  #ready(s: State): boolean {
    return s.dirty && !s.refused && s.subscriptions.size > 0 && !s.pending.size;
  }

  #request() {
    if (this.#scheduled || !this.#online) return;
    for (const s of this.#rooms.values()) {
      if (!this.#ready(s)) continue;
      this.#scheduled = true;
      this.#schedule((time) => this.#flush(time));
      return;
    }
  }

  #flush(time: number) {
    this.#scheduled = false;
    if (!this.#online) return;
    for (const s of this.#rooms.values()) {
      if (
        !this.#ready(s) ||
        time - s.last < 1000 / this.#limits.maxPresenceRatePerSec
      ) continue;
      const subId = s.subscriptions.values().next().value;
      const write = s.confirmed;
      s.dirty = false;
      if (
        subId === undefined || !write ||
        (write.value?.length ?? 0) > this.#limits.maxPresenceBytes
      ) continue;
      s.last = time;
      this.#send({
        kind: "present",
        room: { ...s.room },
        subId,
        label: write.label.slice(),
        ...(write.value !== undefined && { value: write.value.slice() }),
      });
    }
    this.#request();
  }
}
