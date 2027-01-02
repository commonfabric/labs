/** What the page stores, and what its buttons do. */

import {
  type Default,
  handler,
  type PerSession,
  type PerUser,
} from "@commonfabric/pattern-language";

import {
  type Couple,
  namedIn,
  type Person,
  readPerson,
  type Role,
  unfit,
  withDescendants,
} from "./family.ts";
import type { StartingCouples, StartingPeople } from "./starters.ts";

/** What `undo` needs to know about a person who was removed. */
type Removal = {
  id: number;
  name: string;
  born: number;
  parentA: number;
  parentB: number;
};

export interface State {
  people: Default<Person[], StartingPeople>;
  couples: Default<Couple[], StartingCouples>;

  /** The highest number that a person has had. */
  lastId: Default<number, 15>;

  /** The number of the person in the middle. */
  middle: PerSession<Default<number, 1>>;

  /** Who is being added. Without it, the page shows the relatives. */
  role: PerSession<Role | undefined>;

  /** The relative whom this tab has asked about, before it unlinks them. */
  leaving: PerSession<number | undefined>;

  /** The person whom this user removed last. */
  removed: PerUser<Removal | undefined>;
}

export const show = handler<{ id: number }, State>(({ id }, s) => {
  s.middle = id;
  s.role = undefined;
  s.leaving = undefined;
});

export const ask = handler<{ role: Role }, State>(({ role }, s) => {
  s.role = role;
});

/** Shows the ancestor at a place of the fan, or asks who belongs there. */
export const pressPlace = handler<
  { id?: number; child: number; second: boolean },
  State
>(({ id, child, second }, s) => {
  if (id === undefined) s.role = { kind: "parent", child, second };
  else s.middle = id;
});

export const cancel = handler<void, State>((_, s) => {
  s.role = undefined;
});

/**
 * Gives the role to a new person, whose name and year are in `text`, or to the
 * person with the number `id`. Without a role, a new person belongs to nobody yet.
 */
export const add = handler<{ text?: string; id?: number }, State>((e, s) => {
  const role = s.role;
  // The next new person would get this number, and with it these relatives.
  if (role !== undefined && namedIn(role).some((one) => one > s.lastId)) {
    throw new Error("Nobody has had this number yet.");
  }
  if (e.id !== undefined) {
    // The second of two quick presses finds no role.
    if (role === undefined) return;
    if (!s.people.some((one) => one.id === e.id)) {
      throw new Error("This person was removed.");
    }
    if (unfit(s.people.slice(), s.couples.slice(), role).includes(e.id)) {
      throw new Error(
        "Nobody can be their own ancestor, or have a role twice.",
      );
    }
  }
  const id = e.id ?? s.lastId + 1;
  if (e.id === undefined) {
    const { name, born } = readPerson(e.text ?? "");
    if (name === "") throw new Error("Write a name, such as Hanne Lund, 1929.");
    s.people.push({ id, name, born, parentA: 0, parentB: 0 });
    s.lastId = id;
  }
  s.role = undefined;
  if (role === undefined) {
    s.middle = id;
    return;
  }
  if (role.kind === "partner") {
    s.couples.push({ a: role.of, b: id });
    return;
  }
  const child = s.people.find((one) =>
    one.id === (role.kind === "child" ? id : role.child)
  );
  if (child === undefined) throw new Error("This person was removed.");
  if (role.kind === "child") {
    child.parentA = role.parent;
    child.parentB = role.other;
    return;
  }
  const now = role.second ? child.parentB : child.parentA;
  if (s.people.some((one) => one.id === now)) {
    throw new Error("Somebody else has just filled this place.");
  }
  if (role.second) child.parentB = id;
  else child.parentA = id;
});

export const rename = handler<{ id: number; name: string }, State>((e, s) => {
  const person = s.people.find((one) => one.id === e.id);
  if (e.name.trim() === "") throw new Error("A person needs a name.");
  if (person !== undefined) person.name = e.name.trim();
});

export const setBorn = handler<{ id: number; year: string }, State>((e, s) => {
  const person = s.people.find((one) => one.id === e.id);
  if (!/^(\d{4})?$/.test(e.year.trim())) {
    throw new Error("Write a year, such as 1929, or nothing.");
  }
  if (person !== undefined) person.born = Number(e.year);
});

/**
 * The page asks first. The next relative moves up when one goes, so the second
 * of two quick presses would unlink that one too.
 */
export const askToUnlink = handler<{ other?: number }, State>((e, s) => {
  s.leaving = e.other;
});

/** Undoes a wrong link between two people, whichever of them it starts from. */
export const unlink = handler<{ id: number; other: number }, State>(
  ({ id, other }, s) => {
    for (const person of s.people) {
      if (person.id !== id && person.id !== other) continue;
      const parent = person.id === id ? other : id;
      if (person.parentA === parent) person.parentA = 0;
      if (person.parentB === parent) person.parentB = 0;
    }
    const wrong = s.couples.filter((one) =>
      (one.a === id && one.b === other) || (one.a === other && one.b === id)
    );
    for (const couple of wrong) s.couples.remove(couple);
    s.leaving = undefined;
  },
);

/**
 * Removes only the person. Children and partners keep the number, which then
 * belongs to nobody, so that `undo` brings all the links back.
 */
export const remove = handler<{ id: number }, State>(({ id }, s) => {
  const person = s.people.find((one) => one.id === id);
  if (person === undefined) return;
  const { name, born, parentA, parentB } = person;
  s.removed = { id, name, born, parentA, parentB };
  s.people.remove(person);
  s.leaving = undefined;
});

export const undo = handler<void, State>((_, s) => {
  const person = s.removed;
  if (person === undefined) return;
  // Meanwhile a descendant can have become an ancestor. That link stays out.
  const below = withDescendants(s.people.slice(), person.id);
  s.people.push({
    id: person.id,
    name: person.name,
    born: person.born,
    parentA: below.includes(person.parentA) ? 0 : person.parentA,
    parentB: below.includes(person.parentB) ? 0 : person.parentB,
  });
  s.middle = person.id;
  s.removed = undefined;
});
