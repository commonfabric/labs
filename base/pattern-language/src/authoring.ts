/** TypeScript authoring declarations and availability guards for compiled rows. */

import type { JSXElement } from "@commonfabric/api";
import type { Integrity } from "@commonfabric/api/cfc-authoring";

import type { GuestContract, GuestGrant, Profile } from "../guest/contract.ts";
import {
  checkPlainEvalIntegrity,
  readPlainMembers,
  readPlainPresence,
  readPlainPrincipal,
  readPlainRole,
} from "./plain-eval.ts";

declare const blob: unique symbol;
declare const principal: unique symbol;
declare const wish: unique symbol;
declare const scope: unique symbol;
declare const defaultValue: unique symbol;
declare const statement: unique symbol;
declare const field: unique symbol;
declare const verb: unique symbol;
declare const instance: unique symbol;

/** A file in this space. Only its media type and byte length are readable. */
export type BlobRef = {
  readonly [blob]: true;
  readonly type: string;
  readonly size: number;
};

/** An opaque identity obtained from context or a row. */
export type Principal = { readonly [principal]: true };

declare const defaultUI: unique symbol;

/** The default view and the keys for target-specific presentations. */
export declare const UI: typeof defaultUI & {
  /** Additional targets are identified by their static property names. */
  readonly [target: string]: symbol;

  /** Web clients use this view when present and fall back to the default. */
  readonly web: unique symbol;

  /** View for a terminal client. */
  readonly terminal: unique symbol;

  /** View for a SwiftUI client. */
  readonly swiftUI: unique symbol;
};

/** Presentation keys carry JSX independently of the stored data fields. */
type ViewKey =
  | typeof defaultUI
  | typeof UI.web
  | typeof UI.terminal
  | typeof UI.swiftUI;

/** Optional views on an explicitly declared output. */
type Presentations = { readonly [Key in ViewKey]?: JSXElement };

/** TypeScript merges computed keys into one symbol index. Only include
 * values of the native data outputs that the result explicitly names. */
type NativeKey =
  | typeof UIterminal
  | typeof UIswift
  | typeof UIandroid
  | typeof UIwidget
  | typeof UIgpu;

// A native presenter can forward its provider as the default view.
type NativeValues<
  T,
  Keys extends keyof Explicit<T> = NativeKey & keyof Explicit<T>,
> = [Keys] extends [never] ? never : Explicit<T>[Keys] | InstanceRef<object>;

type ComputedViews<Native = never> =
  | { readonly [key: symbol]: JSXElement | Native | undefined }
  | {
    readonly [TITLE]: string | undefined;
    readonly [key: symbol]: JSXElement | Native | string | undefined;
  }
  | {
    readonly [instance]: true;
    readonly [key: symbol]: JSXElement | Native | string | true | undefined;
  };

/** The terminal view supplied by a presentation. */
export const UIterminal: unique symbol = Symbol("UIterminal");

/** The SwiftUI view supplied by a presentation. */
export const UIswift: unique symbol = Symbol("UIswift");

/** A presentation for the Android host. */
export const UIandroid: unique symbol = Symbol("UIandroid");

/** A read-only presentation for a system widget. */
export const UIwidget: unique symbol = Symbol("UIwidget");

/** A presentation for a programmable GPU surface. */
export const UIgpu: unique symbol = Symbol("UIgpu");

/** Plain text supplied to the host by the mounted pattern. */
export const TITLE: unique symbol = Symbol("TITLE");

/** Structural row type. The compiler checks the origin of the reference. */
export type RowRef = object & {
  readonly [field]?: never;
  readonly [verb]?: never;
  readonly bind?: never;
};

declare const opened: unique symbol;

/** A handler result that the gesturing client may open after commit. */
export type Opened<T extends RowRef | InstanceRef<object>> = T & {
  readonly [opened]: true;
};

/** Returns the reference unchanged in plain evaluation. */
export function open<T extends RowRef | InstanceRef<object>>(
  target: T,
): Opened<T> {
  return target as Opened<T>;
}

type NonNullValue = NonNullable<unknown> | undefined;

type Scope<T, Kind> = T & ({ readonly [scope]?: Kind } | undefined);

