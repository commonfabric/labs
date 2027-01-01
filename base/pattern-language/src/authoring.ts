/** TypeScript authoring declarations and availability guards for compiled rows. */

import type { JSXElement } from "@commonfabric/api";
import type { Integrity } from "@commonfabric/api/cfc-authoring";

import type { GuestContract, GuestGrant, Profile } from "../guest/contract.ts";

declare const blob: unique symbol;
declare const principal: unique symbol;
declare const wish: unique symbol;
declare const scope: unique symbol;
declare const defaultValue: unique symbol;
declare const statement: unique symbol;
declare const field: unique symbol;
declare const verb: unique symbol;
declare const reads: unique symbol;
declare const instance: unique symbol;

/** A file in this space. Only its media type and byte length are readable. */
export type BlobRef = {
  readonly [blob]: true;
  readonly type: string;
  readonly size: number;
};

/** An opaque identity obtained from context or a row. */
export type Principal = { readonly [principal]: true };

/** The membership change a control shows. Times are Unix milliseconds. */
export type Access =
  | {
    act: "give" | "invite";
    subject: Principal;
    role: "reader" | "writer" | "owner";
    space: string;
  }
  | {
    act: "give";
    subject: "everyone";
    role: "reader" | "writer";
    space: string;
  }
  | { act: "take"; subject: Principal | "everyone"; space: string }
  | { act: "delete"; space: string; members: number }
  | {
    act: "link";
    role: "reader" | "writer" | "owner";
    space: string;
    limit: number;
    until: number;
  };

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

/** Computed keys share a symbol index in TypeScript. Permit a title or
 * reference brand in that index only on results that carry the key. */
type ComputedViews =
  | { readonly [key: symbol]: JSXElement | undefined }
  | {
    readonly [TITLE]: string | undefined;
    readonly [key: symbol]: JSXElement | string | undefined;
  }
  | {
    readonly [instance]: true;
    readonly [key: symbol]: JSXElement | string | true | undefined;
  };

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

/** Returns the reference unchanged when the source runs as JavaScript. */
export function open<T extends RowRef | InstanceRef<object>>(
  target: T,
): Opened<T> {
  return target as Opened<T>;
}

type NonNullValue = NonNullable<unknown> | undefined;

// The marker admits `undefined` and `null`, so that the intersection keeps
// them in `T`.
type Scope<T, Kind> = T & ({ readonly [scope]?: Kind } | undefined | null);

/** Reads a named root export when the caller supplies no binding. */
export type Wish<T, From extends "home" | "space", Name extends string> =
  & T
  & ({ readonly [wish]?: readonly [From, Name] } | undefined | null);

/** A field with one value for the space. */
export type PerSpace<T> = Scope<T, "space">;

/** A field whose value follows a principal across sessions. */
export type PerUser<T> = Scope<T, "user">;

/** A field whose value belongs to a single session. */
export type PerSession<T> = Scope<T, "session">;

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
export declare function present<T extends NonNullValue>(
  field: Presence<T>,
): readonly {
  readonly principal: Principal;
  readonly own: boolean;
  readonly value: Exclude<T, undefined>;
}[];

/** A field whose value starts at `Value`. */
export type Default<T, Value extends (T extends Text ? string : T)> =
  & T
  & ({ readonly [defaultValue]?: Value } | undefined | null);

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

/** Named keys, excluding the index TypeScript infers for computed symbols. */
type Explicit<T> = {
  [Key in keyof T as symbol extends Key ? never : Key]: T[Key];
};

type OptionalCreationFields<Row> = {
  [Key in keyof Row]-?: undefined extends Row[Key] ? Key
    // A field that can only be null has no place for a marker.
    : [Row[Key]] extends [null | Writable<null>] ? never
    : Row[Key] extends Writable<infer T>
      ? typeof defaultValue extends keyof NonNullable<T> ? Key : never
    : typeof wish extends keyof NonNullable<Row[Key]> ? Key
    : typeof defaultValue extends keyof NonNullable<Row[Key]> ? Key
    : never;
}[keyof Row];

