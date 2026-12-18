import { inputCellsForHarnessTurn } from "./input-cells.ts";
import {
  inputsHeldByHarnessRun,
  joinHeldInputs,
  prepareNextHarnessRun,
} from "./run-continuation.ts";
import { createHarnessRunState, type HarnessRunState } from "./run-state.ts";
import {
  createHarnessTranscriptOmissions,
  restoreHarnessTranscriptOmissions,
} from "./contracts/transcript-omissions.ts";
import { selectResearchContext } from "./research/context.ts";
import { loomAuthoringForTurn } from "./loom-authoring.ts";
import { ensureSESLockdown, type Runtime } from "@commonfabric/runner";
import { spliceAll } from "@commonfabric/collections/splice";
import { maxOf } from "@commonfabric/collections/math";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  isObjectNotArray,
  type ReadonlyRecord,
} from "@commonfabric/js-values/types";
import { CfHarnessEngine } from "./engine.ts";
import type { HarnessFabricSession } from "./fabric-session.ts";
import {
  CfHarnessPromptLoop,
  type CreateHarnessPromptLoopOptions,
  type RunHarnessTranscriptOptions,
} from "./prompt-loop.ts";
import { establishHarnessSessionContext } from "./session-assembly.ts";
import {
  DOCKER_RUNTIME_NAME,
  sandboxRuntimeNamed,
  sandboxRuntimeOfOptions,
} from "./sandbox/runtime-selection.ts";
import type { SandboxRuntimeKind } from "./sandbox/types.ts";
import { pieceTargetingContextMessages } from "./piece-targeting.ts";
import { REVISION_VERIFICATION_GUIDANCE } from "./revision-verification.ts";
import type { HarnessBrowserHost } from "./contracts/browser-host.ts";
import type {
  HarnessHeldInput,
  HarnessInputCellSpec,
} from "./contracts/input-cells.ts";
import type { HarnessAssignedPiece } from "./contracts/assigned-piece.ts";
import type { HarnessHandleTable } from "./contracts/handle-table.ts";
import type { HarnessPatternRefSpec } from "./contracts/pattern-refs.ts";
import {
  createHarnessChatErrorResponse,
  createHarnessChatEventEnvelope,
  createHarnessChatOkResponse,
  createHarnessChatSessionStatus,
  type HarnessChatBrowserAccessLease,
  type HarnessChatError,
  type HarnessChatErrorResponse,
  type HarnessChatEventEnvelope,
  type HarnessChatListEventsParams,
  type HarnessChatListEventsResult,
  type HarnessChatListTurnsParams,
  type HarnessChatListTurnsResult,
  type HarnessChatPolicy,
  type HarnessChatRequestEnvelope,
  type HarnessChatResolveClientActionResult,
  type HarnessChatResponse,
  type HarnessChatSessionStatus,
  type HarnessChatStartSessionParams,
  type HarnessChatStartTurnParams,
  type HarnessChatStatusResult,
  type HarnessChatStructuredEvent,
  type HarnessChatSubagentRef,
  type HarnessChatSubagentSummary,
  harnessChatTurnElapsedMs,
  type HarnessChatTurnRecord,
  type HarnessChatTurnStatus,
  reduceHarnessChatSessionStatus,
  resolveHarnessChatPolicy,
} from "./contracts/interactive-chat.ts";
import {
  BROWSER_SUBAGENT_PROFILE,
  isHarnessSubagentProfile,
} from "./contracts/subagent.ts";
import {
  type HarnessCredentialOwnerRef,
  harnessCredentialOwnersEqual,
  type LoomLocalHostBinding,
} from "./contracts/run-manifest.ts";
import {
  type HarnessAssistantTranscriptMessage,
  type HarnessToolCall,
  type HarnessToolTranscriptMessage,
  type HarnessTranscriptMessage,
  type HarnessTranscriptSubagentContext,
  isResumableHarnessTranscript,
} from "./contracts/transcript.ts";
import type {
  HarnessChatResearchContext,
  HarnessChatSessionStore,
} from "./session-store.ts";
import { HarnessControlError } from "./control-errors.ts";
import { HARNESS_CLIENT_ACTION_IDLE_TIMEOUT_MS } from "./contracts/client-action.ts";
import {
  HARNESS_CLIENT_ACTION_ANSWER_REQUIREMENT,
  HarnessClientActionCoordinator,
  type HarnessClientActionRequester,
  readHarnessClientActionAnswer,
} from "./client-actions/coordinator.ts";
import {
  checkHarnessClientProtocol,
  HARNESS_SUPPORTED_CLIENT_FEATURES,
  type HarnessClientProtocolDeclaration,
  type HarnessClientProtocolEcho,
  harnessClientProtocolEcho,
} from "./contracts/client-command.ts";

export { HARNESS_CHAT_INTERRUPTED_TURN_NOTICE } from "./turn-history.ts";

export type HarnessInteractivePromptLoop = Pick<
  CfHarnessPromptLoop,
  "runTranscript"
>;

export type HarnessInteractivePromptLoopFactory = (
  options: CreateHarnessPromptLoopOptions,
) => HarnessInteractivePromptLoop;

export type HarnessInteractiveChatEventListener = (
  event: HarnessChatEventEnvelope,
) => void | Promise<void>;

/**
 * Told that a listener could not take an event that is already durable.
 *
 * Delivery is not part of committing, so a host that wants to act on a failed
 * delivery — a transport whose peer has gone, say — reads it here rather than
 * from the outcome of whatever turn produced the event.
 */
export type HarnessInteractiveChatEventDeliveryErrorHandler = (
  event: HarnessChatEventEnvelope,
  error: unknown,
) => void;

export interface CreateHarnessInteractiveChatServiceOptions {
  /** An injected engine remains caller-owned, including its Fabric runtime. */
  basePromptLoopOptions?: CreateHarnessPromptLoopOptions;

  /**
   * Maps one service turn to a run artifact identifier when the transport
   * owns that mapping. The prompt loop must construct the run from its
   * options, so this cannot accompany an injected engine or run state.
   */
  runIdForTurn?: (sessionId: string, turnId: string) => string;

  /**
   * System prompt seeded as the first message of a session's transcript.
   *
   * A session without one runs with no system message at all, which is what
   * the console does by default: the parent's guidance is the tool
   * descriptors and nothing else. Seeding happens once per session, on the
   * first turn that finds no system message in the durable transcript, so a
   * following turn inherits it from history rather than prepending a second.
   */
  systemPrompt?: string;

  /**
   * The single authenticated owner bound to this service process. Required
   * for openai-codex; interactive requests cannot select or replace it.
   */
  credentialOwner?: HarnessCredentialOwnerRef;

  createPromptLoop?: HarnessInteractivePromptLoopFactory;
  now?: () => string;
  randomUUID?: () => string;
  onEvent?: HarnessInteractiveChatEventListener;
  onEventDeliveryError?: HarnessInteractiveChatEventDeliveryErrorHandler;
  sessionStore?: HarnessChatSessionStore;
  maxInMemoryEvents?: number;

  /**
   * How long a `weaver_action` call waits with none of its actions settled
   * before the rest fail as "timeout". Defaults to five minutes; tests shorten
   * it.
   */
  clientActionIdleTimeoutMs?: number;
}

/**
 * Names one run of a turn's task. A task settling compares its token by
 * identity with the session's, so it clears only its own ownership.
 */
interface HarnessActiveTurnToken {
  readonly turnId: string;
}

interface HarnessInteractiveChatSessionRecord {
  status: HarnessChatSessionStatus;

  /**
   * The last durable resumable transcript: the model history a following turn
   * is built from. Normal turns advance it only when they complete; legacy
   * recovery may also atomically adopt a normalized transcript. Every snapshot
   * persisted alongside an event is one a provider accepts.
   */
  transcript: readonly HarnessTranscriptMessage[];

  /** Host-admitted findings retained with the durable transcript. */
  researchContext?: HarnessChatResearchContext;

  /** Host-confirmed named pieces available to a bare follow-up. */
  assignedPieces?: readonly HarnessAssignedPiece[];

  /**
   * The handle table matching the durable transcript. The next turn's run
   * starts from it, so the tokens that history names still resolve; it
   * advances only with the transcript, in the same durable write.
   */
  handleTable?: HarnessHandleTable;

  /** Names bound to handles in the retained history, each with its cell. */
  heldInputs?: readonly HarnessHeldInput[];

  /**
   * Why a restored session cannot be resumed. Set when the recorded history
   * could not be repaired into valid model history; a turn started on such a
   * session is refused rather than sent to a provider.
   */
  recoveryError?: HarnessChatError;

  startingTurnId?: string;
  startingTurn?: HarnessChatTurnStatus;
  /** Identifies the turn `activeTask` runs; replaced for each new turn. */
  activeTurnToken?: HarnessActiveTurnToken;
  activeTask?: Promise<void>;
  activeAbortController?: AbortController;

  /**
   * Settles once the active turn's cancel is recorded, however that went; a
   * turn that stops first waits for it before it settles.
   */
  pendingCancel?: Promise<void>;
  fabricRuntimes: Set<Runtime>;
  canceledTurnIds: Set<string>;
  turns: Map<string, HarnessChatTurnRecord>;

  /**
   * Whether the client that started this session opted in to `weaver_action`.
   * Held in memory only, so a session restored from the store starts without
   * it until a client starts a session again.
   */
  clientActions?: boolean;

  /**
   * The session's pending and settled client actions, created when the
   * session first asks for one or is restored with requests in its log.
   */
  clientActionCoordinator?: HarnessClientActionCoordinator;

  /** Durable catalog resend identities, separate from the wire event record. */
  clientActionCatalogAnswers?: Readonly<Record<string, string>>;
}

interface HarnessInteractiveChatEmitOptions {
  /** Admitted catalog identity to commit atomically with a resolved event. */
  answerFingerprint?: string;

  turnRecord?: HarnessChatTurnRecord;
  createTurn?: boolean;

  /**
   * A transcript to persist with this event and adopt as the session's durable
   * checkpoint. It replaces `record.transcript` only once the durable write has
   * committed, so an event that fails to persist leaves the previous checkpoint
   * in place for the failure path to fall back on.
   */
  transcript?: readonly HarnessTranscriptMessage[];

  /** Research checkpoint committed atomically with a completed turn. */
  researchContext?: HarnessChatResearchContext;

  /** Naming checkpoint committed with the completed turn's transcript. */
  assignedPieces?: readonly HarnessAssignedPiece[];

  /**
   * Runs once the event is committed to the store and the in-memory log, and
   * before it is delivered, so a caller can publish state the event's reader
   * may act on during delivery.
   */
  onCommitted?: () => void;

  /** The handle table matching `transcript`, committed and adopted with it. */
  handleTable?: HarnessHandleTable;

  /** Names bound to handles in the retained history, each with its cell. */
  heldInputs?: readonly HarnessHeldInput[];
}

/**
 * The resumable history a turn reached before it stopped: the last completed
 * tool batch or opening-research handoff, with the research and CFC context
 * that matches it, or only the turn's own request when none completed.
 */
interface HarnessChatTurnCheckpoint {
  transcript: HarnessTranscriptMessage[];
  researchContext?: HarnessChatResearchContext;

  /**
   * The run's handle table at that point. Absent where the turn's run holds
   * none, which leaves the session's table as it was.
   */
  handleTable?: HarnessHandleTable;

  /** Names bound to handles in the retained history, each with its cell. */
  heldInputs?: readonly HarnessHeldInput[];
}

const defaultPromptLoopFactory: HarnessInteractivePromptLoopFactory = (
  options,
) => new CfHarnessPromptLoop(options);

const defaultRandomUUID = (): string => crypto.randomUUID();

class DurableTurnExistsError extends Error {
  readonly sessionId: string;
  readonly turnId: string;

  constructor(sessionId: string, turnId: string) {
    super(`chat turn already exists for session ${sessionId}: ${turnId}`);
    this.name = "DurableTurnExistsError";
    this.sessionId = sessionId;
    this.turnId = turnId;
  }
}