/** Reads a named root export when the caller supplies no binding. */
export type Wish<T, From extends "home" | "space", Name extends string> =
  & T
  & ({ readonly [wish]?: readonly [From, Name] } | undefined);

/** A field with one value for the space. */
export type PerSpace<T extends NonNullValue> = Scope<T, "space">;

/** A field whose value follows a principal across sessions. */
export type PerUser<T extends NonNullValue> = Scope<T, "user">;

/** A field whose value belongs to a single session. */
export type PerSession<T extends NonNullValue> = Scope<T, "session">;

/** A session's ephemeral publication, cleared by assigning `undefined`. */
export type Presence<T extends NonNullValue> = Scope<T, "presence"> | undefined;

/** Required component attributes for a guest declaration (LANG-134). */
type GuestProps<C extends GuestContract> =
  & C["inputs"]
  & {
    [K in keyof C["verbs"] as K extends string ? `on${Capitalize<K>}` : never]:
      | ((event: C["verbs"][K]) => void)
      | C["verbs"][K];
  }
  & {
    [K in keyof C["presence"]]: Presence<C["presence"][K] & NonNullValue>;
  }
  & {
    [K in keyof C as K extends "self" | "participants" ? K : never]:
      | true
      | (K extends "self" ? Profile & C[K] : readonly (Profile & C[K])[]);
  }
  & {
    title?: string;
    "aria-label"?: string;
    "aria-describedby"?: string;
  };

/** Declares a sandboxed component from files relative to this module. */
export declare function guest<C extends GuestContract>(files: {
  document: string;
  script: string;
  assets?: string;
  grants?: readonly GuestGrant[];
}): (props: GuestProps<C>) => JSXElement;

/** All current entries of this field, including the viewer's own tab. */
export function present<T extends NonNullValue>(field: Presence<T>): readonly {
  readonly principal: Principal;
  readonly own: boolean;
  readonly value: Exclude<T, undefined>;
}[] {
  return readPlainPresence(field) as readonly {
    principal: Principal;
    own: boolean;
    value: Exclude<T, undefined>;
  }[];
}

/** A field whose value starts at `Value`. */
export type Default<
  T extends NonNullValue,
  Value extends (T extends Text ? string : T) & StoredTypeCheck<T>,
> =
  & T
  & StoredTypeCheck<Value>
  & ({ readonly [defaultValue]?: Value } | undefined);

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

/** A non-callable marker for a verb whose event contains `null`. */
interface InvalidVerb {
  /** Distinguishes the marker from a bound handler. */
  readonly [verb]: false;
}

/** Named keys, excluding the index TypeScript infers for computed symbols. */
type Explicit<T> = {
  [Key in keyof T as symbol extends Key ? never : Key]: T[Key];
};

/** Finds explicit nulls in data, including writable fields and verb events. */
type ContainsNull<T, Seen = never> = unknown extends T ? false
  : T extends null | InvalidVerb ? true
  : T extends Seen ? false
  : T extends { readonly [field]: true; get(): infer Value }
    ? ContainsNull<Value, Seen | T>
  : T extends (...args: never[]) => unknown
    ? T extends { readonly [verb]: unknown }
      ? ContainsNull<Parameters<T>[0], Seen | T>
    : false
  : T extends readonly (infer Element)[] ? ContainsNull<Element, Seen | T>
  : T extends object ?
      | {
        [Key in keyof Explicit<T>]-?: Key extends ViewKey | "__ct_cfc__" ? false
          : ContainsNull<T[Key], Seen | T>;
      }[keyof Explicit<T>]
      | (symbol extends keyof T
        ? ContainsNull<Exclude<T[symbol], JSXElement>, Seen | T>
        : false)
  : false;

/** Whether a data type can be stored without admitting `null`. */
type IsStoredType<T> = true extends ContainsNull<T> ? false : true;

/** Makes a declaration with a nullable data type uncallable. */
type StoredTypeCheck<T> = IsStoredType<T> extends true ? unknown : never;

