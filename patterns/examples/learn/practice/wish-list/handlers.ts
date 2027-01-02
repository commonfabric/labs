/** What the page stores, who may read a promise, and every way to change it. */

import {
  type Confidential,
  type Default,
  handler,
  type PerSession,
  type Principal,
  type UserRole,
} from "@commonfabric/pattern-language";

import type { People, Person } from "../../people.ts";
import {
  FULL,
  type How,
  NOTE_LENGTH,
  type Promised,
  stickerName,
  TITLE_LENGTH,
  type Wish,
} from "./wishes.ts";

export interface State extends People {
  wishes: Default<Wish[], []>;

  /** Whose birthday it is. Absent if a parent writes for a small child. */
  wisher?: Principal;

  /**
   * The guests, who read `promises`. Everybody can read this list. Whoever
   * creates the page passes `[]`: a role has to have a value from the start.
   */
  givers: Principal[];

  /** Who wants to be a guest and waits for one of them to agree. */
  asking: Default<Principal[], []>;

  /** `UserRole` names the field `givers`. Nobody else gets a row of this. */
  promises: Confidential<
    Default<Promised[], []>,
    readonly [UserRole<"givers">]
  >;

  /** What this tab has typed into the form. */
  title: PerSession<Default<string, "">>;
  note: PerSession<Default<string, "">>;
  sticker: PerSession<Default<string, "🎁">>;
  hearts: PerSession<Default<number, 2>>;

  /** Whether a guest has opened the form. */
  writing: PerSession<Default<boolean, false>>;
}

/** Throws unless the sender has joined. */
function checkJoined(people: readonly Person[], sender: Principal): void {
  if (!people.some((p) => p.principal === sender)) {
    throw new Error("Write your name on the page first.");
  }
}

/**
 * There is one person who wishes. Somebody who pressed "I give a present" by
 * mistake can still do this while there is no other guest.
 */
export const itIsMyBirthday = handler<void, State>((_, s, { issuer }) => {
  checkJoined(s.people, issuer);
  if (s.wisher === issuer) return;
  if (s.wisher !== undefined) {
    throw new Error("It is somebody else's birthday here.");
  }
  if (s.givers.includes(issuer)) {
    if (s.givers.length > 1) throw new Error("You are a guest here.");
    s.givers = [];
  }
  s.asking = s.asking.filter((p) => p !== issuer);
  s.wisher = issuer;
});

/**
 * For a wrong press. Once there is a guest, only a guest can do this, so that
 * the person who wishes does not change sides without them.
 */
export const notMyBirthday = handler<void, State>((_, s, { issuer }) => {
  if (s.givers.includes(issuer)) {
    s.wisher = undefined;
    return;
  }
  if (s.wisher !== issuer) throw new Error("It is not your birthday here.");
  if (s.givers.length > 0) throw new Error("You have guests already.");
  s.wisher = undefined;
});

/**
 * The first guest begins at once. Everybody else waits for a guest. The check of
 * `wisher` alone is not enough: with `cf undo`, a person can take back that it is
 * their birthday and then ask here.
 */
export const iGive = handler<void, State>((_, s, { issuer }) => {
  checkJoined(s.people, issuer);
  if (s.wisher === issuer) throw new Error("It is your birthday.");
  if (s.givers.includes(issuer) || s.asking.includes(issuer)) return;
  if (s.givers.length === 0) s.givers = [issuer];
  else s.asking = [...s.asking, issuer];
});

export const letIn = handler<{ person: Person }, State>(
  ({ person }, s, { issuer }) => {
    if (!s.givers.includes(issuer)) throw new Error("Only a guest does this.");
    // The second of two quick presses finds nobody waiting.
    if (!s.asking.includes(person.principal)) return;
    s.asking = s.asking.filter((p) => p !== person.principal);
    s.givers = [...s.givers, person.principal];
  },
);

/**
 * Adds a row and looks nothing up in `promises`. What a handler decides with a
 * private value has the readers that the value had then. With a check whether the
 * wish is taken, the server would refuse the promises to a guest who comes
 * later, and would refuse each new promise too. So nothing stops two guests who
 * press at the same time.
 *
 * The person who wishes gets the same refusal whatever has been promised.
 */
export const promise = handler<{ wish: Wish; how: How }, State>(
  ({ wish, how }, s, { issuer }) => {
    if (!s.givers.includes(issuer)) {
      throw new Error("Only a guest does this.");
    }
    if (wish.crossed && how !== "no") {
      throw new Error("This wish is crossed out.");
    }
    s.promises.push({ wish, by: issuer, how });
  },
);

/**
 * The button sends `{}`. What the page shows can lack the last letter if somebody
 * presses right after typing it, and the fields in `s` have it. A program sends
 * the texts.
 */
export const writeDown = handler<{ title?: string; note?: string }, State>(
  (e, s, { issuer }) => {
    checkJoined(s.people, issuer);
    const title = (e.title ?? s.title).trim();
    const note = (e.note ?? s.note).trim();
    // The second of two quick presses finds the form empty.
    if (title === "" && note === "") return;
    if (title === "") throw new Error("What is the wish?");
    if (title.length > TITLE_LENGTH) throw new Error("Use fewer words.");
    if (note.length > NOTE_LENGTH) throw new Error("Write a shorter note.");
    if (s.wishes.length >= FULL) throw new Error("This page is full.");
    s.wishes.push({
      title,
      note,
      sticker: s.sticker,
      hearts: s.hearts,
      by: issuer,
      crossed: false,
    });
  },
);

/** Empties the form after `writeDown`, or keeps what `writeDown` refuses. */
export const clearForm = handler<void, State>((_, s) => {
  const title = s.title.trim();
  if (title === "" || title.length > TITLE_LENGTH) return;
  if (s.note.trim().length > NOTE_LENGTH) return;
  s.title = "";
  s.note = "";
  s.sticker = "🎁";
  s.hearts = 2;
  s.writing = false;
});

/** This never looks at the promises, so it says nothing about them. */
export const setCrossed = handler<{ wish: Wish; crossed: boolean }, State>(
  ({ wish, crossed }, s, { issuer }) => {
    if (issuer !== s.wisher && issuer !== wish.by) {
      throw new Error("This is not your wish.");
    }
    wish.crossed = crossed;
  },
);

export const typeTitle = handler<{ value: string }, State>((e, s) => {
  s.title = e.value;
});

export const typeNote = handler<{ value: string }, State>((e, s) => {
  s.note = e.value;
});

export const chooseSticker = handler<{ sticker: string }, State>((e, s) => {
  // A text that is no sticker becomes the present.
  s.sticker = stickerName(e.sticker) === "Surprise" ? "🎁" : e.sticker;
});

export const chooseHearts = handler<{ hearts: number }, State>((e, s) => {
  s.hearts = e.hearts >= 3 ? 3 : e.hearts >= 2 ? 2 : 1;
});

export const setWriting = handler<{ writing: boolean }, State>((e, s) => {
  s.writing = e.writing;
});
