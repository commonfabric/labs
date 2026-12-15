/** Projects one session position through the guest's declared bindings. */

import { deepEqual } from "@commonfabric/js-values/deep-equal";
import {
  type GuestParticipant,
  type GuestState,
  type GuestTheme,
  type GuestUnavailable,
  type GuestUpdate,
  guestWindowPatch,
  type GuestWindowRequest,
} from "@commonfabric/pattern-language/guest";

import type { createGuestHandles, GuestFields, GuestType } from "./values.ts";

/** Runtime bindings decoded from a PLAN-104 node. */
export type GuestBindings = {
  version: number;
  inputs?: Record<
    string,
    GuestType | { row: GuestFields } | { collection: GuestFields }
  >;
  verbs?: Record<string, { args: GuestType; result?: GuestType }>;
  presence?: Record<string, GuestType>;
  self?: GuestFields;
  participants?: GuestFields;
};

/** A readable session observation with its kernel label. */
export type Labeled<L, T = unknown> = { value: T; label: L };

/** Absent fields are unreadable or unbound. */
type Fields<L> = Record<string, Labeled<L>>;

/** A visible row and its independently readable fields. */
export type HostRow<L> = { id: string; label: L; fields: Fields<L> };

/** Bound profile fields keyed by the record's principal. */
type HostProfile<L> = { principal: string; fields: Fields<L>; label: L };

/** A consistent view from the client, with only requested rows materialized. */
export type GuestSnapshot<L> = {
  inputs?: Record<
    string,
    Labeled<L> | { unavailable: GuestUnavailable; label: L }
  >;
  rows?: Record<string, HostRow<L>>;
  collections?: Record<string, { rows: HostRow<L>[]; more: boolean; label: L }>;
  presence?: Record<
    string,
    Labeled<L, {
      number: number;
      principal: string;
      own: boolean;
      value: unknown;
      label: L;
    }[]>
  >;
  self?: HostProfile<L>;
  members?: Labeled<
    L,
    ({ principal: string; role: GuestParticipant["role"] } | {
      everyone: true;
    })[]
  >;
  profiles?: HostProfile<L>[];
  theme: GuestTheme;
};

/** The windows a snapshot must satisfy together. */
export type GuestWindows = Readonly<Record<string, GuestWindowRequest>>;

/** Returns nothing until each requested input and room has resolved. */
export function projectGuest<L>(
  bindings: GuestBindings,
  source: GuestSnapshot<L>,
  viewer: string,
  handles: ReturnType<typeof createGuestHandles>,
  windows: GuestWindows,
  join: (label: L) => void,
): GuestState | undefined {
  const state: GuestState = {
    inputs: Object.create(null),
    rows: Object.create(null),
    collections: Object.create(null),
    unavailable: Object.create(null),
    presence: Object.create(null),
    theme: { ...source.theme },
  };

  /** Filters fields before projecting any nested identity or joining its label. */
  function fields(types: GuestFields, values?: Fields<L>) {
    return Object.fromEntries(
      Object.entries(types).map(([name, type]) => {
        const field = values && Object.hasOwn(values, name)
          ? values[name]
          : undefined;
        if (!field) return [name, undefined];
        join(field.label);
        return [name, handles.project(type, field.value)];
      }),
    );
  }

  function row(types: GuestFields, value: HostRow<L>) {
    join(value.label);
    return { id: handles.row(value.id), fields: fields(types, value.fields) };
  }

  for (const [name, type] of Object.entries(bindings.inputs ?? {})) {
    const input = source.inputs?.[name];
    if (input && "unavailable" in input) {
      join(input.label);
      state.unavailable[name] = input.unavailable;
    } else if (typeof type === "object" && "collection" in type) {
      const page = source.collections?.[name];
      if (!page) return;
      join(page.label);
      const count = windows[name].count;
      state.collections[name] = {
        rows: page.rows.slice(0, count).map((item) =>
          row(type.collection, item)
        ),
        more: page.more || page.rows.length > count,
      };
    } else if (typeof type === "object" && "row" in type) {
      const value = source.rows?.[name];
      if (!value) return;
      state.rows[name] = row(type.row, value);
    } else {
      if (!input) return;
      join(input.label);
      state.inputs[name] = handles.project(type, input.value);
    }
  }

  for (const [name, type] of Object.entries(bindings.presence ?? {})) {
    const room = source.presence?.[name];
    if (!room) return;
    join(room.label);
    state.presence[name] = room.value.map((entry) => {
      join(entry.label);
      return {
        number: entry.number,
        own: entry.own,
        value: handles.project(type, entry.value),
        ...(!entry.own || bindings.self
          ? {
            principal: handles.principal(entry.own ? viewer : entry.principal),
          }
          : {}),
      };
    });
  }

  function profile(
    principal: string,
    extra: GuestFields,
    record?: HostProfile<L>,
  ) {
    if (record) join(record.label);
    const { principal: _subject, id: _id, role: _role, ...requested } = extra;
    return {
      ...fields({ ...requested, displayName: "string" }, record?.fields),
      id: handles.principal(principal),
    };
  }

  if (bindings.self) {
    state.self = profile(
      viewer,
      bindings.self,
      source.self?.principal === viewer ? source.self : undefined,
    );
  }
  if (bindings.participants) {
    if (!source.members) return;
    join(source.members.label);
    const records = new Map(
      source.profiles?.map((record) => [record.principal, record]),
    );
    state.participants = [];
    for (const member of source.members.value) {
      if ("everyone" in member) continue;
      const person = profile(
        member.principal,
        bindings.participants,
        records.get(member.principal),
      );
      state.participants.push({ ...person, role: member.role });
    }
  }
  return state;
}

/** Compares complete projections so coalescing cannot lose intermediate edits. */
export function diffGuest(before: GuestState, after: GuestState): GuestUpdate {
  const update: GuestUpdate = {};
  for (const key of ["inputs", "rows", "presence"] as const) {
    for (const [name, value] of Object.entries(after[key])) {
      if (
        !Object.hasOwn(before[key], name) ||
        !deepEqual(before[key][name], value)
      ) {
        (update[key] ??= Object.create(null))[name] = value;
      }
    }
  }
  if (!deepEqual(before.unavailable, after.unavailable)) {
    update.unavailable = after.unavailable;
  }
  if (!deepEqual(before.self, after.self)) update.self = after.self;
  if (!deepEqual(before.participants, after.participants)) {
    update.participants = after.participants;
  }
  if (!deepEqual(before.theme, after.theme)) update.theme = after.theme;
  for (const [name, page] of Object.entries(after.collections)) {
    const previous = before.collections[name];
    if (!previous) {
      (update.collections ??= Object.create(null))[name] = page;
      continue;
    }
    const patch = guestWindowPatch(previous, page);
    if (patch.edits.length || previous.more !== page.more) {
      (update.patches ??= Object.create(null))[name] = patch;
    }
  }
  return update;
}