type OptionalCreationFields<Row> = {
  [Key in keyof Row]-?: undefined extends Row[Key] ? Key
    : [Row[Key]] extends [never] ? never
    : Row[Key] extends Writable<infer T>
      ? typeof defaultValue extends keyof T ? Key : never
    : typeof wish extends keyof Row[Key] ? Key
    : typeof defaultValue extends keyof Row[Key] ? Key
    : never;
}[keyof Row];

// A reference inserted into a collection already has its instance identity.
type NewRow<Row> = Row extends InstanceRef<object> ? Row
  : Row extends Statement
    ? PatternInput<Omit<Row, keyof Statement>> & { readonly issuer?: never }
  : PatternInput<Row>;

/** Ordered stored rows, with insertion and removal by row identity in handlers. */
export type Collection<Row extends object> =
  & StoredTypeCheck<Row>
  & Array<Row>
  & {
    push(...rows: (Row | NewRow<Row>)[]): number;
    remove(row: Row): void;
    insertBefore(row: Row | NewRow<Row>, anchor: Row): void;
    insertAfter(row: Row | NewRow<Row>, anchor: Row): void;
    moveBefore(row: Row, anchor: Row): void;
    moveAfter(row: Row, anchor: Row): void;
  };

/** An instance reference exposing the fields and verbs of an interface. */
export type InstanceRef<Interface extends object> =
  & Interface
  & {
    readonly [instance]: true;
    readonly [TITLE]?: string | undefined;
  }
  // TypeScript gives computed UI keys a symbol index. Keep it separate
  // from the brand and title when matching an optional view contract.
  & { readonly [key: symbol]: JSXElement | undefined };

/** A collection of instance references read through a common interface. */
export type Members<Interface extends object> = Collection<
  InstanceRef<Interface>
>;

/** A row of a member's interface, with availability tracked independently per field. */
export type InterfaceRow<Interface> = {
  [Key in keyof Interface]: Available<Interface[Key]>;
};

type StateField<T> = T extends (infer Row)[]
  ? [Row] extends [object] ? Collection<Row> & T : T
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

  /** The authenticated signing key, including when it acts for the issuer. */
  readonly sessionKey: Principal;

  readonly time: number;
  readonly utcDay: number;
  /** Draws the next admitted random value in [0, 1). */
  readonly random: () => number;
  readonly owner?: object;
}

/** A handler bound to its state and exposed for a later event. */
export type Verb<Event> = IsStoredType<Event> extends true
  ? ((event: Event) => void) & { readonly [verb]: true }
  : InvalidVerb;

/**
 * Reads the viewer's role in this space or the space containing `ref`.
 * A reader, writer, or owner gets the space's label. A sender's role and
 * a refusal are confidential to the viewer. The label of `ref` also applies.
 */
export function myRole(ref?: object): "sender" | "reader" | "writer" | "owner" {
  return readPlainRole(ref);
}

/** Reads the current entries in the space containing the reference or this instance. */
export function members(ref?: object): readonly {
  readonly subject: Principal | undefined;
  readonly role: ReturnType<typeof myRole>;
}[] {
  return readPlainMembers(ref);
}

/** Runs a bound handler once for each new entry in the current space. */
export declare function onInsert(
  rows: ReturnType<typeof members>,
  handler: Verb<ReturnType<typeof members>[number]>,
): void;

/** Reads the one subject attested by the projected label. */
export function principalOf(
  value: unknown,
  kind: "authored-by" | "represents-principal",
): Principal | undefined {
  return readPlainPrincipal(value, kind);
}

type IntegrityEvidence<Requirement extends readonly unknown[]> = {
  readonly __ct_cfc__?: Pick<
    NonNullable<Integrity<unknown, Requirement>["__ct_cfc__"]>,
    "meta"
  >;
};

// Ruling needed (LABEL-92): An integrity a reader requires.
/** Tests whether the read value carries the requested integrity. */
export function hasIntegrity<Requirement extends readonly unknown[]>(
  value: unknown,
): value is IntegrityEvidence<Requirement> {
  return checkPlainEvalIntegrity(value);
}

/**
 * Declares a synchronous handler with a caller-supplied event and runtime-supplied
 * context. The return type union also accepts callbacks explicitly typed as void.
 */
