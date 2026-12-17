import {
  ClientSideConnection,
  type CloseSessionRequest,
  type InitializeResponse,
  type ListSessionsRequest,
  type ListSessionsResponse,
  type LoadSessionRequest,
  type LoadSessionResponse,
  ndJsonStream,
  type NewSessionRequest,
  type NewSessionResponse,
  type PromptRequest,
  type PromptResponse,
  PROTOCOL_VERSION,
  type RequestPermissionRequest,
  type RequestPermissionResponse,
  type ResumeSessionRequest,
  type ResumeSessionResponse,
  type SessionNotification,
  type SetSessionConfigOptionRequest,
  type SetSessionConfigOptionResponse,
  type SetSessionModeRequest,
  type SetSessionModeResponse,
} from "@agentclientprotocol/sdk";
import type {
  AgentDriver,
  AgentSourceConfig,
  CommandExecutionOptions,
  CommandExecutionResult,
  LiveMessage,
  NativeSessionSnapshot,
  NormalizedMessage,
  PermissionOption,
  PermissionRequest,
  PromptInput,
  SessionPage,
  SessionSummary,
  SourceDescriptor,
  StartInput,
} from "../types.ts";
import { normalizeSourceId } from "../session-contract.ts";
import { terminateChildProcess } from "../child-process.ts";
import {
  chosenPermissionOption,
  type CommandEventSink,
  commandEventSink,
  type CommandPermissions,
  permissionDecision,
} from "./command-events.ts";

/** Answers one `session/request_permission` request of the agent. */
export type AcpPermissionHandler = (
  request: RequestPermissionRequest,
) => Promise<RequestPermissionResponse>;

export interface AcpTransport {
  setSessionUpdateSink(sink: (notification: SessionNotification) => void): void;
  /**
   * Sets who answers the agent's permission requests. A transport without
   * this method, or with no handler set, answers each one `cancelled`.
   */
  setPermissionHandler?(handler: AcpPermissionHandler): void;
  initialize(signal?: AbortSignal): Promise<InitializeResponse>;
  /**
   * Creates a session. A driver over a transport without this method cannot
   * start sessions.
   */
  newSession?(params: NewSessionRequest): Promise<NewSessionResponse>;
  /**
   * Closes a session that is open in the agent. A driver over a transport
   * without this method leaves a session it gave up on open.
   */
  closeSession?(params: CloseSessionRequest): Promise<unknown>;
  listSessions(params: ListSessionsRequest): Promise<ListSessionsResponse>;
  loadSession(params: LoadSessionRequest): Promise<LoadSessionResponse>;
  resumeSession(params: ResumeSessionRequest): Promise<ResumeSessionResponse>;
  prompt(params: PromptRequest): Promise<PromptResponse>;
  cancel(params: { sessionId: string }): Promise<void>;
  setSessionMode(
    params: SetSessionModeRequest,
  ): Promise<SetSessionModeResponse>;
  setSessionConfigOption(
    params: SetSessionConfigOptionRequest,
  ): Promise<SetSessionConfigOptionResponse>;
  stop(): Promise<void>;
}

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === "object"
    ? value as Record<string, unknown>
    : {};
}

function arrayConfigValues(value: unknown): Set<string> {
  const values = new Set<string>();
  if (!Array.isArray(value)) return values;
  for (const itemValue of value) {
    const item = record(itemValue);
    if (typeof item.value === "string") values.add(item.value);
    if (Array.isArray(item.options)) {
      for (const optionValue of item.options) {
        const option = record(optionValue);
        if (typeof option.value === "string") values.add(option.value);
      }
    }
  }
  return values;
}

function textFrom(value: unknown): string | null {
  if (typeof value === "string") return value.slice(0, 500);
  if (Array.isArray(value)) {
    const result = value.map(textFrom).filter((item): item is string =>
      Boolean(item)
    ).join("\n");
    return result ? result.slice(0, 500) : null;
  }
  const item = record(value);
  if (typeof item.text === "string") return item.text.slice(0, 500);
  return "content" in item ? textFrom(item.content) : null;
}

function roleForUpdate(
  update: Record<string, unknown>,
): NormalizedMessage["role"] {
  const kind = String(update.sessionUpdate ?? "unknown");
  if (kind === "user_message_chunk") return "user";
  if (kind === "agent_message_chunk" || kind === "agent_thought_chunk") {
    return "assistant";
  }
  if (kind.includes("tool_call")) return "tool";
  return "unknown";
}

/**
 * The normalized view of the session update at position `index`, stored or
 * live. A stored session's position is the update's place in the replay. A
 * live one's is its place in the session as the driver holds it, or among the
 * updates of the running prompt when the driver holds no more than those.
 */
