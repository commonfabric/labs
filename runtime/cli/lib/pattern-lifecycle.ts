/**
 * Client for the pattern-lifecycle verbs
 * (docs/features/server-pattern-lifecycle.md). Under server execution the
 * serving runtime compiles, materializes or replaces, and commits a pattern;
 * what `cf` keeps is resolving the program from disk and sending it. A verb
 * goes as a `pattern.lifecycle` request on the space's memory session, which
 * reaches the process serving the space, and runs as the session's principal,
 * whom the server admits only as a writer of the space.
 */

import type { FabricPlainObject } from "@commonfabric/api";
import type { MemorySpace } from "@commonfabric/memory/interface";
import type { PatternLifecycleVerb } from "@commonfabric/memory/v2";
import type { PatternLifecycleRequirement } from "@commonfabric/memory/v2/client";
import type { RuntimeProgram } from "@commonfabric/runner";

/** How a verb reaches the serving side. */
export interface LifecycleClientConfig {
  /**
   * Sends a verb, with its arguments but without `space`, on the memory
   * session of `space`, as `IStorageManager.runPatternLifecycle()` does,
   * refusing it unsent for each of `requires` the connection it would go out
   * on does not advertise.
   */
  session: (
    space: MemorySpace,
    verb: PatternLifecycleVerb,
    body: FabricPlainObject,
    requires?: readonly PatternLifecycleRequirement[],
  ) => Promise<FabricPlainObject>;

  /**
   * Whether the lifecycle verbs of the deployment serving `space` take an
   * origin, as its memory server advertises (`patternLifecycleOrigins`, beside
   * `patternLifecycle`);
   * `undefined` where the connection cannot ask. Only a `false` refuses
   * early. What decides whether a `setsrc` carrying an origin is sent is the
   * connection it goes out on (`session`'s `requires`), which refuses it
   * unsent when that connection's server does not advertise the flag.
   */
  takesOrigins?: (space: MemorySpace) => Promise<boolean | undefined>;

  /**
   * Whether the `setsrc` and `follow` verbs of the deployment serving `space`
   * take a scope, as its memory server advertises (`patternLifecycleScopes`, beside
   * `patternLifecycle`).
   * A verb addressed at a scope is sent only when this answers `true`: a
   * server that takes none changes the piece's space instance instead.
   */
  takesScopes?: (space: MemorySpace) => Promise<boolean | undefined>;

  /**
   * Whether the `setsrc` verb of the deployment serving `space` takes a
   * revision pin and a revision id, as its memory server advertises
   * (`patternLifecycleRevisions`, beside
   * `patternLifecycle`). A `setsrc` carrying either is sent only
   * when this answers `true`: a server that takes neither drops them, and
   * would write unpinned under an id of its own.
   */
  takesRevisions?: (space: MemorySpace) => Promise<boolean | undefined>;

  /**
   * Whether the memory server of the deployment serving `space` serves the
   * lifecycle verbs at all (`patternLifecycle`); `undefined` where the
   * connection cannot ask. Only a `false` refuses early. A server that
   * serves none takes none of the fields the three answers above name,
   * whatever their own flags say, and those answer `false` for it.
   */
  servesLifecycle?: (space: MemorySpace) => Promise<boolean | undefined>;
}

/** The scope a served verb names a piece's requester instance at. */
export type ServedPieceScope = "user" | "session";

/** A content-addressed pattern pointer. */
export interface PatternRef {
  identity: string;
  symbol: string;
}

/**
 * One step the serving side timed while answering a request: `phase` names
 * it (`instantiate.queue`, `registration.delivery`), and `ms` is its elapsed
 * time in milliseconds.
 */
export interface ServedPhaseTiming {
  phase: string;
  ms: number;
}

/**
 * The refusal codes that settle a verb: the server decided it, and the verb
 * did nothing. Every other code, like a lost connection, leaves the outcome
 * unknown.
 */