export declare function handler<Event, State extends object>(
  body:
    & ((
      event: Event,
      state: PatternState<State>,
      context: HandlerContext,
    ) => void | PlainData | Opened<RowRef | InstanceRef<object>> | undefined)
    & StoredTypeCheck<NoInfer<Event>>
    & StoredTypeCheck<NoInfer<State>>,
): (state: State) => Verb<Event>;

type PatternInput<Input> =
  & StoredTypeCheck<Input>
  & {
    [Key in keyof Omit<Input, OptionalCreationFields<Input>>]:
      Input[Key] extends Members<object> ? Input[Key] | [] : Input[Key];
  }
  & Partial<Pick<Input, OptionalCreationFields<Input>>>;

/** All keys that may be supplied when binding inputs. */
type BoundKeys<Bound> = Bound extends unknown ? keyof Bound : never;

type BoundInputs<Input, Bound> = {
  // A union can bind inputs only if every branch supplies the same keys.
  [Key in BoundKeys<Bound>]-?: Key extends keyof Input ? Input[Key]
    : never;
};

/** A callable reference to a pattern with its remaining inputs and minimum exports. */
export interface PatternRef<Input, Output extends object> {
  (input: PatternInput<Input>): InstanceRef<Output>;
  bind<const Bound extends object>(
    inputs: Bound & BoundInputs<Input, Bound> & StoredTypeCheck<NoInfer<Bound>>,
  ): PatternRef<Omit<Input, keyof Bound>, Output>;
}

/** A pattern reference that can be applied as a JSX element for its owning row. */
export type PerRowRef<Input, Output extends object> = PatternRef<Input, Output>;

/** A declared pattern is itself a reference to that pattern. */
export type Pattern<Input, Output extends object> = PatternRef<Input, Output>;

type StoredOutputValue =
  | string
  | number
  | boolean
  | bigint
  | symbol
  | undefined
  | (((...args: never[]) => unknown) & { readonly [verb]?: true })
  | { readonly [field]: true; get(): StoredOutputValue }
  | readonly StoredOutputValue[]
  | StoredOutput;

/** Recursive context for a result without declared output fields. */
type StoredOutput = {
  readonly [Key in string | symbol]: Key extends symbol
    ? JSXElement | string | true | undefined
    : StoredOutputValue;
};

/** Gives broad output fields a stored shape and preserves callable fields. */
type StoredOutputField<Value> = unknown extends Value ? StoredOutputValue
  : Value extends (...args: never[]) => unknown ? Value
  : Value extends object
    ? [keyof Value] extends [never] ? Value & StoredOutputValue
    : StoredOutputFields<Value>
  : Value;

/** Checks only declared fields, preserving optional fields and tuple positions. */
type StoredOutputFields<Value> = {
  [Key in keyof Value]: Key extends ViewKey | "__ct_cfc__" ? Value[Key]
    : StoredOutputField<Value[Key]>;
};

/** Context for each branch of the body's result, including view and metadata. */
type PatternOutput<Output> = Output extends unknown ?
    & Explicit<Output>
    & { readonly [TITLE]?: string | undefined }
    & Presentations
    & ([keyof Output] extends [never] ? StoredOutput & ComputedViews
      : StoredOutputFields<Explicit<Output>> & {
        readonly __ct_cfc__?: unknown;
      })
  : never;

/**
 * Declares a pattern whose body can be evaluated for a viewer.
 * Inference checks the body's full return type. Explicit output declarations
 * check their declared fields. Broadly typed fields and keyless results give
 * the return value a recursive context for stored data.
 */
export declare function pattern<
  Input extends object,
  Output extends object,
  Body extends (input: PatternState<Input>, context: PatternContext) => Output,
>(
  body:
    & ((
      input: PatternState<Input>,
      context: PatternContext,
    ) => Output & Presentations & { readonly [TITLE]?: string | undefined })
    & Body
    & StoredTypeCheck<NoInfer<Input>>
    & StoredTypeCheck<NoInfer<Output>>
    & StoredTypeCheck<NoInfer<ReturnType<Body>>>
    & (symbol extends keyof ReturnType<Body>
      ? ReturnType<Body> extends ComputedViews<NativeValues<ReturnType<Body>>>
        ? unknown
      : never
      : unknown),
): Pattern<Input, Output>;
export declare function pattern<
  Input extends object,
  Output extends object = object,