export function normalizedAcpUpdate(
  value: unknown,
  index: number,
): LiveMessage {
  const update = record(value);
  return {
    id: String(update.id ?? `update-${index}`),
    role: roleForUpdate(update),
    kind: String(update.sessionUpdate ?? "unknown"),
    createdAt: null,
    textPreview: textFrom(update.content ?? update),
  };
}

function normalizeUpdates(updates: unknown[]): NormalizedMessage[] {
  return updates.map((value, index) => ({
    ...normalizedAcpUpdate(value, index),
    rawIndex: index,
  }));
}

const ACP_OPTION_KINDS: Record<string, PermissionOption["kind"]> = {
  allow_once: "allow-once",
  allow_always: "allow-always",
  reject_once: "deny-once",
  reject_always: "deny-always",
};

/** An ACP permission request as a `PermissionRequest`. */
export function acpPermissionRequest(
  native: RequestPermissionRequest,
): PermissionRequest {
  const toolCall = native.toolCall;
  return {
    id: toolCall.toolCallId,
    nativeSessionId: native.sessionId,
    tool: toolCall.kind ?? "other",
    ...(toolCall.title ? { title: toolCall.title } : {}),
    input: toolCall.rawInput ?? null,
    options: native.options.map((option) => ({
      id: option.optionId,
      label: option.name,
      kind: ACP_OPTION_KINDS[option.kind] ?? "other",
    })),
    native,
  };
}

const ACP_CANCELLED: RequestPermissionResponse = {
  outcome: { outcome: "cancelled" },
};

/** What an agent's refusal of a request says, with its JSON-RPC code. */
function refusalText(error: unknown): string {
  const { code, message } = record(error);
  if (typeof message !== "string") return String(error);
  return typeof code === "number" ? `${message} (code ${code})` : message;
}

function unsupported(message: string): CommandExecutionResult {
  return {
    status: "unsupported",
    error: { code: "unsupported", message, retryable: false },
  };
}

class ProcessAcpTransport implements AcpTransport {
  readonly #config: AgentSourceConfig;
  #child?: Deno.ChildProcess;
  #connection?: ClientSideConnection;
  #sink: (notification: SessionNotification) => void = () => {};
  #permissionHandler: AcpPermissionHandler = () =>
    Promise.resolve(ACP_CANCELLED);

  constructor(config: AgentSourceConfig) {
    this.#config = config;
  }

  setPermissionHandler(handler: AcpPermissionHandler): void {
    this.#permissionHandler = handler;
  }

  setSessionUpdateSink(
    sink: (notification: SessionNotification) => void,
  ): void {
    this.#sink = sink;
  }

  async initialize(signal?: AbortSignal): Promise<InitializeResponse> {
    if (this.#connection) throw new Error("ACP transport already initialized");
    signal?.throwIfAborted();
    const [command, ...args] = this.#config.command ?? [];
    if (!command) {
      throw new Error(`ACP source ${this.#config.id} requires a command`);
    }
    this.#child = new Deno.Command(command, {
      args,
      cwd: this.#config.cwd,
      env: this.#config.env,
      stdin: "piped",
      stdout: "piped",
      stderr: "piped",
      signal,
    }).spawn();
    const child = this.#child;
    child.stderr.pipeTo(
      new WritableStream({
        write(chunk: Uint8Array) {
          console.error(
            `[agents-connector][acp] ${
              new TextDecoder().decode(chunk).trimEnd()
            }`,
          );
        },
      }),
    ).catch(() => {});
    this.#connection = new ClientSideConnection(
      () => ({
        requestPermission: (params) => this.#permissionHandler(params),
        sessionUpdate: (params) => this.#sink(params),
      }),
      ndJsonStream(child.stdin, child.stdout),
    );
    const initialized = await this.#connection.initialize({
      protocolVersion: PROTOCOL_VERSION,
      clientCapabilities: {},
      clientInfo: { name: "commonfabric-agents-connector", version: "0.1.0" },
    });
    signal?.throwIfAborted();
    return initialized;
  }

  #connected(): ClientSideConnection {
    if (!this.#connection) throw new Error("ACP transport is not initialized");
    return this.#connection;
  }

  newSession(params: NewSessionRequest): Promise<NewSessionResponse> {
    return this.#connected().newSession(params);
  }

  closeSession(params: CloseSessionRequest): Promise<unknown> {
    return this.#connected().closeSession(params);
  }

  listSessions(params: ListSessionsRequest): Promise<ListSessionsResponse> {
    return this.#connected().listSessions(params);
  }

  loadSession(params: LoadSessionRequest): Promise<LoadSessionResponse> {
    return this.#connected().loadSession(params);
  }

  resumeSession(params: ResumeSessionRequest): Promise<ResumeSessionResponse> {
    return this.#connected().resumeSession(params);
  }

  prompt(params: PromptRequest): Promise<PromptResponse> {
    return this.#connected().prompt(params);
  }

  cancel(params: { sessionId: string }): Promise<void> {
    return this.#connected().cancel(params);
  }

  setSessionMode(
    params: SetSessionModeRequest,
  ): Promise<SetSessionModeResponse> {
    return this.#connected().setSessionMode(params);
  }

  setSessionConfigOption(
    params: SetSessionConfigOptionRequest,
  ): Promise<SetSessionConfigOptionResponse> {
    return this.#connected().setSessionConfigOption(params);
  }

  async stop(): Promise<void> {
    const child = this.#child;
    this.#connection = undefined;
    this.#child = undefined;
    if (!child) return;
    terminateChildProcess(child);
    await child.status.catch(() => undefined);
  }
}

