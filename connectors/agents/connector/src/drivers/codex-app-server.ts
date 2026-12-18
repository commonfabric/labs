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
  UsageLimit,
  UsageReport,
} from "../types.ts";
import {
  chosenPermissionOption,
  type CommandEventSink,
  commandEventSink,
  type CommandPermissions,
  permissionDecision,
} from "./command-events.ts";
import { CodexJsonlClient, CodexServerError } from "./codex-jsonl-client.ts";
import { normalizeSourceId } from "../session-contract.ts";

export interface CodexAppServerLaunch {
  command: string[];
  bootstrapCommand?: string[];
}

export function codexTurnExecutionPolicy(
  config: AgentSourceConfig,
): Record<string, unknown> {
  return config.allowDangerFullAccess
    ? {
      approvalPolicy: "never",
      sandboxPolicy: { type: "dangerFullAccess" },
    }
    : {};
}

/**
 * The answer to a Codex server request that nobody is asked about: approval
 * requests are declined, so a turn fails closed instead of hanging or silently
 * granting host access, and any other request is refused.
 */
export function codexServerRequestPolicy(
  method: string,
): Record<string, unknown> {
  switch (method) {
    case "item/commandExecution/requestApproval":
    case "item/fileChange/requestApproval":
      return { decision: "decline" };
    default:
      throw new Error(`Unsupported Codex server request: ${method}`);
  }
}

/** The server requests `codexPermissionRequest()` describes. */
const ACCOUNT_LIMITS_UPDATED = "account/rateLimits/updated";
const CODEX_APPROVALS = new Set([
  "item/commandExecution/requestApproval",
  "item/fileChange/requestApproval",
]);

// How each Codex approval decision is offered to the person deciding.
const CODEX_DECISIONS: Record<
  string,
  Pick<PermissionOption, "label" | "kind">
> = {
  accept: { label: "Allow once", kind: "allow-once" },
  acceptForSession: {
    label: "Allow for this session",
    kind: "allow-always",
  },
  acceptWithExecpolicyAmendment: {
    label: "Allow, and allow commands like it from now on",
    kind: "allow-always",
  },
  applyNetworkPolicyAmendment: {
    label: "Apply the proposed network rule",
    kind: "other",
  },
  decline: { label: "Deny", kind: "deny-once" },
  cancel: { label: "Deny and stop the turn", kind: "other" },
};

const CODEX_DEFAULT_DECISIONS = [
  "accept",
  "acceptForSession",
  "decline",
  "cancel",
];

/**
 * A Codex approval request as a `PermissionRequest`, with the decision value
 * Codex expects for each option the request offers. `item` is the thread item
 * the approval is for, when the turn has announced it: an approval request
 * names its item without repeating what the item will do.
 */
export function codexPermissionRequest(
  method: string,
  params: Record<string, unknown>,
  item?: Record<string, unknown>,
): { request: PermissionRequest; decisions: Map<string, unknown> } {
  const decisions = new Map<string, unknown>();
  const offered = Array.isArray(params.availableDecisions)
    ? params.availableDecisions
    : CODEX_DEFAULT_DECISIONS;
  for (const decision of offered) {
    // A decision is its name, or an object keyed by its name.
    const name = typeof decision === "string"
      ? decision
      : Object.keys(record(decision))[0];
    if (name) decisions.set(name, decision);
  }
  const command = method === "item/commandExecution/requestApproval";
  const input: Record<string, unknown> = {};
  const fields = command ? ["command", "cwd"] : ["changes", "grantRoot"];
  for (const field of fields) {
    const value = params[field] ?? item?.[field];
    if (value !== undefined && value !== null) input[field] = value;
  }
  return {
    request: {
      id: String(params.approvalId ?? params.itemId ?? ""),
      nativeSessionId: String(params.threadId ?? ""),
      tool: command ? "commandExecution" : "fileChange",
      ...(typeof params.reason === "string" ? { title: params.reason } : {}),
      input,
      options: [...decisions.keys()].map((id) => ({
        id,
        ...(CODEX_DECISIONS[id] ?? { label: id, kind: "other" as const }),
      })),
      native: { method, params },
    },
    decisions,
  };
}

