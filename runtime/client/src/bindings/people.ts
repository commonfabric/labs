/**
 * Who a person reference is, as the viewer's host answers.
 *
 * A pattern holds a reference to a person, never the person: a principal, or
 * an address as it was written. The trusted face (`cf-profile-badge`) asks
 * the embedding host who that is, and draws the answer inside its own shadow
 * tree. The answer never returns to the pattern, and nothing the pattern
 * passes takes part in it beyond the reference itself, so a pattern cannot
 * make a face look proved, and cannot learn the viewer's name for someone.
 *
 * A page with no provider draws every face as not in the
 * viewer's people, by a fixed label and never by the pattern's text.
 *
 * The finder (`cf-person-input`) asks the same host who the viewer's typed
 * text names. The text, the candidates and the viewer's names stay inside
 * the control; a pick hands the pattern one reference.
 */

import { isPlainObject } from "@commonfabric/js-values/types";

import { identitySeal } from "../../../ui/src/v2/components/cf-profile-badge/identity-seal.ts";
import { parseDid } from "@commonfabric/identity/peer";

/** A person as a pattern names one. */
export type PersonReference =
  | { readonly principal: string }
  | { readonly address: string };

/**
 * - `proved`: the host holds an attested profile for exactly this principal,
 *   or exactly one such profile has proved this address.
 * - `yours`: the viewer's own understanding of who this is.
 * - `unknown`: the host read its people, and this reference is not in them.
 * - `unreadable`: the host could not read its people.
 */
export type PersonState = "proved" | "yours" | "unknown" | "unreadable";

/** What the host says about one reference. */
export interface PersonAnswer {
  readonly state: PersonState;

  /** The profile's own name when proved, the viewer's name for them otherwise. */
  readonly name?: string;

  /** A picture, as an absolute path on the page's own origin. */
  readonly picture?: string;

  /** With `proved`: the principal the seal's colours come from. */
  readonly principal?: string;

  /** With `proved`: the space of the profile, which tells two profiles apart. */
  readonly profileSpace?: string;

  /** Whether the person is in the viewer's people. */
  readonly inPeople?: boolean;

  /** With `proved`: the viewer's own name for the person, where they have one. */
  readonly yourName?: string;

  /**
   * The host's own token for the person, where it knows them. Two
   * references whose answers carry the same token are one person, which a
   * group draws once. It is opaque here and is never shown.
   */
  readonly person?: string;

  /**
   * With `unknown`: the address the reference names, as the host spells it.
   * Absent where the reference is no address the host recognises.
   */
  readonly address?: string;
}

/** One person a search found: what a pick hands the pattern, and what the row says it adds. */
export interface PersonResult {
  readonly reference: PersonReference;
  readonly adds: string;
}

/** What a finder asks of a search beside its text. */
export interface SearchOptions {
  readonly exclude?: readonly PersonReference[];
  readonly allowAddress?: boolean;
  readonly includeSelf?: boolean;

  /** Aborted when a newer search replaces this one, or the list closes. */
  readonly signal?: AbortSignal;
}

/** The embedding host's answers. */
export interface PeopleProvider {
  /** The viewer’s name for a space, or its title. */
  space?(did: string): Promise<string | undefined>;

  /** Answers every reference of one batch, in order. */
  resolve(
    references: readonly PersonReference[],
  ): Promise<readonly PersonAnswer[]>;

  /**
   * Calls `onChange` whenever an answer the host gave may differ from the
   * last one. It is called once, when the first face or space is drawn,
   * with the person references drawn then. It covers every name drawn
   * later. The returned function ends it when the last name goes.
   */
  subscribe?(
    references: readonly PersonReference[],
    onChange: () => void,
  ): () => void;

  /**
   * The viewer's people that `text` names, for a finder. `exclude` names
   * people the page already holds: the host leaves them out, since only it
   * knows that an address and an identity are one person. With
   * `allowAddress`, text that is itself an address of no one found is
   * offered as that address. The viewer themself is left out unless
   * `includeSelf`. A failure rejects: it is not "no one". Text too short
   * for the host to search answers null, which is not "no one" either.
   */
  search?(
    text: string,
    options: SearchOptions,
  ): Promise<readonly PersonResult[] | null | undefined>;

  /** Opens the host's own page for a person, when the viewer clicks a face. */
  open?(reference: PersonReference): void;

  /** Opens the host's own list of a group's people, when the viewer clicks the group. */
  openList?(references: readonly PersonReference[]): void;
}

const ADDRESS_LIMIT = 320;
const NAME_LIMIT = 200;

function ownString(value: object, key: string): string | undefined {
  const data = Object.getOwnPropertyDescriptor(value, key)?.value;
  return typeof data === "string" ? data : undefined;
}