export class AcpDriver implements AgentDriver {
  readonly source: SourceDescriptor;
  readonly #config: AgentSourceConfig;
  readonly #transport: AcpTransport;
  readonly #summaries = new Map<string, SessionSummary>();
  readonly #updates = new Map<string, unknown[]>();
  readonly #loadQueues = new Map<string, Promise<void>>();
  readonly #activePrompts = new Set<string>();
  readonly #pendingPrompts = new Set<string>();
  readonly #inventorySessionIds = new Set<string>();
  /** The event sink of each session's running prompt that asked for events,
   * with the number of updates it has delivered. */
  readonly #eventSinks = new Map<
    string,
    { deliver: CommandEventSink; updates: number }
  >();
  /** Each session's running prompt that decides its permission requests. */
  readonly #permissions = new Map<string, CommandPermissions>();
  /**
   * The sessions this driver created, which stay open in the agent for as
   * long as it runs: the agent's session ID to the ID the start named.
   */
  readonly #startedAs = new Map<string, string>();
  /**
   * The IDs named by starts that have not yet created their session, each to
   * the start's own reservation.
   */
  readonly #pendingStarts = new Map<string, object>();
  /** Counts `stop()` calls, so a start that outlives one keeps nothing. */
  #stops = 0;
  /**
   * The updates of each session this driver has seen whole: one it created,
   * for as long as the agent runs, and one it loaded to run a prompt, until
   * that prompt ends. An agent that cannot load a session has no other copy,
   * and no agent can replay a session while its prompt runs without the
   * replay and the prompt's own updates becoming indistinguishable.
   *
   * The record of a created session grows with the session and is freed only
   * by `stop()`. It is not pruned: for an agent that cannot load it is the
   * only copy, and for one that can, a later prompt of the session neither
   * loads nor resumes it, so a read during that prompt has nothing else to
   * answer from.
   */
  readonly #records = new Map<string, unknown[]>();
  /**
   * The `session/prompt` requests of each running prompt: its own, then one
   * for each input sent to it since.
   */
  readonly #turns = new Map<string, Promise<PromptResponse>[]>();
  readonly #sessionModes = new Map<string, Set<string>>();
  readonly #sessionConfigOptions = new Map<
    string,
    Map<string, Record<string, unknown>>
  >();
  #initialized?: InitializeResponse;

  constructor(
    config: AgentSourceConfig,
    transport: AcpTransport = new ProcessAcpTransport(config),
  ) {
    this.#config = config;
    this.#transport = transport;
    this.source = {
      id: normalizeSourceId(config.id),
      driver: "acp",
      capabilities: {
        inventory: false,
        read: false,
        prompt: true,
        cancel: true,
        rename: false,
        setMode: false,
        setConfigOption: false,
      },
    };
    transport.setSessionUpdateSink((notification) => {
      const replay = this.#updates.get(notification.sessionId);
      if (replay) {
        // No prompt runs while a load is in flight, so this is the stored
        // session.
        replay.push(notification.update);
        return;
      }
      this.#records.get(notification.sessionId)?.push(notification.update);
      const sink = this.#eventSinks.get(notification.sessionId);
      sink?.deliver(notification, {
        message: normalizedAcpUpdate(notification.update, sink.updates++),
      });
    });
    transport.setPermissionHandler?.((request) =>
      this.#answerPermissionRequest(request)
    );
  }