/** The permission requests of one turn, with the items the turn announced. */
interface CodexTurnPermissions extends CommandPermissions {
  items: Map<string, Record<string, unknown>>;
  /** One promise per request not yet answered, settled once its answer is. */
  answers: Set<Promise<void>>;
}

/**
 * The events of one command's turn. Codex names the turn only in its answer
 * to `turn/start`, so the thread's notifications are held until then.
 */
interface CodexTurnEvents {
  sink: CommandEventSink;
  turnId?: string;
  held: Record<string, unknown>[];
}

/** The turn a notification names, or `undefined` when it names none. */
function notifiedTurn(params: Record<string, unknown>): string | undefined {
  const turnId = params.turnId ?? record(params.turn).id;
  return typeof turnId === "string" ? turnId : undefined;
}

export function resolveCodexAppServerLaunch(
  config: AgentSourceConfig,
  env: Record<string, string | undefined> = Deno.env.toObject(),
): CodexAppServerLaunch {
  if (config.command?.length) return { command: [...config.command] };
  const codex = config.codexBin || env.CODEX_BIN || "codex";
  switch (config.codexTransport ?? "stdio") {
    case "stdio":
      return {
        command: [codex, "app-server", "--listen", "stdio://"],
      };
    case "managed":
      return {
        bootstrapCommand: [codex, "app-server", "daemon", "start"],
        command: [codex, "app-server", "proxy"],
      };
    case "proxy":
      return {
        command: [
          codex,
          "app-server",
          "proxy",
          ...(config.codexSocket ? ["--sock", config.codexSocket] : []),
        ],
      };
  }
}

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === "object"
    ? value as Record<string, unknown>
    : {};
}