const REFUSED_CODES: ReadonlySet<string> = new Set([
  "compile-failed",
  "forbidden",
  "incompatible",
  "invalid-request",
  "invalid-source",
  "lifecycle-unsupported",
  "origin-unreachable",
  "origin-unsupported",
  "payload-too-large",
  "pattern-not-found",
  "piece-not-found",
  "revision-exists",
  "revision-unsupported",
  "scope-unsupported",
  "server-execution-off",
  "setup-failed",
  "slug-taken",
  "source-moved",
]);

/**
 * A refusal the serving side answered with, or the memory client raised
 * before sending. `code` is the stable name for it.
 */
export class ServedLifecycleError extends Error {
  readonly #code: string;

  /** Constructs an instance for the refusal `code`. */
  constructor(code: string, message: string) {
    super(message);
    this.name = "ServedLifecycleError";
    this.#code = code;
  }

  /** The stable name for the refusal. */
  get code(): string {
    return this.#code;
  }

  /**
   * Whether the verb was decided without running, so that it did nothing and
   * a retry gets the same answer.
   */
  get refused(): boolean {
    return REFUSED_CODES.has(this.#code);
  }
}

/**
 * The program as the wire carries it. A resolved program holds nothing but
 * strings, and this projection is what keeps that true when the type grows
 * a field the server does not take.
 */
export function wireProgram(program: RuntimeProgram): {
  main: string;
  mainExport?: string;
  files: { name: string; contents: string }[];
  sourceRoots?: string[];
  dataFiles?: string[];
} {
  return {
    main: program.main,
    ...(program.mainExport === undefined
      ? {}
      : { mainExport: program.mainExport }),
    files: program.files.map(({ name, contents }) => ({ name, contents })),
    ...(program.sourceRoots === undefined
      ? {}
      : { sourceRoots: program.sourceRoots }),
    ...(program.dataFiles === undefined
      ? {}
      : { dataFiles: program.dataFiles }),
  };
}

/**
 * Sends `verb` on the memory session of the payload's space, with the rest of
 * the payload as its arguments, and returns its receipt.
 *
 * @throws ServedLifecycleError when the server refuses the verb, or the memory
 *   client refuses to send it.
 */
async function call<T>(
  config: LifecycleClientConfig,
  verb: PatternLifecycleVerb,
  { space, ...payload }: Record<string, unknown> & { space: MemorySpace },
  requires: readonly PatternLifecycleRequirement[] = [],
): Promise<T> {
  // Through JSON, so the arguments are plain data: what JSON decodes an
  // object to is a plain fabric object.
  const body: FabricPlainObject = JSON.parse(JSON.stringify(payload));
  try {
    return await (requires.length === 0
      ? config.session(space, verb, body)
      : config.session(space, verb, body, requires)) as T;
  } catch (error) {
    const code = error instanceof Error &&
        error.name === "PatternLifecycleRefusal"
      ? (error as Error & { code?: unknown }).code
      : undefined;
    if (typeof code === "string") {
      throw new ServedLifecycleError(code, (error as Error).message);
    }
    throw error;
  }
}

/**
 * What a verb carrying an origin needs of the connection it goes out on: a
 * server whose lifecycle verbs take none refuses `follow` unread and drops a
 * `setsrc` origin, detaching the piece.
 */
const originRequirement = (refusal: string): PatternLifecycleRequirement => ({
  flag: "patternLifecycleOrigins",
  code: "origin-unsupported",
  message: refusal,
});

/**
 * What a verb addressed at a scope needs of the connection it goes out on: a
 * server whose verbs take none reads past `scope` and changes the piece's
 * space instance.
 */
const scopeRequirement = (
  verb: "setsrc" | "follow",
): PatternLifecycleRequirement => ({
  flag: "patternLifecycleScopes",
  code: "scope-unsupported",
  message: `This deployment serves \`${verb}\` for a piece's space instance ` +
    "only, and this piece is addressed at a scope, so the change was " +
    "not sent.",
});

/**
 * What a `setsrc` carrying a revision pin or a revision id needs of the
 * connection it goes out on: a server whose `setsrc` takes neither reads past
 * both, so the update would land unpinned on the revision, under an id the
 * caller did not choose. `consequence` ends the refusal's message.
 */
const revisionsRequirement = (
  consequence = "so the update was not sent.",
): PatternLifecycleRequirement => ({
  flag: "patternLifecycleRevisions",
  code: "revision-unsupported",
  message: "This deployment's `setsrc` takes neither a revision pin " +
    "(--expect-revision) nor a revision id (--revision-id), " + consequence,
});

/**
 * Refuses, as `origin-unsupported` and before anything is sent, a verb that
 * carries an origin to a deployment whose lifecycle verbs take none
 * ({@link originRequirement}). What decides is the connection the verb goes
 * out on; this answers early where the deployment says so.
 */
async function refuseUntakenOrigin(
  config: LifecycleClientConfig,
  space: MemorySpace,
  refusal: string,
): Promise<void> {
  if (await config.takesOrigins?.(space) === false) {
    const { code, message } = originRequirement(refusal);
    throw new ServedLifecycleError(code, message);
  }
}

/**
 * Refuses, as `scope-unsupported` and before anything is sent, a verb
 * addressed at a scope to a deployment that does not say its verbs take one
 * ({@link scopeRequirement}).
 */
async function refuseUntakenScope(
  config: LifecycleClientConfig,
  space: MemorySpace,
  verb: "setsrc" | "follow",
): Promise<void> {
  if (await config.takesScopes?.(space) !== true) {
    const { code, message } = scopeRequirement(verb);
    throw new ServedLifecycleError(code, message);
  }
}

/**
 * Refuses, as `revision-unsupported` and before anything is sent, a `setsrc`
 * that carries a revision pin or a revision id to a deployment that does not
 * say its `setsrc` takes them ({@link revisionsRequirement}). `setsrc --check`
 * asks the same, so that it passes only an update the deployment would be
 * sent; the update itself is refused unsent too when the connection it goes
 * out on does not advertise them.
 */
export async function refuseUntakenRevisions(
  config: LifecycleClientConfig,
  space: MemorySpace,
  consequence?: string,
): Promise<void> {
  if (await config.takesRevisions?.(space) !== true) {
    const { code, message } = revisionsRequirement(consequence);
    throw new ServedLifecycleError(code, message);
  }
}

/** What a `setsrc` carrying an origin to a deployment that takes none is told. */
const SETSRC_ORIGIN_REFUSAL =
  "This deployment does not record an origin with `setsrc` yet, so the " +
  "update was not sent.";

/**
 * Refuses, before anything is sent, a `setsrc` the deployment serving `space`
 * says it would not take, as {@link setPieceSourceOnServer} sends it with
 * `fields`: a revision pin or id (`revision-unsupported`), a scope
 * (`scope-unsupported`), an origin (`origin-unsupported`), in that order, and
 * then a deployment that says it serves no lifecycle verb
 * (`lifecycle-unsupported`), the order the connection that sends the update
 * refuses in. The update runs this, and so does `setsrc --check` with the
 * fields the update would carry, so a check passes no update this refuses.
 * `consequence` ends a revision refusal's message.
 */
export async function refuseUnsendableSetsrc(
  config: LifecycleClientConfig,
  space: MemorySpace,
  fields: { revisions: boolean; scope: boolean; origin: boolean },
  consequence?: string,
): Promise<void> {
  if (fields.revisions) {
    await refuseUntakenRevisions(config, space, consequence);
  }
  if (fields.scope) await refuseUntakenScope(config, space, "setsrc");
  if (fields.origin) {
    await refuseUntakenOrigin(config, space, SETSRC_ORIGIN_REFUSAL);
  }
  if (await config.servesLifecycle?.(space) === false) {
    throw new ServedLifecycleError(
      "lifecycle-unsupported",
      "This deployment's memory server serves no lifecycle verb, so the " +
        "update would not be sent.",
    );
  }
}

/**
 * Create a piece in `space` from `program`, or from a `pattern` the space
 * already holds (a request-key retry names the one its receipt recorded),
 * set up and not started here,
 * with its name in the setup transaction and registration through the
 * default pattern action after setup commits. Missing roots or handlers retain
 * the created piece and report failed registration for a request-key retry.
 * The serving loop derives the piece in the cycle after the
 * creation commits unless `start` is `false`, which leaves it to the
 * first demand.
 */
export async function instantiatePieceOnServer(
  config: LifecycleClientConfig,
  input:
    & {
      space: MemorySpace;

      /** Stable key reused when a creation result is uncertain. */
      requestKey?: string;
    }
    & (
      | { program: RuntimeProgram; pattern?: undefined }
      | { pattern: PatternRef; program?: undefined }
    )
    & {
      argument?: object;
      repository?: string;
      slug?: string;
      force?: boolean;
      register?: boolean;
      start?: boolean;
    },
): Promise<{
  pieceId: string;
  pattern: PatternRef;
  slug?: string;
  requestKey: string;
  registration: {
    status: "skipped" | "pending" | "handled" | "failed";
    error?: string;
    attempt?: number;
    terminal?: true;
  };

  /** The steps the serving side timed; absent from a server that does not. */
  timings?: ServedPhaseTiming[];
}> {
  return await call(config, "instantiate", {
    space: input.space,
    ...(input.requestKey === undefined ? {} : { requestKey: input.requestKey }),
    ...(input.program === undefined
      ? { pattern: input.pattern }
      : { program: wireProgram(input.program) }),
    ...(input.argument === undefined ? {} : { argument: input.argument }),
    ...(input.repository === undefined ? {} : { repository: input.repository }),
    ...(input.slug === undefined ? {} : { slug: input.slug }),
    ...(input.force === undefined ? {} : { force: input.force }),
    ...(input.register === undefined ? {} : { register: input.register }),
    ...(input.start === undefined ? {} : { start: input.start }),
  });
}

/**
 * Replace `piece`'s source in `space` with `program`, through the same
 * compatibility checks a client-side update runs, in a setup transaction
 * the serving runtime commits to the store on its own. With `origin`, the
 * piece follows that origin from then on rather than being detached. With
 * `scope`, the change is to the session principal's instance of a piece
 * addressed at that scope. With `expectedPattern`, a piece that is not on
 * that pattern when the update reads it, or whose source another write moves
 * before it commits, is refused (`source-moved`); every server that serves
 * `setsrc` takes the pin, so it is sent without asking. With
 * `expectedRevision`, a piece whose source log does not end at that revision
 * (`null`: is not empty) when the update reads it is refused the same way;
 * with `revisionId`, the revision the update appends gets that id, and a log
 * that already holds it is refused (`revision-exists`). Either is sent only
 * to a deployment that advertises it takes them, and refused
 * (`revision-unsupported`) before anything is sent otherwise. The receipt is that
 * transaction's: the pointer the piece now holds, the revision it appended,
 * the origin it detached, the origin it records, which a server that does not
 * take one leaves out, and the scope it changed. Unless `start` is `false`, the serving loop derives
 * an updated space piece in the cycle after; a scoped one derives when this
 * connection asks for it.
 */
export async function setPieceSourceOnServer(
  config: LifecycleClientConfig,
  input: {
    space: MemorySpace;
    piece: string;
    scope?: ServedPieceScope;
    program: RuntimeProgram;
    repository?: string;
    dangerouslyAllowIncompatibleSchema?: boolean;
    expectedPattern?: PatternRef;
    expectedRevision?: string | null;
    revisionId?: string;
    origin?: string;
    start?: boolean;
  },
): Promise<{
  pieceId: string;
  pattern: PatternRef;
  revisionId: string;
  seq: number;
  detachedOrigin: string | null;
  origin?: string;
  scope?: ServedPieceScope;
}> {
  const revisions = input.expectedRevision !== undefined ||
    input.revisionId !== undefined;
  // `setsrc --check` runs this same refusal with the fields this update
  // carries, so the two answer alike.
  await refuseUnsendableSetsrc(config, input.space, {
    revisions,
    scope: input.scope !== undefined,
    origin: input.origin !== undefined,
  });
  // And again on the connection the update goes out on, which a mixed
  // deployment may not have negotiated alike: a field its server does not
  // take, it reads past.
  const requires = [
    ...(revisions ? [revisionsRequirement()] : []),
    ...(input.scope === undefined ? [] : [scopeRequirement("setsrc")]),
    ...(input.origin === undefined
      ? []
      : [originRequirement(SETSRC_ORIGIN_REFUSAL)]),
  ];
  return await call(config, "setsrc", {
    space: input.space,
    piece: input.piece,
    ...(input.scope === undefined ? {} : { scope: input.scope }),
    program: wireProgram(input.program),
    ...(input.repository === undefined ? {} : { repository: input.repository }),
    ...(input.origin === undefined ? {} : { origin: input.origin }),
    ...(input.expectedPattern === undefined
      ? {}
      : { expectedPattern: input.expectedPattern }),
    ...(input.expectedRevision === undefined
      ? {}
      : { expectedRevision: input.expectedRevision }),
    ...(input.revisionId === undefined ? {} : { revisionId: input.revisionId }),
    ...(input.dangerouslyAllowIncompatibleSchema === undefined ? {} : {
      dangerouslyAllowIncompatibleSchema:
        input.dangerouslyAllowIncompatibleSchema,
    }),
    ...(input.start === undefined ? {} : { start: input.start }),
  }, requires);
}

/**
 * Point `piece` in `space` at `origin` and adopt what the origin serves now,
 * through the review a client's follow runs, in a transition the serving
 * runtime commits to the store on its own and that records the origin. The
 * pins refuse a piece that moved off the pattern or the source-log head they
 * name (`source-moved`), and a candidate that cannot run over the piece's
 * retained state is refused (`incompatible`) unless the override is sent.
 * With `scope`, the follow is of the session principal's instance of a
 * piece addressed at that scope. The receipt names the pointer the piece now
 * holds, the origin as it records it, the revision the transition appended,
 * and the scope it changed. Unless `start` is `false`, the serving loop
 * derives a space piece in the cycle after; a scoped one derives when this
 * connection asks for it.
 */
export async function followPieceOnServer(
  config: LifecycleClientConfig,
  input: {
    space: MemorySpace;
    piece: string;
    scope?: ServedPieceScope;
    origin: string;
    expectedPattern?: PatternRef;
    expectedRevision?: string | null;
    dangerouslyAllowIncompatibleSchema?: boolean;
    start?: boolean;
  },
): Promise<{
  pieceId: string;
  pattern: PatternRef;
  origin: string;
  revisionId: string;

  /** The incompatibility the override accepted, when the review found one. */
  acceptedIncompatibility?: string;

  scope?: ServedPieceScope;
}> {
  await refuseUntakenOrigin(
    config,
    input.space,
    "This deployment serves piece lifecycle verbs, and `follow` is not " +
      "served yet: its memory server does not advertise origins.",
  );
  if (input.scope !== undefined) {
    await refuseUntakenScope(config, input.space, "follow");
  }
  // A scope is checked again on the connection the follow goes out on, as
  // `setsrc`'s fields are; a server that takes no origin refuses `follow`
  // unread.
  const requires = input.scope === undefined
    ? []
    : [scopeRequirement("follow")];
  return await call(config, "follow", {
    space: input.space,
    piece: input.piece,
    ...(input.scope === undefined ? {} : { scope: input.scope }),
    origin: input.origin,
    ...(input.expectedPattern === undefined
      ? {}
      : { expectedPattern: input.expectedPattern }),
    ...(input.expectedRevision === undefined
      ? {}
      : { expectedRevision: input.expectedRevision }),
    ...(input.dangerouslyAllowIncompatibleSchema === undefined ? {} : {
      dangerouslyAllowIncompatibleSchema:
        input.dangerouslyAllowIncompatibleSchema,
    }),
    ...(input.start === undefined ? {} : { start: input.start }),
  }, requires);
}