  async start(signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    let abortListener: (() => void) | undefined;
    const aborted = signal
      ? new Promise<never>((_resolve, reject) => {
        abortListener = () => reject(signal.reason);
        signal.addEventListener("abort", abortListener, { once: true });
      })
      : undefined;
    try {
      const initialization = this.#transport.initialize(signal);
      this.#initialized = aborted
        ? await Promise.race([initialization, aborted])
        : await initialization;
      signal?.throwIfAborted();
      const caps = this.#initialized.agentCapabilities;
      const inventory = caps?.sessionCapabilities?.list != null;
      const read = caps?.loadSession === true;
      this.source.version = this.#initialized.agentInfo?.version ?? undefined;
      this.source.capabilities.inventory = inventory;
      this.source.capabilities.read = read;
      if (this.#transport.newSession) {
        this.source.capabilities.startSession = true;
      }
      if (this.#config.acpConcurrentPrompts) {
        this.source.capabilities.midTurnInput = true;
      }
    } catch (error) {
      await this.#transport.stop();
      throw error;
    } finally {
      if (signal && abortListener) {
        signal.removeEventListener("abort", abortListener);
      }
    }
  }

  stop(): Promise<void> {
    // No answer reaches a stopped agent, so nobody need decide its requests.
    for (const permissions of this.#permissions.values()) {
      permissions.controller.abort();
    }
    // The sessions this driver created end with the agent process.
    for (const sessionId of this.#startedAs.keys()) {
      this.#summaries.delete(sessionId);
    }
    this.#startedAs.clear();
    this.#records.clear();
    this.#pendingStarts.clear();
    this.#stops++;
    return this.#transport.stop();
  }

