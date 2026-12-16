export type DriverKind =
  | "claude-agent-sdk"
  | "codex-app-server"
  | "acp";

export type CodexAppServerTransport = "stdio" | "managed" | "proxy";

export interface AgentSourceConfig {
  id: string;
  driver: DriverKind;
  enabled: boolean;
  command?: string[];
  configDir?: string;
  codexBin?: string;
  codexHome?: string;
  codexTransport?: CodexAppServerTransport;
  codexSocket?: string;
  /**
   * Whether the ACP agent takes a `session/prompt` for a session whose prompt
   * is still running, as Antigravity does. ACP defines no such thing and no
   * agent advertises it, so the source states it; `sendInput()` then reaches
   * a running prompt.
   */
  acpConcurrentPrompts?: boolean;
  cwd?: string;
  env?: Record<string, string>;
  allowDangerFullAccess?: boolean;
}

export interface DriverCapabilities {
  inventory: boolean;
  read: boolean;
  prompt: boolean;
  /** Present and true for a driver that can start a new session; absent
   * otherwise. */
  startSession?: boolean;
  cancel: boolean;
  rename: boolean;
  setMode: boolean;
  setConfigOption: boolean;
  modes?: string[];
  /** Present and true for a driver whose `sendInput()` can reach a running
   * prompt; absent otherwise. */
  midTurnInput?: boolean;
  /** Present and true for a driver whose `readUsage()` reports the account's
   * subscription limits; absent otherwise. */
  usage?: boolean;
  /** Where a started session can run, for a driver that can start one:
   * `headless` runs the first prompt in this process; `desktop` opens the
   * Claude Code desktop app on this Mac with the prompt ready to send.
   * Absent means headless only. */
  surfaces?: string[];
  configOptions?: Record<string, unknown>;
}

export interface SourceDescriptor {
  /** Trimmed, lowercase source identity used by commands and by the records
   * stored in the fabric. */
  id: string;

  driver: DriverKind;
  version?: string;
  capabilities: DriverCapabilities;
}

export interface SessionSummary {
  nativeSessionId: string;
  title: string | null;
  cwd: string | null;
  gitRepo?: string | null;
  gitBranch?: string | null;
  gitWorktreeRoot?: string | null;
  createdAt: string | null;
  updatedAt: string | null;
  archived: boolean | null;
  active: boolean | null;
  /** The id a `start` command named, for a session that start produced
   * under another id (a desktop start, whose session the app minted, or an
   * ACP start, whose session the agent names); the workbench that sent the
   * start confirms it through this. */
  startedAs?: string;
  raw: Record<string, unknown>;
}

export interface SessionPage {
  sessions: SessionSummary[];
  nextCursor?: string;
}

export interface NormalizedMessage {
  id: string;
  parentId?: string;
  role: "user" | "assistant" | "system" | "tool" | "unknown";
  kind: string;
  createdAt: string | null;
  textPreview: string | null;
  rawIndex: number;
}

/**
 * The normalized view of one provider event delivered while a command runs:
 * a `NormalizedMessage` without the position only a stored snapshot has. A
 * driver derives it with the function that derives `normalizedMessages` in
 * `readSession()`.
 */
export interface LiveMessage extends Omit<NormalizedMessage, "rawIndex"> {
  /**
   * True when the provider is still producing the message: a text delta, or
   * an item that has started and not completed.
   */
  partial?: boolean;
}

/** One subscription limit of a provider account. */
export interface UsageLimit {
  /** `five-hour`, `seven-day`, or the provider's own name for the window. */
  window: string;

  /** Share of the limit used, as a percentage, which passes 100 when the
   * provider lets use run past the limit; `null` when the provider did not
   * say. */
  usedPercent: number | null;

  /** When the window resets, as an ISO 8601 instant; `null` when the provider
   * did not say. */
  resetsAt: string | null;

  /** Whether the provider is accepting work under this limit. */
  status?: "allowed" | "warning" | "rejected";
}

/** The subscription limits a provider reported at one moment. */
export interface UsageReport {
  limits: UsageLimit[];

  /** The provider's payload, unmodified. */
  native: unknown;
}