// A reference inserted into a collection already has its instance identity.
type NewRow<Row> = Row extends InstanceRef<object> ? Row
  : Row extends Statement
    ? PatternInput<Omit<Row, keyof Statement>> & { readonly issuer?: never }
  : PatternInput<Row>;

/** Ordered stored rows, with insertion and removal by row identity in handlers. */
export type Collection<Row extends object> =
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

  /**
   * Returns the start of the current period, in seconds since 1970. The period
   * is a literal of at least one minute, and it divides a day evenly. Periods
   * are counted from midnight UTC. An open page is evaluated again at the end of
   * each period.
   */
  readonly time: (
    period:
      | { readonly minutes: number; readonly hours?: never }
      | { readonly hours: number; readonly minutes?: never },
  ) => number;
}

/** The replayable context supplied to a handler by the runtime. */
export interface HandlerContext {
  readonly issuer: Principal;

  /** The authenticated signing key, including when it acts for the issuer. */
  readonly sessionKey: Principal;

  /**
   * The time of the event, in seconds since 1970. `new Date(time * 1000)` is
   * its date.
   */
  readonly time: number;

  /** The day of the event in UTC, in days since 1970. */
  readonly utcDay: number;

  /** Draws the next admitted random value in [0, 1). */
  readonly random: () => number;
  readonly owner?: object;
}

/** What a bound handler reads, for a type that has no call signature. */
type BoundReading<Event> = { readonly [reads]: (event: Event) => void };

/** A handler bound to its state and exposed for a later event. */
export type Verb<Event> =
  & ((event: Event) => void)
  & { readonly [verb]: true }
  & BoundReading<Event>;

/** Creates a space owned by the caller and returns its root instance. */
export declare function createSpace<Output extends object>(
  root: PatternRef<Record<never, never>, Output>,
): InstanceRef<Output>;

/** Changes membership in the same commit as the handler's other writes. */
export declare function space(): {
  /** Gives the displayed person the displayed role. */
  give(
    subject: Principal,
    role: "reader" | "writer" | "owner",
  ): void;
  give(subject: "everyone", role: "reader" | "writer"): void;

  /** Removes the displayed entry. */
  take(subject: Principal): void;
  take(subject: "everyone"): void;

  /** Removes the caller's own entry. */
  leave(): void;

  /** Deletes this space for all its members. */
  delete(): void;
};

/**
 * Reads the viewer's role in this space or the space containing `ref`.
 * A reader, writer, or owner gets the space's label. A sender's role and
 * a refusal are confidential to the viewer. The label of `ref` also applies.
 */
export declare function myRole(
  ref?: object,
): "sender" | "reader" | "writer" | "owner";

/**
 * Reads the current entries in the space containing the reference or this instance.
 * A change of a role moves no entry. The order means nothing to a person, so sort
 * the entries before you show them.
 */
export declare function members(ref?: object): readonly {
  readonly subject: Principal | undefined;

  /** The group identifier. Only `everyone` has neither a subject nor a group. */
  readonly group?: string;

  readonly role: ReturnType<typeof myRole>;
}[];

/** Runs a bound handler once for each new entry in the current space. */
export declare function onInsert(
  rows: ReturnType<typeof members>,
  handler: Verb<ReturnType<typeof members>[number]>,
): void;

/** One address in a header of a mail message. */
export interface MailAddress {
  name?: string;
  address: string;
}

/** A part of a mail message that is not its text. */
export interface MailAttachment {
  /** The name that the sender chose. It can hold a path. */
  filename?: string;
  mimeType: string;
  /** The name by which the HTML of the message refers to the part. */
  contentId?: string;
  content: Uint8Array;
}

