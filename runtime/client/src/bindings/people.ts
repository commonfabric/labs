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
 * A page with no provider (the labs shell) draws every face as not in the
 * viewer's people.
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
}

/** The embedding host's answers. */
export interface PeopleProvider {
  /** Answers every reference of one batch, in order. */
  resolve(
    references: readonly PersonReference[],
  ): Promise<readonly PersonAnswer[]>;

  /**
   * Calls `onChange` whenever the answer for one of `references` may differ
   * from the last one given. Returns the function that ends the subscription.
   */
  subscribe?(
    references: readonly PersonReference[],
    onChange: () => void,
  ): () => void;

  /** Finds people by text, for a picker. Not called yet. */
  search?(
    text: string,
    options: { readonly exclude?: readonly PersonReference[] },
  ): Promise<readonly PersonReference[]>;

  /** Opens the host's own page for a person. Not called yet. */
  open?(reference: PersonReference): void;
}

const ADDRESS_LIMIT = 320;
const NAME_LIMIT = 200;

function ownString(value: object, key: string): string | undefined {
  const data = Object.getOwnPropertyDescriptor(value, key)?.value;
  return typeof data === "string" ? data : undefined;
}

/**
 * Reads a reference from a template-supplied value: a record with exactly
 * one field, `principal` or `address`. Anything else is not a reference.
 */
export function personReference(value: unknown): PersonReference | undefined {
  if (!isPlainObject(value)) return;
  const keys = Object.keys(value);
  if (keys.length !== 1) return;
  // A compiled template sends a record by position, so both forms arrive as
  // one unnamed text. A principal's identifier names a principal; any other
  // text is an address as written. The host's answer decides what is drawn
  // either way.
  const sent = ownString(value, "0");
  if (sent !== undefined) {
    if (parseDid(sent)) return { principal: sent };
    return sent && sent.length <= ADDRESS_LIMIT ? { address: sent } : undefined;
  }
  const principal = ownString(value, "principal");
  if (principal !== undefined) {
    return parseDid(principal) ? { principal } : undefined;
  }
  const address = ownString(value, "address");
  if (address && address.length <= ADDRESS_LIMIT) return { address };
}

function referenceKey(reference: PersonReference): string {
  return "principal" in reference
    ? "p:" + reference.principal
    : "a:" + reference.address;
}

const UNREADABLE: PersonAnswer = Object.freeze({ state: "unreadable" });
const UNKNOWN: PersonAnswer = Object.freeze({ state: "unknown" });

/** Keeps only the fields of an answer that a face draws, each checked. */
export function checkedAnswer(value: unknown): PersonAnswer {
  if (!isPlainObject(value)) return UNREADABLE;
  const state = ownString(value, "state");
  if (state === "unknown") return UNKNOWN;
  if (state !== "proved" && state !== "yours") return UNREADABLE;
  const name = ownString(value, "name")?.slice(0, NAME_LIMIT);
  const picture = ownString(value, "picture");
  const principal = ownString(value, "principal");
  const profileSpace = ownString(value, "profileSpace");
  return {
    state,
    name,
    // An absolute path on this origin. `//host` names another origin.
    picture: picture && /^\/[^/\\]/.test(picture) ? picture : undefined,
    principal: state === "proved" && principal && parseDid(principal)
      ? principal
      : undefined,
    profileSpace: state === "proved" && profileSpace && parseDid(profileSpace)
      ? profileSpace
      : undefined,
    inPeople: Object.getOwnPropertyDescriptor(value, "inPeople")?.value ===
      true,
  };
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
    const written = "address" in reference ? reference.address : "";
    return {
      state: "unknown",
      name: written || "Not in your people",
      initial: "",
      ring: "",
      title: (written ? written + " — " : "") + "not in your people",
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
      title: name + " — proved Fabric profile",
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
  #batch = 0;
  #stop: (() => void) | undefined;
  /** Whether the host's subscription names the references watched now. */
  #subscribed = true;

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
      this.#subscribed = false;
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
      this.#subscribed = false;
      if (!this.#queued.size) queueMicrotask(() => this.#flush());
    };
  }

  #ask(key: string) {
    if (!this.#queued.size) queueMicrotask(() => this.#flush());
    this.#queued.add(key);
  }

  /** Tells the host which references are drawn now. */
  #subscribe() {
    if (this.#subscribed) return;
    this.#subscribed = true;
    this.#stop?.();
    this.#stop = this.#watched.size
      ? this.#provider.subscribe?.(
        [...this.#watched.values()].map((entry) => entry.reference),
        () => {
          for (const key of this.#watched.keys()) this.#ask(key);
        },
      )
      : undefined;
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

/** Makes `provider` answer the faces drawn under `root`. */
export function providePeople(root: Node, provider?: PeopleProvider) {
  if (provider) provided.set(root, new People(provider));
  else provided.delete(root);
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