/** One provider event of a running `prompt()` or `startSession()`. */
export interface DriverEvent {
  nativeSessionId: string;

  /** Position of the event within its command, counting from 0 without
   * gaps. */
  sequence: number;

  /**
   * The provider's event, unmodified: a Claude `SDKMessage`, a Codex App
   * Server notification (`{ method, params }`), or an ACP
   * `SessionNotification`.
   */
  native: unknown;

  /** The normalized view, for an event that is a message or part of one. */
  message?: LiveMessage;

  /** The subscription limits the event carries, for an event that reports
   * them. */
  usage?: UsageReport;
}

/** One answer a provider offers to a permission request. */
export interface PermissionOption {
  /** The value to send back as `PermissionDecision.optionId`. */
  id: string;

  /** The provider's name for the option, for display. */
  label: string;

  kind: "allow-once" | "allow-always" | "deny-once" | "deny-always" | "other";
}

/** A provider asking whether an agent may do something. */
export interface PermissionRequest {
  /** Identity of the request for as long as it is pending, unique within its
   * session. */
  id: string;

  nativeSessionId: string;

  /** What asks to run: the tool's name, or the provider's kind of request. */
  tool: string;

  /** The provider's one-line description of the request, when it sends
   * one. */
  title?: string;

  /** What would run: a command, a patch, or a tool's arguments, in the
   * provider's shape. */
  input: unknown;

  /** The answers the provider offers, in its order. */
  options: PermissionOption[];

  /**
   * The provider's request as the driver received it: Claude's `canUseTool`
   * arguments without the abort signal, a Codex server request's
   * `{ method, params }`, or ACP's `session/request_permission` parameters.
   */
  native: unknown;
}

/** The answer to a `PermissionRequest`. */
export interface PermissionDecision {
  outcome: "allow" | "deny";

  /**
   * The `PermissionOption.id` chosen. Absent means the once-only option for
   * `outcome`.
   */
  optionId?: string;

  /** Reason for a denial, passed to the agent where the provider carries
   * one. */
  message?: string;

  /**
   * Provider-shaped fields merged over the answer the driver builds, for an
   * answer the options cannot express: Claude's `updatedInput` and
   * `updatedPermissions`, or a Codex `decision` that amends a policy. They
   * cannot turn a denial into an allowance: the field that carries the
   * outcome stays the driver's, except that an allow decision may name
   * another Codex `decision`.
   */
  native?: Record<string, unknown>;
}

export interface NativeSessionSnapshot {
  summary: SessionSummary;
  events: unknown[];
  normalizedMessages: NormalizedMessage[];
  complete: boolean;
  revision?: string;
}

export interface PromptInput {
  text: string;
}

export interface StartInput {
  /** The first prompt of the new session. */
  text: string;
  /**
   * Working directory the session runs in. When absent, the source's
   * configured `cwd` is used.
   */
  cwd?: string;
  /** Title given to the session once it exists. */
  title?: string;
  /**
   * Driver-advertised mode for a headless session's first turn and later
   * connector-owned prompts. A desktop start rejects a mode because the app
   * supplies its own permission setting.
   */
  mode?: string;
  /**
   * Where the session runs. `headless` (the default) runs the first prompt
   * in this process. `desktop` opens the Claude Code desktop app on this
   * Mac with the prompt ready to send, so the session exists only once the
   * person sends it, under an id the app mints; the driver pairs that
   * session with the start afterwards (`SessionSummary.startedAs`). A driver
   * advertises the surfaces it offers in `capabilities.surfaces`.
   */
  surface?: string;
}

export interface CommandExecutionOptions {
  force?: boolean;

  /**
   * Callback reporting when `cancel()` can address a prompt or headless
   * start. A desktop start never reports readiness: it reads provider
   * inventory but starts no prompt or turn in the connector.
   */
  onCancellationReady?: () => void;

  onSessionActive?: () => Promise<void>;

  /**
   * Receives each provider event of the command as it arrives, in order. The
   * driver does not wait for the callback, and a callback that throws or
   * rejects changes nothing about the command; a consumer that needs
   * back-pressure queues events itself. The provider's terminal event is
   * delivered before the command's promise resolves.
   */
  onEvent?: (event: DriverEvent) => void | Promise<void>;

