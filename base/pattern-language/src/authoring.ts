/** TypeScript authoring declarations and availability guards for compiled rows. */

import type { Integrity } from "@commonfabric/api/cfc-authoring";

declare const principal: unique symbol;
declare const scope: unique symbol;
declare const defaultValue: unique symbol;
declare const statement: unique symbol;
declare const field: unique symbol;
declare const verb: unique symbol;
declare const instance: unique symbol;

/** An opaque identity obtained from context or a row. */
export type Principal = { readonly [principal]: true };

/** The slot for a pattern's view in its result. */
export declare const UI: unique symbol;

type Scope<T, Kind> =
  & T
  & (
    { readonly [scope]?: Kind } | Extract<T, null | undefined>
  );

/** A field with one value for the space. */
export type PerSpace<T> = Scope<T, "space">;

/** A field whose value follows a principal across sessions. */
export type PerUser<T> = Scope<T, "user">;

/** A field whose value belongs to a single session. */
export type PerSession<T> = Scope<T, "session">;

/** A field whose value starts at `Value`. */
export type Default<T, Value extends T> =
  & T
  & (
    { readonly [defaultValue]?: Value } | Extract<T, null | undefined>
  );

/** The compiler's request to keep a derived collection. */
export type Kept<T> = T;

/** A row whose issuer is assigned by the event that creates it. */
export interface Statement {
  readonly [statement]: true;
  readonly issuer: Principal;
}

/** A reference to an existing field, with writes checked on commit. */
export interface Writable<T> {
  readonly [field]: true;
  get(): T;
  readonly set: (value: T) => void;
}

type OptionalCreationFields<Row> = {
  [Key in keyof Row]-?: undefined extends Row[Key] ? Key
    : [NonNullable<Row[Key]>] extends [never] ? never
    : typeof defaultValue extends keyof NonNullable<Row[Key]> ? Key
    : never;
}[keyof Row];

type NewRow<Row> = Row extends Statement
  ? PatternInput<Omit<Row, keyof Statement>> & { readonly issuer?: never }
  : PatternInput<Row>;

/** Ordered stored rows, with insertion and removal by row identity in handlers. */
export type Collection<Row extends object> = Array<Row> & {
  push(...rows: (Row | NewRow<Row>)[]): number;
  remove(row: Row): void;
  insertBefore(row: Row | NewRow<Row>, anchor: Row): void;
  insertAfter(row: Row | NewRow<Row>, anchor: Row): void;
  moveBefore(row: Row, anchor: Row): void;
  moveAfter(row: Row, anchor: Row): void;
};

/** An instance reference exposing the fields and verbs of an interface. */
export type InstanceRef<Interface extends object> = Interface & {
  readonly [instance]: true;
};

/** A collection of instance references read through a common interface. */
export type Members<Interface extends object> = Collection<
  InstanceRef<Interface>
>;

/** A row of a member's interface, with availability tracked independently per field. */
export type InterfaceRow<Interface> = {
  [Key in keyof Interface]: Available<Interface[Key]>;
};

type StateField<T> = T extends (infer Row)[]
  ? [Row] extends [object] ? T & Collection<Row> : T
  : T;

/** The fields available while a pattern or handler is running. */
export type PatternState<Input> = {
  [Key in keyof Input]: StateField<Input[Key]>;
};

/** The context available to derived values. */
export interface PatternContext {
  readonly viewer: Principal;
  readonly utcDay: number;
}

/** The replayable context supplied to a handler by the runtime. */
export interface HandlerContext {
  readonly issuer: Principal;
  readonly time: number;
  readonly utcDay: number;
  /** Draws the next admitted random value in [0, 1). */
  readonly random: () => number;
  readonly owner?: object;
}

/** A handler bound to its state and exposed for a later event. */
export type Verb<Event> = ((event: Event) => void) & {
  readonly [verb]: true;
};

type IntegrityEvidence<Requirement extends readonly unknown[]> = {
  readonly __ct_cfc__?: Pick<
    NonNullable<Integrity<unknown, Requirement>["__ct_cfc__"]>,
    "meta"
  >;
};

// Ruling needed (LABEL-92): An integrity a reader requires.
/** Tests whether the read value carries the requested integrity. */
export declare function hasIntegrity<Requirement extends readonly unknown[]>(
  value: unknown,
): value is IntegrityEvidence<Requirement>;