/**
 * Reads a reference: a record with exactly one field, `principal` or
 * `address`. Anything else is not a reference.
 */
export function personReference(value: unknown): PersonReference | undefined {
  if (!isPlainObject(value)) return;
  const keys = Object.keys(value);
  if (keys.length !== 1) return;
  const principal = ownString(value, "principal");
  if (principal !== undefined) {
    return parseDid(principal) ? { principal } : undefined;
  }
  const address = ownString(value, "address");
  if (address && address.length <= ADDRESS_LIMIT) return { address };
}

/**
 * Reads the reference a compiled template sends. A record's fields travel by
 * position, so the template's compiler says which kind it checked, in the
 * property the value is sent to; the text alone never decides.
 */
export function sentReference(
  kind: "principal" | "address",
  value: unknown,
): PersonReference | undefined {
  if (!isPlainObject(value) || Object.keys(value).length !== 1) return;
  const sent = ownString(value, "0");
  return sent === undefined ? undefined : personReference({ [kind]: sent });
}

/** One text for a reference, the same for the same reference. */
export function referenceKey(reference: PersonReference): string {
  return "principal" in reference
    ? "p:" + reference.principal
    : "a:" + reference.address;
}

const UNREADABLE: PersonAnswer = Object.freeze({ state: "unreadable" });
const UNKNOWN: PersonAnswer = Object.freeze({ state: "unknown" });

/** An email address or a number with its country, and nothing with a space. */
const ADDRESS = /^(?:[^\s@\p{Cc}]+@[^\s@\p{Cc}]+|\+\d{4,20})$/u;

/** Whether the finder can offer the text itself as a new address. */
export function isPersonAddress(text: string) {
  return text.length <= ADDRESS_LIMIT && ADDRESS.test(text);
}

/** `picture` where it names a file on `origin` itself, by an absolute path. */
function ownPicture(picture: string | undefined, origin: string | undefined) {
  if (!picture || !origin || !picture.startsWith("/")) return;
  // The URL parser drops tabs and newlines, so "/\t/host" names another
  // origin: compare what it resolves to, not how it is written.
  const url = URL.parse(picture, origin);
  return url && url.origin === origin ? picture : undefined;
}

/**
 * Keeps only the fields of an answer that a face draws, each checked.
 * `origin` is the page's own, which a picture must be on.
 */
export function checkedAnswer(
  value: unknown,
  origin: string | undefined = globalThis.location?.origin,
): PersonAnswer {
  if (!isPlainObject(value)) return UNREADABLE;
  const state = ownString(value, "state");
  if (state === "unknown") {
    const address = ownString(value, "address");
    return address && isPersonAddress(address) ? { state, address } : UNKNOWN;
  }
  if (state !== "proved" && state !== "yours") return UNREADABLE;
  const name = ownString(value, "name")?.slice(0, NAME_LIMIT);
  const picture = ownString(value, "picture");
  const principal = ownString(value, "principal");
  const profileSpace = ownString(value, "profileSpace");
  return {
    state,
    name,
    picture: ownPicture(picture, origin),
    principal: state === "proved" && principal && parseDid(principal)
      ? principal
      : undefined,
    profileSpace: state === "proved" && profileSpace && parseDid(profileSpace)
      ? profileSpace
      : undefined,
    inPeople: Object.getOwnPropertyDescriptor(value, "inPeople")?.value ===
      true,
    yourName: state === "proved"
      ? ownString(value, "yourName")?.slice(0, NAME_LIMIT)
      : undefined,
    person: token(ownString(value, "person")),
  };
}

const TOKEN_LIMIT = 512;

function token(value: string | undefined) {
  return value && value.length <= TOKEN_LIMIT ? value : undefined;
}

/**
 * The people of a group, of the references it was given: one for each
 * person the host tells apart. Two references with one token are one
 * person. A reference with no token is someone of their own: one the host
 * does not know, one not yet answered, and one whose answer could not be
 * read, which is drawn blank and still counted.
 */
export function distinctPeople(
  answered: readonly (readonly [PersonReference, PersonAnswer | undefined])[],
): PersonReference[] {
  const seen = new Set<string>();
  const people: PersonReference[] = [];
  for (const [reference, answer] of answered) {
    const key = answer?.person ? "t:" + answer.person : referenceKey(reference);
    if (seen.has(key)) continue;
    seen.add(key);
    people.push(reference);
  }
  return people;
}

/** Whether a list could not be read at all: it has people, and no answer for any of them. */
export function unreadableList(
  answers: readonly (PersonAnswer | undefined)[],
): boolean {
  return answers.length > 0 &&
    answers.every((answer) => answer?.state === "unreadable");
}

