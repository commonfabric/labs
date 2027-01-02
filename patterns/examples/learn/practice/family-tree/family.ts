/** What is stored about a family, and the rules for who can belong to whom. */

export interface Person {
  /**
   * Parents and couples are named by this number, because a starting row cannot
   * refer to another row. No number is given twice, not even after a removal.
   */
  id: number;

  name: string;

  /** The year, or 0 if nobody knows it. */
  born: number;

  /** The numbers of the parents. 0, or the number of nobody, means unknown. */
  parentA: number;
  parentB: number;
}

/** Two people who are or were together. A person can be in several couples. */
export interface Couple {
  a: number;
  b: number;
}

/** What somebody who is about to be added will be. */
export type Role =
  | { kind: "parent"; child: number; second: boolean }
  | { kind: "partner"; of: number }
  | { kind: "child"; parent: number; other: number };

/** The numbers of the people whom a role names. */
export function namedIn(role: Role): number[] {
  if (role.kind === "parent") return [role.child];
  return role.kind === "partner" ? [role.of] : [role.parent, role.other];
}

export function personOf(
  people: readonly Person[],
  id: number,
): Person | undefined {
  return people.find((one) => one.id === id);
}

/** Takes "Hanne Lund, 1929" apart. The year can be missing. */
export function readPerson(text: string): { name: string; born: number } {
  const found = text.trim().match(/^(.+?)[\s,]+(\d{4})$/);
  return found
    ? { name: found[1], born: Number(found[2]) }
    : { name: text.trim(), born: 0 };
}

/** The name in the fan. The whole name is beside the fan. */
export function firstName(name: string): string {
  return name.split(" ").at(0) ?? "";
}

/** The year of birth, or an empty text if nobody knows it. */
export function yearOf(born: number): string {
  return born === 0 ? "" : String(born);
}

/** The numbers of everybody who is or was together with this person. */
export function partnersOf(couples: readonly Couple[], id: number): number[] {
  return [
    ...couples.filter((one) => one.a === id).map((one) => one.b),
    ...couples.filter((one) => one.b === id).map((one) => one.a),
  ];
}

function hasParent(person: Person, id: number): boolean {
  return person.parentA === id || person.parentB === id;
}

/** How somebody belongs to the person in the middle. */
export interface Tie {
  kind: "parent" | "partner" | "sibling" | "child" | "none";

  /** Parents come first in the list, and children last. */
  order: number;

  text: string;
}

/** What `tieOf` needs to know about the middle. It is the same for everybody. */
export interface Middle {
  person: Person;
  parents: Person[];
  partnerIds: number[];
}

export function tieOf(
  people: readonly Person[],
  { person, parents, partnerIds }: Middle,
  one: Person,
): Tie {
  if (hasParent(person, one.id)) {
    return { kind: "parent", order: 0, text: "parent" };
  }
  if (partnerIds.includes(one.id)) {
    return { kind: "partner", order: 1, text: "partner" };
  }
  if (hasParent(one, person.id)) {
    const other = one.parentA === person.id ? one.parentB : one.parentA;
    const name = personOf(people, other)?.name;
    const text = name === undefined ? "child" : `child with ${name}`;
    return { kind: "child", order: 3, text };
  }
  const shared = parents.filter((parent) => hasParent(one, parent.id));
  const [first] = shared;
  if (one.id === person.id || first === undefined) {
    return { kind: "none", order: 4, text: "" };
  }
  const text = shared.length === 2
    ? "brother or sister"
    : `brother or sister through ${first.name}`;
  return { kind: "sibling", order: 2, text };
}

/**
 * The number itself and all that can be reached from it through `next`, which
 * has the numbers of the children or the parents of everybody. A `Map` and a
 * `Set` find an entry at once, also in a large family.
 */
function reach(id: number, next: Map<number, number[]>): number[] {
  const found = new Set([id]);
  const waiting = [id];
  for (let i = 0; i < waiting.length; i++) {
    const group = next.get(waiting[i] ?? 0) ?? [];
    for (const other of group) {
      if (!found.has(other)) waiting.push(other);
      found.add(other);
    }
  }
  return waiting;
}

/** The number itself, and those of all children, grandchildren and so on. */
export function withDescendants(
  people: readonly Person[],
  id: number,
): number[] {
  const children = new Map<number, number[]>();
  for (const child of people) {
    for (const parent of [child.parentA, child.parentB]) {
      const group = children.get(parent) ?? [];
      group.push(child.id);
      children.set(parent, group);
    }
  }
  return reach(id, children);
}

/** The number itself, and those of all parents, grandparents and so on. */
function withAncestors(people: readonly Person[], id: number): number[] {
  const parents = new Map<number, number[]>();
  for (const one of people) parents.set(one.id, [one.parentA, one.parentB]);
  return reach(id, parents);
}

/** The numbers of the people with a known parent. */
function withParent(people: readonly Person[]): number[] {
  const ids = new Set<number>();
  for (const one of people) ids.add(one.id);
  const found: number[] = [];
  for (const one of people) {
    if (ids.has(one.parentA) || ids.has(one.parentB)) found.push(one.id);
  }
  return found;
}

/** The numbers of the people who cannot have this role. */
export function unfit(
  people: readonly Person[],
  couples: readonly Couple[],
  role: Role,
): number[] {
  switch (role.kind) {
    case "parent": {
      // A descendant as a parent would make somebody their own ancestor.
      const child = personOf(people, role.child);
      return [
        ...withDescendants(people, role.child),
        child?.parentA ?? 0,
        child?.parentB ?? 0,
      ];
    }
    case "partner":
      return [role.of, ...partnersOf(couples, role.of)];
    case "child":
      // Somebody with a known parent is changed from their own place in the fan.
      return [
        ...withAncestors(people, role.parent),
        ...withAncestors(people, role.other),
        ...withParent(people),
      ];
  }
}

/**
 * The ancestors of a person, each one at its own number: 1 is the person, 2 and
 * 3 are the parents of 1, 4 and 5 the parents of 2, and so on up to 15.
 */
export function ancestors(
  people: readonly Person[],
  id: number,
): (Person | undefined)[] {
  const line = [undefined, personOf(people, id)];
  for (let place = 2; place < 16; place++) {
    const child = line[Math.floor(place / 2)];
    const parent = place % 2 === 0 ? child?.parentA : child?.parentB;
    line.push(personOf(people, parent ?? 0));
  }
  return line;
}

/** The person whose parent belongs at this place. */
export function childAt(
  fan: readonly (Person | undefined)[],
  place: number,
): Person | undefined {
  return fan[Math.floor(place / 2)];
}

/** What the button at a place does, for a screen reader. */
export function labelAt(
  fan: readonly (Person | undefined)[],
  place: number,
): string {
  return fan[place]?.name ??
    `Add a ${place % 2 === 0 ? "first" : "second"} parent of ${
      childAt(fan, place)?.name ?? "nobody"
    }`;
}

/** What the page asks for while somebody is being added. */
export function question(people: readonly Person[], role: Role): string {
  switch (role.kind) {
    case "parent":
      return `A parent of ${personOf(people, role.child)?.name ?? "somebody"}`;
    case "partner":
      return `A partner of ${personOf(people, role.of)?.name ?? "somebody"}`;
    case "child": {
      const parent = personOf(people, role.parent)?.name ?? "somebody";
      const other = personOf(people, role.other)?.name;
      return other === undefined
        ? `A child of ${parent}`
        : `A child of ${parent} and ${other}`;
    }
  }
}
