/** TypeScript declarations for compiled-row pattern authors. */

declare const principal: unique symbol;
declare const scope: unique symbol;
declare const defaultValue: unique symbol;
declare const statement: unique symbol;
declare const field: unique symbol;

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
  set(value: T): void;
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
export type Verb<Event> = (event: Event) => void;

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

/** A composition from inputs to exported values, verbs, and a view. */
export type Pattern<Input, Output> = (input: PatternInput<Input>) => Output;

/** Declares a pattern whose body can be evaluated for a viewer. */
export declare function pattern<
  Input extends object,
  Output extends object = object,
>(
  body: (input: PatternState<Input>, context: PatternContext) => Output,
): Pattern<Input, Output>;
