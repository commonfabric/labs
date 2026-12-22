/** Synchronous runtime binding for the authored integrity guard. */

import type { members, Principal } from "./authoring.ts";

/** The originating row and field path of an authored read. */
export interface PlainFieldRead {
  readonly row: unknown;
  readonly field: string;
}

/** Supplies integrity evidence for a read in a plain-evaluation fixture. */
export type PlainEvalIntegrityGuard =
  & ((
    value: unknown,
    read?: PlainFieldRead,
  ) => boolean)
  & {
    /** Durable entry number of each row in the searched collection. */
    searchNumber?: (row: unknown) => bigint;

    principals?: PlainPrincipalReader;
    members?: typeof members;
    role?: (ref?: object) => "sender" | "reader" | "writer" | "owner";
  };

type Kind = "authored-by" | "authored-for" | "represents-principal";

/** A harness supplies only the atoms visible at this read. */
export type PlainPrincipalReader = (
  value: unknown,
  kind: Kind,
  read?: PlainFieldRead,
) => Iterable<Principal>;

/** Reads evidence by origin so equal scalar values can have different labels. */
export function readPlainPrincipal(
  value: unknown,
  kind: Kind,
  read?: PlainFieldRead,
): Principal | undefined {
  const subjects = new Set(activeGuard?.principals?.(value, kind, read));
  return subjects.size === 1 ? subjects.values().next().value : undefined;
}

let activeGuard: PlainEvalIntegrityGuard | undefined;

/** Returns the text index entry order supplied by the current fixture. */
export function plainSearchNumbers(
  rows: readonly unknown[],
): bigint[] | undefined {
  const number = activeGuard?.searchNumber;
  return number && rows.map((row) => number(row));
}

/** Resolves the current member relation supplied for this read. */
export function readPlainMembers(ref?: object): ReturnType<typeof members> {
  if (!activeGuard?.members) {
    throw new Error("members requires a member list in plain evaluation");
  }
  return activeGuard.members(ref);
}

/** Resolves a role from the fixture for the current viewer only. */
export function readPlainRole(ref?: object) {
  if (!activeGuard?.role) {
    throw new Error("myRole requires a viewer role in plain evaluation");
  }
  return activeGuard.role(ref);
}

/** Runs a fixture with its own integrity guard for the duration of the call. */
export function withPlainEvalIntegrity<Output>(
  guard: PlainEvalIntegrityGuard | undefined,
  run: () => Output,
): Output {
  const previous = activeGuard;
  activeGuard = guard;
  try {
    return run();
  } finally {
    activeGuard = previous;
  }
}

/** Checks integrity using the evidence supplied by the current fixture. */
export function checkPlainEvalIntegrity(
  value: unknown,
  read?: PlainFieldRead,
): boolean {
  if (activeGuard === undefined) {
    throw new Error("`hasIntegrity` requires a guard inside plain evaluation");
  }
  return activeGuard(value, read);
}

type Entry = { principal: Principal; own: boolean; value: unknown };
type Room = Map<PlainSession, Entry>;

interface PlainSession {
  principal: Principal;
  rooms: Set<Room>;
}

let lastRead: { session: PlainSession; room: Room; value: unknown } | undefined;

/** Reads the room selected by the immediately preceding field access. */
export function readPlainPresence(value: unknown): readonly Entry[] {
  const read = lastRead;
  lastRead = undefined;
  if (!read || !Object.is(read.value, value)) {
    throw new Error("Expected a presence field");
  }
  return Array.from(read.room, ([session, entry]) => ({
    ...entry,
    own: session === read.session,
  }));
}

/**
 * A fixture owns one room for each owner and field. Bind the same owner
 * in several sessions to model independent tabs of the same principal.
 */
export class PlainPresence {
  readonly #owners = new WeakMap<object, Map<string, Room>>();

  /** Creates a tab with its own lifetime and default values. */
  join(principal: Principal) {
    const session: PlainSession = { principal, rooms: new Set() };
    let live = true;
    const check = () => {
      if (!live) throw new Error("The session has ended");
    };
    return {
      bind: <T extends object>(owner: object, defaults: T): T => {
        check();
        const rooms = this.#owners.get(owner) ?? new Map<string, Room>();
        this.#owners.set(owner, rooms);
        const state = { ...defaults };
        for (const [name, initial] of Object.entries(defaults)) {
          const room: Room = rooms.get(name) ?? new Map();
          rooms.set(name, room);
          const set = (value: unknown) => {
            check();
            if (value === undefined) room.delete(session);
            else room.set(session, { principal, own: false, value });
          };
          if (!session.rooms.has(room)) {
            session.rooms.add(room);
            set(initial);
          }
          Object.defineProperty(state, name, {
            enumerable: true,
            get() {
              check();
              const value = room.get(session)?.value;
              lastRead = { session, room, value };
              return value;
            },
            set,
          });
        }
        return state;
      },
      leave() {
        live = false;
        for (const room of session.rooms) room.delete(session);
        session.rooms.clear();
        if (lastRead?.session === session) lastRead = undefined;
      },
    };
  }
}
