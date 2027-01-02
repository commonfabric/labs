/**
 * What the page stores, who may read it, and every way to change it. The type
 * `Readers` and the field `privateNotes` decide who receives a private note.
 */

import {
  type AllowListingSkip,
  type AnyOf,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type Principal,
  type RequiresOwner,
  type UserRole,
} from "@commonfabric/pattern-language";

import type { People, Person } from "../people.ts";

/**
 * Who may read a private note: the person who stores it, or anybody in the
 * list `children`. `CurrentPrincipal` is the sender of the event. `UserRole`
 * names an input of this pattern that holds a list of principals.
 */
type Readers = readonly [
  AnyOf<
    readonly [
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: CurrentPrincipal;
      },
      UserRole<"children">,
    ]
  >,
];

/** Something that whoever helps has to know on every day. */
export interface Fact {
  text: string;
  source: string;

  /** The day on which somebody marked it as out of date. */
  ended?: number;
}

/** A note for everybody. */
export interface Note {
  text: string;

  /**
   * The name that the writer joined with. `nameOf()` can give the name from a
   * profile that has become private since then, and the server does not store a
   * private name where others can read it.
   */
  name: string;
  by: Principal;
  day: number;
}

/** A note for its writer and the children. */
export interface PrivateNote {
  text: string;
  name: string;
  by: Principal;
  day: number;
}

export interface State extends People {
  parent: Default<string, "Rosa">;

  /**
   * The group of readers. Everybody here has to be able to read this list: the
   * server refuses a page whose readers are named in a private one. Whoever
   * installs the page passes the first list, which can be `[]`. A role has to
   * have a value from the start, and a `Default` does not count.
   */
  children: Principal[];

  facts: Default<Fact[], [
    { text: "Allergic to penicillin."; source: "Hospital letter" },
    {
      text: "Blood pressure tablet at eight, with breakfast.";
      source: "Pharmacy";
    },
    {
      text:
        "Walks to the bakery and back on most days. Take an arm on the steps.";
      source: "Physiotherapist";
    },
  ]>;

  notes: Default<Note[], []>;

  /**
   * `Confidential` on the whole list makes each row private and not only its
   * text, so the page does not show that a note is missing. Without
   * `AllowListingSkip`, one note that a person may not read would refuse that
   * person the list.
   */
  privateNotes: AllowListingSkip<
    Confidential<Default<PrivateNote[], []>, Readers>
  >;
}

function today(time: number): number {
  return Math.floor(time / 86400);
}

export const tellEverybody = handler<{ message: string }, State>(
  ({ message }, s, { issuer, time }) => {
    const text = message.trim();
    const me = s.people.find((person) => person.principal === issuer);
    if (me === undefined) throw new Error("Join the page first.");
    if (text === "") throw new Error("Write something first.");
    s.notes.push({ text, name: me.name, by: issuer, day: today(time) });
  },
);

/** Moves a note. Its text stays on the page, so everybody may do this. */
export const keepAtTop = handler<{ note: Note }, State>(({ note }, s) => {
  s.facts.push({ text: note.text, source: note.name });
  s.notes.remove(note);
});

/**
 * One press must not lose an allergy. A fact is never removed. It moves to the
 * earlier facts on the page and can come back from there.
 */
export const setCurrent = handler<{ fact: Fact; current: boolean }, State>(
  ({ fact, current }, _, { time }) => {
    fact.ended = current ? undefined : today(time);
  },
);

/** The text has the same readers on its way to the list as in the list. */
export const tellChildren = handler<
  { message: Confidential<string, Readers> },
  State
>(
  ({ message }, s, { issuer, time }) => {
    const text = message.trim();
    const me = s.people.find((person) => person.principal === issuer);
    if (me === undefined) throw new Error("Join the page first.");
    if (text === "") throw new Error("Write something first.");
    s.privateNotes.push({
      text,
      name: me.name,
      by: issuer,
      day: today(time),
    });
  },
);

export const removeNote = handler<{ note: Note }, State>(
  ({ note }, s, { issuer }) => {
    if (note.by !== issuer) throw new Error("Only its writer removes a note.");
    s.notes.remove(note);
  },
);

/**
 * `RequiresOwner` refuses the event from anybody but an owner of the space. An
 * owner can remove the public notes of others, and not their private ones.
 */
export const removeAnyNote = handler<RequiresOwner<{ note: Note }>, State>(
  ({ note }, s) => {
    s.notes.remove(note);
  },
);

export const removePrivateNote = handler<{ note: PrivateNote }, State>(
  ({ note }, s, { issuer }) => {
    if (note.by !== issuer) throw new Error("Only its writer removes a note.");
    s.privateNotes.remove(note);
  },
);

export const addChild = handler<RequiresOwner<{ person: Person }>, State>(
  ({ person }, s) => {
    if (s.children.includes(person.principal)) return;
    s.children = [...s.children, person.principal];
  },
);

export const removeChild = handler<RequiresOwner<{ person: Person }>, State>(
  ({ person }, s) => {
    s.children = s.children.filter((child) => child !== person.principal);
  },
);