/**
 * The one chat error that waiting alone clears: the turn in flight ends on its
 * own, and the identical request then succeeds. That is what `retryable`
 * claims, in the sense HTTP's `Retry-After` gives it — not that a caller could
 * do something about the failure, which is true of most of the errors here.
 */
const activeTurnError = (
  requestId: string,
  session: HarnessChatSessionStatus,
  activeTurnId = session.activeTurnId,
): HarnessChatErrorResponse =>
  createHarnessChatErrorResponse(requestId, {
    code: "turn_already_running",
    message: activeTurnId === undefined
      ? `session ${session.sessionId} already has an active turn task`
      : `session ${session.sessionId} already has active turn ${activeTurnId}`,
    retryable: true,
  });

/**
 * The refusal a host's protocol declaration earns before any session or turn
 * starts, or undefined when it requires nothing this console lacks.
 */
const protocolMismatchError = (
  requestId: string,
  declaration: HarnessClientProtocolDeclaration | undefined,
): HarnessChatErrorResponse | undefined => {
  if (declaration === undefined) return undefined;
  const check = checkHarnessClientProtocol(
    declaration,
    HARNESS_SUPPORTED_CLIENT_FEATURES,
  );
  if (check.ok) return undefined;
  const { message, ...details } = check.mismatch;
  return createHarnessChatErrorResponse(requestId, {
    code: "protocol_mismatch",
    message,
    details: { ...details },
  });
};

/**
 * An accepted stdio `start_session` or `start_turn` answer, carrying the
 * console's client protocol as `POST /api/task` does, so a host learns what
 * this console serves from an acceptance and not only from a refusal.
 */
const withProtocolEcho = <Result extends object>(
  response: HarnessChatResponse<Result>,
): HarnessChatResponse<Result & { protocol: HarnessClientProtocolEcho }> =>
  response.ok
    ? {
      ...response,
      result: {
        ...response.result,
        protocol: harnessClientProtocolEcho(HARNESS_SUPPORTED_CLIENT_FEATURES),
      },
    }
    : response;

const sessionExistsError = (
  requestId: string,
  sessionId: string,
): HarnessChatErrorResponse =>
  createHarnessChatErrorResponse(requestId, {
    code: "session_exists",
    message: `chat session already exists: ${sessionId}`,
  });

const turnExistsError = (
  requestId: string,
  sessionId: string,
  turnId: string,
): HarnessChatErrorResponse =>
  createHarnessChatErrorResponse(requestId, {
    code: "turn_exists",
    message: `chat turn already exists for session ${sessionId}: ${turnId}`,
  });

const sessionNotFoundError = (
  requestId: string,
  sessionId: string,
): HarnessChatErrorResponse =>
  createHarnessChatErrorResponse(requestId, {
    code: "session_not_found",
    message: `chat session not found: ${sessionId}`,
  });

const sessionClosedError = (
  requestId: string,
  sessionId: string,
): HarnessChatErrorResponse =>
  createHarnessChatErrorResponse(requestId, {
    code: "session_closed",
    message: `chat session is closed: ${sessionId}`,
  });

const providerMismatchError = (
  requestId: string,
  message: string,
): HarnessChatErrorResponse =>
  createHarnessChatErrorResponse(requestId, {
    code: "provider-mismatch",
    message,
  });

const isLoomLocalHostBinding = (
  value: unknown,
): value is LoomLocalHostBinding => {
  if (!isObjectNotArray(value) || value.source !== "loom") {
    return false;
  }
  if (
    value.modelProvider !== "openai-compatible-gateway" &&
    value.modelProvider !== "openai-codex"
  ) {
    return false;
  }
  if (
    value.modelAuthSource !== "api-key" &&
    value.modelAuthSource !== "none" &&
    value.modelAuthSource !== "cf-harness-local-store"
  ) {
    return false;
  }
  const owner = value.credentialOwner;
  return isObjectNotArray(owner) &&
    owner.type === "cf-harness.credential-owner-ref" && owner.version === 1 &&
    typeof owner.ownerKey === "string" && owner.ownerKey.length > 0 &&
    (owner.tenantKey === undefined || typeof owner.tenantKey === "string") &&
    typeof value.harnessHomeIdentity === "string" &&
    value.harnessHomeIdentity.length > 0;
};

const loomLocalHostBindingFromPromptLoopOptions = (
  options: CreateHarnessPromptLoopOptions,
): LoomLocalHostBinding | undefined => {
  const manifest = options.runManifest;
  if (!isLoomLocalHostBinding(manifest)) {
    return undefined;
  }
  const binding: LoomLocalHostBinding = {
    source: "loom",
    modelProvider: manifest.modelProvider,
    modelAuthSource: manifest.modelAuthSource,
    credentialOwner: structuredClone(manifest.credentialOwner),
    harnessHomeIdentity: manifest.harnessHomeIdentity,
  };
  if (
    options.modelProvider !== binding.modelProvider
  ) {
    throw new Error(
      "interactive service provider does not match its Loom-local run manifest",
    );
  }
  if (
    options.modelAuthSource !== undefined &&
    options.modelAuthSource !== binding.modelAuthSource
  ) {
    throw new Error(
      "interactive service auth source does not match its Loom-local run manifest",
    );
  }
  if (
    options.credentialOwner !== undefined &&
    !harnessCredentialOwnersEqual(
      options.credentialOwner,
      binding.credentialOwner,
    )
  ) {
    throw new Error(
      "interactive service credential owner does not match its Loom-local run manifest",
    );
  }
  if (
    options.harnessHomeIdentity !== undefined &&
    options.harnessHomeIdentity !== binding.harnessHomeIdentity
  ) {
    throw new Error(
      "interactive service harness home does not match its Loom-local run manifest",
    );
  }
  return binding;
};

const loomLocalHostBindingsEqual = (
  expected: LoomLocalHostBinding,
  actual: unknown,
): boolean =>
  isLoomLocalHostBinding(actual) &&
  expected.source === actual.source &&
  expected.modelProvider === actual.modelProvider &&
  expected.modelAuthSource === actual.modelAuthSource &&
  harnessCredentialOwnersEqual(
    expected.credentialOwner,
    actual.credentialOwner,
  ) && expected.harnessHomeIdentity === actual.harnessHomeIdentity;

/**
 * A lease reaches a turn on the request that starts it, or on the one that
 * started the session; no request adds one to a session already running. So
 * resending this turn unchanged fails the same way however long the caller
 * waits, and it carries no `retryable` — the next attempt has to carry the
 * lease, which makes it a different request.
 */
const browserAccessRequiredError = (
  requestId: string,
): HarnessChatErrorResponse =>
  createHarnessChatErrorResponse(requestId, {
    code: "browser_access_required",
    message: "Browser Access lease is required for browser profile turns.",
  });

const turnNotFoundError = (
  requestId: string,
  sessionId: string,
): HarnessChatErrorResponse =>
  createHarnessChatErrorResponse(requestId, {
    code: "turn_not_found",
    message: `active turn not found for session ${sessionId}`,
  });

const createTurnAbortError = (turnId: string, reason: string): DOMException =>
  new DOMException(
    `cf-harness chat turn ${turnId} canceled: ${reason}`,
    "AbortError",
  );

const interruptedTurnError = (
  turnId: string,
  priorStatus: HarnessChatTurnStatus["status"],
): HarnessChatError => ({
  code: "internal_error",
  message:
    `cf-harness chat turn ${turnId} was interrupted before it reached a terminal state`,
  details: {
    terminalReason: "process_interrupted",
    priorStatus,
  },
});

/** A transcript defect whose missing history cannot be inferred honestly. */
type HarnessTranscriptMalformation =
  | "duplicate_tool_call_id"
  | "tool_result_without_pending_call";

/** Identifies where durable transcript normalization found malformed history. */
class MalformedHarnessChatTranscriptError extends Error {
  /** Kind of malformed history encountered. */
  readonly malformation: HarnessTranscriptMalformation;

  /** Zero-based index of the message where validation failed. */
  readonly transcriptIndex: number;

  /** Constructs an instance naming the defect and its transcript position. */
  constructor(
    malformation: HarnessTranscriptMalformation,
    transcriptIndex: number,
  ) {
    super(
      `durable chat transcript is malformed at message ${transcriptIndex}: ${malformation}`,
    );
    this.name = "MalformedHarnessChatTranscriptError";
    this.malformation = malformation;
    this.transcriptIndex = transcriptIndex;
  }
}

/** Returns the chat error for malformed durable history. */
const malformedTranscriptChatError = (
  error: MalformedHarnessChatTranscriptError,
): HarnessChatError => ({
  code: "internal_error",
  message:
    "The durable chat transcript is malformed and cannot be safely repaired.",
  details: {
    reason: "malformed_transcript",
    malformation: error.malformation,
    transcriptIndex: error.transcriptIndex,
  },
});

/** Returns an explicit tool result whose execution outcome remains unknown. */
const unknownToolOutcome = (
  toolCall: HarnessToolCall,
): HarnessToolTranscriptMessage => ({
  role: "tool",
  toolCallId: toolCall.id,
  toolName: toolCall.function.name,
  content: JSON.stringify({
    type: "cf-harness.tool-outcome-unknown",
    outcome: "unknown",
    reason: "process_interrupted",
    message:
      "The run was interrupted after this tool call was recorded and before a result was recorded. Whether the tool ran or produced side effects is unknown. Inspect current state before deciding whether to retry.",
  }),
});

/** Provider-safe transcript and tool results synthesized to make it safe. */
interface NormalizedHarnessChatTranscript {
  /** Transcript with every repairable tool call paired to one result. */
  transcript: HarnessTranscriptMessage[];

  /** Tool call IDs paired to synthesized unknown-outcome results. */
  synthesizedToolCallIds: readonly string[];
}

/**
 * Makes persisted tool exchanges safe for the next provider request without
 * deleting model-visible history. Missing results become explicit
 * unknown-outcome results at the declaring batch boundary, retaining both the
 * original call (including any compaction continuation) and every later
 * message. Existing results pair by call id across the whole transcript, not
 * by adjacency; only results still missing after that scan are synthesized.
 *
 * A tool result without a pending call cannot be repaired honestly: inventing
 * a call would claim an invocation that may never have happened, while deleting
 * the result would erase the only remaining evidence. A reused call id is
 * similarly ambiguous across batches. Callers therefore fail closed for that
 * session before provider traffic rather than guessing.
 */
const normalizeIncompleteToolExchanges = (
  transcript: readonly HarnessTranscriptMessage[],
): NormalizedHarnessChatTranscript => {
  const normalized: HarnessTranscriptMessage[] = [];
  const synthesizedToolCallIds: string[] = [];
  const seenToolCallIds = new Set<string>();
  const pendingToolCalls = new Map<
    string,
    { toolCall: HarnessToolCall; transcriptIndex: number }
  >();

  for (const [index, message] of transcript.entries()) {
    if (message.role === "tool") {
      if (!pendingToolCalls.delete(message.toolCallId)) {
        throw new MalformedHarnessChatTranscriptError(
          "tool_result_without_pending_call",
          index,
        );
      }
      continue;
    }
    if (message.role !== "assistant" || !message.toolCalls?.length) {
      continue;
    }
    const batchToolCallIds = new Set<string>();
    for (const toolCall of message.toolCalls) {
      if (
        seenToolCallIds.has(toolCall.id) ||
        batchToolCallIds.has(toolCall.id)
      ) {
        throw new MalformedHarnessChatTranscriptError(
          "duplicate_tool_call_id",
          index,
        );
      }
      batchToolCallIds.add(toolCall.id);
      seenToolCallIds.add(toolCall.id);
      pendingToolCalls.set(toolCall.id, { toolCall, transcriptIndex: index });
    }
  }

  const insertions = new Map<number, HarnessToolCall[]>();
  for (const { toolCall, transcriptIndex } of pendingToolCalls.values()) {
    // Keep a batch's real contiguous results in their recorded order, then
    // close only its missing calls before later conversation or compaction can
    // move the provider projection boundary past the declaring call.
    let insertionIndex = transcriptIndex;
    while (transcript[insertionIndex + 1]?.role === "tool") {
      insertionIndex += 1;
    }
    const calls = insertions.get(insertionIndex) ?? [];
    calls.push(toolCall);
    insertions.set(insertionIndex, calls);
  }
  for (const [index, message] of transcript.entries()) {
    normalized.push(message);
    for (const toolCall of insertions.get(index) ?? []) {
      normalized.push(unknownToolOutcome(toolCall));
      synthesizedToolCallIds.push(toolCall.id);
    }
  }
  return { transcript: normalized, synthesizedToolCallIds };
};

