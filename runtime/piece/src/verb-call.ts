/**
 * Calling a verb: sending an event to a stream a piece declares, and reading
 * back what the handling returned.
 *
 * {@link callVerb} is the whole call for a caller that names a piece and a
 * verb — a runtime, a piece's address, a verb's name and a JSON event — and
 * is what an agent's tool and a service's warm runtime call. It finds the verb
 * in the piece's compiled pattern, judges the event through the gate in
 * `./verb-input.ts`, and dispatches it with {@link sendVerbEvent}.
 * `cf piece call` resolves its target its own way, with fallbacks a named verb
 * on a piece's result never needs, and dispatches through
 * {@link sendVerbEvent} directly. Either way one implementation sends the
 * event and settles it.
 */

import type { JSONSchema, Pattern } from "@commonfabric/api";
import {
  type Cell,
  type EventAppendDeliveryOutcome,
  type IExtendedStorageTransaction,
  isStream,
  isWithheldDelivery,
  type MemorySpace,
  type NormalizedFullLink,
  type Runtime,
  sendEvent,
  startWithInputSources,
  transactionFailureMessage,
} from "@commonfabric/runner";
import {
  type CfcConfClause,
  CfcReadCeilingError,
} from "@commonfabric/runner/cfc";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isInstance, isObjectNotArray } from "@commonfabric/js-values/types";
import { loadPiecePattern } from "./ops/piece-controller.ts";
import { nearestName } from "./refusal.ts";
import { verbEventForDispatch } from "./verb-input.ts";
import {
  handlerVerbEvents,
  type PieceCallableListing,
  verbsFromCompiledPattern,
} from "./verb-listing.ts";

/**
 * What names one handler invocation: the caller's idempotency key for a
 * dispatch, and the session that key was chosen within.
 *
 * The two travel as a pair because an id is the caller's own word, and
 * another caller can pick the same one. The pair reaches the durable event
 * id, so a retry naming both collides on the handling's create-only receipt
 * and reads the original outcome back, while the same id under another
 * session is a different invocation entirely.
 *
 * The guarantee is at-most-once *commit*, not at-most-once *execution* — a
 * redelivered event re-runs the handler body and loses the race for the
 * receipt, so a verb whose body has effects outside its transaction (an LLM
 * call, a fetch) repeats those effects on retry even though nothing commits
 * twice.
 */
export interface VerbInvocation {
  id: string;
  session: string;
}

/** The failure a handling's transaction carries. */
export type VerbHandlingError = Extract<
  ReturnType<IExtendedStorageTransaction["status"]>,
  { status: "error" }
>["error"];

/** The two spans a dispatch passes through, named to a timing hook. */
export type VerbDispatchSpan = "dispatch" | "handled";

/** How {@link sendVerbEvent} dispatches, and what it reports on the way. */
export interface SendVerbEventOptions {
  /** The id and session naming this call's invocation. Absent for a call
   * that names none, which is dispatched under a runtime-minted event id. */
  invocation?: VerbInvocation;

  /** Reports each phase as it is reached. */
  onPhase?: (phase: "dispatched" | "committed") => void;

  /** Wraps each span, for a caller that times them. */
  time?: <T>(span: VerbDispatchSpan, run: () => Promise<T>) => Promise<T>;

  /**
   * `false` sends the event without running its handler in this runtime, for
   * a caller under server execution that has not started the piece.
   */
  echo?: false;

  /** @internal Seam for tests, which dispatch to a stand-in handler. */
  sendEvent?: typeof sendEvent;
}

/** A handling's failure. */
export interface VerbHandlingFailed {
  status: "failed";
  error: VerbHandlingError;
}

/** What {@link sendVerbEvent} returns once the caller's act committed. */
export interface VerbEventCommitted {
  status: "committed";

  /** The transaction the commit callback handed back. */
  tx: IExtendedStorageTransaction;

  /** True when this call collided on the create-only receipt: the handling
   * did not commit again, and its receipt is the ORIGINAL handling's. */
  deduplicated: boolean;

  /** The handling's receipt, where its outcome is written. Absent when the
   * runtime wrote none. Known at commit, before anything is read. */
  receipt?: NormalizedFullLink;

