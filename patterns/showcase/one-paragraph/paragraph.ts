/** What the paragraph keeps, and what the members of the house can do. */

import {
  type BlobRef,
  type Default,
  handler,
  type InstanceRef,
  type PerSession,
  type PerSpace,
  type Principal,
  principalOf,
  type RequiresOwner,
  type TrustedActionWrite,
  type Wish,
  type WritePolicyAnyOf,
} from "@commonfabric/pattern-language";

import { firstDay, INVENTED, invented, namesAt } from "./neighbors.ts";
import { tidy } from "./words.ts";

/**
 * What a public profile space exports (`patterns/system/profile`). It has to
 * name every field, also the picture, which nobody reads here.
 */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** One way to say one of the sentences. Its text never changes. */
export interface Wording {
  /** Which sentence of the paragraph this is, from 1. */
  readonly place: number;
  readonly text: string;
  /** Who wrote it. */
  readonly author: string;
  /** Why its author could not agree to the words before. */
  readonly why: string;
  /** Invented neighbors who agree, for the example. They are not signatures. */
  printed: string[];
  /** Whether these words are in the paragraph now. */
  stands: boolean;
  /** The day on which they last came into the paragraph, or 0. */
  since: number;
}

/** One person's agreement to exact words. */
export interface Signature {
  readonly wording: Wording;
  /** The words that were on the screen of the person who pressed. */
  readonly words: string;
  readonly by: Principal;
  /** The name in the signer's profile. */
  readonly name: string;
  readonly day: number;
}

/** Somebody has read a sentence and wants to think about it. */
export interface Pause {
  readonly place: number;
  readonly by: Principal;
  readonly name: string;
}

export interface State {
  /** The real members. The invented neighbors come on top. */
  neighbors: Default<Principal[], []>;
  wordings: PerSpace<Default<Wording[], []>>;
  /** Only a press on this page can write here, for the person who pressed. */
  signatures: PerSpace<
    WritePolicyAnyOf<Default<Signature[], []>, [
      TrustedActionWrite<unknown, typeof agree, "Agree", "Paragraph">,
      TrustedActionWrite<unknown, typeof offer, "Offer", "Paragraph">,
      TrustedActionWrite<unknown, typeof withdraw, "TakeOff", "Paragraph">,
    ]>
  >;
  pauses: PerSpace<Default<Pause[], []>>;
  /** The profile of the viewer, found through their home. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  /** The sentence this tab shows, or 0 for the one that needs the viewer. */
  open: PerSession<Default<number, 0>>;
  /** Whether the viewer is writing other words for that sentence. */
  writing: PerSession<Default<boolean, false>>;
  words: PerSession<Default<string, "">>;
  why: PerSession<Default<string, "">>;
}

/** The name in the profile of a member. The profile has to be the member's. */
function nameOf(
  s: Pick<State, "neighbors" | "profile">,
  issuer: Principal,
): string {
  if (!s.neighbors.includes(issuer)) {
    throw new Error("Only the members of the house can agree or object.");
  }
  const card = s.profile?.profile;
  if (
    card === undefined ||
    principalOf(card.principal, "represents-principal") !== issuer
  ) {
    throw new Error("Make a profile on your home page first.");
  }
  return card.displayName.trim().slice(0, 40);
}

type Votes = Pick<State, "neighbors" | "wordings" | "signatures">;

/** How many people agree to these words. */
export function namesUnder(
  wording: Wording,
  signatures: readonly Signature[],
): number {
  return wording.printed.length +
    signatures.filter((g) => g.wording === wording).length;
}

/**
 * Puts the words with the most names into the paragraph. With equal numbers
 * nothing changes. Words that everybody signed stay until everybody has signed
 * others.
 */
function settle(s: Votes, place: number, day: number): void {
  let most = 0;
  for (const w of s.wordings.filter((w) => w.place === place && !w.stands)) {
    most = Math.max(most, namesUnder(w, s.signatures));
  }
  const now = s.wordings.find((w) => w.place === place && w.stands);
  if (now === undefined) return;
  const have = namesUnder(now, s.signatures);
  if (most < (have === INVENTED + s.neighbors.length ? have : have + 1)) return;
  const rival = s.wordings.find((w) =>
    w.place === place && !w.stands && namesUnder(w, s.signatures) === most
  );
  if (rival === undefined) return;
  now.stands = false;
  rival.stands = true;
  rival.since = day;
}

/** Fills the page with the invented neighbors and their paragraph. */
export const open = handler<
  RequiresOwner<void>,
  Pick<State, "wordings">
>((_, s, { utcDay }) => {
  if (s.wordings.length > 0) throw new Error("The paragraph is here already.");
  for (const one of firstDay()) {
    s.wordings.push({
      place: one.place,
      text: one.text,
      author: one.author,
      why: one.why,
      printed: namesAt(one.names),
      stands: one.stands,
      since: one.stands ? utcDay : 0,
    });
  }
});