function array(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

function timestamp(value: unknown): string | null {
  if (typeof value === "string") return value;
  if (typeof value !== "number" || !Number.isFinite(value)) return null;
  const millis = value < 10_000_000_000 ? value * 1000 : value;
  return new Date(millis).toISOString();
}

function threadActive(value: unknown): boolean | null {
  switch (record(value).type) {
    case "active":
      return true;
    case "idle":
    case "notLoaded":
    case "systemError":
      return false;
    default:
      return null;
  }
}

function threadSummary(
  value: unknown,
  archivedFallback: boolean | null = null,
): SessionSummary {
  const thread = record(value);
  return {
    nativeSessionId: String(thread.id ?? ""),
    title: typeof thread.name === "string"
      ? thread.name
      : typeof thread.title === "string"
      ? thread.title
      : null,
    cwd: typeof thread.cwd === "string" ? thread.cwd : null,
    createdAt: timestamp(thread.createdAt ?? thread.created_at),
    updatedAt: timestamp(thread.updatedAt ?? thread.updated_at),
    archived: typeof thread.archived === "boolean"
      ? thread.archived
      : archivedFallback,
    active: threadActive(thread.status),
    raw: { ...thread },
  };
}

function textFrom(value: unknown): string | null {
  if (typeof value === "string") return value.slice(0, 500);
  if (Array.isArray(value)) {
    const joined = value.map(textFrom).filter((item): item is string =>
      Boolean(item)
    ).join("\n");
    return joined ? joined.slice(0, 500) : null;
  }
  const item = record(value);
  if (typeof item.text === "string") return item.text.slice(0, 500);
  return "content" in item ? textFrom(item.content) : null;
}

/** The normalized view of a thread item, stored or live, under `id`. */
function normalizedItem(
  item: Record<string, unknown>,
  id: string,
): LiveMessage {
  const type = String(item.type ?? "unknown");
  const role = type === "userMessage"
    ? "user"
    : type === "agentMessage"
    ? "assistant"
    : type.toLowerCase().includes("tool") || type === "commandExecution"
    ? "tool"
    : "unknown";
  return {
    id,
    role,
    kind: type,
    createdAt: timestamp(item.createdAt ?? item.created_at),
    textPreview: textFrom(item.content ?? item.text ?? item),
  };
}

function normalizedItems(turns: unknown[]): NormalizedMessage[] {
  const out: NormalizedMessage[] = [];
  for (const [rawIndex, turn] of turns.entries()) {
    for (const itemValue of array(record(turn).items)) {
      const item = record(itemValue);
      out.push({
        ...normalizedItem(item, String(item.id ?? `item-${out.length}`)),
        rawIndex,
      });
    }
  }
  return out;
}

/** The name of a limit window that lasts `minutes`. */
function codexWindowName(minutes: unknown): string {
  if (minutes === 300) return "five-hour";
  if (minutes === 10080) return "seven-day";
  return typeof minutes === "number" ? `${minutes}-minute` : "unknown";
}

/**
 * The subscription limits in an App Server payload that holds a `rateLimits`
 * snapshot: the answer to `account/rateLimits/read`, or the parameters of an
 * `account/rateLimits/updated` notification. A limit is rejected once it is
 * fully used.
 */
export function codexUsage(value: unknown): UsageReport {
  const snapshot = record(record(value).rateLimits);
  const limits: UsageLimit[] = [];
  for (const window of [snapshot.primary, snapshot.secondary]) {
    if (!window || typeof window !== "object") continue;
    const limit = record(window);
    const usedPercent = typeof limit.usedPercent === "number"
      ? limit.usedPercent
      : null;
    limits.push({
      window: codexWindowName(limit.windowDurationMins),
      usedPercent,
      resetsAt: typeof limit.resetsAt === "number"
        ? new Date(limit.resetsAt * 1000).toISOString()
        : null,
      ...(usedPercent === null
        ? {}
        : { status: usedPercent >= 100 ? "rejected" : "allowed" }),
    });
  }
  return { limits, native: value };
}

/**
 * The normalized view of one App Server notification of a running turn: the
 * view a stored thread gives the item of an `item/completed`, the same view
 * marked partial for an `item/started`, a partial assistant message for an
 * `item/agentMessage/delta`, and nothing for any other notification.
 */
export function codexLiveMessage(
  notification: Record<string, unknown>,
): LiveMessage | undefined {
  const params = record(notification.params);
  switch (notification.method) {
    case "item/started":
    case "item/completed": {
      const item = record(params.item);
      if (typeof item.id !== "string") return undefined;
      return {
        ...normalizedItem(item, item.id),
        ...(notification.method === "item/started" ? { partial: true } : {}),
      };
    }
    case "item/agentMessage/delta":
      if (typeof params.itemId !== "string") return undefined;
      return {
        id: params.itemId,
        role: "assistant",
        kind: "agentMessage",
        createdAt: null,
        textPreview: textFrom(params.delta),
        partial: true,
      };
    default:
      return undefined;
  }
}

function unsupported(message: string): CommandExecutionResult {
  return {
    status: "unsupported",
    error: { code: "unsupported", message, retryable: false },
  };
}

function cursorState(cursor?: string): { archived: boolean; cursor?: string } {
  if (!cursor) return { archived: false };
  if (cursor === "archived:") return { archived: true };
  if (cursor.startsWith("active:")) {
    return { archived: false, cursor: cursor.slice(7) };
  }
  if (cursor.startsWith("archived:")) {
    return { archived: true, cursor: cursor.slice(9) || undefined };
  }
  throw new Error("invalid Codex cursor");
}

export class CodexAppServerDriver implements AgentDriver {
  readonly source;
  readonly #config: AgentSourceConfig;
  readonly #client: CodexJsonlClient;
  readonly #bootstrapCommand?: string[];
  readonly #env: Record<string, string>;
  readonly #activeTurns = new Map<string, string>();
  readonly #pendingTurns = new Set<string>();
  /** The events of each thread's running command that asked for events. */
  readonly #turnEvents = new Map<string, CodexTurnEvents>();
  /** Each thread's running command that decides its permission requests. */
  readonly #permissions = new Map<string, CodexTurnPermissions>();

  constructor(config: AgentSourceConfig) {
    this.#config = config;
    const launch = resolveCodexAppServerLaunch(config);
    this.#bootstrapCommand = launch.bootstrapCommand;
    this.#env = {
      ...config.env,
      ...(config.codexHome ? { CODEX_HOME: config.codexHome } : {}),
    };
    this.#client = new CodexJsonlClient(launch.command, config.cwd, {
      env: this.#env,
      handleServerRequest: (method, params, answered) =>
        this.#answerServerRequest(method, record(params), answered),
    });
    this.#client.onNotification((notification) => {
      const params = record(notification.params);
      if (notification.method === ACCOUNT_LIMITS_UPDATED) {
        // The limits belong to the account, so every running command hears.
        for (const events of this.#turnEvents.values()) {
          this.#route(events, notification);
        }
        return;
      }
      const threadId = params.threadId;
      if (typeof threadId !== "string") return;
      const item = record(params.item);
      if (
        notification.method === "item/started" && typeof item.id === "string"
      ) {
        this.#permissions.get(threadId)?.items.set(item.id, item);
      }
      const events = this.#turnEvents.get(threadId);
      if (!events) return;
      this.#route(events, notification);
    });
    this.source = {
      id: normalizeSourceId(config.id),
      driver: config.driver,
      capabilities: {
        inventory: true,
        read: true,
        prompt: true,
        cancel: true,
        rename: true,
        midTurnInput: true,
        usage: true,
        setMode: false,
        setConfigOption: false,
      },
    } as const;
  }

  async start(signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    if (this.#bootstrapCommand) {
      const output = await new Deno.Command(this.#bootstrapCommand[0], {
        args: this.#bootstrapCommand.slice(1),
        cwd: this.#config.cwd,
        env: this.#env,
        stdout: "piped",
        stderr: "piped",
        signal,
      }).output();
      signal?.throwIfAborted();
      if (!output.success) {
        const stderr = new TextDecoder().decode(output.stderr).trim();
        throw new Error(
          `Codex managed app-server failed to start` +
            (stderr ? `: ${stderr}` : ` (exit ${output.code})`),
        );
      }
    }
    await this.#client.start(signal);
  }

  stop(): Promise<void> {
    return this.#client.stop();
  }

  async listSessions(cursor?: string): Promise<SessionPage> {
    const state = cursorState(cursor);
    const result = record(
      await this.#client.call("thread/list", {
        archived: state.archived,
        limit: 100,
        ...(state.cursor ? { cursor: state.cursor } : {}),
      }),
    );
    const threads = array(result.data ?? result.threads);
    const next = typeof result.nextCursor === "string" && result.nextCursor
      ? `${state.archived ? "archived" : "active"}:${result.nextCursor}`
      : state.archived
      ? undefined
      : "archived:";
    return {
      sessions: threads.map((thread) => threadSummary(thread, state.archived)),
      nextCursor: next,
    };
  }

  async readSession(nativeSessionId: string): Promise<NativeSessionSnapshot> {
    const result = record(
      await this.#client.call("thread/read", {
        threadId: nativeSessionId,
        includeTurns: true,
      }),
    );
    const thread = record(result.thread ?? result);
    if (!thread.id) {
      throw new Error(`Codex thread not found: ${nativeSessionId}`);
    }
    const turns = array(thread.turns);
    return {
      summary: threadSummary(thread),
      events: turns,
      normalizedMessages: normalizedItems(turns),
      complete: true,
      revision: String(thread.updatedAt ?? thread.updated_at ?? ""),
    };
  }

  async renameSession(
    nativeSessionId: string,
    title: string,
  ): Promise<CommandExecutionResult> {
    await this.#client.call("thread/name/set", {
      threadId: nativeSessionId,
      name: title,
    });
    return { status: "succeeded", result: { title } };
  }

  async prompt(
    nativeSessionId: string,
    input: PromptInput,
    options: CommandExecutionOptions = {},
  ): Promise<CommandExecutionResult> {
    if (
      this.#pendingTurns.has(nativeSessionId) ||
      this.#activeTurns.has(nativeSessionId)
    ) {
      return {
        status: "needs-confirmation",
        error: {
          code: "already-active",
          message: "thread already has an active connector turn",
          retryable: true,
        },
      };
    }
    this.#pendingTurns.add(nativeSessionId);
    const events: CodexTurnEvents | undefined = options.onEvent
      ? {
        sink: commandEventSink(nativeSessionId, options.onEvent),
        held: [],
      }
      : undefined;
    if (events) this.#turnEvents.set(nativeSessionId, events);
    const permissions = options.onPermissionRequest
      ? {
        decide: options.onPermissionRequest,
        controller: new AbortController(),
        items: new Map<string, Record<string, unknown>>(),
        answers: new Set<Promise<void>>(),
      }
      : undefined;
    if (permissions) this.#permissions.set(nativeSessionId, permissions);
    try {
      await this.#client.call("thread/resume", { threadId: nativeSessionId });
      const executionPolicy = codexTurnExecutionPolicy(this.#config);
      const started = record(
        await this.#client.call("turn/start", {
          threadId: nativeSessionId,
          input: [{ type: "text", text: input.text, text_elements: [] }],
          ...executionPolicy,
        }),
      );
      const turn = record(started.turn ?? started);
      const turnId = String(turn.id ?? "");
      if (!turnId) {
        return {
          status: "unknown",
          error: {
            code: "missing-turn-id",
            message: "Codex turn/start returned no turn id",
            retryable: false,
          },
        };
      }
      this.#pendingTurns.delete(nativeSessionId);
      this.#activeTurns.set(nativeSessionId, turnId);
      if (events) {
        events.turnId = turnId;
        for (const held of events.held.splice(0)) this.#deliver(events, held);
      }
      try {
        options.onCancellationReady?.();
        await options.onSessionActive?.();
        const completed = await this.#client.waitForNotification((message) => {
          if (message.method !== "turn/completed") return false;
          const params = record(message.params);
          return params.threadId === nativeSessionId &&
            record(params.turn).id === turnId;
        });
        const status = String(
          record(record(completed).params).turn
            ? record(record(record(completed).params).turn).status ??
              "completed"
            : "completed",
        );
        return status === "completed"
          ? { status: "succeeded", providerOperationId: turnId }
          : {
            status: "failed",
            providerOperationId: turnId,
            error: {
              code: "turn-failed",
              message: `Codex turn ended with ${status}`,
              retryable: false,
            },
          };
      } catch (error) {
        return {
          status: "unknown",
          providerOperationId: turnId,
          error: {
            code: "turn-outcome-unknown",
            message: String(error),
            retryable: false,
          },
        };
      } finally {
        this.#activeTurns.delete(nativeSessionId);
      }
    } finally {
      this.#pendingTurns.delete(nativeSessionId);
      this.#turnEvents.delete(nativeSessionId);
      this.#permissions.delete(nativeSessionId);
      permissions?.controller.abort();
    }
  }

  async cancel(nativeSessionId: string): Promise<CommandExecutionResult> {
    const turnId = this.#activeTurns.get(nativeSessionId);
    if (!turnId) {
      return unsupported(
        "Codex cancel is available only for a connector-owned turn",
      );
    }
    // A request nobody will answer is answered `cancel`, and Codex has that
    // answer before the interrupt.
    const permissions = this.#permissions.get(nativeSessionId);
    permissions?.controller.abort();
    await Promise.all(permissions?.answers ?? []);
    await this.#client.call("turn/interrupt", {
      threadId: nativeSessionId,
      turnId,
    });
    return { status: "succeeded", providerOperationId: turnId };
  }

  async readUsage(): Promise<UsageReport | null> {
    let answer: unknown;
    try {
      answer = await this.#client.call("account/rateLimits/read", {});
    } catch {
      // An account without a subscription has no limits to read.
      return null;
    }
    const usage = codexUsage(answer);
    return usage.limits.length > 0 ? usage : null;
  }

  async sendInput(
    nativeSessionId: string,
    input: PromptInput,
  ): Promise<CommandExecutionResult> {
    const turnId = this.#activeTurns.get(nativeSessionId);
    if (!turnId) {
      return unsupported(
        "Codex takes input only for a connector-owned turn that is running",
      );
    }
    try {
      await this.#client.call("turn/steer", {
        threadId: nativeSessionId,
        input: [{ type: "text", text: input.text, text_elements: [] }],
        expectedTurnId: turnId,
      });
    } catch (error) {
      if (!(error instanceof CodexServerError)) {
        // Codex never answered, so it may have taken the input.
        return {
          status: "unknown",
          providerOperationId: turnId,
          error: {
            code: "steer-outcome-unknown",
            message: String(error),
            retryable: false,
          },
        };
      }
      // Codex refuses a steer whose turn has ended; the input was not taken.
      return {
        status: "failed",
        providerOperationId: turnId,
        error: {
          code: "steer-refused",
          message: String(error),
          retryable: false,
        },
      };
    }
    return { status: "succeeded", providerOperationId: turnId };
  }

  setMode(
    _nativeSessionId: string,
    _mode: string,
  ): Promise<CommandExecutionResult> {
    return Promise.resolve(
      unsupported(
        "Codex App Server does not expose a persistent generic set-mode operation",
      ),
    );
  }

  setConfigOption(
    _nativeSessionId: string,
    key: string,
    _value: unknown,
  ): Promise<CommandExecutionResult> {
    return Promise.resolve(
      unsupported(`unsupported Codex config option: ${key}`),
    );
  }

  startSession(): Promise<CommandExecutionResult> {
    return Promise.resolve(
      unsupported("Codex sessions are started by the Codex app, not here"),
    );
  }

  /**
   * Delivers a thread's notification as an event of the command's turn. One
   * that names another turn of the thread is not the command's.
   */
  /** Delivers `notification`, once Codex has named the command's turn. */
  #route(events: CodexTurnEvents, notification: Record<string, unknown>) {
    if (events.turnId === undefined) events.held.push(notification);
    else this.#deliver(events, notification);
  }

  #deliver(events: CodexTurnEvents, notification: Record<string, unknown>) {
    if (notification.method === ACCOUNT_LIMITS_UPDATED) {
      events.sink(notification, { usage: codexUsage(notification.params) });
      return;
    }
    const turnId = notifiedTurn(record(notification.params));
    if (turnId !== undefined && turnId !== events.turnId) return;
    events.sink(notification, { message: codexLiveMessage(notification) });
  }

  /**
   * Answers a server request: with the decision of the command running on the
   * request's thread when that command decides its permission requests, and
   * with `codexServerRequestPolicy()` otherwise. A request that is not one of
   * the approvals this driver knows how to answer still reaches that command,
   * with no options; only its decision's `native` can answer it.
   */
  async #answerServerRequest(
    method: string,
    params: Record<string, unknown>,
    answered: Promise<void>,
  ): Promise<Record<string, unknown>> {
    const permissions = typeof params.threadId === "string"
      ? this.#permissions.get(params.threadId)
      : undefined;
    if (!permissions) return codexServerRequestPolicy(method);
    permissions.answers.add(answered);
    answered.then(() => permissions.answers.delete(answered));
    if (!CODEX_APPROVALS.has(method)) {
      const decision = await permissionDecision(
        permissions.decide,
        {
          id: String(params.itemId ?? params.callId ?? method),
          nativeSessionId: String(params.threadId),
          tool: method,
          input: params,
          options: [],
          native: { method, params },
        },
        permissions.controller.signal,
      );
      if (decision?.native) return decision.native;
      return codexServerRequestPolicy(method);
    }
    const { request, decisions } = codexPermissionRequest(
      method,
      params,
      permissions.items.get(String(params.itemId)),
    );
    const decision = await permissionDecision(
      permissions.decide,
      request,
      permissions.controller.signal,
    );
    if (!decision) return { decision: "cancel" };
    const option = chosenPermissionOption(request, decision);
    const chosen = option ? decisions.get(option.id) : "decline";
    return decision.outcome === "allow"
      ? { decision: chosen, ...decision.native }
      : { ...decision.native, decision: chosen };
  }
}
