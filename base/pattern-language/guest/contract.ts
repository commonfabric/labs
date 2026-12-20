/** Shared authoring types and structured clone messages for CLIENT-98. */

import type { BlobRef, Principal } from "../src/authoring.ts";

/** Pattern-side profile fields. Only the host handles the principal. */
export interface Profile {
  /** Subject of this record. */
  principal: Principal;

  /** Human-readable name, which several members can share. */
  displayName: string;
}

/** Optional bindings declared by a guest component (LANG-133). */
export interface GuestContract {
  /** Values and windowed rows. */
  inputs?: object;

  /** Event payloads by binding name. */
  verbs?: object;

  /** Published values by room. */
  presence?: object;

  /** Extra viewer fields. An empty record requests identity alone. */
  self?: object;

  /** Extra profile fields per member. */
  participants?: object;
}

/** Browser features a guest node can request. */
export type GuestGrant = "pointer-lock" | "gamepad" | "autoplay";

/** Frame-local identity for a person or profile. */
export type GuestPrincipalHandle = string & {
  readonly __principal: unique symbol;
};

/** Frame-local identity for a row. */
export type GuestRowHandle = string & { readonly __row: unique symbol };

/** Metadata and frame-local lookup key for a delivered blob. */
export type GuestBlob = { type: string; size: number; blob: string };

/** The guest representation of an authored value, including nested identities. */
export type GuestValue<T> = T extends Principal ? GuestPrincipalHandle
  : T extends BlobRef ? GuestBlob
  : T extends Uint8Array ? Uint8Array
  : T extends readonly (infer V)[] ? readonly GuestValue<V>[]
  : T extends object ? { readonly [K in keyof T]: GuestValue<T[K]> }
  : T;

/** Unreadable and unbound profile fields have no value. */
export type GuestProfile<Extra = object> = {
  readonly id: GuestPrincipalHandle;
  readonly displayName?: string;
} & Partial<GuestValue<Extra>>;

/** One principal on the member list. */
export type GuestParticipant<Extra = object> = GuestProfile<Extra> & {
  readonly role: "owner" | "writer" | "reader" | "sender";
};

/** One session's publication, with the viewer's identity subject to opt-in. */
export type GuestEntry<T = unknown> = {
  number: number;
  principal?: GuestPrincipalHandle;
  own: boolean;
  value: T;
};

/** Final response to one numbered verb call. */
export type GuestOutcome =
  | { kind: "committed"; result?: unknown; rows?: readonly GuestRowHandle[] }
  | { kind: "refused"; class: string; reason: string }
  | { kind: "fault" | "busy" | "closed" };

/** File listed by the guest's bundle, relative to the assets directory. */
export type GuestAsset = { path: string; type: string; size: number };

/** Contents returned by an asset request. */
export type GuestBytes = { bytes: Uint8Array<ArrayBuffer>; type: string };

/** Deployment limits advertised at initialization. */
export type GuestBounds = {
  eventsPerSecond: number;
  queuedEvents: number;
  presencePerSecond: number;
  presenceBytes: number;
  window: number;
};

/** Style tokens inherited from the enclosing view. */
export type GuestTheme = Record<string, string>;

/** Start position and requested length of one collection. */
export type GuestWindowRequest = { cursor: number; count: number };

/** A row's identity lives outside its fields so an authored id stays intact. */
export type GuestRow = { id: GuestRowHandle; fields: Record<string, unknown> };

/** The delivered part of a collection. */
export type GuestWindow = { rows: GuestRow[]; more: boolean };

/** Edits apply in order, with indices relative to the preceding edit. */
export type GuestPatch =
  | { kind: "add"; index: number; row: GuestRow }
  | { kind: "remove"; id: GuestRowHandle }
  | { kind: "move"; id: GuestRowHandle; index: number }
  | { kind: "change"; id: GuestRowHandle; fields: Record<string, unknown> };

/** VIEW-79 reason delivered in place of a missing value. */
export type GuestUnavailable =
  | "pending"
  | "syncing"
  | "refused"
  | "error"
  | "obsolete";

/** One consistent projection. Omitted update members retain their values. */
export type GuestState = {
  inputs: Record<string, unknown>;
  rows: Record<string, GuestRow>;
  collections: Record<string, GuestWindow>;
  unavailable: Record<string, GuestUnavailable>;
  presence: Record<string, GuestEntry[]>;
  self?: GuestProfile;
  participants?: GuestParticipant[];
  theme: GuestTheme;
};

/** Incremental projection. A supplied unavailable map replaces the old map. */
export type GuestUpdate = Partial<GuestState> & {
  patches?: Record<string, { edits: GuestPatch[]; more: boolean }>;
};

/** The only messages carried on a version 1 port. */
export type GuestBridgeMessage =
  | { kind: "hello"; version: 1; windows?: Record<string, GuestWindowRequest> }
  | ({
    kind: "init";
    verbs: string[];
    assets: GuestAsset[];
    bounds: GuestBounds;
  } & GuestState)
  | ({ kind: "update" } & GuestUpdate)
  | { kind: "call"; call: number; name: string; args: unknown }
  | { kind: "outcome"; call: number; outcome: GuestOutcome }
  | { kind: "present"; name: string; value?: unknown }
  | ({ kind: "window"; name: string } & GuestWindowRequest)
  | { kind: "asset"; request: number; asset: string | GuestBlob }
  | { kind: "asset"; request: number; file?: GuestBytes };