/** What `parseMail` reads from a message. Texts are decoded. */
export interface Mail {
  /** Every header in the order of the message. */
  headers: { name: string; value: string }[];
  /** Whom the message names as its author. It does not prove who wrote it. */
  from: MailAddress[];
  replyTo: MailAddress[];
  to: MailAddress[];
  cc: MailAddress[];
  bcc: MailAddress[];
  subject?: string;
  /** The `Date` header. `decode<Temporal.Instant>` reads the time in it. */
  date?: string;
  messageId?: string;
  inReplyTo: string[];
  references: string[];
  /** The plain text, which can be only a part of what the HTML says. */
  text?: string;
  html?: string;
  attachments: MailAttachment[];
  /** What could not be read, in plain sentences. */
  problems: string[];
}

/**
 * Reads a mail message as RFC 5322 and MIME define it. A malformed message
 * gives the parts that could be read. Only a handler can call it.
 */
export declare function parseMail(raw: Uint8Array): Mail;

/**
 * Reads the one subject attested by the projected label. `"authored-by"` names
 * the person who wrote the value. `"authored-for"` names that person too, and
 * also the person for whom an agent wrote it.
 */
export declare function principalOf(
  value: unknown,
  kind: "authored-by" | "authored-for" | "represents-principal",
): Principal | undefined;

/** Gives the SHA-256 hash of the bytes, which has 32 bytes. */
export declare function sha256(bytes: Uint8Array): Uint8Array;

/**
 * Checks an item of parsed JSON against the type `T`. An item that does not
 * match gives the reason, and the other items are not affected.
 */
export declare function decode<T>(
  item: unknown,
):
  | { status: "fulfilled"; value: T }
  | { status: "rejected"; reason: string };

/**
 * Converts the visible content of an HTML document or fragment to Markdown.
 * Scripts, styles, comments and hidden elements are left out. Only a handler
 * can call it.
 */
export declare function htmlToMarkdown(html: string): string;

type IntegrityEvidence<Requirement extends readonly unknown[]> = {
  readonly __ct_cfc__?: Pick<
    NonNullable<Integrity<unknown, Requirement>["__ct_cfc__"]>,
    "meta"
  >;
};

// Ruling needed (LABEL-92): An integrity a reader requires.
/** Tests whether the read value carries the requested integrity. */
export declare function hasIntegrity<
  Requirement extends readonly unknown[],
>(value: unknown): value is IntegrityEvidence<Requirement>;

/**
 * Declares a synchronous handler with a caller-supplied event and runtime-supplied
 * context. The return type union also accepts callbacks explicitly typed as void.
 */
export declare function handler<Event, State extends object>(
  body: (
    event: Event,
    state: PatternState<State>,
    context: HandlerContext,
  ) => void | PlainData | Opened<RowRef | InstanceRef<object>> | undefined,
): (state: State) => Verb<Event>;

type PatternInput<Input> =
  & {
    [Key in keyof Omit<Input, OptionalCreationFields<Input>>]:
      Input[Key] extends Members<object> ? Input[Key] | [] : Input[Key];
  }
  & Partial<Pick<Input, OptionalCreationFields<Input>>>;

/** An input at creation. A collection also takes its first rows written out. */
type InputArgument<T> = T extends Members<object> ? T
  : T extends (infer Row)[]
    ? [Row] extends [object] ? T | readonly NewRow<Row>[] : T
  : T;

/** The arguments of a call that creates an instance. */
type PatternArguments<Input> = {
  [Key in keyof PatternInput<Input>]: Key extends keyof Input
    ? PatternInput<Input>[Key] | InputArgument<Input[Key]>
    : PatternInput<Input>[Key];
};

/** All keys that may be supplied when binding inputs. */
type BoundKeys<Bound> = Bound extends unknown ? keyof Bound : never;

type BoundInputs<Input, Bound> = {
  // A union can bind inputs only if every branch supplies the same keys.
  [Key in BoundKeys<Bound>]-?: Key extends keyof Input ? Input[Key]
    : never;
};