  /**
   * Waits for the handling itself to land — under server execution the
   * served handling's consequence, otherwise the commit already in hand — and
   * returns its failure, if it failed there, or `withheld` for a handling
   * whose outcome is withheld: one that read data its stream's space doesn't
   * admit, which reports the same thing whether it committed or not
   * (`isWithheldDelivery()`).
   */
  handled(): Promise<
    { status: "handled" } | { status: "withheld" } | VerbHandlingFailed
  >;
}

const defaultTime = <T>(
  _span: VerbDispatchSpan,
  run: () => Promise<T>,
): Promise<T> => run();

/** Whether a handling's failure is the receipt-exists collision a
 * deduplicated retry meets. */
const isReceiptCollision = (error: VerbHandlingError): boolean =>
  "precondition" in error && error.precondition === "receipt-exists";

/**
 * Sends `event` to the verb stream `stream` and returns once the caller's act
 * is durable, or the handling's failure where its commit was refused. Under
 * server execution the act is the event append, and a failure of the local
 * echo of the handler is not the handling's: the served handling's outcome is
 * what `handled()` returns.
 * `event` is dispatched as given, so a caller judges it first —
 * `verbEventForDispatch` is that gate.
 *
 * @throws Error when the event append is refused on an otherwise clean
 * transaction, or the send itself throws.
 */
export async function sendVerbEvent(
  stream: Cell<unknown>,
  event: unknown,
  options: SendVerbEventOptions = {},
): Promise<VerbEventCommitted | VerbHandlingFailed> {
  const { invocation } = options;
  const time = options.time ?? defaultTime;
  options.onPhase?.("dispatched");
  // Two settlements come back from one send. `appended` is the caller's
  // own authored act durable: under server execution the event append,
  // which the server then handles; otherwise the handling's commit, the
  // same moment as `handled`. `handled` is the handling's final commit
  // callback — under server execution, the served handling's consequence.
  // The dispatch span runs to the first, and a readback waits for the second
  // before it reads the receipt.
  const handled = Promise.withResolvers<IExtendedStorageTransaction>();
  // Whether the append was reported delivered. Under server execution the
  // transaction that report carries is the local echo's, whose failure says
  // nothing of the served handling; otherwise a delivered report carries an
  // error only for a collision on the receipt.
  let delivered = false;
  const tx = await time(
    "dispatch",
    () =>
      new Promise<IExtendedStorageTransaction>((resolve, reject) => {
        const onAppended = (
          delivery: EventAppendDeliveryOutcome,
          appendedTx: IExtendedStorageTransaction,
        ) => {
          // A refusal the transaction itself carries — a handling that
          // threw or whose commit was rejected — is reported below off
          // the transaction's status; only an append refused on an
          // otherwise clean transaction is reported here.
          if (delivery.delivered) {
            delivered = true;
            resolve(appendedTx);
          } else if (appendedTx.status().status === "error") {
            resolve(appendedTx);
          } else {
            reject(new Error(`event append refused: ${delivery.refused}`));
          }
        };
        // The commit callback settles both: a sender that never reports
        // the append — one whose act IS the commit — is acknowledged
        // here, and the appended report, when it comes, comes first.
        const onCommit = (committedTx: IExtendedStorageTransaction) => {
          resolve(committedTx);
          handled.resolve(committedTx);
        };
        try {
          (options.sendEvent ?? sendEvent)(
            stream,
            event,
            onCommit,
            {
              ...(invocation === undefined ? {} : {
                // The id and the session that chose it travel together:
                // an id is the caller's own word, and only the pair
                // decides which receipt this handling files under.
                eventId: invocation.id,
                session: invocation.session,
              }),
              ...(options.echo === false ? { echo: false } : {}),
              onAppended,
            },
          );
        } catch (error) {
          reject(error);
        }
      }),
  );
  // Acknowledgment is transaction-local (verb contract, Settlement): the
  // callback above fires on THIS caller's durable act. Awaiting
  // runtime.idle() here instead would hold an already-committed write
  // hostage to every derived recomputation it triggered elsewhere in the
  // graph.
  options.onPhase?.("committed");

  const txStatus = tx.status();
  const deduplicated = txStatus.status === "error" &&
    isReceiptCollision(txStatus.error);
  // A delivered append's echo that failed leaves the outcome to the served
  // handling, which `handled()` reports.
  if (txStatus.status === "error" && !deduplicated && !delivered) {
    return { status: "failed", error: txStatus.error };
  }

  return {
    status: "committed",
    tx,
    deduplicated,
    // The handling's receipt address, taken off the transaction the commit
    // callback handed back (verb contract WS-D). It is known HERE — at
    // commit, before anything is read — which is what lets a caller that
    // does not wait publish an address for an outcome nobody read.
    ...(tx.handlingReceiptLink !== undefined
      ? { receipt: tx.handlingReceiptLink }
      : {}),
    handled: async () => {
      // The readback needs the handling itself to have landed, which under
      // server execution is the served handling's consequence — refused,
      // errored, or dropped there, a readback would find no receipt. Off
      // it, `handled` settled with `tx` above.
      const handledTx = await time("handled", () => handled.promise);
      const handledStatus = handledTx.status();
      if (
        handledStatus.status === "error" &&
        !isReceiptCollision(handledStatus.error)
      ) {
        return { status: "failed", error: handledStatus.error };
      }
      if (isWithheldDelivery(handledTx)) return { status: "withheld" };
      return { status: "handled" };
    },
  };
}