  async listSessions(cursor?: string): Promise<SessionPage> {
    if (this.#initialized && !this.source.capabilities.inventory) {
      // All this driver knows of an agent that cannot list its sessions.
      return {
        sessions: [...this.#startedAs.keys()].flatMap((sessionId) =>
          this.#summaries.get(sessionId) ?? []
        ),
      };
    }
    if (!cursor) this.#inventorySessionIds.clear();
    const result = await this.#transport.listSessions({
      ...(cursor ? { cursor } : {}),
    });
    const sessions = result.sessions.map((item): SessionSummary => ({
      nativeSessionId: item.sessionId,
      title: item.title ?? null,
      cwd: item.cwd,
      createdAt: null,
      updatedAt: item.updatedAt ?? null,
      archived: null,
      active: null,
      ...(this.#startedAs.has(item.sessionId)
        ? { startedAs: this.#startedAs.get(item.sessionId) }
        : {}),
      raw: { ...item },
    }));
    for (const summary of sessions) {
      this.#summaries.set(summary.nativeSessionId, summary);
      this.#inventorySessionIds.add(summary.nativeSessionId);
    }
    if (!result.nextCursor) {
      for (const [sessionId, summary] of this.#summaries) {
        if (this.#inventorySessionIds.has(sessionId)) continue;
        if (this.#startedAs.has(sessionId)) {
          // An agent need not list a session it has not yet persisted. The
          // session exists all the same, so the inventory's last page names
          // it: a caller that took the inventory for complete without it
          // would take the session for deleted.
          sessions.push(summary);
          continue;
        }
        this.#summaries.delete(sessionId);
        this.#sessionModes.delete(sessionId);
        this.#sessionConfigOptions.delete(sessionId);
      }
      this.#publishSessionControls();
    }
    return { sessions, nextCursor: result.nextCursor ?? undefined };
  }

  readSession(named: string): Promise<NativeSessionSnapshot> {
    const nativeSessionId = this.#sessionNamed(named) ?? named;
    const loads = !this.#initialized || this.source.capabilities.read;
    const summary = this.#summaries.get(nativeSessionId);
    const events = this.#records.get(nativeSessionId);
    // A load while a prompt runs would replay the session among the prompt's
    // own updates, so a read then answers from what the driver holds, as a
    // read of a session the agent cannot load always does.
    if (
      summary && events && (!loads || this.#activePrompts.has(nativeSessionId))
    ) {
      return Promise.resolve({
        summary,
        events: [...events],
        normalizedMessages: normalizeUpdates(events),
        complete: true,
        revision: summary.updatedAt ?? undefined,
      });
    }
    if (!loads) {
      if (!summary) {
        return Promise.reject(
          new Error(
            `ACP source ${this.#config.id} cannot load sessions, and did not start this one: ${nativeSessionId}`,
          ),
        );
      }
      // A session the agent lists and cannot load: all there is to read of
      // it is what the inventory said.
      return Promise.resolve({
        summary,
        events: [],
        normalizedMessages: [],
        complete: false,
        revision: summary.updatedAt ?? undefined,
      });
    }
    return this.#withSessionLoad(
      nativeSessionId,
      () => this.#readSession(nativeSessionId),
    );
  }

  #withSessionLoad<T>(
    nativeSessionId: string,
    load: () => Promise<T>,
  ): Promise<T> {
    const preceding = this.#loadQueues.get(nativeSessionId) ??
      Promise.resolve();
    const result = preceding.then(load);
    const tail = result.then(
      () => undefined,
      () => undefined,
    );
    this.#loadQueues.set(nativeSessionId, tail);
    return result.finally(() => {
      if (this.#loadQueues.get(nativeSessionId) === tail) {
        this.#loadQueues.delete(nativeSessionId);
      }
    });
  }

  async #readSession(
    nativeSessionId: string,
  ): Promise<NativeSessionSnapshot> {
    const summary = this.#summaries.get(nativeSessionId);
    if (!summary?.cwd) {
      throw new Error(
        `ACP session not listed or missing cwd: ${nativeSessionId}`,
      );
    }
    const events: unknown[] = [];
    this.#updates.set(nativeSessionId, events);
    try {
      const response = await this.#transport.loadSession({
        sessionId: nativeSessionId,
        cwd: summary.cwd,
        additionalDirectories: Array.isArray(summary.raw.additionalDirectories)
          ? summary.raw.additionalDirectories as string[]
          : undefined,
        mcpServers: [],
      });
      this.#rememberSessionControls(nativeSessionId, response);
      // The replay is newer than what the driver kept of a session it
      // created.
      if (this.#records.has(nativeSessionId)) {
        this.#records.set(nativeSessionId, [...events]);
      }
      return {
        summary,
        events,
        normalizedMessages: normalizeUpdates(events),
        complete: true,
        revision: summary.updatedAt ?? undefined,
      };
    } finally {
      this.#updates.delete(nativeSessionId);
    }
  }

  async prompt(
    named: string,
    input: PromptInput,
    options: CommandExecutionOptions = {},
  ): Promise<CommandExecutionResult> {
    const nativeSessionId = this.#sessionNamed(named) ?? named;
    if (
      this.#pendingPrompts.has(nativeSessionId) ||
      this.#activePrompts.has(nativeSessionId)
    ) {
      return {
        status: "needs-confirmation",
        error: {
          code: "already-active",
          message: "ACP session already has a connector-owned prompt",
          retryable: true,
        },
      };
    }
    const summary = this.#summaries.get(nativeSessionId);
    if (!summary?.cwd) {
      return unsupported(`ACP session was not listed: ${nativeSessionId}`);
    }
    const capabilities = this.#initialized?.agentCapabilities;
    const resumes = capabilities?.sessionCapabilities?.resume != null;
    // A session this driver created is already open in the agent.
    const open = this.#startedAs.has(nativeSessionId);
    if (!open && !resumes && capabilities?.loadSession !== true) {
      return unsupported(
        `ACP agent can neither resume nor load a session it did not start here: ${nativeSessionId}`,
      );
    }
    this.#pendingPrompts.add(nativeSessionId);
    try {
      const cwd = summary.cwd;
      if (open) {
        // Nothing to prepare.
      } else if (
        capabilities?.loadSession === true && (options.onEvent || !resumes)
      ) {
        // Loading opens the session and replays it, and a read during the
        // prompt answers from that replay. A prompt that reports its events
        // needs this even of an agent that resumes: a load during the prompt
        // would replay the session among the updates the caller is owed.
        const snapshot = await this.#withSessionLoad(
          nativeSessionId,
          () => this.#readSession(nativeSessionId),
        );
        this.#records.set(nativeSessionId, snapshot.events);
      } else {
        const response = await this.#transport.resumeSession({
          sessionId: nativeSessionId,
          cwd,
          mcpServers: [],
        });
        this.#rememberSessionControls(nativeSessionId, response);
      }
      this.#pendingPrompts.delete(nativeSessionId);
      return await this.#runPrompt(nativeSessionId, input.text, options);
    } finally {
      this.#pendingPrompts.delete(nativeSessionId);
      if (!open) this.#records.delete(nativeSessionId);
    }
  }

  /**
   * Runs `text` as a turn of a session that is open in the agent and has no
   * connector-owned prompt.
   */
  async #runPrompt(
    nativeSessionId: string,
    text: string,
    options: CommandExecutionOptions,
  ): Promise<CommandExecutionResult> {
    this.#activePrompts.add(nativeSessionId);
    // A load that began before this prompt ends before the prompt is sent.
    await this.#loadQueues.get(nativeSessionId);
    const kept = this.#records.get(nativeSessionId);
    // Where the prompt's first update falls among the updates kept of the
    // session.
    let updates = 0;
    if (kept) {
      // A replay reports a prompt as a user message chunk, so a kept record
      // holds the prompt in that shape.
      updates = kept.push({
        sessionUpdate: "user_message_chunk",
        content: { type: "text", text },
      });
    }
    if (options.onEvent) {
      this.#eventSinks.set(nativeSessionId, {
        deliver: commandEventSink(nativeSessionId, options.onEvent),
        updates,
      });
    }
    const permissions = options.onPermissionRequest
      ? {
        decide: options.onPermissionRequest,
        controller: new AbortController(),
      }
      : undefined;
    if (permissions) this.#permissions.set(nativeSessionId, permissions);
    try {
      const turn = [this.#transport.prompt({
        sessionId: nativeSessionId,
        prompt: [{ type: "text", text }],
      })];
      this.#turns.set(nativeSessionId, turn);
      options.onCancellationReady?.();
      await options.onSessionActive?.();
      // An agent that takes input for a running prompt answers the earlier
      // request once it has the later one, so the turn ends with the last.
      let result = await turn[0];
      for (let next = 1; next < turn.length; next++) result = await turn[next];
      return result.stopReason === "cancelled"
        ? {
          status: "failed",
          result: { stopReason: result.stopReason },
          error: {
            code: "cancelled",
            message: "ACP prompt was cancelled",
            retryable: false,
          },
        }
        : { status: "succeeded", result: { stopReason: result.stopReason } };
    } catch (error) {
      return {
        status: "unknown",
        error: {
          code: "prompt-outcome-unknown",
          message: String(error),
          retryable: false,
        },
      };
    } finally {
      this.#activePrompts.delete(nativeSessionId);
      this.#turns.delete(nativeSessionId);
      this.#eventSinks.delete(nativeSessionId);
      this.#permissions.delete(nativeSessionId);
      permissions?.controller.abort();
      const summary = this.#summaries.get(nativeSessionId);
      if (kept && summary) {
        this.#summaries.set(nativeSessionId, {
          ...summary,
          updatedAt: new Date().toISOString(),
        });
      }
    }
  }

  async startSession(
    nativeSessionId: string,
    input: StartInput,
    options: CommandExecutionOptions = {},
  ): Promise<CommandExecutionResult> {
    const newSession = this.#transport.newSession;
    if (!newSession || !this.#initialized) {
      return unsupported("ACP source cannot create a session");
    }
    if (input.surface !== undefined && input.surface !== "headless") {
      return unsupported(
        `ACP starts sessions only headless, not on: ${input.surface}`,
      );
    }
    const cwd = input.cwd ?? this.#config.cwd;
    if (!cwd) {
      return unsupported(
        "An ACP session needs a working directory, from the start or the source",
      );
    }
    // A start ID names one session, so a retried start cannot create a
    // second session under it. The refusal names the session that exists,
    // for a sender whose first start's receipt was lost.
    const existing = this.#sessionNamed(nativeSessionId);
    if (existing !== undefined || this.#pendingStarts.has(nativeSessionId)) {
      return {
        status: "failed",
        ...(existing === undefined
          ? {}
          : { result: { nativeSessionId: existing } }),
        error: {
          code: "acp-session-exists",
          message: `ACP session already exists: ${nativeSessionId}`,
          retryable: false,
        },
      };
    }
    const reservation = {};
    this.#pendingStarts.set(nativeSessionId, reservation);
    try {
      return await this.#createSession(
        (request) => newSession.call(this.#transport, request),
        cwd,
        nativeSessionId,
        input,
        options,
      );
    } finally {
      if (this.#pendingStarts.get(nativeSessionId) === reservation) {
        this.#pendingStarts.delete(nativeSessionId);
      }
    }
  }

  /**
   * Creates, with `newSession`, the session a start named `nativeSessionId`,
   * and runs its first prompt.
   */
  async #createSession(
    newSession: (request: NewSessionRequest) => Promise<NewSessionResponse>,
    cwd: string,
    nativeSessionId: string,
    input: StartInput,
    options: CommandExecutionOptions,
  ): Promise<CommandExecutionResult> {
    const stops = this.#stops;
    let response: NewSessionResponse;
    try {
      response = await newSession({ cwd, mcpServers: [] });
    } catch (error) {
      return {
        status: "failed",
        error: {
          code: "session-new-failed",
          message: refusalText(error),
          retryable: false,
        },
        affectedSession: null,
      };
    }
    const sessionId = response.sessionId;
    if (input.mode !== undefined) {
      const offered = response.modes?.availableModes.some((mode) =>
        mode.id === input.mode
      );
      if (!offered) {
        await this.#abandonSession(sessionId);
        return {
          ...unsupported(
            `ACP agent did not offer this mode for the new session: ${input.mode}`,
          ),
          affectedSession: null,
        };
      }
      try {
        await this.#transport.setSessionMode({
          sessionId,
          modeId: input.mode,
        });
      } catch (error) {
        await this.#abandonSession(sessionId);
        return {
          status: "failed",
          error: {
            code: "set-mode-failed",
            message: refusalText(error),
            retryable: false,
          },
          affectedSession: null,
        };
      }
    }
    // A session created by an agent process that has since stopped ended
    // with it.
    if (this.#stops !== stops) {
      return {
        status: "failed",
        error: {
          code: "driver-stopped",
          message: "The ACP agent stopped while the session was being created",
          retryable: true,
        },
        affectedSession: null,
      };
    }
    const createdAt = new Date().toISOString();
    this.#startedAs.set(sessionId, nativeSessionId);
    this.#summaries.set(sessionId, {
      nativeSessionId: sessionId,
      title: input.title ?? null,
      cwd,
      createdAt,
      updatedAt: createdAt,
      archived: null,
      active: null,
      startedAs: nativeSessionId,
      raw: { sessionId, cwd },
    });
    this.#records.set(sessionId, []);
    this.#rememberSessionControls(sessionId, response);
    const outcome = await this.#runPrompt(sessionId, input.text, options);
    // The session stays whatever the prompt's outcome, so every outcome
    // names it.
    return {
      ...outcome,
      result: {
        ...outcome.result,
        nativeSessionId: sessionId,
        cwd,
        title: input.title ?? null,
      },
      affectedSession: sessionId,
    };
  }

  /**
   * Closes a session the driver created and will not use, in an agent that
   * closes sessions. The start that created it has failed for its own reason,
   * so a refusal to close changes nothing.
   */
  async #abandonSession(sessionId: string): Promise<void> {
    const closes =
      this.#initialized?.agentCapabilities?.sessionCapabilities?.close != null;
    if (!closes || !this.#transport.closeSession) return;
    await this.#transport.closeSession({ sessionId }).catch(() => undefined);
  }

  /**
   * The agent's ID of the session `named`, or `undefined` when the driver
   * knows no such session: a session this driver created answers to the ID
   * its start named as well as the agent's.
   */
  #sessionNamed(named: string): string | undefined {
    if (this.#summaries.has(named)) return named;
    for (const [sessionId, startedAs] of this.#startedAs) {
      if (startedAs === named) return sessionId;
    }
    return undefined;
  }

  async cancel(named: string): Promise<CommandExecutionResult> {
    const nativeSessionId = this.#sessionNamed(named) ?? named;
    if (!this.#activePrompts.has(nativeSessionId)) {
      return unsupported(
        "ACP cancel is available only for a connector-owned prompt",
      );
    }
    // ACP requires pending permission requests to be answered `cancelled`
    // once the prompt is cancelled.
    this.#permissions.get(nativeSessionId)?.controller.abort();
    await this.#transport.cancel({ sessionId: nativeSessionId });
    return { status: "succeeded" };
  }

  sendInput(
    named: string,
    input: PromptInput,
  ): Promise<CommandExecutionResult> {
    if (!this.#config.acpConcurrentPrompts) {
      return Promise.resolve(
        unsupported(
          "ACP defines no way to add input to a running prompt, and the source does not set acpConcurrentPrompts",
        ),
      );
    }
    const nativeSessionId = this.#sessionNamed(named) ?? named;
    const turn = this.#turns.get(nativeSessionId);
    if (!turn) {
      return Promise.resolve(
        unsupported(
          "ACP takes input only for a connector-owned prompt that is running",
        ),
      );
    }
    let sent: Promise<PromptResponse>;
    try {
      sent = this.#transport.prompt({
        sessionId: nativeSessionId,
        prompt: [{ type: "text", text: input.text }],
      });
    } catch (error) {
      // A transport that has stopped throws instead of sending.
      return Promise.resolve({
        status: "unknown",
        error: {
          code: "prompt-outcome-unknown",
          message: String(error),
          retryable: false,
        },
      });
    }
    this.#records.get(nativeSessionId)?.push({
      sessionUpdate: "user_message_chunk",
      content: { type: "text", text: input.text },
    });
    const sink = this.#eventSinks.get(nativeSessionId);
    if (sink) sink.updates++;
    // The command reports a refusal once it reaches this prompt, which may be
    // long after the agent refused.
    sent.catch(() => undefined);
    turn.push(sent);
    return Promise.resolve({ status: "succeeded" });
  }

  renameSession(
    _nativeSessionId: string,
    _title: string,
  ): Promise<CommandExecutionResult> {
    return Promise.resolve(
      unsupported("ACP does not define a portable session rename method"),
    );
  }

  async setMode(
    nativeSessionId: string,
    mode: string,
  ): Promise<CommandExecutionResult> {
    if (!this.#sessionModes.get(nativeSessionId)?.has(mode)) {
      return unsupported(
        `ACP adapter did not advertise mode for this session: ${mode}`,
      );
    }
    await this.#transport.setSessionMode({
      sessionId: nativeSessionId,
      modeId: mode,
    });
    return { status: "succeeded", result: { mode } };
  }

  async setConfigOption(
    nativeSessionId: string,
    key: string,
    value: unknown,
  ): Promise<CommandExecutionResult> {
    const option = this.#sessionConfigOptions.get(nativeSessionId)?.get(key);
    if (!option) {
      return unsupported(
        `ACP adapter did not advertise config option for this session: ${key}`,
      );
    }
    if (option.type !== "boolean" && option.type !== "select") {
      return unsupported(`ACP config option has an unknown type: ${key}`);
    }
    if (option.type === "boolean" && typeof value !== "boolean") {
      return unsupported(
        `ACP config value has the wrong type: ${key}`,
      );
    }
    if (option.type === "select") {
      if (typeof value !== "string") {
        return unsupported(`ACP config value has the wrong type: ${key}`);
      }
      if (!arrayConfigValues(option.options).has(value)) {
        return unsupported(`ACP config value was not advertised: ${key}`);
      }
    }
    const response = await this.#transport.setSessionConfigOption({
      sessionId: nativeSessionId,
      configId: key,
      ...(typeof value === "boolean"
        ? { type: "boolean" as const, value }
        : { value: value as string }),
    });
    this.#rememberSessionControls(nativeSessionId, {
      configOptions: response.configOptions,
    }, true);
    return { status: "succeeded", result: { key, value } };
  }

  /**
   * Answers an agent's permission request with the decision of the prompt
   * running on the request's session, or `cancelled` when that prompt does
   * not decide its permission requests, is cancelled, or selects no option
   * the agent offered.
   */
  async #answerPermissionRequest(
    native: RequestPermissionRequest,
  ): Promise<RequestPermissionResponse> {
    const permissions = this.#permissions.get(native.sessionId);
    if (!permissions) return ACP_CANCELLED;
    const request = acpPermissionRequest(native);
    const decision = await permissionDecision(
      permissions.decide,
      request,
      permissions.controller.signal,
    );
    const option = decision && chosenPermissionOption(request, decision);
    if (!option) return ACP_CANCELLED;
    return {
      ...decision.native,
      outcome: { outcome: "selected", optionId: option.id },
    };
  }

  #rememberSessionControls(
    nativeSessionId: string,
    response: Pick<LoadSessionResponse, "modes" | "configOptions">,
    partial = false,
  ): void {
    if (!partial || "modes" in response) {
      const modes = new Set(
        response.modes?.availableModes.map((mode) => mode.id) ?? [],
      );
      this.#sessionModes.set(nativeSessionId, modes);
    }
    if (!partial || "configOptions" in response) {
      const options = new Map<string, Record<string, unknown>>();
      for (const option of response.configOptions ?? []) {
        options.set(option.id, { ...option });
      }
      this.#sessionConfigOptions.set(nativeSessionId, options);
    }
    this.#publishSessionControls();
  }

  #publishSessionControls(): void {
    const modes = new Set<string>();
    for (const sessionModes of this.#sessionModes.values()) {
      for (const mode of sessionModes) modes.add(mode);
    }
    const configOptions = new Map<string, Record<string, unknown>>();
    const sessions = [...this.#sessionConfigOptions].sort(([left], [right]) =>
      left.localeCompare(right)
    );
    for (const [, sessionOptions] of sessions) {
      for (const [id, option] of sessionOptions) {
        configOptions.set(id, option);
      }
    }
    this.source.capabilities.setMode = modes.size > 0;
    this.source.capabilities.modes = [...modes].sort();
    this.source.capabilities.setConfigOption = configOptions.size > 0;
    this.source.capabilities.configOptions = Object.fromEntries(
      [...configOptions].sort(([left], [right]) => left.localeCompare(right)),
    );
  }
}