/** A callable reference to a pattern with its remaining inputs and minimum exports. */
export interface PatternRef<Input, Output extends object> {
  (input: PatternArguments<Input>): InstanceRef<Output>;
  bind<const Bound extends object>(
    inputs: Bound & BoundInputs<Input, Bound>,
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
  | null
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

/** Statements about a pattern as a whole. */
export interface PatternOptions {
  /**
   * States that an update of the runtime never loosens a label, a writer list, a
   * required gesture or an integrity floor of this pattern, or of a pattern that
   * it embeds. A save is refused if it keeps something that only a newer compiler
   * loosened. It is accepted if the source states the stricter form itself.
   */
  readonly runtimeUpdates: "never-relax";
}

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
    & (symbol extends keyof ReturnType<Body>
      ? ReturnType<Body> extends ComputedViews ? unknown : never
      : unknown),
  options?: PatternOptions,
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
    & (typeof TITLE extends keyof Explicit<Output> ? never : unknown),
  options?: PatternOptions,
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

/** Represents a viewer-visible reason when a fixture runs as JavaScript. */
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

/** A demand read at a repeatable service of the server. */
interface DemandOptions {
  /** Name of the service, `"http"` or `"model"` if left out. */
  sink?: string;

  /** Permission to issue requests from a view. */
  allow_demand?: true;

  /** Repeatability declaration checked against the installation. */
  repeatable?: true;

  /**
   * Duration of one cache bucket, in milliseconds. The shortest is 60000, one
   * minute.
   */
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
 * runs as the creator of the instance. With `once<PerUser<Result>>` each person
 * who may write has an event of their own, which runs as that person. Their own
 * change or first read sends it, and not one of somebody else. The person it
 * runs as has not written what the handler stores: an `AuthoredByCurrentUser`
 * field keeps the author of a value that is stored unchanged, and otherwise has
 * none.
 */
export declare function once<Event>(
  target: ((event: Event) => void) & { readonly [verb]: true },
  event: NoInfer<Event> | undefined,
  key?: IssueKey,
): DemandResult<boolean>;
export declare function once<Result = never>(
  target: ((event: never) => void) & { readonly [verb]: true },
  event: [Result] extends [never] ? never : unknown,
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
  /** Why the request ended without a result. The caller's message is in `.error`. */
  stopClass?:
    | "limit"
    | "gateway"
    | "canceled"
    | "configuration"
    | "refused"
    | "other";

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
  | null
  | readonly PlainData[]
  | { readonly [key: string]: PlainData | undefined };

/**
 * Rejects capabilities in nested replies, including array items, and a part
 * that can only be `null`.
 */
type InvalidReply<T> = [T] extends [null] ? true
  : T extends string | number | boolean | null ? false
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

  /**
   * The name of a model that the service offers. Without it, the service
   * chooses the model.
   */
  model?: string;

  /** The length of the answer, 16,384 tokens if left out. */
  maxTokens?: number;

  /**
   * A value that was not used before asks again, also with the same prompt. An
   * earlier value shows the answer that was stored for it. The model does not
   * get the key.
   */
  key?: IssueKey;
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

/** The requested headers of a response. */
interface Headers<Name extends string> {
  /**
   * Returns a header, or `undefined` if the response has none with this name.
   * A header that the server sent several times is one text, joined by `, `.
   */
  get(name: Name): string | undefined;
}

/** A response of any status. */
interface Response<Name extends string> {
  /** The status code, such as 200 or 404. */
  readonly status: number;

  /** Whether the status is from 200 to 299. */
  readonly ok: boolean;

  /** The body as text. */
  readonly text: string;

  /** The headers that `responseHeaders` lists. */
  readonly headers: Headers<Name>;
}

/**
 * Reads a repeatable GET with its status and headers, or enqueues a mutation
 * from a handler.
 */
export declare function fetch<const Name extends string = never>(
  request: DemandOptions & {
    url: string | undefined;
    method?: "GET";

    /** The headers to return, from those that the destination allows. */
    responseHeaders?: readonly Name[];
  },
): DemandResult<Response<Name>>;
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
  /** Name of the model service, `"model"` if left out. */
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
export declare function requireIntegrity<
  Requirement extends readonly unknown[],
>(value: string): string;