>(
  body:
    & ((
      input: PatternState<Input>,
      context: PatternContext,
    ) => NoInfer<PatternOutput<Output>>)
    & StoredTypeCheck<NoInfer<Input>>
    & StoredTypeCheck<NoInfer<Output>>
    & (typeof TITLE extends keyof Explicit<Output> ? never : unknown),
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

/** Tests whether a value carries no unavailable reason. */
export function isReady<T>(value: T | Unavailable): value is T {
  return !isUnavailable(value);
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

/** A UTF-16 replacement in the version read by the handler. */
export interface TextChange {
  /** First replaced code unit. */
  from: number;

  /** Exclusive end. */
  to: number;

  /** Replacement text. */
  insert: string;
}

/** A persistent position that moves with its source field. */
export type Anchor = { readonly offset: number };

/** A half-open highlight in a stored text field. */
export type TextRange = { readonly from: number; readonly to: number };

/** Positions indexed by the identifier of their holding field. */
export type FieldAnchors = ReadonlyMap<string, number>;

/** A stored string with versioned edits and persistent positions. */
export type Text = string & {
  /** Number of committed edits. */
  readonly version: number;

  /** Replaces disjoint ranges in the handler's snapshot. */
  applyChanges(changes: readonly TextChange[]): void;

  /** Makes a position, optionally from an earlier selection. */
  anchor(offset: number, version?: number): Anchor;

  /** Makes a highlight, optionally from an earlier selection. */
  range(from: number, to: number, version?: number): TextRange;
};

/** Reads the offsets attached to a stored text field. */
export declare function anchorsOf(field: Text): FieldAnchors;

/** A demand read at a repeatable destination configured by the host. */
interface DemandOptions {
  /** Installed destination name. */
  sink?: string;

  /** Permission to issue requests from a view. */
  allow_demand?: true;

  /** Repeatability declaration checked against the installation. */
  repeatable?: true;

  /** Duration of one cache bucket, in milliseconds. */
  freshness_interval_ms?: number;

  /** Maximum requests per second at this site and label class. */
  maxRequests?: number;
}

/** An inert reply to a demand request. */
interface DemandResult<T> {
  /** True until the current request settles. */
  pending: boolean;

  /** Value decoded against the declared type. */
  result?: T;

  /** Failure reported instead of a result. */
  error?: string;
}

type IssuePart = string | number | boolean | Principal | RowRef;
type IssueKey = IssuePart | Readonly<Record<string, IssuePart>>;

/**
 * Sends a defined event once per site, owning row, scope and key. The event
 * runs as the person whose act caused it, but it is not their own writing: an
 * `AuthoredByCurrentUser` field keeps the author that a value already has when
 * the handler stores the value unchanged, and otherwise has none.
 */
export declare function once<Event>(
  target: ((event: Event) => void) & { readonly [verb]: true },
  event: NoInfer<Event> | undefined,
  key?: IssueKey,
): DemandResult<boolean>;
export declare function once<Result = never>(
  target: ((event: never) => void) & { readonly [verb]: true },
  event: [Result] extends [never] ? never : NonNullValue,
  key?: IssueKey,
): DemandResult<Result>;

/** A scoped harness request. Inputs remain references until the run reads them. */
interface AgentRequest {
  prompt: string | readonly string[];
  inputs?: Readonly<
    Record<string, RowRef | readonly RowRef[] | InstanceRef<object>>
  >;
  tools?: readonly string[];
  profile?: string;
  progress?: boolean;
  key?: IssueKey;
  ceiling?: readonly Principal[];
}

/** The latest milestone stays available after the run settles. */
interface AgentResult<T> extends DemandResult<T> {
  progress?: { message: string; sequence: number; time: number };
}

/** Requests one harness run for each defined request and issue key. */
export declare function agent<Result>(
  request: AgentRequest | undefined,
): AgentResult<Result>;

/** JSON data with optional object members. */
type PlainData =
  | string
  | number
  | boolean
  | readonly PlainData[]
  | { readonly [key: string]: PlainData | undefined };

/** Rejects capabilities and nulls in nested replies, including array items. */
type InvalidReply<T> = T extends string | number | boolean ? false
  : T extends readonly (infer Item)[] ? InvalidReply<Item>
  : T extends object ? typeof instance extends keyof T ? true
    : typeof field extends keyof T ? true
    : T extends (...args: never[]) => unknown ? true
    : {
      [K in keyof T]-?: InvalidReply<Exclude<T[K], undefined>>;
    }[keyof T]
  : true;

/** Requires a concrete plain reply. */
type ReplyCheck<T> = true extends InvalidReply<T> ? never : unknown;

/** A prompt for a model installed by the host. */
interface Generation extends DemandOptions {
  /** Text to complete. */
  prompt: string | undefined;

  /** Plain data supplied alongside the prompt. */
  context?: PlainData;

  /** Instructions included in the model request. */
  system?: string;

  /** Model name allowed by the destination. */
  model?: string;

  /** Generation limit. */
  maxTokens?: number;
}

/** Requests the text field of a model response. */
export declare function generateText(request: Generation): DemandResult<string>;

/** Decodes a structured model response as plain stored data. */
export declare function generateObject<T extends object>(
  request: Generation & ReplyCheck<T>,
): DemandResult<T>;

/** Reads text at a path relative to the installed HTTP destination. */
export declare function fetchText(
  request: DemandOptions & { url: string | undefined },
): DemandResult<string>;

/** Decodes a GET response against its declared data type. */
export declare function fetchJson<T>(
  request: DemandOptions & { url: string | undefined } & ReplyCheck<T>,
): DemandResult<T>;

/** Reads a repeatable GET or enqueues a mutation from a handler. */
export declare function fetch(
  request: DemandOptions & { url: string; method?: "GET" },
): DemandResult<string>;
export declare function fetch(
  request: {
    sink?: string;
    url: string;
    method: "POST" | "PUT" | "DELETE" | "PATCH";
    body?: string;
    repeatable?: false;
  },
): void;

/** A bound action or a read from the same instance's exports. */
type DialogTool =
  | ((event: never) => unknown)
  | { kind: "view"; view: string | ((parameters: never) => unknown) };

/** Messages and bound actions of one durable dialog. */
export declare function llmDialog(options: {
  /** Installed model destination. */
  sink?: string;

  /** Model name allowed by the destination. */
  model?: string;

  /** Text sent with each turn. */
  system?: string;

  /** Limits per dialog and per person message. */
  budget?: {
    turns?: number;
    stepsPerTurn?: number;
    hops?: number;
    chargePerRequest?: number;
    chargeLimit?: number;
  };

  /** Tools selected from the pattern's own exports. */
  tools?: Record<string, DialogTool>;
}): {
  /** Conversation in turn order. */
  messages: { role: string; state: string; text: string }[];

  /** A model turn or tool call is in progress. */
  pending: boolean;

  /** Starts a turn. */
  addMessage: Verb<{ text: string }>;

  /** Stops the pending turn. */
  stop: Verb<Record<never, never>>;

  /** Cancels pending work and empties the conversation. */
  clear: Verb<Record<never, never>>;
};

/** Requires evidence on an instance export reached from the event row. */
export type RequiresMemberIntegrity<
  Row,
  Member extends keyof Row,
  Export extends string,
  Evidence,
> = Row;

/** A User atom bound to a principal or roster input of this instance. */
export type UserRole<Input extends string> = {
  type: "https://commonfabric.org/cfc/atom/User";
  subject: { input: Input };
};

/** Lets a listing omit a withheld row. Aggregates still require every row. */
export type AllowListingSkip<T> = T;

/** Requests omission on this listing, subject to each source's permission. */
export function listWithSkip<T>(rows: readonly T[]): readonly T[] {
  return rows;
}

/** Withholds a projected value when its source lacks the required evidence. */
export function requireIntegrity<Requirement extends readonly unknown[]>(
  value: string,
): string {
  if (!hasIntegrity<Requirement>(value)) {
    throw new Error("Missing integrity evidence.");
  }
  return value;
}