/** Declares a handler with a caller-supplied event and runtime-supplied context. */
export declare function handler<Event, State extends object>(
  body: (
    event: Event,
    state: PatternState<State>,
    context: HandlerContext,
  ) => void,
): (state: State) => Verb<Event>;

type PatternInput<Input> =
  & Omit<Input, OptionalCreationFields<Input>>
  & Partial<Pick<Input, OptionalCreationFields<Input>>>;

type BoundInputs<Input, Bound> = {
  [Key in keyof Bound]-?: Key extends keyof Input ? Input[Key] : never;
};

/** A callable reference to a pattern with its remaining inputs and minimum exports. */
export interface PatternRef<Input, Output extends object> {
  (input: PatternInput<Input>): InstanceRef<Output>;
  bind<const Bound extends object>(
    inputs: Bound & BoundInputs<Input, Bound>,
  ): PatternRef<Omit<Input, keyof Bound>, Output>;
}

/** A pattern reference that can be applied as a JSX element for its owning row. */
export type PerRowRef<Input, Output extends object> = PatternRef<Input, Output>;

/** A declared pattern is itself a reference to that pattern. */
export type Pattern<Input, Output extends object> = PatternRef<Input, Output>;

/** Declares a pattern whose body can be evaluated for a viewer. */
export declare function pattern<
  Input extends object,
  Output extends object = object,
>(
  body: (input: PatternState<Input>, context: PatternContext) => Output,
): Pattern<Input, Output>;

const unavailableValue: unique symbol = Symbol();

/** A viewer-visible reason for an unavailable input. */
export type UnavailableReason =
  | { readonly reason: "pending" }
  | { readonly reason: "syncing" }
  | { readonly reason: "refused" }
  | {
    readonly reason: "error";
    readonly kind: string;
    readonly message: string;
  }
  | { readonly reason: "obsolete"; readonly message?: string };

/** A fixture's representation of a reason that a value cannot be read. */
export type Unavailable<
  Reason extends UnavailableReason["reason"] = UnavailableReason["reason"],
> = Extract<UnavailableReason, { reason: Reason }> & {
  readonly [unavailableValue]: true;
};

/** An input or interface field that can report unavailability. */
export type Available<T> = T | Unavailable;

/** Represents a viewer-visible reason in a plain evaluation fixture. */
export function unavailable<const Detail extends UnavailableReason>(
  detail: Detail,
): Unavailable<Detail["reason"]>;
export function unavailable(detail: UnavailableReason): Unavailable {
  const reason = detail.reason;
  const mark = { [unavailableValue]: true } as const;
  switch (reason) {
    case "error":
      return Object.freeze({
        ...mark,
        reason,
        kind: detail.kind,
        message: detail.message,
      });
    case "obsolete":
      return Object.freeze(
        detail.message === undefined
          ? { ...mark, reason }
          : { ...mark, reason, message: detail.message },
      );
    case "pending":
    case "syncing":
    case "refused":
      return Object.freeze({ ...mark, reason });
    default:
      throw new TypeError("Unsupported unavailable reason");
  }
}

/** Tests whether a fixture input wraps an unavailable reason. */
export function isUnavailable(value: unknown): value is Unavailable {
  return typeof value === "object" && value !== null &&
    unavailableValue in value && value[unavailableValue] === true;
}

/** Tests whether a request has yet to settle. */
export function isPending(value: unknown): value is Unavailable<"pending"> {
  return isUnavailable(value) && value.reason === "pending";
}

/** Tests whether a source is loading or unreachable. */
export function isSyncing(value: unknown): value is Unavailable<"syncing"> {
  return isUnavailable(value) && value.reason === "syncing";
}

/** Tests whether a read was refused. */
export function isRefused(value: unknown): value is Unavailable<"refused"> {
  return isUnavailable(value) && value.reason === "refused";
}

/** Tests whether a computation failed and exposes its viewer-visible details. */
export function hasError(value: unknown): value is Unavailable<"error"> {
  return isUnavailable(value) && value.reason === "error";
}

/** Tests whether the source was retired and exposes any replacement guidance. */
export function isObsolete(value: unknown): value is Unavailable<"obsolete"> {
  return isUnavailable(value) && value.reason === "obsolete";
}