const unresumableSessionError = (sessionId: string): HarnessChatError => ({
  code: "incomplete_transcript",
  message:
    `chat session was marked not reusable by an earlier recovery: ${sessionId}`,
});

/** Reports a transcript normalization which could not be made durable. */
const normalizationPersistenceError = (
  sessionId: string,
): HarnessChatError => ({
  code: "incomplete_transcript",
  message: `chat session history could not be normalized: ${sessionId}`,
});

/** A prompt loop reported success with history a provider would reject. */
class HarnessIncompleteTranscriptError extends Error {
  constructor(turnId: string) {
    super(
      `cf-harness chat turn ${turnId} completed with history that does not pair its tool calls with tool results`,
    );
    this.name = "HarnessIncompleteTranscriptError";
  }
}

const chatTurnError = (error: unknown): HarnessChatError => {
  if (error instanceof HarnessIncompleteTranscriptError) {
    return { code: "incomplete_transcript", message: error.message };
  }
  if (
    error instanceof HarnessControlError &&
    (error.code === "provider-configuration-required" ||
      error.code === "provider-auth-required" ||
      error.code === "provider-mismatch" ||
      error.code === "provider-unavailable")
  ) {
    return { code: error.code, message: error.message };
  }
  return {
    code: "internal_error",
    message: describeFailure(error),
  };
};

const isTerminalTurnStatus = (
  status: HarnessChatTurnStatus["status"] | undefined,
): boolean =>
  status === "completed" || status === "failed" || status === "canceled";

const clearActiveTurnStatus = (
  status: HarnessChatSessionStatus,
  updatedAt: string,
): HarnessChatSessionStatus => {
  const { activeTurn: _activeTurn, activeTurnId: _activeTurnId, ...rest } =
    status;
  if (status.status === "closed" || status.status === "failed") {
    return {
      ...rest,
      reusable: false,
      updatedAt,
    };
  }
  return {
    ...rest,
    status: "idle",
    reusable: true,
    updatedAt,
  };
};

const parseToolMessageContent = (
  content: string,
): ReadonlyRecord | undefined => {
  try {
    const parsed: unknown = JSON.parse(content);
    return isObjectNotArray(parsed) ? parsed : undefined;
  } catch {
    return undefined;
  }
};

const toolMessageStatus = (
  parsedContent: ReadonlyRecord | undefined,
): "completed" | "failed" | "denied" => {
  if (parsedContent?.type === "cf-harness.observation-denied") {
    return "denied";
  }
  if (parsedContent?.ok === false) {
    return "failed";
  }
  return "completed";
};

const fileChangeFromToolMessage = (
  message: HarnessToolTranscriptMessage,
  parsedContent: ReadonlyRecord | undefined,
):
  | Extract<HarnessChatStructuredEvent, { kind: "file_changed" }>
  | undefined => {
  if (
    parsedContent === undefined ||
    toolMessageStatus(parsedContent) !== "completed"
  ) {
    return undefined;
  }
  const path = parsedContent.path;
  if (typeof path !== "string" || path.length === 0) {
    return undefined;
  }
  switch (message.toolName) {
    case "write_file": {
      const mode = typeof parsedContent.mode === "string"
        ? parsedContent.mode
        : "replace";
      return {
        kind: "file_changed",
        change: {
          kind: "update",
          path,
          summary: `write_file ${mode}`,
        },
      };
    }
    case "edit_file": {
      const editsApplied = typeof parsedContent.editsApplied === "number"
        ? parsedContent.editsApplied
        : undefined;
      const replacements = typeof parsedContent.replacements === "number"
        ? parsedContent.replacements
        : undefined;
      return {
        kind: "file_changed",
        change: {
          kind: "update",
          path,
          summary: editsApplied !== undefined || replacements !== undefined
            ? `edit_file applied ${editsApplied ?? "?"} edit(s), ${
              replacements ?? "?"
            } replacement(s)`
            : "edit_file updated file",
        },
      };
    }
    default:
      return undefined;
  }
};

export class HarnessInteractiveChatService {
  readonly #basePromptLoopOptions: CreateHarnessPromptLoopOptions;
  readonly #runIdForTurn?: (sessionId: string, turnId: string) => string;
  readonly #loomLocalHostBinding?: LoomLocalHostBinding;
  readonly #loomLocalHostModel?: string;
  readonly #sandboxRuntime: SandboxRuntimeKind;
  readonly #createPromptLoop: HarnessInteractivePromptLoopFactory;
  readonly #now: () => string;
  readonly #randomUUID: () => string;
  readonly #onEvent?: HarnessInteractiveChatEventListener;
  readonly #onEventDeliveryError?:
    HarnessInteractiveChatEventDeliveryErrorHandler;
  readonly #sessionStore?: HarnessChatSessionStore;
  readonly #maxInMemoryEvents?: number;
  readonly #clientActionIdleTimeoutMs: number;
  readonly #systemPrompt?: string;
  readonly #sessions = new Map<string, HarnessInteractiveChatSessionRecord>();
  readonly #events: HarnessChatEventEnvelope[] = [];
  #emitQueue: Promise<void> = Promise.resolve();
  #sequence = 0;