/**
 * What a group draws of `count` people where at most `max` places fit:
 * every face, or one place fewer and how many more there are.
 */
export function groupShown(count: number, max: number) {
  const places = Math.max(1, Math.floor(max) || 1);
  return count <= places
    ? { faces: count, more: 0 }
    : { faces: places - 1, more: count - (places - 1) };
}

const ADDS_LIMIT = 200;
const RESULTS_LIMIT = 20;

/** Keeps the results of a search that are whole, each checked. */
export function checkedResults(value: unknown): PersonResult[] {
  if (!Array.isArray(value)) throw new TypeError("Expected search results");
  return value.slice(0, RESULTS_LIMIT).flatMap((item) => {
    if (!isPlainObject(item)) return [];
    const reference = personReference(
      Object.getOwnPropertyDescriptor(item, "reference")?.value,
    );
    const adds = ownString(item, "adds");
    return reference && adds
      ? [{ reference, adds: adds.slice(0, ADDS_LIMIT) }]
      : [];
  });
}

/** What a face draws. Every field comes from the reference or the host. */
export interface Face {
  readonly state: PersonState | "pending";

  /** The name beside the face, empty for a blank. */
  readonly name: string;

  /** The initial inside the face, empty for none. */
  readonly initial: string;

  /** CSS for the ring: a seal's gradient only when proved. */
  readonly ring: string;

  readonly picture?: string;

  /** The hover text. */
  readonly title: string;
}

const NOT_IN_PEOPLE = "Not in your people";

const GREYS = ["#8a9099", "#9a9388", "#8c9a90", "#978c99", "#8f97a3"];

/** A steady grey for one person, so that neighbours can be told apart. */
function steadyGrey(key: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < key.length; i++) {
    hash = Math.imul(hash ^ key.charCodeAt(i), 0x01000193);
  }
  return GREYS[(hash >>> 0) % GREYS.length];
}

/**
 * The drawing for a reference and the host's answer to it. Before an answer
 * arrives, and when the host could not read, the face is a blank of the same
 * size, so layout says nothing of the viewer's private name.
 */
export function face(
  reference: PersonReference,
  answer: PersonAnswer | undefined,
): Face {
  const blank = { name: "", initial: "", ring: "", title: "" };
  if (!answer) return { state: "pending", ...blank };
  if (answer.state === "unreadable") return { state: "unreadable", ...blank };
  if (answer.state === "unknown") {
    // Only an address the host said back is shown. What the pattern wrote
    // could be any text, a name included, and is never drawn.
    return {
      state: "unknown",
      name: answer.address || NOT_IN_PEOPLE,
      initial: "",
      ring: "",
      title: (answer.address ? answer.address + " — " : "") + NOT_IN_PEOPLE,
    };
  }
  const name = answer.name?.trim() || "";
  const initial = (name[Symbol.iterator]().next().value ?? "").toUpperCase();
  // A seal's colours come from a principal: the one the host names, or the
  // one the reference does. Proved with neither has no seal to draw.
  const sealed = answer.principal ??
    ("principal" in reference ? reference.principal : undefined);
  if (answer.state === "proved" && !sealed) {
    return { state: "unreadable", ...blank };
  }
  if (answer.state === "proved") {
    return {
      state: "proved",
      name,
      initial,
      ring: identitySeal(sealed!, answer.profileSpace).ringGradient,
      picture: answer.picture,
      title: name + " — proved Fabric profile. " +
        (!answer.inPeople
          ? NOT_IN_PEOPLE
          : answer.yourName && answer.yourName !== name
          ? "In your people as " + answer.yourName
          : "In your people"),
    };
  }
  return {
    state: "yours",
    name,
    initial,
    ring: steadyGrey(name + "\n" + referenceKey(reference)),
    picture: answer.picture,
    title: name + " — from your people",
  };
}

type Listener = (answer: PersonAnswer) => void;

interface Watched {
  readonly reference: PersonReference;
  readonly listeners: Set<Listener>;
  answer?: PersonAnswer;

  /** The newest batch whose answer was applied. */
  applied: number;
}

/**
 * The faces of one mount, asking one provider. References asked for in the
 * same task go to the host in one batch, and a change the host announces
 * asks again for every reference still drawn.
 */
export class People {
  readonly #provider: PeopleProvider;
  readonly #watched = new Map<string, Watched>();
  readonly #queued = new Set<string>();
  readonly #spaces = new Set<() => void>();
  #batch = 0;
  #stop: (() => void) | undefined;

  constructor(provider: PeopleProvider) {
    this.#provider = provider;
  }