/**
 * The verbs an event can be sent to on a piece's result, read from the
 * compiled pattern it is pinned to: the rows `cf piece verbs` lists, narrowed
 * to the handlers the result declares or wires.
 */
export const resultVerbs = (pattern: Pattern): PieceCallableListing[] =>
  verbsFromCompiledPattern(pattern).filter((verb) =>
    verb.kind === "handler" && verb.on === "result"
  );

/**
 * The verbs {@link callVerb} can call on the piece whose result cell is
 * `piece`.
 *
 * @throws Error when the piece's pattern cannot be loaded.
 */
export async function pieceVerbs(
  runtime: Runtime,
  piece: Cell<unknown>,
): Promise<PieceCallableListing[]> {
  const { pattern } = await loadPiecePattern(
    runtime,
    piece,
    piece.getAsNormalizedFullLink().space,
    { projectResult: false },
  );
  return resultVerbs(pattern);
}

/** What {@link callVerb} returns. */
export type VerbCall =
  /** Refused before the event was sent: no handler ran, so a retry cannot
   * commit twice. Starting the piece may already have started it, or the
   * pieces that enclose it, and they keep running. */
  | { status: "refused"; message: string }
  /** Sent, and the handling failed: nothing it wrote was kept. */
  | { status: "failed"; message: string }
  /** Sent, and the handling's outcome is withheld: it read data its stream's
   * space doesn't admit, so whether it committed, and what it returned, is
   * not told. */
  | { status: "withheld"; message: string }
  | VerbCallSettled;

/** A call whose handling landed. */
export interface VerbCallSettled {
  status: "settled";

  /** The handling's receipt, where its outcome is written. Absent when the
   * runtime wrote none. */
  receipt?: NormalizedFullLink;

  /** What the verb returned, read off the receipt. Absent for a verb that
   * returns nothing. */
  result?: unknown;

  /** The result the verb declares, as its listing states it. Absent where it
   * declares none. */
  outputSchema?: JSONSchema;

  /** True when this call collided on the create-only receipt: the handling
   * did not commit again, and {@link result} is the ORIGINAL outcome. */
  deduplicated?: true;

  /** Why the result could not be read off the receipt, when it could not:
   * the handling landed, and only its outcome is unknown here. */
  unread?: string;
}

/** The refusal for a name `verbs` does not hold, naming the ones it does. */
const notAVerbMessage = (
  name: string,
  verbs: readonly PieceCallableListing[],
): string => {
  const names = verbs.map((verb) => verb.name);
  const nearest = nearestName(name, names);
  return `"${name}" is not a verb of this piece. ` +
    (nearest === undefined ? "" : `Did you mean "${nearest}"? `) +
    (names.length === 0
      ? "It declares no verbs"
      : `Its verbs are ${names.map((verb) => `"${verb}"`).join(", ")}`);
};

/**
 * Whether a receipt's stored value is the value-less witness: the plain empty
 * record a handling writes when its verb returned nothing. Decided on the
 * stored value, never the materialized one: an instance read through a cell
 * arrives as a proxy over an empty stub, so only the stored form tells the
 * two apart.
 */
const isValueLessReceipt = (raw: unknown): boolean =>
  isObjectNotArray(raw) && !isInstance(raw) && Object.keys(raw).length === 0;