  /**
   * Decides a provider's permission request. Without it, the driver answers
   * as an unattended host does: Claude's permission mode decides, Codex is
   * declined, and ACP is cancelled. A callback that throws or rejects denies
   * the request. `signal` aborts once the answer no longer matters, because
   * the command was cancelled or its turn ended; the driver has answered the
   * provider by then and ignores a later decision.
   */
  onPermissionRequest?: (
    request: PermissionRequest,
    signal: AbortSignal,
  ) => Promise<PermissionDecision>;

  /**
   * Whether `onEvent` also receives token-level deltas from a provider that
   * sends them only on request (Claude's `stream_event` messages).
   */
  partialMessages?: boolean;

  /**
   * Whether the command takes further input from `sendInput()` while it
   * runs. A driver whose provider must be told when the prompt begins (Claude)
   * accepts input only for a command that sets this; the command then ends
   * with the turn that has taken up all the input sent to it.
   */
  acceptInput?: boolean;
}

export interface CommandExecutionResult {
  status:
    | "succeeded"
    | "failed"
    | "unsupported"
    | "needs-confirmation"
    | "unknown";
  providerOperationId?: string;
  result?: Record<string, unknown>;
  error?: { code: string; message: string; retryable: boolean };
  /**
   * The session the worker refreshes once the command is done: absent means
   * the command's own; `null` means none. A desktop start has none yet, since
   * the person has yet to create its session, and a start that failed before
   * its first prompt left none behind.
   */
  affectedSession?: string | null;
}

export interface AgentDriver {
  readonly source: SourceDescriptor;
  start(signal?: AbortSignal): Promise<void>;
  stop(): Promise<void>;
  listSessions(cursor?: string): Promise<SessionPage>;
  readSession(nativeSessionId: string): Promise<NativeSessionSnapshot>;
  prompt(
    nativeSessionId: string,
    input: PromptInput,
    options?: CommandExecutionOptions,
  ): Promise<CommandExecutionResult>;
  /**
   * Starts a new session. Where the provider lets the caller choose, its
   * provider identity is `nativeSessionId`. A headless start (the default
   * surface) runs `input.text` as the session's first prompt here. A provider
   * that names its own sessions (ACP) reports the session's identity in
   * `affectedSession` and lists the session with `nativeSessionId` as
   * `SessionSummary.startedAs`. A start on the `desktop` surface reads
   * provider inventory and opens the Claude Code desktop app with
   * `input.text` ready to send, but starts no
   * prompt or turn here: the session exists once the person sends it, under an
   * id the app mints, and the driver pairs it with this start afterwards
   * (`SessionSummary.startedAs`), answering with `affectedSession: null`
   * without reporting cancellation readiness.
   */
  startSession(
    nativeSessionId: string,
    input: StartInput,
    options?: CommandExecutionOptions,
  ): Promise<CommandExecutionResult>;
  cancel(nativeSessionId: string): Promise<CommandExecutionResult>;
  renameSession(
    nativeSessionId: string,
    title: string,
  ): Promise<CommandExecutionResult>;
  setMode(
    nativeSessionId: string,
    mode: string,
  ): Promise<CommandExecutionResult>;
  setConfigOption(
    nativeSessionId: string,
    key: string,
    value: unknown,
  ): Promise<CommandExecutionResult>;

  /**
   * Gives further user input to the prompt this driver is running for the
   * session, without waiting for its turn to end. The provider decides
   * whether the input steers the turn in progress or runs as the next one.
   * Returns `unsupported` when no prompt that accepts input is running. A
   * `succeeded` result says the provider has the input, not that the agent
   * acted on it: cancelling or stopping can still discard it. A driver
   * without `capabilities.midTurnInput` may omit the method.
   */
  sendInput?(
    nativeSessionId: string,
    input: PromptInput,
  ): Promise<CommandExecutionResult>;

  /**
   * Reports the subscription limits of the account the driver runs under, or
   * `null` when the provider has reported none or the account has none. A
   * driver whose provider reports no limits omits the method.
   */
  readUsage?(): Promise<UsageReport | null>;
}