  /**
   * Follows the answer for `reference`. `listener` receives the answer held
   * now, if any, before this returns, and every later one. Returns the
   * function that stops following.
   */
  watch(reference: PersonReference, listener: Listener): () => void {
    const key = referenceKey(reference);
    let entry = this.#watched.get(key);
    if (!entry) {
      entry = { reference, listeners: new Set(), applied: 0 };
      this.#watched.set(key, entry);
      this.#ask(key);
    }
    entry.listeners.add(listener);
    if (entry.answer) listener(entry.answer);
    const watched = entry;
    return () => {
      watched.listeners.delete(listener);
      if (watched.listeners.size) return;
      if (this.#watched.get(key) !== watched) return;
      this.#watched.delete(key);
      this.#release();
    };
  }

  /** A control redrawn in the same task keeps the subscription. */
  #release() {
    queueMicrotask(() => {
      if (this.#watched.size || this.#spaces.size) return;
      this.#stop?.();
      this.#stop = undefined;
    });
  }

  #ask(key: string) {
    if (!this.#queued.size) queueMicrotask(() => this.#flush());
    this.#queued.add(key);
  }

  /**
   * One subscription for as long as any face or space name is drawn.
   * A change covers every name the host supplies.
   */
  #subscribe() {
    if (this.#stop || (!this.#watched.size && !this.#spaces.size)) return;
    this.#stop = this.#provider.subscribe?.(
      [...this.#watched.values()].map((entry) => entry.reference),
      () => {
        for (const key of this.#watched.keys()) this.#ask(key);
        for (const read of this.#spaces) read();
      },
    ) ?? (() => {});
  }

  /**
   * The viewer's people that `text` names, or undefined where the text is
   * too short for the host to search. Rejects where the host has no search
   * or could not answer.
   */
  async search(
    text: string,
    options: SearchOptions,
  ): Promise<PersonResult[] | undefined> {
    if (!this.#provider.search) throw new Error("The host has no search");
    const found = await this.#provider.search(text, options);
    return found === null || found === undefined
      ? undefined
      : checkedResults(found);
  }

  /** Follows the name of a space, including for an act with no person. */
  watchSpace(did: string, show: (name?: string) => void) {
    let latest = 0;
    const read = async () => {
      const batch = ++latest;
      let name: unknown;
      try {
        name = await this.#provider.space?.(did);
      } catch {
        // No title is available while the space cannot be read.
      }
      if (batch === latest) {
        show(typeof name === "string" ? name.slice(0, NAME_LIMIT) : undefined);
      }
    };
    this.#spaces.add(read);
    queueMicrotask(() => this.#subscribe());
    void read();
    return () => {
      latest++;
      this.#spaces.delete(read);
      this.#release();
    };
  }

  /** Asks the host to open its own page for a person. */
  open(reference: PersonReference) {
    this.#provider.open?.(reference);
  }

  /** Asks the host to open its own list of a group's people. */
  openList(references: readonly PersonReference[]) {
    this.#provider.openList?.(references);
  }

  #flush() {
    this.#subscribe();
    const batch = ++this.#batch;
    const asked = [...this.#queued].flatMap((key) => {
      const entry = this.#watched.get(key);
      return entry ? [entry] : [];
    });
    this.#queued.clear();
    if (!asked.length) return;
    const settle = (answers: readonly unknown[] | undefined) => {
      for (const [index, entry] of asked.entries()) {
        // A slower, older batch must not replace a newer answer.
        if (entry.applied > batch) continue;
        entry.applied = batch;
        entry.answer = answers?.length === asked.length
          ? checkedAnswer(answers[index])
          : UNREADABLE;
        for (const listener of [...entry.listeners]) listener(entry.answer);
      }
    };
    let pending: Promise<readonly unknown[]>;
    try {
      pending = this.#provider.resolve(asked.map((entry) => entry.reference));
    } catch {
      settle(undefined);
      return;
    }
    pending.then(
      (answers) => settle(Array.isArray(answers) ? answers : undefined),
      () => settle(undefined),
    );
  }
}

const provided = new WeakMap<Node, People>();

/**
 * Makes `provider` answer the faces drawn under `root`, once. The faces drawn
 * there keep the people they first found, so a root's provider is neither
 * replaced nor removed: a second call for the same root is refused.
 */
export function providePeople(root: Node, provider?: PeopleProvider) {
  if (provided.has(root)) throw new Error("This root has its people already");
  if (provider) provided.set(root, new People(provider));
}

/** The people of the nearest providing ancestor, through shadow roots. */
export function peopleFor(node: Node): People | undefined {
  for (let at: Node | null = node; at;) {
    const people = provided.get(at);
    if (people) return people;
    at = at.parentNode ?? (at instanceof ShadowRoot ? at.host : null);
  }
}

/** The answer every face gets on a page whose host provides no people. */
export const notInYourPeople = UNKNOWN;