/**
 * Helper for {@link callVerb}: judges `event` against the verb `listed`
 * declares, starts the piece in `runtime` with what encloses it, and finds the
 * verb's stream, or returns the refusal of whichever step refused. Nothing is
 * sent.
 *
 * @throws Whatever a read on the way throws, the read ceiling's
 * `CfcReadCeilingError` among them.
 */
async function prepareDispatch(
  runtime: Runtime,
  cell: Cell<unknown>,
  verb: string,
  event: unknown,
  listed: PieceCallableListing,
  pattern: Pattern,
): Promise<{ value: unknown; stream: Cell<unknown> } | VerbCall> {
  const schema = listed.inputSchema === true
    ? undefined
    : listed.inputSchema as JSONSchema;
  const judged = await verbEventForDispatch(
    event,
    schema,
    () => Promise.resolve(handlerVerbEvents(pattern).get(verb)),
  );
  if ("refusal" in judged) {
    return {
      status: "refused",
      message:
        `the event for "${verb}" was refused before it was sent: ${judged.refusal}`,
    };
  }
  // A web client the server replicates this space's views to starts nothing
  // of its own here: its start reports only whether a view of the piece is
  // installed, and the served run handles the event either way.
  const served = runtime.viewScopedReplicationRequested &&
    runtime.viewReplication.active(cell.space);
  if (!await startWithInputSources(runtime, cell) && !served) {
    return {
      status: "refused",
      message:
        "the piece could not be started here: its start was superseded or it was stopped",
    };
  }
  const stream = cell.key(verb).asSchemaFromLinks() as Cell<unknown>;
  if (!isStream(stream)) {
    return {
      status: "refused",
      message: `"${verb}" did not resolve to a stream on this piece`,
    };
  }
  return { value: judged.value, stream };
}

/** What {@link callVerb} takes beside the dispatch options. */
export interface CallVerbOptions
  extends Pick<SendVerbEventOptions, "invocation" | "sendEvent"> {
  /**
   * The confidentiality of what decided the event: for an agent's call, the
   * label of everything its run read. The event's values are written to a
   * document of their own under this confidentiality, and the verb is sent a
   * link to it, so the handler reads them through that document and every
   * write it makes carries the clauses by the runtime's own flow derivation.
   * Absent or empty, the event is sent as it is.
   */
  eventConfidentiality?: readonly CfcConfClause[];
}

/**
 * Writes `value` into a document of its own in `space`, declared as holding
 * `confidentiality`, and returns that document's cell. The document is
 * committed before the event that links to it is sent, so the handler reads
 * it as stored. `space` is the piece's, so a handler the server runs reads it
 * where it reads the stream, and the event the stream records holds the link
 * rather than the values. Its cause is the invocation's where there is one, so a retry
 * naming the same pair writes the same document again rather than another.
 *
 * @throws Error when the write does not commit.
 */
async function eventCarrier(
  runtime: Runtime,
  space: MemorySpace,
  verb: string,
  value: unknown,
  confidentiality: readonly CfcConfClause[],
  invocation: VerbInvocation | undefined,
): Promise<Cell<unknown>> {
  const tx = runtime.edit();
  const carrier = runtime.getCell<unknown>(
    space,
    {
      type: "piece.verb-event",
      verb,
      ...(invocation === undefined
        ? { id: crypto.randomUUID() }
        : { invocation }),
    },
    { ifc: { confidentiality: [...confidentiality] } },
    tx,
  );
  carrier.set(value);
  const { error } = await tx.commit().settled;
  if (error !== undefined) {
    throw new Error(
      `the event's labelled copy was not written: ${describeFailure(error)}`,
    );
  }
  return runtime.getCellFromLink(carrier.getAsNormalizedFullLink());
}

/**
 * The refusal of a call to `verb` that threw before its event was sent. A
 * read the read ceiling withholds is said in fixed text, since what was
 * withheld is not the caller's to learn and the ceiling binds every reader the
 * session runs; anything else is described.
 */
const refusedBeforeSending = (verb: string, error: unknown): string =>
  error instanceof CfcReadCeilingError
    ? `the event for "${verb}" was not sent: this piece could not be ` +
      "started here, because something it reads is above this session's " +
      "read ceiling"
    : `the event for "${verb}" was not sent: ${describeFailure(error)}`;