  constructor(options: CreateHarnessInteractiveChatServiceOptions = {}) {
    this.#clientActionIdleTimeoutMs = options.clientActionIdleTimeoutMs ??
      HARNESS_CLIENT_ACTION_IDLE_TIMEOUT_MS;
    this.#basePromptLoopOptions = options.basePromptLoopOptions ?? {};
    if (
      this.#basePromptLoopOptions.fabricSession !== undefined ||
      this.#basePromptLoopOptions.fabricSessionFactory !== undefined
    ) {
      // SES retains its initialization stack. Initialize before a turn's
      // engine can appear there and retain the runtime it later constructs.
      ensureSESLockdown();
    }
    const injectedRunSource = this.#basePromptLoopOptions.engine !== undefined
      ? "engine"
      : this.#basePromptLoopOptions.runState !== undefined
      ? "run state"
      : undefined;
    if (
      options.runIdForTurn !== undefined &&
      injectedRunSource !== undefined
    ) {
      throw new Error(
        `turn run-id mapping cannot be combined with an injected ${injectedRunSource}`,
      );
    }
    this.#runIdForTurn = options.runIdForTurn;
    // Every turn of this host runs on one runtime: the one of the engine or
    // runtime it was handed, or the one its engines build.
    this.#sandboxRuntime = sandboxRuntimeOfOptions({
      sandboxRuntime: this.#basePromptLoopOptions.engine?.sandbox ??
        this.#basePromptLoopOptions.sandboxRuntime,
    });
    if (options.systemPrompt !== undefined) {
      this.#systemPrompt = options.systemPrompt;
    }
    this.#loomLocalHostBinding = loomLocalHostBindingFromPromptLoopOptions(
      this.#basePromptLoopOptions,
    );
    const manifestModel = this.#basePromptLoopOptions.runManifest?.model;
    if (
      this.#loomLocalHostBinding !== undefined &&
      this.#basePromptLoopOptions.model !== undefined &&
      manifestModel !== undefined &&
      this.#basePromptLoopOptions.model !== manifestModel
    ) {
      throw new Error(
        "interactive service model does not match its Loom-local run manifest",
      );
    }
    this.#loomLocalHostModel = this.#loomLocalHostBinding === undefined
      ? undefined
      : this.#basePromptLoopOptions.model ?? manifestModel;
    const codexConfigured =
      this.#basePromptLoopOptions.modelProvider === "openai-codex" ||
      this.#basePromptLoopOptions.modelClient?.providerId === "openai-codex";
    if (codexConfigured && options.credentialOwner === undefined) {
      throw new Error(
        "openai-codex interactive services require one explicit authenticated credential owner",
      );
    }
    if (
      codexConfigured &&
      this.#basePromptLoopOptions.credentialOwnerKey !==
        options.credentialOwner!.ownerKey
    ) {
      throw new Error(
        "interactive service credential owner does not match the owner-bound model client",
      );
    }
    if (
      codexConfigured &&
      this.#basePromptLoopOptions.modelClient?.credentialOwner === undefined
    ) {
      throw new Error(
        "openai-codex interactive services require a model client with an exact credential owner binding",
      );
    }
    if (
      codexConfigured &&
      !harnessCredentialOwnersEqual(
        this.#basePromptLoopOptions.modelClient!.credentialOwner!,
        options.credentialOwner!,
      )
    ) {
      throw new Error(
        "interactive service credential owner does not match the model client's full owner binding",
      );
    }
    this.#createPromptLoop = options.createPromptLoop ??
      defaultPromptLoopFactory;
    this.#now = options.now ?? (() => new Date().toISOString());
    this.#randomUUID = options.randomUUID ?? defaultRandomUUID;
    this.#onEvent = options.onEvent;
    this.#onEventDeliveryError = options.onEventDeliveryError;
    this.#sessionStore = options.sessionStore;
    if (
      options.maxInMemoryEvents !== undefined &&
      (!Number.isInteger(options.maxInMemoryEvents) ||
        options.maxInMemoryEvents < 0)
    ) {
      throw new Error("maxInMemoryEvents must be a non-negative integer");
    }
    this.#maxInMemoryEvents = options.maxInMemoryEvents;
  }

  /**
   * Loads every session, turn, and event the store holds and settles the
   * turns no process is running. A durable store reaches this service held
   * for its own process — a SQLite store another live process holds is
   * refused at open — so every non-terminal turn it carries was left by a
   * process that has exited.
   */
  async initializeFromStore(): Promise<void> {
    if (this.#sessionStore === undefined) {
      return;
    }
    this.#sessions.clear();
    const turnsBySession = new Map<string, HarnessChatTurnRecord[]>();
    for (const turn of await this.#sessionStore.listTurns()) {
      const turns = turnsBySession.get(turn.sessionId) ?? [];
      turns.push(turn);
      turnsBySession.set(turn.sessionId, turns);
    }
    for (const snapshot of await this.#sessionStore.listSessions()) {
      this.#sessions.set(snapshot.session.sessionId, {
        ...(snapshot.clientActionCatalogAnswers === undefined ? {} : {
          clientActionCatalogAnswers: snapshot.clientActionCatalogAnswers,
        }),
        status: snapshot.session,
        transcript: [...snapshot.transcript],
        heldInputs: snapshot.heldInputs,
        ...(snapshot.researchContext === undefined
          ? {}
          : { researchContext: snapshot.researchContext }),
        ...(snapshot.assignedPieces === undefined
          ? {}
          : { assignedPieces: snapshot.assignedPieces }),
        ...(snapshot.handleTable === undefined
          ? {}
          : { handleTable: snapshot.handleTable }),
        canceledTurnIds: new Set(),
        fabricRuntimes: new Set(),
        turns: new Map(
          (turnsBySession.get(snapshot.session.sessionId) ?? []).map((
            turn,
          ) => [turn.turn.turnId, turn]),
        ),
      });
    }
    spliceAll(
      this.#events,
      0,
      this.#events.length,
      await this.#sessionStore.listEvents(),
    );
    this.#pruneInMemoryEvents();
    this.#sequence = Math.max(
      await this.#sessionStore.latestSequence(),
      maxOf(this.#events.map((event) => event.sequence)),
    );
    await this.#terminalizeInterruptedTurnsFromStore();
  }

  events(
    sessionId?: string,
    options: Omit<HarnessChatListEventsParams, "sessionId"> = {},
  ): readonly HarnessChatEventEnvelope[] {
    const afterSequence = options.afterSequence ?? 0;
    const filtered = this.#events.filter((event) =>
      (sessionId === undefined || event.sessionId === sessionId) &&
      event.sequence > afterSequence
    );
    return options.limit === undefined
      ? [...filtered]
      : filtered.slice(0, options.limit);
  }

  listEvents(
    params: HarnessChatListEventsParams = {},
  ): HarnessChatListEventsResult {
    return {
      events: this.events(params.sessionId, {
        afterSequence: params.afterSequence,
        limit: params.limit,
      }),
      latestSequence: this.#sequence,
    };
  }

  async listEventsForReplay(
    params: HarnessChatListEventsParams = {},
  ): Promise<HarnessChatListEventsResult> {
    if (this.#sessionStore === undefined) {
      return this.listEvents(params);
    }
    const [events, latestSequence] = await Promise.all([
      this.#sessionStore.listEvents(params),
      this.#sessionStore.latestSequence(),
    ]);
    return { events, latestSequence };
  }

  turns(
    sessionId?: string,
    options: Omit<HarnessChatListTurnsParams, "sessionId"> = {},
  ): readonly HarnessChatTurnRecord[] {
    const turns = [...this.#sessions.values()].flatMap((
      record,
    ) => [...record.turns.values()]).filter((turn) =>
      (sessionId === undefined || turn.sessionId === sessionId) &&
      (options.status === undefined || turn.turn.status === options.status)
    );
    return turns.map((turn) => ({
      ...turn,
      turn: { ...turn.turn },
    }));
  }

  listTurns(
    params: HarnessChatListTurnsParams = {},
  ): HarnessChatListTurnsResult {
    return {
      turns: this.turns(params.sessionId, { status: params.status }),
    };
  }

  async listTurnsForReplay(
    params: HarnessChatListTurnsParams = {},
  ): Promise<HarnessChatListTurnsResult> {
    if (this.#sessionStore === undefined) {
      return this.listTurns(params);
    }
    return {
      turns: await this.#sessionStore.listTurns(params),
    };
  }

  status(sessionId?: string): HarnessChatStatusResult {
    return {
      sessions: [...this.#sessions.values()]
        .map((record) => record.status)
        .filter((status) =>
          sessionId === undefined || status.sessionId === sessionId
        ),
    };
  }

  /**
   * Waits for the session's turn `turnId` to settle, returning at once when it
   * already has. Throws for a session or turn this service does not know.
   */
  async waitForTurn(sessionId: string, turnId: string): Promise<void> {
    const record = this.#sessions.get(sessionId);
    if (record === undefined) {
      throw new Error(`no session ${sessionId}`);
    }
    if (!record.turns.has(turnId)) {
      throw new Error(`session ${sessionId} has no turn ${turnId}`);
    }
    if (record.activeTurnToken?.turnId === turnId) {
      await record.activeTask;
    }
  }

  async waitForIdle(): Promise<void> {
    while (true) {
      const tasks = [...this.#sessions.values()].flatMap((record) =>
        record.activeTask === undefined ? [] : [record.activeTask]
      );
      if (tasks.length === 0) {
        return;
      }
      await Promise.allSettled(tasks);
    }
  }

  /**
   * Settles every turn, as {@link waitForIdle} does, then releases the Fabric
   * runtimes every session holds, for a host that is stopping. The sessions
   * stay as they are stored, open, so that a later host resumes them on
   * runtimes of its own. A runtime that fails to release does not stop the
   * others; the failures are thrown once every release has settled.
   */
  async releaseFabricRuntimes(): Promise<void> {
    await this.waitForIdle();
    await this.#disposeFabricRuntimes([...this.#sessions.values()]);
  }

  /**
   * Hands a restored session's stored log to its client-action coordinator,
   * which settles as interrupted every request the log left open.
   */
  async #settleInterruptedClientActions(
    record: HarnessInteractiveChatSessionRecord,
  ): Promise<void> {
    const sessionId = record.status.sessionId;
    const stored = this.#sessionStore === undefined
      ? this.events(sessionId)
      : await this.#sessionStore.listEvents({ sessionId });
    const events = stored.map(({ event }) => event);
    if (!events.some((event) => event.kind.startsWith("client_action_"))) {
      return;
    }
    await this.#clientActionCoordinator(record).restore(
      events,
      record.clientActionCatalogAnswers,
    );
  }

  /** The session's client-action coordinator, created on first use. */
  #clientActionCoordinator(
    record: HarnessInteractiveChatSessionRecord,
  ): HarnessClientActionCoordinator {
    const sessionId = record.status.sessionId;
    return record.clientActionCoordinator ??=
      new HarnessClientActionCoordinator({
        emit: (turnId, event, options) =>
          this.#emit(sessionId, turnId, event, options ?? {}),
        newActionId: () => this.#randomUUID(),
        idleTimeoutMs: this.#clientActionIdleTimeoutMs,
      });
  }

  async #terminalizeInterruptedTurnsFromStore(): Promise<void> {
    for (const record of [...this.#sessions.values()]) {
      await this.#settleInterruptedClientActions(record);
      let normalized: NormalizedHarnessChatTranscript | undefined;
      let malformation: MalformedHarnessChatTranscriptError | undefined;
      try {
        normalized = normalizeIncompleteToolExchanges(record.transcript);
      } catch (error) {
        if (error instanceof MalformedHarnessChatTranscriptError) {
          malformation = error;
        } else {
          throw error;
        }
      }
      const normalizedTranscript = normalized !== undefined &&
          normalized.synthesizedToolCallIds.length > 0
        ? normalized.transcript
        : undefined;
      const recoveryEmitOptions = (
        options: HarnessInteractiveChatEmitOptions = {},
      ): HarnessInteractiveChatEmitOptions =>
        normalizedTranscript === undefined
          ? options
          : { ...options, transcript: normalizedTranscript };

      const activeTurnId = record.status.activeTurnId;
      const activeTurn = activeTurnId === undefined
        ? undefined
        : record.turns.get(activeTurnId);
      if (activeTurnId !== undefined && activeTurn === undefined) {
        await this.#emit(record.status.sessionId, activeTurnId, {
          kind: "turn_failed",
          turnId: activeTurnId,
          error: interruptedTurnError(
            activeTurnId,
            record.status.activeTurn?.status ?? "running",
          ),
        }, recoveryEmitOptions());
      } else if (
        activeTurn !== undefined &&
        isTerminalTurnStatus(activeTurn.turn.status)
      ) {
        const updatedAt = this.#now();
        const session = clearActiveTurnStatus(record.status, updatedAt);
        const nextTurn = activeTurnId === undefined ? undefined : activeTurn;
        await this.#emit(
          record.status.sessionId,
          undefined,
          {
            kind: "status_changed",
            session,
          },
          recoveryEmitOptions(
            nextTurn === undefined ? {} : { turnRecord: nextTurn },
          ),
        );
      }

      for (const turn of [...record.turns.values()]) {
        if (isTerminalTurnStatus(turn.turn.status)) {
          continue;
        }
        if (turn.turn.status === "canceling") {
          const updatedAt = this.#now();
          const nextTurn = this.#updatedTurnRecord(record, turn.turn.turnId, {
            status: "canceled",
            updatedAt,
            endedAt: updatedAt,
            cancelReason: turn.turn.cancelReason ?? "process_interrupted",
          });
          if (record.status.activeTurnId === turn.turn.turnId) {
            const session = clearActiveTurnStatus(record.status, updatedAt);
            await this.#emit(
              record.status.sessionId,
              undefined,
              {
                kind: "status_changed",
                session,
              },
              recoveryEmitOptions(
                nextTurn === undefined ? {} : { turnRecord: nextTurn },
              ),
            );
          } else if (nextTurn !== undefined) {
            const session = {
              ...record.status,
              updatedAt,
            };
            await this.#emit(record.status.sessionId, undefined, {
              kind: "status_changed",
              session,
            }, recoveryEmitOptions({ turnRecord: nextTurn }));
          }
          continue;
        }
        await this.#emit(record.status.sessionId, turn.turn.turnId, {
          kind: "turn_failed",
          turnId: turn.turn.turnId,
          error: interruptedTurnError(turn.turn.turnId, turn.turn.status),
        }, recoveryEmitOptions());
      }

      if (malformation !== undefined) {
        // Terminalization can make a session reusable, so apply the malformed
        // transcript refusal only after every interrupted turn is settled.
        record.recoveryError = malformedTranscriptChatError(malformation);
        if (record.status.reusable) {
          const updatedAt = this.#now();
          await this.#emit(record.status.sessionId, undefined, {
            kind: "status_changed",
            session: { ...record.status, reusable: false, updatedAt },
          });
        }
        continue;
      }
      if (normalizedTranscript === undefined) {
        // A safe transcript does not explain a durable `reusable=false` marker.
        // Preserve that refusal rather than inferring that the session is safe.
        if (!record.status.reusable) {
          record.recoveryError = unresumableSessionError(
            record.status.sessionId,
          );
        }
        continue;
      }
      if (record.transcript === normalizedTranscript) {
        continue;
      }
      const updatedAt = this.#now();
      // No turn needed terminalization, so persist normalized history on its
      // own status event. Adoption still happens only after the write commits.
      try {
        await this.#emit(record.status.sessionId, undefined, {
          kind: "status_changed",
          session: { ...record.status, updatedAt },
        }, { transcript: normalizedTranscript });
      } catch (error) {
        // #emit adopts the transcript only after the store commit, before it
        // notifies the listener. A listener fault must still propagate, but it
        // cannot turn already-durable provider-safe history into a refusal.
        if (record.transcript !== normalizedTranscript) {
          record.recoveryError = normalizationPersistenceError(
            record.status.sessionId,
          );
        }
        throw error;
      }
    }
  }

  async handleRequest(
    request: HarnessChatRequestEnvelope,
  ): Promise<HarnessChatResponse> {
    switch (request.method) {
      case "start_session":
        return withProtocolEcho(
          await this.startSession(request.requestId, request.params),
        );
      case "start_turn":
        return withProtocolEcho(
          await this.startTurn(request.requestId, request.params),
        );
      case "cancel_turn":
        return await this.cancelTurn(
          request.requestId,
          request.params.sessionId,
          request.params.turnId,
          request.params.reason,
        );
      case "close_session":
        return await this.closeSession(
          request.requestId,
          request.params.sessionId,
          request.params.reason,
        );
      case "resolve_client_action":
        return await this.resolveClientAction(
          request.requestId,
          request.params,
        );
      case "status":
        return createHarnessChatOkResponse(
          request.requestId,
          this.status(request.params.sessionId),
        );
      case "list_events":
        return createHarnessChatOkResponse(
          request.requestId,
          await this.listEventsForReplay(request.params),
        );
      case "list_turns":
        return createHarnessChatOkResponse(
          request.requestId,
          await this.listTurnsForReplay(request.params),
        );
    }
  }

  async startSession(
    requestId: string,
    params: HarnessChatStartSessionParams,
  ): Promise<HarnessChatResponse<HarnessChatSessionStatus>> {
    const mismatch = protocolMismatchError(requestId, params.protocol);
    if (mismatch !== undefined) return mismatch;
    const sessionId = params.sessionId ?? this.#randomUUID();
    if (this.#sessions.has(sessionId)) {
      return sessionExistsError(requestId, sessionId);
    }
    if (await this.#sessionStore?.getSession(sessionId) !== undefined) {
      return sessionExistsError(requestId, sessionId);
    }
    if (this.#sessions.has(sessionId)) {
      return sessionExistsError(requestId, sessionId);
    }
    if (
      this.#loomLocalHostModel !== undefined && params.model !== undefined &&
      params.model !== this.#loomLocalHostModel
    ) {
      return providerMismatchError(
        requestId,
        "chat session model does not match the local Loom host binding",
      );
    }
    const model = this.#loomLocalHostModel ?? params.model;
    if (
      this.#loomLocalHostBinding !== undefined &&
      (model === undefined || model.trim() === "")
    ) {
      return providerMismatchError(
        requestId,
        "local Loom chat sessions require a durable model binding",
      );
    }
    const session = createHarnessChatSessionStatus({
      sessionId,
      createdAt: this.#now(),
      workspace: params.workspace,
      context: params.context,
      model,
      loomLocalHostBinding: this.#loomLocalHostBinding,
      artifactRoot: params.artifactRoot,
      sandboxRuntime: this.#sandboxRuntime,
      capabilities: params.capabilities,
      policy: resolveHarnessChatPolicy(
        params.policy,
        params.context,
        this.#basePromptLoopOptions.loomAuthoring?.allowCommentThreads === true,
      ),
      browserAccess: params.browserAccess,
      metadata: params.metadata,
    });
    this.#sessions.set(session.sessionId, {
      status: session,
      transcript: [],
      canceledTurnIds: new Set(),
      fabricRuntimes: new Set(),
      turns: new Map(),
      ...(params.clientActions === true ? { clientActions: true } : {}),
    });
    try {
      await this.#emit(session.sessionId, undefined, {
        kind: "session_started",
        session,
      });
    } catch (error) {
      this.#sessions.delete(session.sessionId);
      throw error;
    }
    return createHarnessChatOkResponse(requestId, session);
  }

  /**
   * Starts a turn in a session. `attached` carries what an in-process caller
   * hands the turn that no wire request can: a browser host whose session the
   * turn's browser children drive. It lives for the turn and is not recorded.
   */
  async startTurn(
    requestId: string,
    params: HarnessChatStartTurnParams,
    attached: { browserHost?: HarnessBrowserHost } = {},
  ): Promise<HarnessChatResponse<HarnessChatTurnStatus>> {
    const mismatch = protocolMismatchError(requestId, params.protocol);
    if (mismatch !== undefined) return mismatch;
    if (
      params.input.loomId !== undefined &&
      (typeof params.input.loomId !== "string" ||
        !/^loom-[a-f0-9]{16}$/.test(params.input.loomId))
    ) {
      return createHarnessChatErrorResponse(requestId, {
        code: "invalid_request",
        message: "loomId must be a canonical Loom identifier",
      });
    }
    const record = this.#sessions.get(params.sessionId);
    if (record === undefined) {
      return sessionNotFoundError(requestId, params.sessionId);
    }
    // A turn can opt its session in, so a client that talks to a session it
    // did not start (the console's follow-up turns) can still ask.
    if (params.clientActions === true) record.clientActions = true;
    if (this.#loomLocalHostBinding !== undefined) {
      if (
        !loomLocalHostBindingsEqual(
          this.#loomLocalHostBinding,
          record.status.loomLocalHostBinding,
        )
      ) {
        return providerMismatchError(
          requestId,
          "durable chat session does not match the local Loom host binding",
        );
      }
      if (
        record.status.model === undefined || record.status.model.trim() === ""
      ) {
        return providerMismatchError(
          requestId,
          "durable chat session is missing its model binding",
        );
      }
      if (
        this.#loomLocalHostModel !== undefined &&
        record.status.model !== this.#loomLocalHostModel
      ) {
        return providerMismatchError(
          requestId,
          "durable chat session model does not match the local Loom host binding",
        );
      }
    }
    // What the session's earlier turns labelled is labelled where the runtime
    // they ran on keeps labels, which another runtime need not read, so a
    // session goes on only on the runtime it started on. A session stored
    // before hosts recorded a runtime has none to compare, and is bound below
    // to the runtime this turn runs on. The status is read from a store
    // another build may have written, so a runtime it names is checked rather
    // than trusted to be the one there is.
    const recorded: string | undefined = record.status.sandboxRuntime;
    if (recorded === DOCKER_RUNTIME_NAME) {
      return providerMismatchError(
        requestId,
        `chat session \`${params.sessionId}\` started on the Docker driver ` +
          "(`docker`), which this cf-harness no longer has, and a session " +
          "goes on only on the runtime it started on, since another need not " +
          "read the CFC labels of its files where that one kept them. Start a " +
          "new session.",
      );
    }
    if (recorded !== undefined && sandboxRuntimeNamed(recorded) === undefined) {
      return providerMismatchError(
        requestId,
        `chat session \`${params.sessionId}\` records that it started on the ` +
          `sandbox runtime \`${recorded}\`, which this cf-harness does not ` +
          "know, so it cannot tell whether this host runs the same one. " +
          "Start a new session, or go on with this one on the cf-harness " +
          "that started it.",
      );
    }
    if (record.status.status === "closed") {
      return sessionClosedError(requestId, params.sessionId);
    }
    if (record.recoveryError !== undefined) {
      return createHarnessChatErrorResponse(requestId, record.recoveryError);
    }
    // Only provider-safe history reaches a record without a recovery error:
    // the store's malformed history set one above, and every transcript a
    // turn hands back is checked before it is adopted.
    const normalizedTranscript = normalizeIncompleteToolExchanges(
      record.transcript,
    );
    if (
      record.activeTask !== undefined ||
      record.status.activeTurnId !== undefined
    ) {
      return activeTurnError(requestId, record.status);
    }
    if (record.startingTurnId !== undefined) {
      return activeTurnError(requestId, record.status, record.startingTurnId);
    }
    const context = params.context ?? record.status.context;
    const sessionPolicy = resolveHarnessChatPolicy(
      params.policy ?? record.status.policy,
      context,
      this.#basePromptLoopOptions.loomAuthoring?.allowCommentThreads === true,
    );
    // A turn its caller attached a browser host to may delegate to browser
    // children: the host is the browser they drive, and attaching one is the
    // caller's decision. The session's policy, which a later turn without a
    // host runs under, stays as it is.
    const policy = attached.browserHost !== undefined &&
        !sessionPolicy.allowedSubagentProfiles.includes(
          BROWSER_SUBAGENT_PROFILE,
        )
      ? {
        ...sessionPolicy,
        allowedSubagentProfiles: [
          ...sessionPolicy.allowedSubagentProfiles,
          BROWSER_SUBAGENT_PROFILE,
        ],
      }
      : sessionPolicy;
    const browserAccess = params.browserAccess ?? record.status.browserAccess;
    if (
      policy.allowedSubagentProfiles.includes(BROWSER_SUBAGENT_PROFILE) &&
      browserAccess === undefined && attached.browserHost === undefined
    ) {
      return browserAccessRequiredError(requestId);
    }

    const turnId = params.turnId ?? this.#randomUUID();
    if (record.turns.has(turnId)) {
      return turnExistsError(requestId, params.sessionId, turnId);
    }

    const startedAt = this.#now();
    const turn: HarnessChatTurnStatus = {
      turnId,
      status: "running",
      startedAt,
      updatedAt: startedAt,
    };
    const turnRecord: HarnessChatTurnRecord = {
      sessionId: params.sessionId,
      turn,
      input: params.input,
      policy,
      ...(context !== undefined ? { context } : {}),
      ...(browserAccess !== undefined ? { browserAccess } : {}),
      ...(params.metadata !== undefined ? { metadata: params.metadata } : {}),
    };
    // The turn's task starts in the step that commits the turn, so nothing
    // finds the turn without the task that settles it: not a caller waiting
    // for it while `turn_started` is still being delivered, and not a turn
    // whose delivery then fails.
    const abortController = new AbortController();
    const activeTurnToken = { turnId };
    let started = false;
    const startTask = () => {
      const current = this.#sessions.get(params.sessionId);
      if (current === undefined) {
        return;
      }
      started = true;
      const finalizeTask = (interrupted?: HarnessChatTurnCheckpoint) =>
        this.#finalizeTurnTask(
          params.sessionId,
          turnId,
          activeTurnToken,
          interrupted,
        );
      current.activeTurnToken = activeTurnToken;
      current.activeTask = this.#runTurn(
        current,
        turnId,
        params,
        abortController.signal,
        policy,
        browserAccess,
        attached.browserHost,
      ).then(finalizeTask, () => finalizeTask()).catch(() => {});
      current.activeAbortController = abortController;
    };
    record.startingTurnId = turn.turnId;
    record.startingTurn = turn;
    try {
      if (
        await this.#sessionStore?.getTurn(params.sessionId, turnId) !==
          undefined
      ) {
        return turnExistsError(requestId, params.sessionId, turnId);
      }
      // A session with no recorded runtime is bound to the one its first turn
      // here runs on. The status is saved with the event below, so the
      // binding is durable exactly where the turn is.
      if (record.status.sandboxRuntime === undefined) {
        record.status = {
          ...record.status,
          sandboxRuntime: this.#sandboxRuntime,
        };
      }
      await this.#emit(params.sessionId, turn.turnId, {
        kind: "turn_started",
        turn,
      }, {
        turnRecord,
        createTurn: true,
        onCommitted: startTask,
        ...(normalizedTranscript.synthesizedToolCallIds.length > 0
          ? { transcript: normalizedTranscript.transcript }
          : {}),
      });
    } catch (error) {
      if (error instanceof DurableTurnExistsError) {
        return turnExistsError(requestId, params.sessionId, turnId);
      }
      throw error;
    } finally {
      if (record.startingTurnId === turn.turnId) {
        record.startingTurnId = undefined;
        record.startingTurn = undefined;
      }
    }

    if (!started) {
      return sessionNotFoundError(requestId, params.sessionId);
    }
    return createHarnessChatOkResponse(requestId, turn);
  }

  async cancelTurn(
    requestId: string,
    sessionId: string,
    turnId?: string,
    reason = "canceled",
  ): Promise<HarnessChatResponse<HarnessChatSessionStatus>> {
    const record = this.#sessions.get(sessionId);
    if (record === undefined) {
      return sessionNotFoundError(requestId, sessionId);
    }
    if (record.status.activeTurnId === undefined) {
      return turnNotFoundError(requestId, sessionId);
    }
    if (turnId !== undefined && record.status.activeTurnId !== turnId) {
      return turnNotFoundError(requestId, sessionId);
    }
    const activeTurnId = record.status.activeTurnId;
    record.canceledTurnIds.add(activeTurnId);
    record.activeAbortController?.abort(
      createTurnAbortError(activeTurnId, reason),
    );
    const recorded = this.#emit(sessionId, activeTurnId, {
      kind: "turn_canceled",
      turnId: activeTurnId,
      reason,
    });
    record.pendingCancel = recorded.catch(() => {});
    await recorded;
    return createHarnessChatOkResponse(
      requestId,
      this.#sessions.get(sessionId)!.status,
    );
  }

  /**
   * Settles a turn's task. A turn the person canceled is recorded as canceled
   * here, and its interrupted history becomes the session's checkpoint so the
   * next turn still sees what was asked. A session closed mid-turn saves
   * nothing: it never runs another turn.
   */
  async #finalizeTurnTask(
    sessionId: string,
    turnId: string,
    activeTurnToken: HarnessActiveTurnToken,
    interrupted?: HarnessChatTurnCheckpoint,
  ): Promise<void> {
    const latest = this.#sessions.get(sessionId);
    if (latest?.activeTurnToken !== activeTurnToken) {
      return;
    }
    /** Releases this task without clearing a newer turn's ownership. */
    const releaseTask = () => {
      if (latest.activeTurnToken !== activeTurnToken) return;
      latest.activeTurnToken = undefined;
      latest.activeTask = undefined;
      latest.activeAbortController = undefined;
      latest.pendingCancel = undefined;
      latest.canceledTurnIds.delete(turnId);
    };
    try {
      // A turn can stop the moment it is canceled, before the cancel is
      // recorded; once it is, the session reads as canceling.
      if (latest.pendingCancel !== undefined) {
        await latest.pendingCancel;
      }
      if (
        latest.status.status === "canceling" &&
        latest.status.activeTurnId === turnId
      ) {
        const updatedAt = this.#now();
        const nextTurn = this.#updatedTurnRecord(latest, turnId, {
          status: "canceled",
          updatedAt,
          endedAt: updatedAt,
          cancelReason: latest.status.activeTurn?.cancelReason,
        });
        const session = clearActiveTurnStatus(latest.status, updatedAt);
        const transcript = interrupted === undefined
          ? undefined
          : (await prepareNextHarnessRun({
            runState: createHarnessRunState({
              currentDir: latest.status.workspace?.cwd ?? "/workspace",
              cfcEnforcementMode: "disabled",
              status: "canceled",
            }),
            transcript: interrupted.transcript,
          })).transcript;
        // Checked rather than assumed: history a provider would refuse is not
        // saved, and the session keeps the checkpoint it already had.
        const checkpoint = transcript !== undefined &&
            isResumableHarnessTranscript(transcript)
          ? {
            transcript,
            heldInputs: interrupted?.heldInputs,
            ...(interrupted?.researchContext === undefined
              ? {}
              : { researchContext: interrupted.researchContext }),
            ...(interrupted?.handleTable === undefined
              ? {}
              : { handleTable: interrupted.handleTable }),
          }
          : {};
        await this.#emit(sessionId, undefined, {
          kind: "status_changed",
          session,
        }, {
          ...(nextTurn === undefined ? {} : { turnRecord: nextTurn }),
          ...checkpoint,
          onCommitted: releaseTask,
        });
      }
    } finally {
      releaseTask();
    }
  }

  async closeSession(
    requestId: string,
    sessionId: string,
    reason = "closed",
  ): Promise<HarnessChatResponse<HarnessChatSessionStatus>> {
    const record = this.#sessions.get(sessionId);
    if (record === undefined) {
      return sessionNotFoundError(requestId, sessionId);
    }
    if (record.status.activeTurnId !== undefined) {
      const activeTurnId = record.status.activeTurnId;
      record.canceledTurnIds.add(activeTurnId);
      record.activeAbortController?.abort(
        createTurnAbortError(activeTurnId, reason),
      );
      await this.#emit(sessionId, activeTurnId, {
        kind: "turn_canceled",
        turnId: activeTurnId,
        reason,
      });
    }
    try {
      await this.#emit(sessionId, undefined, {
        kind: "session_closed",
        reason,
      });
    } finally {
      // Closing is durable even if event delivery fails. An active turn may
      // still be using its runtime; its finally block releases it on unwind.
      if (
        record.status.status === "closed" && record.activeTask === undefined
      ) {
        await this.#disposeFabricRuntimes([record]);
      }
    }
    return createHarnessChatOkResponse(
      requestId,
      this.#sessions.get(sessionId)!.status,
    );
  }

  /**
   * Takes the person's answer for one pending action: a final action's
   * outcome, or a typed request's settlement. The same method backs the
   * stdio request and the console route, and both read the answer with the
   * coordinator's one reader.
   */
  async resolveClientAction(
    requestId: string,
    params: unknown,
  ): Promise<HarnessChatResponse<HarnessChatResolveClientActionResult>> {
    const answer = readHarnessClientActionAnswer(params);
    if (answer === undefined) {
      return createHarnessChatErrorResponse(requestId, {
        code: "invalid_request",
        message: HARNESS_CLIENT_ACTION_ANSWER_REQUIREMENT,
      });
    }
    const { sessionId, actionId } = answer.params;
    const record = this.#sessions.get(sessionId);
    if (record === undefined) {
      return sessionNotFoundError(requestId, sessionId);
    }
    const verdict = await this.#clientActionCoordinator(record).resolve(
      answer,
    );
    switch (verdict.status) {
      case "accepted":
        return createHarnessChatOkResponse(requestId, { ok: true });
      case "already_settled":
        return createHarnessChatErrorResponse(requestId, {
          code: "action_resolved",
          message: `client action already settled: ${actionId}`,
        });
      case "unknown":
        return createHarnessChatErrorResponse(requestId, {
          code: "unknown_action",
          message: `no pending client action: ${actionId}`,
        });
      case "mismatched":
        return createHarnessChatErrorResponse(requestId, {
          code: "invalid_request",
          message: verdict.message,
        });
    }
  }

  /**
   * Disposes of every Fabric runtime `records` hold, then throws the failure,
   * or an `AggregateError` of the failures, once every disposal has settled.
   */
  async #disposeFabricRuntimes(
    records: readonly HarnessInteractiveChatSessionRecord[],
  ): Promise<void> {
    const runtimes = records.flatMap((record) => {
      const held = [...record.fabricRuntimes];
      record.fabricRuntimes.clear();
      return held;
    });
    const failures = (await Promise.allSettled(
      runtimes.map(async (runtime) => await runtime.dispose()),
    )).flatMap((outcome) =>
      outcome.status === "rejected" ? [outcome.reason] : []
    );
    if (failures.length > 1) {
      throw new AggregateError(
        failures,
        `${failures.length} Fabric runtimes failed to dispose`,
      );
    }
    if (failures.length === 1) {
      throw failures[0];
    }
  }

  async #runTurn(
    record: HarnessInteractiveChatSessionRecord,
    turnId: string,
    params: HarnessChatStartTurnParams,
    signal: AbortSignal,
    policy: HarnessChatPolicy,
    browserAccess: HarnessChatBrowserAccessLease | undefined,
    browserHost: HarnessBrowserHost | undefined,
  ): Promise<HarnessChatTurnCheckpoint | undefined> {
    const session = record.status;
    const researchGoal = record.researchContext?.researchGoal ??
      params.input.text;
    const inputCells = inputCellsForHarnessTurn(
      params.inputCells,
      record.assignedPieces,
    );
    // Seeded only when the durable history carries no system message. A turn
    // persists the transcript it ran, so the second turn of a seeded session
    // finds the message already there and prepends nothing.
    const seededSystemPrompt: readonly HarnessTranscriptMessage[] =
      this.#systemPrompt !== undefined &&
        !record.transcript.some((message) => message.role === "system")
        ? [{ role: "system", content: this.#systemPrompt }]
        : [];
    // The last resumable point this turn reached. It starts at the turn's own
    // request and advances with each completed tool batch; a cancel keeps it,
    // and a failure keeps it only once a batch completed and the host opted in.
    let interruptedCheckpoint: HarnessChatTurnCheckpoint | undefined;
    let completedCheckpoint:
      | (HarnessChatTurnCheckpoint & {
        researchContext: HarnessChatResearchContext;
      })
      | undefined;
    // The `delegate_task` children this turn has announced, keyed by the
    // parent tool call that started each one. Membership is what closes the
    // bracket: a `subagent_completed` is emitted only for a child whose
    // `subagent_started` this turn already wrote.
    const startedSubagents = new Map<string, HarnessChatSubagentSummary>();

    const heldInputs = (state?: HarnessRunState): HarnessHeldInput[] =>
      joinHeldInputs(
        record.heldInputs ?? [],
        inputsHeldByHarnessRun(state ?? {}),
      );

    try {
      let started: {
        loop: HarnessInteractivePromptLoop;
        contextMessages: readonly string[];
        handleTable?: HarnessHandleTable;
        runState?: HarnessRunState;
      } | undefined;
      const prior = createHarnessRunState({
        status: "completed",
        currentDir: session.workspace?.cwd ?? "/workspace",
        cfcEnforcementMode: policy.cfcEnforcementMode ?? "disabled",
        ...(record.transcript.length === 0
          ? {}
          : { promptSlotBinding: policy.promptSlot }),
      });
      prior.handleTable = record.handleTable;
      prior.assignedPieces = record.assignedPieces === undefined
        ? undefined
        : [...record.assignedPieces];
      prior.researchRuns = record.researchContext?.runs === undefined
        ? undefined
        : [...record.researchContext.runs];
      prior.cfcModelContext = record.researchContext?.cfcModelContext;
      prior.researchGoal = researchGoal;
      const { transcript } = await prepareNextHarnessRun({
        runState: prior,
        transcript: [...seededSystemPrompt, ...record.transcript],
        prompt: params.input.text,
        imageAttachments: params.input.imageAttachments,
        inputCells: params.inputCells,
        heldInputs: record.heldInputs,
        ...(this.#basePromptLoopOptions.loomAuthoring === undefined
          ? {}
          : { loomContext: { loomId: params.input.loomId } }),
        establishContext: async (next) => {
          started = await this.#startPromptLoop(
            {
              ...this.#buildPromptLoopOptions(
                session,
                turnId,
                policy,
                browserAccess,
                inputCells,
                params.patternRefs,
                params.input.loomId,
                browserHost,
              ),
              taskText: params.input.text,
              researchGoal,
              ...(this.#basePromptLoopOptions.fabricSession !== undefined ||
                  this.#basePromptLoopOptions.fabricSessionFactory !== undefined
                ? {
                  onFabricSessionCreated: (fabric: HarnessFabricSession) => {
                    record.fabricRuntimes.add(fabric.pieces.runtime);
                    this.#basePromptLoopOptions.onFabricSessionCreated?.(
                      fabric,
                    );
                  },
                }
                : {}),
              ...(next.researchRuns === undefined
                ? {}
                : { inheritedResearchRuns: next.researchRuns }),
              ...(next.cfcModelContext === undefined
                ? {}
                : { inheritedCfcModelContext: next.cfcModelContext }),
              ...(next.handleTable === undefined ||
                  this.#basePromptLoopOptions.engine !== undefined ||
                  this.#basePromptLoopOptions.runState !== undefined
                ? {}
                : { inheritedHandleTable: next.handleTable }),
            },
          );
          return {
            messages: started.contextMessages,
            runState: started.runState,
          };
        },
      });
      const { loop, handleTable: startupHandleTable } = started!;
      interruptedCheckpoint = {
        transcript: [...transcript],
        heldInputs: heldInputs(started!.runState),
        ...(startupHandleTable === undefined
          ? {}
          : { handleTable: startupHandleTable }),
      };
      const result = await loop.runTranscript({
        transcript,
        ...(record.researchContext?.runs.length
          ? {}
          : { openingResearchTask: params.input.text }),
        model: session.model,
        promptSlotBinding: policy.promptSlot,
        signal,
        onOpeningResearch: async (research) => {
          if (record.canceledTurnIds.has(turnId)) return;
          const tool = {
            toolCallId: research.toolCallId,
            toolId: "research",
            title: "Orienting: working out what is already available",
          };
          await this.#emit(
            session.sessionId,
            turnId,
            research.status === "pending"
              ? { kind: "tool_started", tool }
              : { kind: "tool_completed", tool, status: research.status },
          );
        },
        onModelUsage: async ({ totalUsage }) => {
          if (record.canceledTurnIds.has(turnId)) return;
          await this.#emit(session.sessionId, turnId, {
            kind: "turn_usage",
            turnId,
            ...(totalUsage === undefined ? {} : { usage: totalUsage }),
            elapsedMs: harnessChatTurnElapsedMs(
              record.turns.get(turnId)?.turn.startedAt,
              this.#now(),
            ),
          });
        },
        onCheckpoint: (checkpoint) => {
          if (
            record.canceledTurnIds.has(turnId) ||
            !isResumableHarnessTranscript(checkpoint.transcript)
          ) return;
          const transcript = structuredClone([...checkpoint.transcript]);
          restoreHarnessTranscriptOmissions(
            transcript,
            createHarnessTranscriptOmissions(checkpoint.transcript),
          );
          completedCheckpoint = {
            transcript,
            heldInputs: heldInputs(checkpoint.runState),
            researchContext: structuredClone({
              researchGoal,
              runs: selectResearchContext(
                checkpoint.runState.researchRuns ?? [],
              ),
              ...(checkpoint.runState.cfcModelContext === undefined ? {} : {
                cfcModelContext: checkpoint.runState.cfcModelContext,
              }),
            }),
            ...(checkpoint.runState.handleTable === undefined ? {} : {
              handleTable: structuredClone(checkpoint.runState.handleTable),
            }),
          };
          interruptedCheckpoint = completedCheckpoint;
        },
        onTranscriptEvent: async (event) => {
          if (record.canceledTurnIds.has(turnId) || event.seed) return;
          if (event.subagent !== undefined) {
            await this.#emitSubagentTranscriptEvent(
              session.sessionId,
              turnId,
              startedSubagents,
              event.subagent,
              event,
            );
            return;
          }
          await this.#emitTranscriptEvent(
            session.sessionId,
            turnId,
            event,
            startedSubagents,
          );
        },
      });
      if (record.canceledTurnIds.has(turnId)) {
        return interruptedCheckpoint;
      }
      // A loop that reports success still has to hand back history a provider
      // accepts. Checking here keeps an unpaired transcript from being promoted
      // and advertised as reusable, rather than leaving it to be discovered on
      // the next turn.
      if (!isResumableHarnessTranscript(result.transcript)) {
        throw new HarnessIncompleteTranscriptError(turnId);
      }
      // The copy keeps the durable checkpoint independent of the array the loop
      // appended to. Passing it through the emit promotes it inside the same
      // transaction that records `turn_completed`, and only if that commits.
      await this.#emit(session.sessionId, turnId, {
        kind: "turn_completed",
        turnId,
        ...(result.taskOutcome ?? { outcome: "completed" as const }),
        finalText: result.finalAssistantText,
        ...((result.totalUsage ?? result.usage) !== undefined
          ? { usage: result.totalUsage ?? result.usage }
          : {}),
      }, {
        transcript: [...result.transcript],
        heldInputs: heldInputs(result.runState),
        researchContext: {
          researchGoal,
          runs: selectResearchContext(result.runState.researchRuns ?? []),
          ...(result.runState.cfcModelContext === undefined
            ? {}
            : { cfcModelContext: result.runState.cfcModelContext }),
        },
        ...(result.runState.assignedPieces?.length
          ? { assignedPieces: result.runState.assignedPieces }
          : params.inputCells !== undefined
          ? { assignedPieces: [] }
          : {}),
        ...(result.runState.handleTable === undefined
          ? {}
          : { handleTable: result.runState.handleTable }),
      });
    } catch (error) {
      if (record.canceledTurnIds.has(turnId)) {
        return interruptedCheckpoint;
      }
      // A turn that already reached a terminal status committed its outcome
      // before this threw, which leaves delivering the event as the only thing
      // that can have failed. Recording the turn as failed on the strength of
      // that would overwrite an outcome the store already holds, so the turn is
      // left as it finished and the failure stays a delivery failure.
      if (isTerminalTurnStatus(record.turns.get(turnId)?.turn.status)) {
        return;
      }
      // Promote completed evidence atomically with the failure when the host
      // opted in. Unpaired activity remains solely in the audit trail and run
      // artifacts.
      const retained = this.#basePromptLoopOptions.finalizeOnTurnLimit
        ? completedCheckpoint
        : undefined;
      const checkpoint = retained === undefined ? undefined : {
        ...retained,
        transcript: (await prepareNextHarnessRun({
          runState: createHarnessRunState({
            currentDir: session.workspace?.cwd ?? "/workspace",
            cfcEnforcementMode: "disabled",
            status: "failed",
          }),
          transcript: retained.transcript,
        })).transcript,
      };
      await this.#emit(
        session.sessionId,
        turnId,
        {
          kind: "turn_failed",
          turnId,
          error: chatTurnError(error),
        },
        checkpoint,
      );
    } finally {
      if (record.status.status === "closed") {
        await this.#disposeFabricRuntimes([record]);
      }
    }
  }

  /**
   * Starts a turn's loop on a run that already holds everything it was
   * configured with, and returns the context messages announcing it.
   *
   * A turn is its own run, so this happens per turn against the engine this
   * builds and hands to the loop: the skill registry has to be on the run
   * state before the first model turn for `read_skill_resource` to answer and
   * for a delegated subagent to inherit its profile's preloaded skills, and
   * the grants and input cells mint their tokens into that run's handle
   * table — the one the session carried forward, where the options name it —
   * so the tokens a turn is told about are ones its own run holds.
   *
   * Tools reach the tree on the host here, so the skills scan records host
   * paths and no sandbox mount is involved.
   */
  async #startPromptLoop(
    options: CreateHarnessPromptLoopOptions,
  ): Promise<{
    loop: HarnessInteractivePromptLoop;
    contextMessages: readonly string[];

    /**
     * The run's handle table once the context is established: the one the
     * context messages' tokens resolve in. Absent where no run was brought
     * up here.
     */
    handleTable?: HarnessHandleTable;
    runState?: HarnessRunState;
  }> {
    // The skills root reaches this either way: on the options directly, or on
    // an injected engine's own config (where `options.skillsRoot` is unset).
    // Read both so neither shape is missed.
    const skillsRoot = options.engine?.config.skillsRoot ?? options.skillsRoot;
    const fabricSession = options.engine?.config.fabricSession ??
      options.fabricSession;
    if (
      options.engine === undefined && skillsRoot === undefined &&
      fabricSession === undefined &&
      options.fabricSessionFactory === undefined &&
      (options.inputCells?.length ?? 0) === 0 &&
      (options.patternRefs?.length ?? 0) === 0
    ) {
      // Nothing configured needs a run to be brought up before its first model
      // turn, and constructing an engine to discover that would build a
      // sandbox runtime for a turn that has no use for one.
      return {
        loop: this.#createPromptLoop(options),
        contextMessages: [
          ...pieceTargetingContextMessages([]),
          REVISION_VERIFICATION_GUIDANCE,
        ],
      };
    }
    const engine = options.engine ?? new CfHarnessEngine(options);
    const contextMessages = await establishHarnessSessionContext({
      engine,
      config: {
        ...(skillsRoot !== undefined ? { skillsRoot } : {}),
        skillNames: [],
        allowedToolIds: options.allowedToolIds,
        allowedSubagentProfiles: options.allowedSubagentProfiles,
      },
      // The failure is logged as its description, as the CLI logs it. The
      // console keeps what it is handed, and an error's call sites keep their
      // receivers, this engine among them, and with it the fabric session and
      // its runtime, past the session's close.
      onGrantsUnavailable: (error) =>
        console.error(
          `fabric grants unavailable for this turn: ${describeFailure(error)}`,
        ),
    });
    return {
      loop: this.#createPromptLoop({ ...options, engine }),
      contextMessages,
      runState: engine.getRunState(),
      ...(engine.handleTable === undefined
        ? {}
        : { handleTable: engine.handleTable }),
    };
  }

  #buildPromptLoopOptions(
    session: HarnessChatSessionStatus,
    turnId: string,
    policy: HarnessChatPolicy,
    browserAccess?: HarnessChatBrowserAccessLease,
    inputCells?: readonly HarnessInputCellSpec[],
    patternRefs?: readonly HarnessPatternRefSpec[],
    loomId?: string,
    browserHost?: HarnessBrowserHost,
  ): CreateHarnessPromptLoopOptions {
    const loomAuthoring = loomAuthoringForTurn(
      this.#basePromptLoopOptions.loomAuthoring,
      session.sessionId,
      loomId,
    );
    const clientActionsOptedIn =
      this.#sessions.get(session.sessionId)?.clientActions === true;
    return {
      ...this.#basePromptLoopOptions,
      ...(loomAuthoring !== undefined ? { loomAuthoring } : {}),
      ...(inputCells !== undefined ? { inputCells } : {}),
      ...(patternRefs !== undefined && patternRefs.length > 0
        ? { patternRefs }
        : {}),
      ...(session.workspace?.hostPath !== undefined
        ? { workspaceHostPath: session.workspace.hostPath }
        : {}),
      ...(session.workspace?.cwd !== undefined
        ? { cwd: session.workspace.cwd }
        : {}),
      ...(session.model !== undefined ? { model: session.model } : {}),
      ...(this.#runIdForTurn !== undefined
        ? { runId: this.#runIdForTurn(session.sessionId, turnId) }
        : {}),
      // A Loom-local binding is read from a Loom manifest, so the base one
      // is that manifest whenever there is a binding.
      ...(this.#loomLocalHostBinding !== undefined &&
          session.model !== undefined &&
          this.#basePromptLoopOptions.runManifest?.source === "loom"
        ? {
          runManifest: {
            ...this.#basePromptLoopOptions.runManifest,
            model: session.model,
          },
        }
        : {}),
      ...(session.artifactRoot !== undefined
        ? { artifactRoot: session.artifactRoot }
        : {}),
      cacheAffinityKey: `interactive:${session.sessionId}`,
      allowedToolIds: clientActionsOptedIn &&
          !policy.allowedToolIds.includes("weaver_action")
        ? [...policy.allowedToolIds, "weaver_action"]
        : policy.allowedToolIds,
      allowedSubagentProfiles: policy.allowedSubagentProfiles,
      ...(clientActionsOptedIn
        ? {
          requestClientActions: ((actions, signal, holdCommandResult) =>
            this.#clientActionCoordinator(
              this.#sessions.get(session.sessionId)!,
            ).request(
              turnId,
              actions,
              signal,
              holdCommandResult,
            )) satisfies HarnessClientActionRequester,
        }
        : {}),
      ...(browserAccess !== undefined ? { browserAccess } : {}),
      ...(browserHost !== undefined ? { browserHost } : {}),
      ...(policy.cfcEnforcementMode !== undefined
        ? { cfcEnforcementModeOverride: policy.cfcEnforcementMode }
        : {}),
    };
  }

  async #emitTranscriptEvent(
    sessionId: string,
    turnId: string,
    event: Parameters<
      NonNullable<RunHarnessTranscriptOptions["onTranscriptEvent"]>
    >[0],
    startedSubagents: Map<string, HarnessChatSubagentSummary>,
  ): Promise<void> {
    switch (event.message.role) {
      case "assistant":
        await this.#emitAssistantMessage(sessionId, turnId, event.message);
        break;
      case "tool":
        // The parent's own result for a `delegate_task` call closes that
        // child's bracket, and does so before the parent tool line, so the
        // nested block ends where the entry containing it reports.
        await this.#emitSubagentCompletion(
          sessionId,
          turnId,
          startedSubagents,
          event.message,
        );
        await this.#emitToolMessage(sessionId, turnId, event.message);
        break;
    }
  }

  /**
   * Derives from a `delegate_task` child's message exactly what the parent
   * path derives from its own, tagged with the child it came from. Sharing the
   * derivation is what keeps the withholding shared: a child tool result is
   * summarized from the model-facing content the child's loop wrote, never
   * from raw tool output.
   */
  async #emitSubagentTranscriptEvent(
    sessionId: string,
    turnId: string,
    startedSubagents: Map<string, HarnessChatSubagentSummary>,
    context: HarnessTranscriptSubagentContext,
    event: Parameters<
      NonNullable<RunHarnessTranscriptOptions["onTranscriptEvent"]>
    >[0],
  ): Promise<void> {
    if (event.message.role === "system" || event.message.role === "user") {
      return;
    }
    const subagent = await this.#startSubagent(
      sessionId,
      turnId,
      startedSubagents,
      context,
    );
    if (event.message.role === "assistant") {
      await this.#emitAssistantMessage(
        sessionId,
        turnId,
        event.message,
        subagent,
      );
      return;
    }
    await this.#emitToolMessage(sessionId, turnId, event.message, subagent);
  }

  async #startSubagent(
    sessionId: string,
    turnId: string,
    startedSubagents: Map<string, HarnessChatSubagentSummary>,
    context: HarnessTranscriptSubagentContext,
  ): Promise<HarnessChatSubagentRef> {
    const existing = startedSubagents.get(context.parentToolCallId);
    if (existing !== undefined) {
      return existing;
    }
    const subagent: HarnessChatSubagentSummary = {
      parentToolCallId: context.parentToolCallId,
      childRunId: context.childRunId,
      profile: context.profile,
      goal: context.goal,
    };
    startedSubagents.set(context.parentToolCallId, subagent);
    await this.#emit(sessionId, turnId, {
      kind: "subagent_started",
      subagent,
    });
    return subagent;
  }

  async #emitSubagentCompletion(
    sessionId: string,
    turnId: string,
    startedSubagents: Map<string, HarnessChatSubagentSummary>,
    message: HarnessToolTranscriptMessage,
  ): Promise<void> {
    // A child that died before its first message never announced itself, so
    // its start is synthesized from the delegate output's own manifest —
    // otherwise the failure below has no subagent to hang on and the viewer
    // sees a delegation that simply never happened.
    const parsedForStart = parseToolMessageContent(message.content);
    const manifest = typeof parsedForStart?.subagent === "object" &&
        parsedForStart.subagent !== null
      ? (parsedForStart.subagent as {
        manifest?: { childRunId?: string; profile?: string };
      }).manifest
      : undefined;
    let subagent = startedSubagents.get(message.toolCallId);
    if (
      subagent === undefined && typeof manifest?.childRunId === "string" &&
      typeof manifest.profile === "string" &&
      isHarnessSubagentProfile(manifest.profile)
    ) {
      subagent = await this.#startSubagent(
        sessionId,
        turnId,
        startedSubagents,
        {
          parentToolCallId: message.toolCallId,
          childRunId: manifest.childRunId,
          profile: manifest.profile,
          // The manifest carries the goal's digest, not its text, so a
          // synthesized start has none to show; the failure event that
          // follows is the point.
          goal: "",
        },
      );
    }
    if (subagent === undefined) {
      return;
    }
    startedSubagents.delete(message.toolCallId);
    // A delegate_task output carries the child's verdict at
    // `subagent.status`, not at the generic `ok` the tool-message reading
    // knows — read the specific field first, or a failed child announces
    // itself completed.
    const parsed = parseToolMessageContent(message.content);
    const childStatus =
      typeof parsed?.subagent === "object" && parsed.subagent !== null &&
        (parsed.subagent as { status?: unknown }).status === "failed"
        ? "failed"
        : toolMessageStatus(parsed);
    await this.#emit(sessionId, turnId, {
      kind: "subagent_completed",
      subagent,
      status: childStatus === "completed" ? "completed" : "failed",
    });
  }

  async #emitAssistantMessage(
    sessionId: string,
    turnId: string,
    message: HarnessAssistantTranscriptMessage,
    subagent?: HarnessChatSubagentRef,
  ): Promise<void> {
    const tag = subagent === undefined ? {} : { subagent };
    // What the model was thinking comes before what it did about it.
    if (message.reasoning !== undefined) {
      await this.#emit(sessionId, turnId, {
        kind: "assistant_reasoning",
        text: message.reasoning,
        ...tag,
      });
    }
    for (const toolCall of message.toolCalls ?? []) {
      await this.#emit(sessionId, turnId, {
        kind: "tool_started",
        tool: {
          toolCallId: toolCall.id,
          toolId: toolCall.function.name,
        },
        ...tag,
      });
    }
    if (message.content.length === 0) {
      return;
    }
    await this.#emit(sessionId, turnId, {
      kind: "assistant_delta",
      text: message.content,
      ...tag,
    });
    await this.#emit(sessionId, turnId, {
      kind: "assistant_completed",
      text: message.content,
      ...tag,
    });
  }

  async #emitToolMessage(
    sessionId: string,
    turnId: string,
    message: HarnessToolTranscriptMessage,
    subagent?: HarnessChatSubagentRef,
  ): Promise<void> {
    const tag = subagent === undefined ? {} : { subagent };
    const parsedContent = parseToolMessageContent(message.content);
    const status = toolMessageStatus(parsedContent);
    await this.#emit(sessionId, turnId, {
      kind: "tool_completed",
      status,
      tool: {
        toolCallId: message.toolCallId,
        toolId: message.toolName,
      },
      resultSummary: message.content,
      ...tag,
    });
    const fileChange = fileChangeFromToolMessage(message, parsedContent);
    if (fileChange !== undefined) {
      await this.#emit(sessionId, turnId, { ...fileChange, ...tag });
    }
  }

  #updatedTurnRecord(
    record: HarnessInteractiveChatSessionRecord,
    turnId: string,
    update:
      & Pick<HarnessChatTurnStatus, "status" | "updatedAt">
      & Partial<
        Pick<HarnessChatTurnStatus, "endedAt" | "cancelReason" | "error">
      >,
  ): HarnessChatTurnRecord | undefined {
    const current = record.turns.get(turnId);
    if (current === undefined) {
      return undefined;
    }
    return {
      ...current,
      turn: {
        ...current.turn,
        ...update,
      },
    };
  }

  #turnRecordFromEvent(
    record: HarnessInteractiveChatSessionRecord,
    envelope: HarnessChatEventEnvelope,
  ): HarnessChatTurnRecord | undefined {
    switch (envelope.event.kind) {
      case "turn_canceled":
        return this.#updatedTurnRecord(record, envelope.event.turnId, {
          status: "canceling",
          updatedAt: envelope.emittedAt,
          cancelReason: envelope.event.reason,
        });
      case "turn_completed":
        return this.#updatedTurnRecord(record, envelope.event.turnId, {
          status: "completed",
          updatedAt: envelope.emittedAt,
          endedAt: envelope.emittedAt,
        });
      case "turn_failed":
        return this.#updatedTurnRecord(record, envelope.event.turnId, {
          status: "failed",
          updatedAt: envelope.emittedAt,
          endedAt: envelope.emittedAt,
          error: envelope.event.error,
        });
      case "session_closed": {
        const activeTurnId = record.status.activeTurnId;
        return activeTurnId === undefined
          ? undefined
          : this.#updatedTurnRecord(record, activeTurnId, {
            status: "canceled",
            updatedAt: envelope.emittedAt,
            endedAt: envelope.emittedAt,
            cancelReason: envelope.event.reason,
          });
      }
      default:
        return undefined;
    }
  }

  async #emit(
    sessionId: string,
    turnId: string | undefined,
    event: HarnessChatStructuredEvent,
    options: HarnessInteractiveChatEmitOptions = {},
  ): Promise<void> {
    const emitTask = this.#emitQueue.then(() =>
      this.#emitImmediately(sessionId, turnId, event, options)
    );
    this.#emitQueue = emitTask.catch(() => undefined);
    return await emitTask;
  }

  async #emitImmediately(
    sessionId: string,
    turnId: string | undefined,
    event: HarnessChatStructuredEvent,
    options: HarnessInteractiveChatEmitOptions,
  ): Promise<void> {
    const sequence = this.#sequence + 1;
    const envelope = createHarnessChatEventEnvelope({
      sessionId,
      ...(turnId !== undefined ? { turnId } : {}),
      sequence,
      emittedAt: this.#now(),
      event,
    });
    const record = this.#sessions.get(sessionId);
    const transcript = options.transcript ?? record?.transcript ?? [];
    const researchContext = options.researchContext ?? record?.researchContext;
    const researchSnapshot = researchContext === undefined
      ? {}
      : { researchContext };
    const assignedPieces = options.assignedPieces ?? record?.assignedPieces;
    const pieceSnapshot = assignedPieces === undefined
      ? {}
      : { assignedPieces };
    const heldInputs = options.heldInputs ?? record?.heldInputs;
    const heldInputSnapshot = heldInputs === undefined ? {} : { heldInputs };
    const handleTable = options.handleTable ?? record?.handleTable;
    const handleSnapshot = handleTable === undefined ? {} : { handleTable };
    const clientActionCatalogAnswers =
      options.answerFingerprint !== undefined &&
        event.kind === "client_action_resolved"
        ? {
          ...record?.clientActionCatalogAnswers,
          [event.actionId]: options.answerFingerprint,
        }
        : record?.clientActionCatalogAnswers;
    const answerSnapshot = clientActionCatalogAnswers === undefined
      ? {}
      : { clientActionCatalogAnswers };
    const nextStatus = record === undefined
      ? undefined
      : reduceHarnessChatSessionStatus(record.status, envelope);
    const nextTurn = options.turnRecord ??
      (record === undefined
        ? undefined
        : this.#turnRecordFromEvent(record, envelope));
    if (record !== undefined && nextStatus !== undefined) {
      if (nextTurn !== undefined) {
        const saved = await this.#sessionStore?.saveSessionTurnAndAppendEvent({
          session: {
            session: nextStatus,
            transcript,
            ...researchSnapshot,
            ...pieceSnapshot,
            ...handleSnapshot,
            ...heldInputSnapshot,
            ...answerSnapshot,
          },
          turn: nextTurn,
          event: envelope,
          ...(options.createTurn ? { createTurn: true } : {}),
        });
        if (saved === false) {
          throw new DurableTurnExistsError(sessionId, nextTurn.turn.turnId);
        }
      } else {
        await this.#sessionStore?.saveSessionAndAppendEvent({
          session: nextStatus,
          transcript,
          ...researchSnapshot,
          ...pieceSnapshot,
          ...handleSnapshot,
          ...heldInputSnapshot,
          ...answerSnapshot,
        }, envelope);
      }
    } else {
      await this.#sessionStore?.appendEvent(envelope);
    }
    this.#sequence = sequence;
    this.#events.push(envelope);
    this.#pruneInMemoryEvents();
    if (record !== undefined && options.transcript !== undefined) {
      record.transcript = options.transcript;
    }
    if (record !== undefined && options.researchContext !== undefined) {
      record.researchContext = options.researchContext;
    }
    if (record !== undefined && options.assignedPieces !== undefined) {
      record.assignedPieces = options.assignedPieces;
    }
    if (record !== undefined && options.heldInputs !== undefined) {
      record.heldInputs = options.heldInputs;
    }
    if (record !== undefined && options.handleTable !== undefined) {
      record.handleTable = options.handleTable;
    }
    if (record !== undefined && nextStatus !== undefined) {
      record.status = nextStatus;
    }
    if (record !== undefined && nextTurn !== undefined) {
      record.turns.set(nextTurn.turn.turnId, nextTurn);
    }
    if (record !== undefined && clientActionCatalogAnswers !== undefined) {
      record.clientActionCatalogAnswers = clientActionCatalogAnswers;
    }
    options.onCommitted?.();
    try {
      await this.#onEvent?.(envelope);
    } catch (error) {
      // The event is committed. Usage delivery is advisory and cannot decide
      // the turn's outcome; other emit callers still receive delivery errors.
      this.#reportEventDeliveryError(envelope, error);
      if (event.kind !== "turn_usage") throw error;
    }
  }

  #reportEventDeliveryError(
    envelope: HarnessChatEventEnvelope,
    error: unknown,
  ): void {
    if (this.#onEventDeliveryError !== undefined) {
      this.#onEventDeliveryError(envelope, error);
      return;
    }
    // Without a handler the failure would be silent, which reads the same as a
    // delivery that worked.
    console.error(
      `cf-harness chat event ${envelope.sequence} (${envelope.event.kind}) was not delivered: ${
        describeFailure(error)
      }`,
    );
  }

  #pruneInMemoryEvents(): void {
    if (
      this.#maxInMemoryEvents === undefined ||
      this.#events.length <= this.#maxInMemoryEvents
    ) {
      return;
    }
    this.#events.splice(0, this.#events.length - this.#maxInMemoryEvents);
  }
}

export const createHarnessInteractiveChatService = (
  options: CreateHarnessInteractiveChatServiceOptions = {},
): HarnessInteractiveChatService => new HarnessInteractiveChatService(options);