/** Shows a sentence in this tab. */
export const turnTo = handler<
  { place: number },
  Pick<State, "open" | "writing">
>(
  ({ place }, s) => {
    s.open = place;
    s.writing = false;
  },
);

/** Signs exactly the words that were on the signer's screen. */
export const agree = handler<
  { wording: Wording; words: string },
  Pick<
    State,
    "neighbors" | "wordings" | "signatures" | "pauses" | "profile" | "open"
  >
>(({ wording, words }, s, { issuer, utcDay }) => {
  const name = nameOf(s, issuer);
  if (!s.wordings.includes(wording) || wording.text !== words) {
    throw new Error("The words are not the ones you read.");
  }
  if (s.signatures.some((g) => g.wording === wording && g.by === issuer)) {
    return;
  }
  s.signatures.push({ wording, words, by: issuer, name, day: utcDay });
  for (
    const p of s.pauses.filter((p) =>
      p.place === wording.place && p.by === issuer
    )
  ) s.pauses.remove(p);
  s.open = wording.place;
  settle(s, wording.place, utcDay);
});

/** Takes the sender's name off words that are not yet settled. */
export const withdraw = handler<
  { wording: Wording },
  Pick<State, "neighbors" | "wordings" | "signatures" | "open">
>(({ wording }, s, { issuer, utcDay }) => {
  for (
    const g of s.signatures.filter((g) =>
      g.wording === wording && g.by === issuer
    )
  ) s.signatures.remove(g);
  s.open = wording.place;
  settle(s, wording.place, utcDay);
});

/** Starts other words from the ones in the paragraph. */
export const object = handler<
  { place: number; words: string },
  Pick<State, "open" | "writing" | "words" | "why">
>(({ place, words }, s) => {
  s.open = place;
  s.words = words;
  s.why = "";
  s.writing = true;
});

export const cancel = handler<void, Pick<State, "writing">>((_, s) => {
  s.writing = false;
});

export const setWords = handler<{ value: string }, Pick<State, "words">>(
  ({ value }, s) => {
    s.words = value;
  },
);

export const setWhy = handler<{ value: string }, Pick<State, "why">>(
  ({ value }, s) => {
    s.why = value;
  },
);

/**
 * Objects to a sentence with words that the sender would accept, and signs
 * those. An objection without words of its own is refused.
 */
export const offer = handler<
  { words: string; why: string },
  Pick<
    State,
    | "neighbors"
    | "wordings"
    | "signatures"
    | "pauses"
    | "profile"
    | "open"
    | "writing"
    | "words"
    | "why"
  >
>((e, s, { issuer, utcDay }) => {
  const name = nameOf(s, issuer);
  const place = s.open;
  const text = tidy(e.words);
  if (text === "" || text.length > 240) {
    throw new Error("Write a sentence that you could agree to.");
  }
  if (s.wordings.some((w) => w.place === place && w.text === text)) {
    throw new Error("These words are here already. Change them, or agree.");
  }
  if (!s.wordings.some((w) => w.place === place)) {
    throw new Error("The paragraph has no such sentence.");
  }
  s.wordings.push({
    place,
    text,
    author: name,
    why: tidy(e.why).slice(0, 200),
    printed: [],
    stands: false,
    since: 0,
  });
  const wording = s.wordings.at(-1);
  if (wording === undefined) return;
  s.signatures.push({ wording, words: text, by: issuer, name, day: utcDay });
  for (
    const p of s.pauses.filter((p) => p.place === place && p.by === issuer)
  ) s.pauses.remove(p);
  s.open = place;
  s.writing = false;
  s.words = "";
  s.why = "";
  settle(s, place, utcDay);
});

/** Tells the others that the sender has read a sentence and needs time. */
export const later = handler<
  { place: number },
  Pick<State, "neighbors" | "pauses" | "profile" | "open">
>(({ place }, s, { issuer }) => {
  const name = nameOf(s, issuer);
  if (!s.pauses.some((p) => p.place === place && p.by === issuer)) {
    s.pauses.push({ place, by: issuer, name });
  }
  s.open = place;
});

/**
 * Lets up to six invented neighbors agree to the words in the paragraph, so
 * that a few real people can bring the example to its end.
 */
export const askInvented = handler<
  { place: number },
  Pick<State, "neighbors" | "wordings" | "signatures">
>(({ place }, s, { issuer, utcDay }) => {
  if (!s.neighbors.includes(issuer)) {
    throw new Error("Only the members of the house can do this.");
  }
  const now = s.wordings.find((w) => w.place === place && w.stands);
  if (now === undefined) return;
  now.printed = [
    ...now.printed,
    ...invented().filter((name) => !now.printed.includes(name)).slice(0, 6),
  ];
  settle(s, place, utcDay);
});