/**
 * Calls the verb `verb` of the piece at `piece` with `event`, and returns
 * what the handling returned.
 *
 * The verb is one the piece's compiled pattern declares or wires on its
 * result. The event is judged against that verb's declared event schema —
 * the one {@link pieceVerbs} lists — with the handler's own event contract
 * deciding which positions take a reference, where an emitted address
 * converts to the link the verb stores. A name that is not a verb, and an
 * event the gate refuses, are refused before anything is sent.
 *
 * The piece is started in `runtime` if it is not running, after the pieces
 * that enclose it (`startWithInputSources()`), and the handling runs
 * there. A web client the server replicates the piece's space's views to
 * starts nothing of its own, and the served run handles the event. With an
 * `invocation`, a retry naming the same pair settles on the original outcome
 * rather than committing twice.
 */
export async function callVerb(
  runtime: Runtime,
  piece: NormalizedFullLink,
  verb: string,
  event: unknown,
  options: CallVerbOptions = {},
): Promise<VerbCall> {
  const cell = runtime.getCellFromLink({ ...piece, schema: undefined });
  let pattern: Pattern;
  try {
    ({ pattern } = await loadPiecePattern(runtime, cell, piece.space, {
      projectResult: false,
    }));
  } catch (error) {
    return {
      status: "refused",
      message: `could not read the piece's pattern: ${describeFailure(error)}`,
    };
  }
  const verbs = resultVerbs(pattern);
  const listed = verbs.find((candidate) => candidate.name === verb);
  if (listed === undefined) {
    return { status: "refused", message: notAVerbMessage(verb, verbs) };
  }

  // Judging the event, starting the piece and finding the verb's stream all
  // read the piece, and any of them can throw — a read the runtime's read
  // ceiling withholds, above all, since starting a piece reads what it reads.
  // Nothing has been sent yet, so a throw is a refusal the caller can act
  // on, never an error that escapes the call.
  let prepared: { value: unknown; stream: Cell<unknown> } | VerbCall;
  try {
    prepared = await prepareDispatch(
      runtime,
      cell,
      verb,
      event,
      listed,
      pattern,
    );
  } catch (error) {
    return { status: "refused", message: refusedBeforeSending(verb, error) };
  }
  if ("status" in prepared) return prepared;
  const { eventConfidentiality = [], ...sendOptions } = options;
  let sending = prepared.value;
  if (eventConfidentiality.length > 0 && sending !== undefined) {
    try {
      sending = await eventCarrier(
        runtime,
        piece.space,
        verb,
        sending,
        eventConfidentiality,
        options.invocation,
      );
    } catch (error) {
      return { status: "refused", message: refusedBeforeSending(verb, error) };
    }
  }
  let sent: VerbEventCommitted | VerbHandlingFailed;
  try {
    sent = await sendVerbEvent(prepared.stream, sending, sendOptions);
  } catch (error) {
    return {
      status: "failed",
      message: `the event for "${verb}" could not be sent: ${
        describeFailure(error)
      }`,
    };
  }
  const handling = sent.status === "committed" ? await sent.handled() : sent;
  if (handling.status === "failed") {
    return {
      status: "failed",
      message: `the handler for "${verb}" failed, and nothing it wrote was ` +
        `kept: ${transactionFailureMessage(handling.error)}`,
    };
  }
  // Its receipt may never have been written, and is not read.
  if (handling.status === "withheld") {
    return {
      status: "withheld",
      message: `the event for "${verb}" was handled, and its outcome is ` +
        "withheld: the handler read data this space does not admit",
    };
  }
  const committed = sent as VerbEventCommitted;
  const settled: VerbCallSettled = {
    status: "settled",
    ...(committed.deduplicated ? { deduplicated: true as const } : {}),
    ...(listed.outputSchema !== undefined
      ? { outputSchema: listed.outputSchema }
      : {}),
  };
  if (committed.receipt === undefined) return settled;
  const receipt = runtime.getCellFromLink(committed.receipt);
  // The handling landed, so a read of its outcome that fails — a receipt the
  // reader may not see, say — is said beside the receipt rather than turned
  // into a failure of a call that succeeded.
  let value: unknown;
  try {
    value = await receipt.pull();
  } catch (error) {
    return {
      ...settled,
      receipt: committed.receipt,
      unread: describeFailure(error),
    };
  }
  return {
    ...settled,
    receipt: committed.receipt,
    ...(value !== undefined && !isValueLessReceipt(receipt.getRaw())
      ? { result: value }
      : {}),
  };
}
