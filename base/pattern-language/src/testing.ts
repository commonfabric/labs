/** Authoring declarations for native compiled-row pattern tests (LIFE-83). */

import type { BlobRef, InstanceRef, Principal, Verb } from "./authoring.ts";

declare const step: unique symbol;
declare const selector: unique symbol;
declare const observation: unique symbol;
declare const subset: unique symbol;

/** A declaration interpreted in source order by the native runner. */
type Step = { readonly [step]: true };

/** A control in one instance's rendered view. */
type Selector = { readonly [selector]: "single" };

/** An intermediate selector path that cannot be observed or activated. */
type Matches = { readonly [selector]: "all" };

/** A rendered property evaluated by `sees()` in the acting session. */
type Observation<T> = { readonly [observation]: T };

/** A single match or every match in template order. */
type Property<T, All extends boolean> = Observation<
  All extends true ? readonly T[] : T
>;

/** Rendered properties and attributes exposed by the native test compiler. */
type Properties<All extends boolean> = {
  /** Number of matches, available only on the selector. */
  readonly count: All extends true ? Matches : Observation<number>;

  /** Text of the projected children. */
  readonly textContent: Property<string, All>;

  /** Serialized class attribute. */
  readonly className: Property<string, All>;

  /** Serialized inline style and individual declarations. */
  readonly style: Property<string, All> & {
    readonly [key: string]: Property<string, All>;
  };

  /** Empty state message. */
  readonly message: Property<string, All>;

  /** Link preview destination. */
  readonly url: Property<string, All>;

  /** Text claim on an authorship component. */
  readonly requiredTextIntegrity: Property<{
    kind: "authored-by";
    subject: string | Principal;
  }, All>;

  /** Confidentiality ceiling of a render boundary. */
  readonly maxConfidentiality: Property<readonly unknown[], All>;

  /** Verdict for the projected text and its labels. */
  readonly authorshipState: Property<
    "verified" | "unverified" | "unknown",
    All
  >;
} & {
  /** Other attributes carry scalar values. */
  readonly [attribute: string]: Property<string | number | boolean, All>;
};

/** A selector with observations for unique and repeated matches. */
type Control = Selector & Properties<false> & {
  /** Properties of every match. */
  readonly all: Matches & Properties<true>;
};

/** The exports visible to the principal performing this step. */
interface Reads {
  /** Reads a value or evaluates a parameterized query at this step. */
  read<T>(
    output: T extends
      | Selector
      | Matches
      | Observation<unknown>
      | ((...args: never[]) => unknown) ? never
      : T,
  ): T;
  read<P, R>(
    query: ((parameters: P) => R) & (R extends void ? never : unknown),
    parameters: NoInfer<P>,
  ): R;
}

/** A value fixed at authoring time or computed at the step. */
type AtStep<T> = T | ((context: Reads) => T);

/** Only stated fields participate, including inside lists. */
type Stated<T> = T extends readonly (infer R)[] ? readonly Stated<R>[]
  : T extends object ? { [K in keyof T]?: Stated<T[K]> }
  : T;

/** An unordered subset of the rows read. */
type Included<T> = { readonly [subset]: T };

/** A partial value or a subset of rows. */
type Match<T> =
  | Stated<T>
  | (T extends readonly (infer R)[] ? Included<Stated<R>> : never);

/** The compiler distinguishes a destructured read context from a predicate. */
type Expected<T> = Match<T> | ((value: T & Reads) => boolean | Match<T>);

/** A send commits unless the test states a refusal. */
interface Send<R> extends Step {
  /** Compares the committed result. */
  returns(expected: Expected<R>): Step;

  /** Requires a refusal of the given class. */
  refused(
    reason:
      | "invalid"
      | "not-found"
      | "expired"
      | "dependency"
      | "handler"
      | "policy"
      | "guard"
      | "evidence"
      | "budget"
      | "unavailable"
      | "role"
      | "session"
      | "unsupported",
  ): Step;
}

/** One principal acting in the test's isolated space. */
interface Actor extends Principal {
  /** Opens another session with the same identity and independent drafts. */
  session(name: string): Actor;

  /** Sends a typed event to a bound verb. */
  sends<V extends (event: never) => void>(
    verb: V & Verb<Parameters<V>[0]>,
    event: AtStep<NoInfer<Parameters<V>[0]>>,
  ): Send<ReturnType<V>>;

  /** Signs a review with this test principal's key in the isolated test space. */
  reviews<V extends (event: never) => void>(
    verb: V & Verb<Parameters<V>[0]>,
    event: AtStep<NoInfer<Parameters<V>[0]>>,
    action: string,
    trustedPattern: string,
    requiredEventIntegrity: readonly [string, ...string[]],
  ): Send<ReturnType<V>>;

  /** Compares a query result after binding its parameters. */
  sees<P, R>(
    query: ((parameters: P) => R) & (R extends void ? never : unknown),
    expected: NoInfer<Expected<R>>,
  ): {
    /** Supplies the caller's query parameters. */
    given(parameters: NoInfer<P>): Step;
  };

  /** Compares a view's current value. */
  sees<T>(
    output: T extends Selector | Matches | ((...args: never[]) => unknown)
      ? never
      : T,
    expected: NoInfer<Expected<T extends Observation<infer V> ? V : T>>,
  ): Step;

  /** Sets a visible field's value. */
  fills(target: Selector, value: AtStep<string | number | boolean>): Step;

  /**
   * Activates a visible control through its binding. With `at`, a pointer
   * presses at that place in the control, from 0 to 1 across and down. The
   * control is then a native element, as a component sends no place. Without
   * `at`, the press has no place, as one with the keyboard.
   */
  presses(
    target: Selector,
    options?: { at: readonly [x: number, y: number] },
  ): Step;

  /**
   * Requires the control to be absent for this principal. It fails if a pattern
   * that the page applies can show a control with this fixed name, because a test
   * does not draw it. A name that such a pattern computes is not noticed, and
   * neither is a control in a pattern that the page selects from a value.
   */
  lacks(target: Selector): Step;
}

/** The roles available when declaring a test. */
type Principals = Record<
  "owner" | "writer" | "reader" | "sender" | "stranger",
  (name: string) => Actor
>;

/** Declares an independent test with a fresh space and clock. */
export declare function test(
  name: string,
  fn: (t: Principals) => readonly Step[],
): void;

/** Advances the test clock in milliseconds or a sum of named units. */
export declare function wait(
  duration:
    | number
    | Partial<Record<"ms" | "seconds" | "minutes" | "hours" | "days", number>>,
): Step;

/** Selects a button by accessible name. */
export declare function button(
  name: string,
  instance?: InstanceRef<object>,
): Control;

/** Selects a text field by accessible name. */
export declare function field(
  name: string,
  instance?: InstanceRef<object>,
): Control;

/** Selects a control by role and accessible name. */
export declare function control(
  role: string,
  name: string,
  instance?: InstanceRef<object>,
): Control;

/** Requires the stated rows in any order and allows other rows. */
export declare function including<T>(rows: readonly T[]): Included<T>;

/** A test-space reference to UTF-8 content for exercising file handlers. */
export declare function mockFile(mediaType: string, content: string): BlobRef;

/**
 * Supplies one queued reply, in connector wire order, to a test sink. The
 * status and headers are for an HTTP request. A pattern receives only the
 * headers that its request lists. An `agent` run asks the sink `harness`, and
 * its reply is the result as JSON.
 */
export declare function mock(
  sink: string,
  response:
    | {
      ok: string;
      status?: number;
      headers?: Readonly<Record<string, string>>;
    }
    | { error: string },
): Step;
