# Agent connector interfaces and protocols

This document specifies the boundaries implemented by
`@commonfabric/agents-connector`. The TypeScript declarations remain the
authoritative source for exact types. This document explains their lifecycle,
formats, identity rules, and failure semantics.

## Package entry points

| Entry point                 | Purpose                                                                                                                                        |
| --------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| Package root                | Normalized types, collection, Fabric target, command worker, command ledger, stable graph helpers, cell identity helpers, and schema constants |
| `/create-driver`            | Provider selection without requiring the host to import each driver class                                                                      |
| `/drivers/claude-agent-sdk` | Claude Agent SDK driver and its testable SDK adapter interface                                                                                 |
| `/drivers/codex-app-server` | Codex App Server driver, launch selection, and execution policy                                                                                |
| `/drivers/acp`              | Agent Client Protocol driver and its testable transport interface                                                                              |
| `/fabric`                   | Fabric target and top-level cell creation                                                                                                      |
| `/fabric-graph`             | Lower-level stable graph reads, writes, action reads, and subscriptions                                                                        |
| `/commands`                 | Command and receipt values, target interface, and worker                                                                                       |
| `/command-ledger`           | Local command claim storage                                                                                                                    |
| `/reconcile`                | Provider collection and session preparation                                                                                                    |
| `/types`                    | Provider-neutral source, session, driver, and result types                                                                                     |

The package root intentionally excludes provider drivers. This keeps provider
SDK initialization and child-process setup out of programs that only consume the
normalized or Fabric APIs.

## Host orchestration API

### Source configuration

`AgentSourceConfig` describes one logical agent source.

| Field                   | Meaning                                                                                                                                                                                    |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `id`                    | Stable source identity. Hosts should use a non-empty lowercase value. Commands normalize this value to lowercase.                                                                          |
| `driver`                | `claude-agent-sdk`, `codex-app-server`, or `acp`                                                                                                                                           |
| `enabled`               | Host policy flag. `createAgentDriver()` does not filter disabled configurations.                                                                                                           |
| `command`               | Complete provider process command. Required by ACP. Overrides the derived Codex launch command.                                                                                            |
| `cwd`                   | Default working directory for provider processes, provider-owned prompts, and started sessions when supported. For Claude it is also the project directory whose sessions the source lists |
| `env`                   | Environment entries added to provider operations or child processes                                                                                                                        |
| `configDir`             | Claude configuration directory, exposed to the SDK as `CLAUDE_CONFIG_DIR`                                                                                                                  |
| `codexBin`              | Codex executable used when `command` is absent                                                                                                                                             |
| `codexHome`             | Codex home directory, exposed to the child as `CODEX_HOME`                                                                                                                                 |
| `codexTransport`        | `stdio`, `managed`, or `proxy`                                                                                                                                                             |
| `codexSocket`           | Optional socket passed to Codex proxy mode                                                                                                                                                 |
| `allowDangerFullAccess` | Explicit permission for Claude bypass mode and unrestricted Codex turns                                                                                                                    |
| `acpConcurrentPrompts`  | States that the ACP agent takes a `session/prompt` for a session whose prompt is still running, and adds it to that turn. The ACP driver then offers `sendInput()`                         |

`createAgentDriver(config)` selects the class named by `config.driver`. It does
not start the driver. Each bundled driver trims and lowercases `config.id` when
it constructs its `SourceDescriptor`. Hosts use the descriptor ID, rather than
the unprocessed configuration value, as the key in driver maps. Hosts must
reject configurations whose IDs become equal after this normalization.

### Driver lifecycle

Every `AgentDriver` provides:

```ts
interface AgentDriver {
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
  sendInput?(
    nativeSessionId: string,
    input: PromptInput,
  ): Promise<CommandExecutionResult>;
  readUsage?(): Promise<UsageReport | null>;
}
```

The host calls `start()` once before inventory or commands. An abort signal can
cancel startup. The host calls `stop()` once during shutdown. `stop()` closes
connector-owned provider operations and child processes.

`source.capabilities` is mutable because ACP discovers some capabilities while
initializing or loading a session. A host should treat it as the current
provider contract rather than a constructor-time constant.

`CommandExecutionOptions.onCancellationReady` and `onSessionActive` report two
separate prompt milestones to the command worker. A driver calls
`onCancellationReady` as soon as its `cancel()` method can address the admitted
prompt. Claude reaches this point before session metadata lookup because its
pending-prompt record accepts cancellation. ACP and Codex reach it after their
provider prompt or turn has started. A Claude desktop start is the exception: it
reads provider inventory but starts no provider prompt or turn in the connector,
and never calls `onCancellationReady` or `onSessionActive`.

A driver calls and awaits the asynchronous `onSessionActive` callback only after
the provider operation has started. This callback refreshes every command target
while the provider operation remains active. Drivers that can report active
provider state through `readSession()` keep that state observable until the
refresh finishes.

### Live events

`CommandExecutionOptions.onEvent` receives every provider event of one prompt or
start as a `DriverEvent`:

```ts
interface DriverEvent {
  nativeSessionId: string;
  sequence: number;
  native: unknown;
  message?: LiveMessage;
  usage?: UsageReport;
}
```

`sequence` counts the events of that command from 0 without gaps. `native` is
the provider's own value, unmodified: a Claude `SDKMessage`, a Codex App Server
notification with its `method` and `params`, or an ACP `SessionNotification`.

`message` is present when the event is a message, or part of one, that the
stored session also holds. It is a `NormalizedMessage` without `rawIndex`,
derived by the code that derives `normalizedMessages` in `readSession()`.
`partial: true` marks an event that reports a message still being produced; the
message arrives again, complete, in a later event. `usage` is present when the
event reports subscription limits, as "Subscription limits" describes.

| Driver | Events with `message`                                                    | `message.id`                                       |
| ------ | ------------------------------------------------------------------------ | -------------------------------------------------- |
| Claude | `user`, `assistant`, `system`; `stream_event` (partial)                  | The message `uuid`, which the stored message keeps |
| Codex  | `item/completed`; `item/started` and `item/agentMessage/delta` (partial) | The item ID, which the stored item keeps           |
| ACP    | Every session update                                                     | `update-<n>`, the update's position in the session |

ACP session updates carry no identity of their own. A live ID is the update's
position among the updates the driver holds for the session, which is the ID a
`readSession()` made while the prompt runs gives the same update. An ID read
after the prompt is the update's position in the replay `loadSession` then
produces, and an agent may replay a session in fewer updates than it sent:
Antigravity replays a message it streamed in several chunks as one. A consumer
of an ACP agent that loads sessions therefore does not match live messages to
stored ones by ID. The IDs stay equal for an agent that cannot load sessions,
whose updates the driver keeps itself.

A driver calls `onEvent` in arrival order and does not await it. A callback that
throws, or whose promise rejects or never settles, does not change the command's
result or delay it. A consumer that needs back-pressure queues events itself.
The provider's terminal event, a Claude `result` or a Codex `turn/completed`, is
delivered before the command's promise resolves. No event is delivered after it
resolves. A command that `stop()` ends delivers no terminal event, and its
result is `unknown`.

`partialMessages: true` additionally asks for token-level events where the
provider makes them optional. Only Claude does: the driver then sets the SDK's
`includePartialMessages`. Without `onEvent` the option has no effect. Codex
always sends its message deltas.

### Permission requests

`CommandExecutionOptions.onPermissionRequest` decides the permission requests a
provider raises during one prompt or start:

```ts
interface PermissionRequest {
  id: string;
  nativeSessionId: string;
  tool: string;
  title?: string;
  input: unknown;
  options: PermissionOption[];
  native: unknown;
}

interface PermissionOption {
  id: string;
  label: string;
  kind: "allow-once" | "allow-always" | "deny-once" | "deny-always" | "other";
}

interface PermissionDecision {
  outcome: "allow" | "deny";
  optionId?: string;
  message?: string;
  native?: Record<string, unknown>;
}
```

`tool`, `title`, and `input` say what will run. `options` are the provider's
choices in its order. `native` carries the provider's request as the driver
received it: for Claude the `canUseTool` arguments as
`{ toolName, input, ...options }` without the abort signal, for Codex the server
request's `{ method, params }` without its JSON-RPC ID, and for ACP the
`session/request_permission` parameters. `id` is the provider's own identity for
the request and is stable for its life.

| Driver | `id`                        | `tool`                           | `input`                                           | `options`                                                                          |
| ------ | --------------------------- | -------------------------------- | ------------------------------------------------- | ---------------------------------------------------------------------------------- |
| Claude | The tool use ID             | The tool name                    | The tool input                                    | `allow`, `deny`, and `allow-always` when the SDK suggests rules                    |
| Codex  | The approval ID, or item ID | `commandExecution`, `fileChange` | `command` and `cwd`, or `changes` and `grantRoot` | The request's `availableDecisions`, or accept, accept for session, decline, cancel |
| Codex  | The item or call ID         | The server request's method      | The request's `params`                            | None                                                                               |
| ACP    | The tool call ID            | The tool call's kind             | The tool call's `rawInput`                        | The agent's options under their own option IDs                                     |

`{ outcome: "allow" }` and `{ outcome: "deny" }` are complete decisions. They
select the first `allow-once` or `deny-once` option. `optionId` selects another
offered option; one that is not offered, or whose kind contradicts the outcome,
is ignored. A denial of a request with no `deny-once` option selects the first
option that denies. An allowance is never widened that way: a request whose only
allowance is `allow-always` is granted only by naming that option, and an allow
decision that selects nothing is not granted (Codex declines the request, ACP
cancels it). `message` reaches the agent with a Claude denial. `native` fields
are added to the provider answer the driver builds, for answers the options
cannot express, such as a Claude `updatedInput`. They cannot turn a denial into
an allowance: the field that states a denial is the driver's. An allowance may
name a different Codex `decision` that way.

The second Codex row is a server request that is not an approval, such as one
that asks the user a question. It has no options, and the outcome alone cannot
answer it: `native` is the request's result, and a decision without `native`
refuses the request with a JSON-RPC error.

A callback that throws, rejects, or returns no outcome denies the request. The
callback's `signal` aborts when the request no longer needs a decision: the
command was cancelled, the provider withdrew the request, the command ended, or
the driver stopped. The driver then answers the provider itself, and ignores a
decision that arrives later. Requests do not hold up event delivery or one
another. A request holds its own turn until the callback settles or the signal
aborts, so a callback that does neither holds the command open until it is
cancelled.

Without the callback, each driver answers as its provider section describes.
Codex and ACP requests are not granted. Claude applies the session's permission
mode, which grants what that mode grants.

### Input to a running prompt

`sendInput(nativeSessionId, input)` gives further user input to the prompt or
start the driver is running for that session, without waiting for it to end. A
driver that can do so reports `capabilities.midTurnInput`. The method is
optional, and a driver that has it returns `unsupported` when the session has no
running command able to take input. A caller that may send input starts the
command with `acceptInput`: a provider that has to open a command differently to
take input (Claude) does so only then, and one that does not (Codex, ACP)
ignores the option.

A `succeeded` result means the provider accepted the input, not that the agent
has acted on it. The provider decides whether the input changes the turn in
progress or runs as a turn after it. Either way the input belongs to the running
command: its events reach that command's `onEvent`, and the command's promise
resolves only after the turn that took the input up.

| Driver | How input is given                                   | When it is accepted                                                |
| ------ | ---------------------------------------------------- | ------------------------------------------------------------------ |
| Claude | A further user message on the query's input sequence | While a command started with `acceptInput` is running              |
| Codex  | `turn/steer`, naming the running turn                | While a turn this connector started is running                     |
| ACP    | A further `session/prompt` for the session           | While a prompt runs, for a source that sets `acpConcurrentPrompts` |

`CommandExecutionOptions.acceptInput` exists because Claude must be told when a
query starts whether more input will follow. Codex and ACP ignore the option.
`cancel()` and `stop()` end a command together with any input the provider has
not taken up, although `sendInput()` returned `succeeded` for it.

ACP defines no input to a running prompt, so the ACP driver reports
`midTurnInput` and sends input only for a source whose configuration states that
its agent takes a concurrent prompt. The ACP section describes what the driver
then relies on.

### Subscription limits

A provider account that runs under a subscription has limits on how much work it
accepts in a window of time. A `UsageReport` holds the limits a provider
reported at one moment, with the provider's payload as `native`:

```ts
interface UsageLimit {
  window: string;
  usedPercent: number | null;
  resetsAt: string | null;
  status?: "allowed" | "warning" | "rejected";
}
```

`window` is `five-hour` or `seven-day` for those windows, and otherwise a name
made from the provider's own. `usedPercent` is a percentage, which passes 100
when the provider lets use run past the limit. `resetsAt` is an ISO 8601
instant. Either is `null` when the provider did not say.

A report reaches a caller in two ways. An event that carries limits has them as
`DriverEvent.usage`, and `readUsage()` returns the current report, or `null`
when there is none. A driver that has the method reports `capabilities.usage`.

| Driver | Events with `usage`                                              | `readUsage()`                                                        |
| ------ | ---------------------------------------------------------------- | -------------------------------------------------------------------- |
| Claude | `rate_limit_event`, which reports one limit                      | The last limit any query reported for each window, `null` before any |
| Codex  | `account/rateLimits/updated`, delivered to every running command | The answer to `account/rateLimits/read`, `null` when it is refused   |
| ACP    | None                                                             | Not available                                                        |

Claude reports the limit that currently applies, and only when a query runs, so
a Claude report can hold neither every window nor a share used. A
`rate_limit_event` whose status is `allowed` has been seen to carry no
`utilization`, and its limit then has `usedPercent: null`. The `native` of a
Claude `readUsage()` report is the array of the events it was made from. Its
`status` is Claude's own. A Codex `status` is derived: a limit is `rejected`
once its `usedPercent` reaches 100 and `allowed` below that. The remaining
fields of either provider, such as Claude's overage state and Codex's plan and
credits, are in `native` only.

### Collection

`streamSource(driver, signal, retain)` reads one inventory page at a time and
yields each session snapshot before reading the next. The consumer controls when
collection advances. Its signal can be a callback returning the current
cancellation signal. Its `retained` list holds accepted inventory summaries, and
its `outcome` records read counts, errors, and completeness as the stream is
consumed. Repeated cursors, duplicate sessions, and the 100,000-listing limit
use the same rules as the materialized collection.

`collectSource(driver, { signal, retain })` consumes `listSessions()` until
`nextCursor` is absent. It records an inventory error for a repeated cursor, and
one per session a later page lists again, which it keeps once. It also records
an error before keeping a page that would raise the listings, repeats included,
above 100,000. It then calls `readSession()` once for every listed summary the
`retain` predicate does not accept. The optional signal is checked before and
after every provider call. A host still stops the driver to interrupt a provider
call that does not return on its own.

The optional `retain` predicate sees each inventory summary before the session
is read. A summary it accepts goes into the result's `retained` list and its
session is not read; publication keeps that session's graph as it is and its
row's previews, and refreshes the row's Git context from the checkout the
summary names, the way a read session's is refreshed. The predicate is the
host's claim that the published copy is current, and the target checks the claim
against the index: a retained session with no complete published copy is
recorded as an error and makes the source's inventory incomplete, and its row,
where the index holds one, is marked `partial` as a failed read's is.
`AgentFabricTarget.publishedSessions()` supplies what a host needs to make the
claim.

The returned `CollectedSource` contains successful snapshots and structured
errors. Its `complete` field is true only when enumeration completed, every
session read succeeded, every snapshot reported itself complete, and the driver
reports `capabilities.inventory`. A driver without that capability lists only
the sessions it created, so a session it does not list is not deleted on its
word.

`prepareSession(sourceId, snapshot, targetChunkBytes?)` is available when a host
or another target needs the connector's stable key, chunks, and hashes without
publishing to Fabric. It captures the summary, provider events, and normalized
messages as immutable `FabricValue`s before it measures chunks or computes
hashes. The returned chunks contain those captured event values.

### Fabric connection and target

`AgentFabricConnection` contains an initialized Common Fabric `Runtime`, one
`MemorySpace` DID, and the DID of the person who owns the local agent data:

```ts
interface AgentFabricConnection {
  runtime: Runtime;
  spaceDid: MemorySpace;
  ownerDid: string;
}
```

The owner DID participates in every connector cause and stored protocol
envelope. Every connector cell has a Common Fabric confidentiality label for
that owner. Connector-managed writes also require the owner principal and the
connector's trusted writer identity. The debug command queue instead requires
the owner principal and the verified command-submission handler that created it.

`AgentFabricTarget.open(connection)` creates and synchronizes the connector's
top-level cells. It atomically initializes empty index, health, and receipt
roots with owner protection before reading from them. A populated root without
that owner protection is rejected rather than adopted. The command queue is
claimed later when the host can bind its verified command-submission handler.
Opening a target also waits for the runtime storage manager to finish its
initial synchronization.

The target exposes these orchestration methods:

| Method                                      | Behavior                                                                                                                                                         |
| ------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `publishedSessions()`                       | Reads the complete index without transcripts and returns each session's driver, update time, lifecycle state, status, and durable desktop-start pairing, by key. |
| `beginSessionObservation()`                 | Allocates the ordering value that a caller records before it begins a full provider collection.                                                                  |
| `publish(collected, options?)`              | Publishes changed session graphs and replaces both indexes. Returns the number of non-deleted sessions.                                                          |
| `publishHealth(value)`                      | Publishes a host-defined health record under the connector-owned health schema.                                                                                  |
| `subscribeCommands(callback)`               | Subscribes to every bound queue once at least one has been bound to its owner and verified writer; each delivery carries its queue's producer.                   |
| `pollCommands()`                            | Pulls every bound queue's pending commands without their queues, once at least one has been bound; a diagnostic read.                                            |
| `bindCommandCell(cell, writer)`             | Verifies the exact owner-scoped command queue and applies its owner and verified-writer policy.                                                                  |
| `bindProducerCommandCell(producer, writer)` | Creates the deterministic queue for one producer pattern, applies the same policy with that producer's handler as the writer, and returns the cell.              |
| `publishReceipt(receipt)`                   | Publishes one durable receipt cell and updates the bounded receipt index.                                                                                        |
| `readReceipt(commandId, producer?)`         | Reads the deterministic individual receipt cell used as the shared command claim, the producer's when one is named.                                              |
| `refreshSession(driver, nativeSessionId)`   | Reads and publishes one session without changing untouched session statuses.                                                                                     |
| `commandCellId()`                           | Returns the command cell ID without the `of:` link prefix.                                                                                                       |
| `receiptCellId()`                           | Returns the receipt-index cell ID without the `of:` link prefix.                                                                                                 |

The optional `publish()` setting `preserveUntouchedStatus` defaults to false.
Normal full collections should use the default. A targeted refresh should set it
to true.

A full collection calls `beginSessionObservation()` before its first provider
read and passes the returned value to `publish()` as `observationSequence`.
`refreshSession()` allocates its own value before its session read. When an
older full collection reaches the publication queue after a newer targeted
refresh, the target retains the newer session graph and index row. The same rule
prevents an older complete inventory from marking a newly refreshed session as
deleted. The target also records the newest complete observation for each source
so an older complete inventory cannot restore a session absent from a newer
inventory. Ordering values belong to one target instance and are not written to
Fabric.

`readReceipt()` validates the full receipt schema, normalized identities,
status, optional ISO timestamps and strings, error, and result before returning
a trusted receipt. `publishReceipt()` accepts only an absent receipt index or
the current receipt index object. A malformed existing index is an error and is
not replaced with an empty index.

### Command worker

The `CommandWorker` constructor receives a map keyed by normalized source ID,
one or more `CommandTarget` objects, one `CommandLedger`, and an optional
receipt callback followed by an optional command-task failure callback.

`handle(values)` validates and schedules a snapshot of command values. It
serializes overlapping calls to `handle()`, but it does not wait for all
provider operations. `drain()` waits for command parsing and every scheduled
operation. It throws an aggregate error after waiting if any scheduled operation
failed.

Before creating a local claim, the worker calls `readReceipt()` on targets that
provide it. A receipt already published for that command ID prevents another
provider call when a host moves to another local state directory, user, or
machine. The worker republishes a terminal receipt to repair its bounded index.
It changes a shared in-flight receipt without a terminal outcome to `unknown`.
Hosts still need external coordination to prevent two machines from checking and
claiming the same new command concurrently.

Commands other than cancellation run in admission order for each source and
native session. A cancellation admitted after a prompt waits until the driver
reports that its cancellation method can address that prompt. It then bypasses
the remaining session queue. If the prompt fails before reaching that milestone,
the cancellation starts after the prompt has produced its terminal outcome. A
headless start follows the same rule. A desktop start never reaches the
milestone, so a cancellation admitted while its app link is opening waits for
the start's terminal outcome and cannot interrupt the opener.

The optional receipt callback is an observer. It runs after the receipt is
durable in every target and the ledger publication marker is clear. A callback
failure is logged and does not turn a published command receipt back into
pending work.

The optional command-task failure callback receives command ID, the producer
whose queue delivered it when one did, source ID, native session ID, and the
thrown error as soon as scheduled work fails. It does not receive the command
payload.

`recoverUnpublishedReceipts()` changes ledger entries left in flight by a prior
process to unknown, then publishes every receipt whose publication was not
acknowledged. A host calls it before accepting new commands.

`parseCommandReceipt(commandId, value, context?)` is the shared validation
boundary used by Fabric reads and ledger reads. It returns a detached, validated
receipt or rejects the value. The optional context changes only the error
prefix.

## Normalized driver protocol

### Source descriptor and capabilities

`SourceDescriptor` contains the source ID, driver kind, optional provider
version, and `DriverCapabilities`.

The capability booleans describe inventory, reads, prompts, cancellation,
renaming, modes, and configuration options. `startSession` is present and `true`
for a driver that can start a session, and absent otherwise. A driver without
`inventory` lists only sessions it started, and one without `read` returns
events only for those: of any other session it lists, it returns the summary
alone. `midTurnInput` is present and `true` for a driver whose `sendInput()` can
reach a running prompt, and `usage` for one whose `readUsage()` reports
subscription limits. Every driver delivers live events and asks for permission
decisions, so neither has a flag. `modes` lists accepted mode IDs.
`configOptions` carries provider-defined option descriptions.

Unsupported methods still exist on every driver. They return a
`CommandExecutionResult` with status `unsupported` and a structured error.

### Session inventory

`listSessions(cursor?)` returns a `SessionPage`:

```ts
interface SessionPage {
  sessions: SessionSummary[];
  nextCursor?: string;
}
```

`SessionSummary.nativeSessionId` is the provider's durable session identity. The
other normalized fields are nullable because providers expose different
metadata. `archived` reports whether the provider has archived the conversation.
`active` reports whether the provider considers the conversation active. A null
value means that the provider did not report that part of the lifecycle state.
`raw` retains the provider summary as a plain object.

Inventory can expose lifecycle state that a full session read omits.
`collectSource()` retains the inventory value for `archived` or `active` when
the corresponding snapshot value is null. A non-null snapshot value takes
precedence.

The connector enriches `gitRepo`, `gitBranch`, and `gitWorktreeRoot` after the
driver returns the snapshot. Commit and remote observations live in the shallow
checkout index rather than each session manifest.

### Session snapshot

`readSession()` returns a `NativeSessionSnapshot` with four views:

- `summary` is normalized inventory metadata.
- `events` is the provider-native history in its original order.
- `normalizedMessages` is a compact provider-neutral message view.
- `complete` states whether the history is safe to treat as a complete snapshot.

`revision` is an optional provider token used as data and included in the
snapshot hash. The connector does not use it for conditional provider reads.

Each normalized message has an ID, optional parent ID, normalized role, native
kind, nullable timestamp, text preview, and native event index. Text previews
are limited to 500 characters by the bundled drivers.

### Command result

Every provider operation returns `CommandExecutionResult`. Its status is one of
`succeeded`, `failed`, `unsupported`, `needs-confirmation`, or `unknown`.

`providerOperationId` records a provider turn or operation identity when one
exists. `result` contains provider-specific success details. `error` contains a
stable code, human-readable message, and a retryability statement. The command
worker copies these fields into the terminal receipt.

`unknown` means the connector cannot prove whether the provider operation
completed. Callers must not treat it as safe to repeat automatically.

## Native provider boundaries

### Claude Agent SDK

The Claude driver calls these SDK operations through `ClaudeSdkAdapter`:

- `listSessions({ limit, offset, dir })`
- `getSessionInfo(sessionId)`
- `getSessionMessages(sessionId, { includeSystemMessages: true })`
- `renameSession(sessionId, title)`
- `query({ prompt, options })`

Inventory pages contain 100 sessions. The cursor is a decimal offset. A source
with a configured `cwd` lists that project directory's sessions and, when the
directory is inside a Git repository, its worktrees'; never its subdirectories',
which the SDK keys as projects of their own. A source without one lists every
project directory the SDK knows. Giving a `cwd` to a source that had none
narrows its inventory, so its first complete collection marks every session it
published from outside that directory deleted, as it marks any session absent
from a complete inventory. Message objects become native events. Their UUID,
type, and message content provide the normalized message view.

The driver reports `active: true` while a prompt started by that connector
process is running. It snapshots that state when an inventory or session read
starts. It also awaits the command worker's active-session callback before it
consumes provider output. These rules keep short prompts observable during the
publication read. The driver cannot infer `active: false`, because another
process may be using the same conversation. TODO(@ianh): Populate normalized
`archived` and provider-wide `active` values after the Claude SDK exposes
lifecycle metadata for listed sessions. The current session information contains
titles, timestamps, branches, and working directories, but no archive or
activity state.

The SDK owns its on-disk session format. The connector does not parse Claude
session files directly.

Short inventory and metadata calls receive source-specific environment values
through a process-wide serialized environment change. Prompts receive an
explicit environment object. This permits prompts for different Claude sources
to run concurrently without sharing temporary configuration values.

Prompts use the SDK `query()` async generator with `resume` set to the native
session ID. Claude locates resumable sessions within a working directory. The
driver therefore passes the directory recorded by `listSessions()` or
`getSessionInfo()`. It uses the source configuration's `cwd` only when the
session metadata has no directory. An uncached prompt reads the session
information before starting the query. A missing session or failed metadata
lookup produces a failed command result without starting Claude.

Cancellation during that metadata lookup marks the pending prompt and prevents
the query from starting. Stopping the driver does the same for every pending
prompt. A prompt submitted after the driver stops fails without calling the SDK.

With `onEvent`, the driver delivers every message the query yields, including
the final `result` message. With `partialMessages` as well, it passes
`includePartialMessages: true` and the SDK also yields `stream_event` messages.

With `onPermissionRequest`, the driver passes the SDK a `canUseTool` function
that asks the callback. An allow decision returns the tool input unchanged, and
the `allow-always` option also returns the SDK's suggested permission updates. A
request aborted before it is decided denies the tool with `interrupt: true`.
Without the callback the driver passes no `canUseTool`, and the session's
permission mode decides. The SDK does not consult `canUseTool` for a tool its
permission mode or rules already settle.

The final SDK result determines the command status. Cancellation calls
`interrupt()` only for a query started by this connector instance, after
aborting that query's undecided permission requests.

A start runs where its source lists: in the source's configured `cwd`, and a
start naming any other directory fails; a source without one runs the start in
the directory it names, which is then required and made absolute. The native
session ID must be a UUID.

A headless start runs `query()` with `sessionId` set to that caller-chosen ID,
`cwd` set to the directory the start runs in, and `title` set to the start's
title when it names one, so the session carries its title from its first
message. A start for a session the SDK reports information for fails. The driver
reads the session information first, so cancellation during that lookup behaves
as it does for a prompt. The session becomes observable, and its first refresh
runs, once the SDK has emitted its first message. A successful start records the
directory for later prompts. Its `mode` is one the driver advertises; it is
applied to the first turn and kept for later connector-owned prompts, a start
that fails keeps no mode, and a mode the driver does not advertise makes the
start unsupported.

A desktop start instead snapshots the complete SDK inventory, records its
creation-time boundary, and opens `claude://code/new` with the directory and
prompt. It starts no provider prompt or turn in the connector, calls neither
command milestone callback, and returns `affectedSession: null` once the opener
succeeds. The person sends the prompt in the app, which mints a different
session ID. A later inventory pairs that session with the start only when it was
absent from the snapshot, has a finite creation time at or after the boundary,
names the same directory, and opens with the start's prompt. The summary then
carries the caller-chosen ID as `startedAs`. A desktop start takes no `mode`;
the app's own permission setting applies.

Mode and model settings are kept in process memory per session. They apply to
connector-owned prompts. `bypassPermissions` is advertised only when
`allowDangerFullAccess` is true.

A prompt or headless start with `acceptInput` gives `query()` a sequence of user
messages instead of a string, and passes the Claude Code flag
`--replay-user-messages`. The sequence opens with the prompt, and `sendInput()`
appends to it. Claude emits each message again, marked `isReplay`, when it takes
the message up: input that arrives while a tool runs joins the turn in progress,
and input that arrives too late for that runs as a further turn with its own
`result`. The driver ends the sequence, and with it the query, at the first
`result` that follows the replay of every message given. A replay whose UUID is
not one the driver sent is of someone else's message and counts for nothing. A
query that has replayed none of the driver's messages ends at its first
`result`. The command's outcome is that last `result`. `cancel()` ends the
sequence at once, so input Claude has not taken up is dropped. Claude Code
2.1.206 replays each message under the UUID the driver gave it.

`stop()` ends every running query. Each undecided permission request is denied
with `interrupt: true`, input not yet taken up is dropped, and a query that ends
without a `result` gives its command the status `unknown`.

The SDK runs the Claude Code it bundles, not the one installed on the machine. A
profile whose default model that bundled version cannot run fails every query
until the session's `model` option names one it can.

### Codex App Server

The Codex transport uses JSON-RPC 2.0 objects separated by newlines on child
process stdin and stdout. Request IDs are increasing integers. Notifications
have a method and no ID. Server requests have both a method and an ID.

The launch modes are:

| Mode      | Command behavior                                                           |
| --------- | -------------------------------------------------------------------------- |
| `stdio`   | Starts `codex app-server --listen stdio://`                                |
| `managed` | Runs `codex app-server daemon start`, then starts `codex app-server proxy` |
| `proxy`   | Starts `codex app-server proxy` and optionally passes `--sock`             |

An explicit `command` replaces the derived command. `CODEX_HOME` is set from
`codexHome`. Child stderr is drained without copying transcript data to the host
output.

Startup sends `initialize` followed by the `initialized` notification. Inventory
calls `thread/list` for active threads first and archived threads second. Its
internal cursor format is `active:<provider cursor>`, `archived:`, or
`archived:<provider cursor>`. Session reads call `thread/read` with
`includeTurns: true`. The inventory query supplies the normalized `archived`
value when an individual thread object omits it. A thread status with type
`active` maps to `active: true`. The `idle`, `notLoaded`, and `systemError`
statuses map to `active: false`.

Prompts call `thread/resume` and then `turn/start`. The driver waits for the
matching `turn/completed` notification. Cancellation calls `turn/interrupt` only
for a turn started by this connector instance. Rename calls `thread/name/set`.

`sendInput()` calls `turn/steer` with the input and, as `expectedTurnId`, the
turn this connector instance started for the thread. Codex adds the input to
that turn. A steer Codex refuses, as it does once the turn has ended, returns a
failure with code `steer-refused`. A steer Codex never answers, because the app
server exited or stopped first, returns an unknown outcome with code
`steer-outcome-unknown`: Codex may have taken the input.

With `onEvent`, the driver delivers the notifications whose `params.threadId`
names the prompt's thread, from before `thread/resume` until `turn/completed`. A
notification that arrives before `turn/start` answers is held until the answer
names the turn. A notification that names a different turn, as one does that
another client of the same app server started, is not delivered; one that names
no turn is. An `account/rateLimits/updated` notification names no thread and is
delivered to every running command, in its place among that command's other
notifications. Other notifications without a thread ID are not delivered.

The driver resumes threads and does not create them, so a thread's own approval
policy and sandbox decide which actions ask for approval. A thread that has
never run a turn has nothing to resume, and a prompt for it rejects.

The transport retains up to 500 notifications so a completion that arrives
before its waiter is registered can still satisfy that waiter. Process exit
rejects all pending requests and notification waits.

Codex command-execution and file-change approval requests for a thread whose
running prompt has an `onPermissionRequest` callback go to that callback. The
answer is the Codex decision the chosen option names, in the form the request's
`availableDecisions` gave it. A file-change request names only its item, so the
request's `input` takes the changes from the `item/started` notification for
that item. Cancelling the prompt answers its undecided requests `cancel` and
sends `turn/interrupt` only once those answers are written. Approval requests
for any other thread are declined. Any other server request for such a thread
reaches the callback with the request's method as `tool`, its `params` as
`input`, and no options; the decision's `native` is sent as the request's
result, and a decision without `native` refuses the request with a JSON-RPC
error, as does any server request for a thread with no callback. The transport
answers server requests without holding up the messages that follow them. An
answer goes only to the app server process that asked: one decided after that
process has gone is dropped, and a failure to write one to a running process
ends the transport, which rejects all pending requests. When
`allowDangerFullAccess` is true, connector-owned turns set approval policy to
`never` and sandbox policy to `dangerFullAccess`.

### Agent Client Protocol

The ACP transport starts the configured command and uses the ACP SDK's
newline-delimited JSON stream over child stdin and stdout. It initializes with
the current SDK protocol version and identifies itself as
`commonfabric-agents-connector`.

`inventory` is true for an agent that advertises `session/list`, and `read` for
one that advertises `session/load`. An agent that advertises neither still
starts: the driver can create sessions in it and prompt them. Inventory cursors
and summaries pass through the ACP SDK types.

A start calls `session/new` with the start's directory, or the source's `cwd`,
and an empty MCP server list, then runs the start's text as the session's first
prompt. The agent chooses the session ID, so the result names it in
`affectedSession` and, beside the directory and the start's title or `null`, as
`nativeSessionId` in `result`; events carry it, and the session's summary
carries the ID the start named as `startedAs`. `prompt()`, `cancel()`,
`readSession()`, and `sendInput()` accept either ID. A start ID names one
session. A start fails with code `acp-session-exists`, and creates nothing, when
its ID is already a session's start ID or agent ID, or when another start still
creating its session named the same ID. Where a session holds the ID, the
refusal's `result` names that session's agent ID as `nativeSessionId`. The
driver forgets start IDs when it stops, and a start still creating its session
when the driver stops fails with the retryable code `driver-stopped` and keeps
nothing. A `mode` is set with `session/set_mode` before the first prompt. ACP
reports a session's modes only once the session exists, so a mode the new
session does not offer, or one the agent refuses to set, is found after
`session/new`: the start is then unsupported or failed with
`affectedSession: null`, the driver keeps nothing of the session, and it calls
`session/close` when the agent advertises it. An agent without `session/close`
keeps the empty session. Once the first prompt is sent the session stays: a
start whose prompt fails, or ends with an unknown outcome, still names the
session in `affectedSession` and `result`, and the driver keeps and lists it,
because the agent may hold what the prompt did. A start with neither directory,
or on a surface other than `headless`, is unsupported and creates nothing. An
agent that refuses `session/new`, as one does that needs credentials it does not
have, fails the start with code `session-new-failed` and the agent's message and
error code. The driver does not call `authenticate`. ACP has no operation that
sets a title, so a start's title is kept on the summary the driver holds and is
lost when the agent lists the session itself.

A session the driver created stays open in the agent process, so later prompts
for it call neither `resumeSession` nor `loadSession`. An agent need not list a
session it has not yet persisted, so `listSessions()` adds each created session
the agent's inventory omits to the inventory's last page: a complete inventory
names every session the driver holds. The driver keeps the updates of such a
session, preceded for each prompt by a `user_message_chunk` update holding the
prompt text, which is how a replay reports a prompt. The driver forgets these
sessions when it stops.

For an agent without `session/list`, `listSessions()` returns the sessions the
driver created. For an agent without `session/load`, `readSession()` returns the
updates the driver kept of a session it created. For a session such an agent
lists and the driver did not create, it returns the listed summary with no
events and `complete: false`, and it rejects for a session it does not know.

Otherwise session reads call `loadSession`. Session update notifications
received during that call become native events. Their `sessionUpdate` kind,
content, and ID provide the normalized message view. Loads for one native
session are serialized because ACP notifications identify only the session, not
the request that produced them. Loads for different sessions can overlap.

For the same reason a load never overlaps a prompt whose updates the driver
holds: one with `onEvent`, or one of a session the driver created. A
`readSession()` made while such a prompt runs calls no `loadSession`. It returns
the updates the driver holds, those of the running prompt included. A prompt
waits for a load of its session that is already in flight before it is sent.

Prompts for a session the driver did not create open it first. A prompt with
`onEvent` calls `loadSession` when the agent advertises it, which gives the
driver the session's updates to answer reads from while the prompt runs. A
prompt without `onEvent` calls `resumeSession` when the agent advertises it and
`loadSession` otherwise; a read during a resumed prompt loads the session, and
its replay can include the updates the prompt has produced so far. A prompt is
unsupported for an agent that advertises neither. Cancellation is available only
while a connector-owned prompt is active.

With `onEvent`, the driver delivers every session update notification that
arrives for the session while `prompt` is pending. Updates replayed by the
`loadSession` call that prepares a prompt are not delivered.

`sendInput()` is unsupported unless the source sets `acpConcurrentPrompts`. With
it, the driver reports `midTurnInput` and sends the input as a further
`session/prompt` while the first is pending. The updates of both reach the
running command's `onEvent`, and the command resolves when every prompt it sent
has answered, with the last answer's stop reason. An agent that refuses the
further prompt has left the turn in a state the driver cannot name, so the
command's status is then `unknown` with code `prompt-outcome-unknown`. Input
given after the driver has stopped, while the stopped prompt has yet to settle,
returns that same outcome and is not recorded.

`stop()` aborts every undecided permission request and ends the agent process. A
prompt that was running has the status `unknown`.

Session modes and configuration option descriptors are learned from successful
`loadSession` and `resumeSession` responses. A later response replaces the
controls for that session, including removing controls that are absent. A
successful `setSessionConfigOption` response replaces that session's option
descriptors. The published source capabilities contain the sorted union of mode
IDs and an object of option descriptors keyed by option ID. Completed inventory
removes control metadata for sessions that are no longer present.

Mode and configuration commands are checked against the controls for their
target session. Boolean options accept booleans. Select options accept only an
advertised string value, including values nested in option groups. ACP has no
portable rename operation.

A permission request for a session whose running prompt has an
`onPermissionRequest` callback goes to that callback, and the answer selects the
chosen option by its option ID. The answer is `cancelled` when no such prompt is
running, when the prompt is cancelled before the decision, and when the decision
selects no option the agent offered. The connector passes an empty MCP server
list. Child stderr is copied to the connector's error output with an ACP prefix.

#### Antigravity

Google's Antigravity CLI is an ACP agent on stdio, started as `agy acp`. A
source for it is an ACP source that states the one thing ACP cannot advertise:

```jsonc
{
  "id": "antigravity",
  "driver": "acp",
  "enabled": true,
  // The ACP registry entry for Antigravity adds `--process-per-session`, which
  // serves each session from its own worker process.
  "command": ["/absolute/path/to/agy", "acp"],
  "cwd": "/path/to/worktree",
  // A second `session/prompt` during a turn steers that turn.
  "acpConcurrentPrompts": true
}
```

No automated test runs `agy`; the tests use stand-in agents. The following was
observed by running this driver by hand against `agy` 1.5.31, signed in, without
`--process-per-session`:

- The agent advertises `session/list`, `session/load`, resume, close, and fork,
  so the source reports `inventory` and `read`. It lists the sessions created
  over ACP. A load replays the session's prompts, tool results, and replies, and
  replays as one update a message it streamed as several.
- A start in an empty directory creates a session, and the agent names the
  session itself once the first turn ends, so the listed title is the agent's
  and not the start's.
- A start that names a mode the session does not offer is unsupported, and the
  driver closes the session, which the agent then does not list.
- A shell command asks for permission with `Allow` (`allow-once`) and `Deny`
  (`deny-once`), and the command line in the request's title and input. Allowing
  runs the command. Denying does not, and the turn ends with `end_turn`.
- `cancel()` during a turn ends the prompt with the stop reason `cancelled`.
- A `readSession()` during a prompt, by the start's ID or the agent's, returns
  the session with the prompt's updates so far.
- A driver in a new process loads a session an earlier process created and
  prompts it with `onEvent`.
- With `acpConcurrentPrompts`, `sendInput()` during a turn succeeds, the agent
  acts on the input in that turn, and a later read shows both user messages
  before the reply.
- `available_commands_update`, `usage_update`, and `session_info_update` updates
  arrive around a turn and reach `onEvent` with no text preview. `usage_update`
  counts the session's context, not the account's subscription limits, which
  `agy usage --json` reports and ACP does not.
- The agent advertises the authentication methods `oauth-personal`,
  `gemini-api-key`, and `agent-platform`, and uses the credentials `agy` cached.

Antigravity's documentation adds what those runs did not exercise:

- Without cached credentials the agent answers `Authentication required` with
  code `-32000`, and a start then fails with `session-new-failed`.
- The agent does not list the sessions of the Antigravity app. Resuming replays
  no history.
- Its sessions offer the modes `default`, `accept-edits`, `auto`, and `plan`,
  and the configuration options `model`, `thought_level`, and `mode`.

## Fabric protocol

### Top-level cell causes

All top-level causes include the destination `spaceDid` and `ownerDid`. The
remaining fields are fixed:

| Cell                   | Cause field                                                |
| ---------------------- | ---------------------------------------------------------- |
| Recent session index   | `agentConnector: "recent-session-index"`                   |
| Complete session index | `agentConnector: "all-session-index"`                      |
| Health                 | `agentConnector: "health"`                                 |
| Commands               | `agentConnector: "commands"`                               |
| Producer commands      | `agentConnector: "commands"` and `producer: <producer ID>` |
| Receipt index          | `agentConnector: "receipts"`                               |

Session, chunk, and individual receipt causes add their durable identities:

```json
{
  "spaceDid": "did:key:...",
  "ownerDid": "did:key:...",
  "agentConnector": "session-version",
  "sourceId": "codex",
  "nativeSessionId": "session-id",
  "driver": "codex-app-server",
  "contentHash": "sha256:..."
}
```

Manifest causes include the producing `driver` and the complete persisted
manifest hash as `contentHash`. Chunk causes use
`agentConnector: "session-chunk"` and add `part` and `contentHash`. Receipt
causes use `agentConnector: "command-receipt"` and add `commandId`. Readers
continue to accept the earlier unversioned manifest cause while stored indexes
migrate.

### Schema names

`AGENT_CONNECTOR_SCHEMAS` exports every format discriminator:

| Value              | Schema                                          |
| ------------------ | ----------------------------------------------- |
| Session manifest   | `commonfabric.agent-connector.session`          |
| Event chunk        | `commonfabric.agent-connector.session-chunk`    |
| Session index      | `commonfabric.agent-connector.session-index`    |
| Health             | `commonfabric.agent-connector.health`           |
| Command            | `commonfabric.agent-connector.command`          |
| Individual receipt | `commonfabric.agent-connector.command-receipt`  |
| Receipt index      | `commonfabric.agent-connector.command-receipts` |
| Local ledger       | `commonfabric.agent-connector.command-ledger`   |

Schema names remain stable. Future readers must remain compatible with stored
values and cell identities. New fields must be optional because older writers
omit fields they do not know. Readers permit additional fields while continuing
to validate the fields they use.

### Session key

`sessionKey(sourceId, nativeSessionId)` trims both values, lowercases the source
ID, rejects ASCII control characters, percent-encodes each identity, and joins
them with one slash. The native session ID remains case-sensitive.

For example, source `Codex:Work` and session `abc/123` produce
`codex%3Awork/abc%2F123`.

### Event chunks

The default target is 512 KiB of JSON per chunk. Each provider event is
serialized once for byte measurement. Array brackets and separators are counted
exactly. Provider events remain whole. One event larger than the target occupies
one oversized chunk. An empty snapshot produces part zero containing an empty
event array. Byte lengths describe the captured events that publication writes.

A chunk value has this form:

```json
{
  "schema": "commonfabric.agent-connector.session-chunk",
  "ownerDid": "did:key:...",
  "key": "codex/session-id",
  "part": 0,
  "contentHash": "sha256:...",
  "events": []
}
```

The manifest stores a descriptor for each chunk. A descriptor contains the part,
live Fabric cell link, content hash, encoded byte length, and event count.

The chunk root cause includes its content hash. The scope for every array child
inside the chunk includes the part and content hash. Once a chunk graph has been
written, a later snapshot with different content writes different cells.
Publication writes these immutable chunk graphs before it replaces the session
manifest. An interrupted publication can leave unreferenced new chunks, but it
does not change the chunk graph reachable from the retained manifest.

### Session manifest

A session manifest contains:

- `key`, `sourceId`, `driver`, and `nativeSessionId`
- `metadata`, which repeats the provider-native summary object
- `summary`, which contains normalized summary fields
- `normalized.messages`, which contains the complete normalized message list
- `chunks`, which contains chunk descriptors rather than inline native events
- `snapshotHash`, optional provider `revision`, observation time, and
  completeness

`driver` records the provider boundary that produced this snapshot. The target
rewrites the manifest when a source ID is reconfigured to use another driver,
even when the provider content hash is unchanged.

The manifest is authoritative for the provider that produced its snapshot. The
index row repeats `driver` for listing. Its link names a manifest version whose
cause includes the hash of the complete manifest graph. Publication can
therefore write and release each manifest before the final index commit. If
publication stops, the retained index still points to its matching immutable
manifest. New chunks and manifests that were not indexed remain unreachable.

### Session indexes

Both indexes use the session-index schema. `bucket` distinguishes `recent` from
`all`. The recent index contains non-deleted sessions updated within the last
seven days. The complete index contains every non-deleted session and retained
deleted entries. Archived and provider-inactive sessions remain published until
the connector marks their synchronization status as `deleted`.

Each index records generation time, monotonically increasing generation,
non-deleted session count, older session count, source status rows, and session
entries. A session entry includes the producing `driver`, normalized metadata,
nullable `archived` and `active` lifecycle fields, provider capabilities, up to
12 recent normalized message previews, a live manifest cell link, snapshot
content hash, complete manifest hash, and synchronization status. The lifecycle
fields describe provider state. Synchronization status describes the connector's
published copy.

Each index also contains one shallow `checkouts` row per non-deleted worktree.
The row records its root, current branch, current commit, selected repository
remote, every fetch or push remote, and observation time. Consumers can join
repository data to local checkouts without loading session manifests or
deduplicating sessions.

The host can also provide checkout directories discovered below configured
filesystem roots. Those observations are included even when no retained agent
session names the checkout. A failed discovery prevents index publication, so a
partial filesystem scan cannot delete checkout rows. Candidates with stale or
invalid `.git` markers are omitted from the completed scan.

A publication that omits checkout directories preserves the prior checkout rows.
This lets a post-command session refresh update one session without deleting
discovery-only inventory. A complete filesystem scan supplies the directory
array, including an empty array, and replaces the discovery portion of the
inventory.

The manifest and chunk fields are stored as `FabricLink`s rather than copied
objects. A consumer whose schema declares those fields as `Cell` values can read
one session graph without hydrating every session represented by the index. The
target validates the fields it reads and permits additional fields so compatible
protocol additions do not require a new format.

TODO(@ianh): Add a shallow session directory containing each row link and its
sortable title, update-time, and worktree keys. The current stable-cell layout
lets a consumer page without loading every row, but global sorting requires
reading every linked row cell.

Synchronization status is `complete`, `partial`, `stale`, or `deleted`. Deleted
entries retain `deletedAt`.

### Stable array cells

Every array element inside a published graph is represented by a child cell. The
child cause is independent of the element's array position:

```json
{
  "agentConnector": "array-element",
  "scope": {
    "spaceDid": "did:key:...",
    "ownerDid": "did:key:...",
    "agentConnector": "session-index-array-elements"
  },
  "path": ["sessions"],
  "identity": { "field": "key", "value": "codex/session-id" }
}
```

The publisher assigns one base scope to each stored value:

| Stored value                | Base `agentConnector` scope            | Additional scope identity                            |
| --------------------------- | -------------------------------------- | ---------------------------------------------------- |
| Session event chunk         | `session-events-array-elements`        | `sourceId`, `nativeSessionId`, `part`, `contentHash` |
| Session manifest            | `session-array-elements`               | `sourceId`, `nativeSessionId`, `manifestHash`        |
| Recent and complete indexes | `session-index-array-elements`         | None                                                 |
| Health                      | `health-array-elements`                | None                                                 |
| Individual command receipt  | `command-receipt-array-elements`       | `commandId`                                          |
| Receipt index               | `command-receipt-index-array-elements` | None                                                 |

Every base scope also contains the destination `spaceDid` and `ownerDid`. These
fields and the additional identity participate in the child cell ID.

A schema-aware Fabric consumer must declare every array item as
`Cell<T> | undefined`, not as inline `T`. The `undefined` branch represents a
linked child that has not loaded yet. This applies to the index `sources` and
`sessions`, health `sources` and `activity`, receipt-index `receipts`, session
`chunks` and normalized messages, chunk `events`, and arrays nested inside
provider JSON. The pattern runtime presents a loaded item as its live `T` value
while retaining the cell back-pointer, so pattern code reads the item's fields
directly and can forward the value to an input declared as `Cell<T>`. Connector
code outside a pattern can use `readStableCellGraphValue()` when it needs a
detached, fully hydrated value instead.

Nested arrays use their containing array element's complete cause as `scope`.
Their `path` restarts inside that element. For example, the `recentMessages`
array in a session index row is scoped by the cause of that session row and uses
`path: ["recentMessages"]`. This recursive rule prevents equal nested IDs in two
different sessions from resolving to the same child cell.

Identity fields are considered in this order: `key`, `id`, `uuid`, `commandId`,
`messageId`, `toolCallId`, and `toolUseId`. A pair of `sourceId` and
`nativeSessionId` is next. Secondary fields are `nativeSessionId`, `sessionId`,
`part`, and `contentHash`. Values without one of those identities use a
canonical content hash. The planner analyzes the captured value tree once. Each
array or object node hashes its immediate child hashes, so nested provider data
does not require repeated planning.

Colliding identities add `collisionHash`. Exact duplicate values add a
zero-based `duplicate` number after the first occurrence.

### Canonical hashes

Connector hashes use SHA-256 and the `sha256:` prefix. The hash input describes
the graph produced by the stable-array planner. It includes the converted root
value and every deterministic child cell's cause and converted value. Each root
or child value gets its own cell-to-link and JS-to-Fabric conversion. These are
the same conversion boundaries used when the graph is written.

`stableFabricValue()` performs this conversion for both hashing and graph
writes. It replaces connector-owned cells with complete `FabricLink`s. It then
captures native plain data as immutable `FabricValue`s. Native `toJSON()`
methods and property getters run during this capture. Later hashing and writing
use the captured result, so a mutable JS object cannot change between those
steps. Shared JavaScript references retain their `FabricValue` semantics and do
not become path-only links. Circular values and arrays with enumerable named
properties are rejected at this boundary because they have no supported Fabric
representation. Supported Fabric protocol instances are captured as private
immutable values. Links and errors are rebuilt around captured state. Unknown
and problematic tagged values receive the same treatment because their general
deep-clone methods are not yet implemented. This includes links returned by
connector-owned cells in the modern cell representation. Mutating an original
instance, nested state, link, or link payload cannot change a planned hash or
graph. Captured `FabricLink`s are atomic planner values. Arrays inside a link
payload, including a cell subpath, are not split into child cells.

The `FabricValue` hash distinguishes undefined values, sparse array holes,
special numbers, bigints, bytes, dates, errors, and other accepted
`FabricValue`s. Object key order does not affect the hash. Array order is
preserved.

### Graph commits and hydration

`pushStableCellGraph()` accepts `StableCellGraphEntry` values. Each entry names
one root cell and provides a synchronous `value(materializeCell)` callback. The
callback builds the root object. It calls `materializeCell(cause, value)` for
each deterministic child and places the returned cell in that object.

The materializer writes each child through the graph's runtime edit transaction
and returns the child cell. The parent conversion replaces that cell with its
`FabricLink`. Nested children are written before the child that links to them.

Existing object values use the same field-write approach as Loom's stable graph
helper. Each property is written at its own path under the cell's `value` field.
Keys present in the transaction's prior value but absent from the new value are
deleted. This preserves other fields in the stored cell document. New objects,
values replacing a different value type, and non-object child values are written
as complete cell values. Root values are plain objects.

`AgentFabricTarget` serializes its mutations within one process. Observation
ordering also prevents a provider snapshot read earlier from overwriting a
session refresh that finished sooner. The repository's command-line host takes a
target process lock. Hosts on different machines need equivalent single-instance
coordination for each API, space, and owner.

`pushStableCellGraph()` reports transaction commit errors and does not retry.
The callback must finish synchronously and return a plain record. Causes and
values must be accepted by the Common Fabric cell and value converters.

Session graph publication commits one content-addressed chunk at a time and one
manifest at a time. Index cells are committed after session graphs. Because
changed chunks and manifests use new root and child cells, publishing them
cannot mutate the graph reachable from the prior indexes.

`AgentFabricTarget.open()` and `connect()` accept an optional graph-session
factory. The command-line host supplies a separate reusable runtime through this
factory and closes its storage session after each provider session. Closing the
storage session releases every chunk document cached during that publication.
The next provider session reopens the storage connection on demand. A graph
session must use the same space and owner as the target.

`readStableCellGraphValue()` synchronizes a root cell and recursively hydrates
`FabricLink`s. It caches repeated links within one read and synchronizes at most
50 array children concurrently.

Its optional fourth argument accepts `preserveLinkFields`. A link stored under a
named object field in that set remains a link instead of being hydrated. The
Fabric target preserves `manifest` while it merges prior session indexes, so a
normal publication does not read every transcript. The cache key includes the
preserved-field set, so callers can safely reuse a cache across different read
policies.

`subscribeStableActions()` treats a non-array cell value as an empty action
list. `readStableActions()` has the same convention for polling and fully
hydrates linked action values.

## Command and receipt formats

### Command

The command cell is an array of command objects. `CommandWorker` also accepts a
JSON string containing one command object.

```ts
interface AgentSessionCommand {
  schema: "commonfabric.agent-connector.command";
  ownerDid: string;
  id: string;
  createdAt: string;
  sourceId: string;
  nativeSessionId: string;
  type:
    | "prompt"
    | "start"
    | "cancel"
    | "rename"
    | "set-mode"
    | "set-config-option";
  payload: Record<string, unknown>;
  force?: boolean;
  requestedBy?: string;
}
```

Command IDs are limited to 256 characters. Source IDs are limited to 256. Native
session IDs are limited to 1,024. The worker requires non-empty strings but does
not interpret `createdAt` as a date.

Payloads are:

| Type                | Payload                                                                                                                                                |
| ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `prompt`            | `text` string, at most 128 KiB                                                                                                                         |
| `start`             | `text` string, at most 128 KiB; optional `cwd` string; optional `title` string, at most 512 characters; optional `mode` string, at most 128 characters |
| `cancel`            | Empty object                                                                                                                                           |
| `rename`            | `title` string, at most 512 characters                                                                                                                 |
| `set-mode`          | `mode` string, at most 128 characters                                                                                                                  |
| `set-config-option` | `key` string, at most 256 characters, and arbitrary `value`                                                                                            |

A `start` names a session that does not exist yet: the sender mints its native
session ID, and the receipt's `result` names the session the start created, as
`nativeSessionId`, beside the directory the session runs in. That is the ID the
sender minted, except where the agent chooses its own, as an ACP agent does; the
session's summary then carries the minted ID as `startedAs`. Cancellation
admitted after a start is gated the way it is after a prompt, and the session is
refreshed after the start whether it succeeded or failed, as after a prompt, so
a start that emitted output before failing is not left at its first event.

`force` is passed only to `prompt()` and `startSession()`. Bundled drivers
currently do not change their behavior based on it. `requestedBy` is retained on
the parsed command but is not copied to receipts.

The worker rejects a command whose `ownerDid` differs from its configured owner.
Invalid values are logged and skipped. A command already present in the ledger
or already scheduled in the process, under its queue-qualified identity, is
skipped.

Before command processing starts, the host binds the compiled debug handler to
the deterministic owner-scoped command cell. Binding rejects another cell and
rejects a populated queue that does not already carry the configured owner's
confidentiality and integrity labels. The debug pattern receives that protected
cell as an input; the host never selects a queue from pattern output.

A queue's write policy names exactly one verified handler, so a second pattern
that sends commands gets a queue of its own: the host binds a producer queue
under the producer's own cause with that pattern's declared handler as its
writer, and the worker reads every bound queue, learning each command's queue
from the subscription. A command's identity is its ID qualified by the queue it
arrived on, so an ID repeated on another queue names another command with a
receipt of its own, and a receipt records its `producer`. Within one queue an ID
names one command: a repeat is the same command delivered again and does not run
twice, so a producer mints IDs it never reuses. Queues are bound before commands
are subscribed; binding one while a subscription is live is an error.

### Receipt

An `AgentSessionCommandReceipt` records command identity, the producer whose
queue delivered the command (absent for the owner's queue), session identity,
status, claim and completion times, optional provider operation ID, optional
error, and optional provider result.

Command, source, and native session identities must already be in their
canonical form. Claim and completion times, when present, use the exact UTC ISO
format produced by `Date.toISOString()`. Status is one of `pending`,
`in-flight`, `succeeded`, `failed`, `unsupported`, `needs-confirmation`, or
`unknown`. An optional error contains non-empty `code` and `message` strings and
a Boolean `retryable` value. An optional result is an object.

The worker writes an `in-flight` receipt before the provider call. It then
writes one terminal receipt. A failed in-flight receipt publication prevents the
provider call and produces a failed receipt with code `claim-publish-failed`.
For a prompt, the worker passes a session-refresh callback to the driver. A
driver can call it after the session can safely report connector-owned activity.
The driver awaits that callback while the activity remains observable. The
worker refreshes the session again after every terminal outcome, which clears
the connector-owned activity after success or failure. Each ledger write marks
that receipt as awaiting publication. The worker removes that marker only after
every target accepts the value. It then invokes the optional receipt callback as
an observer. Startup republishes markers left by a failed publication or process
exit.

Each command has a deterministic individual receipt cell. The top-level receipt
index stores summary rows and links to those cells. It retains the 200 most
recently appended command IDs. Republishing one command replaces its existing
summary row before appending the new state.

The receipt index contains the current receipt-index schema, an ISO `updatedAt`
timestamp, and a `receipts` array. Each summary row repeats the canonical
command, source, and native session identities, receipt status, ISO update time,
and optional structured error. Its `receipt` field is the complete `id`,
`space`, and `path` link for that command's deterministic receipt cell.
Duplicate command IDs and malformed current-schema indexes are errors. The index
may contain at most 200 rows. Publication does not carry invalid rows into a
rewritten index.

## Local command ledger

`CommandLedger.open(path)` reads a UTF-8 JSON file with this shape:

```json
{
  "schema": "commonfabric.agent-connector.command-ledger",
  "generation": 12,
  "receipts": {
    "command-id": {
      "schema": "commonfabric.agent-connector.command-receipt",
      "commandId": "command-id",
      "sourceId": "codex",
      "nativeSessionId": "session-id",
      "status": "succeeded"
    }
  },
  "pendingPublicationCommandIds": []
}
```

A missing file opens as an empty ledger. A present file must contain valid JSON
with the current schema, a non-negative safe-integer `generation`, a `receipts`
object, and a `pendingPublicationCommandIds` string array. Invalid or older
formats are rejected. Receipt map keys must equal their receipt `commandId`
values. Every receipt schema, identity, status, optional error, and optional
result is validated. Pending command IDs must be unique and must refer to stored
receipts.

The optional receipt `result` is stored as an `fvj1:` Fabric JSON string inside
the outer ledger JSON file. The ledger decodes that string before returning a
receipt. This preserves `undefined`, big integers, special numbers, links, and
other `FabricValue`s across process restarts.

Writes are serialized. Receipts are sorted by command ID. Every committed write
increments `generation`. On Unix systems, the ledger writes an indented
temporary file in the same directory and atomically renames it over the
configured path. It synchronizes the temporary file before the rename and the
parent directory afterward.

Windows alternates generations between the configured path and a `.previous`
file. It writes and synchronizes the inactive slot before making it current in
memory, so it never truncates the newest valid generation. Startup validates
both slots and selects the valid value with the highest generation. An invalid
slot left by an interrupted write is ignored when the other slot is valid. Two
valid slots with the same generation must contain the same state. The initial
empty generation is committed before `open()` returns. When only one valid slot
exists, `open()` repairs the inactive slot before returning. Every later
mutation therefore overwrites an existing inactive file while retaining the
newest valid file.

The ledger creates its directory with mode `0700` and its files with mode
`0600`. On systems with Unix permissions, it rejects the final directory or
either ledger slot when it is a symbolic link, belongs to another user, or
permits group or other-user access.

The ledger takes the operating system, which selects the Unix or Windows layout,
and the user that must own the directory and files from the running process
(`Deno.build.os` and `Deno.uid()`). A test states them through
`CommandLedger.accessForTestingOnly.open(path, system)`, so it can exercise
either layout and the ownership check on any machine; nothing else can open a
ledger as if on another system.

`pendingPublicationCount()` reports the current outbox size. It does not expose
receipt contents. A host uses this value when deciding whether health can return
to ready.

`put()` stores a receipt and marks it pending. `markPublished()` clears that
marker. `get()` and recovery results return clones. Callers cannot mutate the
ledger's in-memory values without calling `put()`.

## Git metadata boundary

`GitContextResolver` uses the session working directory as input. It runs:

1. `git -C <cwd> rev-parse --show-toplevel`
2. `git -C <root> branch --show-current`
3. `git -C <root> remote get-url upstream`
4. `git -C <root> remote get-url origin` when upstream is absent
5. `git -C <root> rev-parse HEAD`
6. `git -C <root> remote -v`

`beginObservation()` creates a lookup scope for one publication. It deduplicates
equal working directories and equal repository roots within that scope. A new
publication creates a new scope and reruns the commands, so branch and remote
changes appear in later publications. Failed lookups are also scoped to one
observation, which allows a directory that becomes a repository later to acquire
metadata. Direct `resolve()` and `enrich()` calls each create a fresh
observation.

A missing working directory, a non-repository directory, or a failed Git process
produces null metadata rather than a failed session publication.

The connector removes credentials, query strings, and fragments from standard
URL remotes before publication. It preserves SCP-style SSH remotes and otherwise
keeps Git's spelling. It omits local paths, remote-helper commands, and other
opaque remote forms. It deduplicates the fetch and push forms of an equal URL
under each remote name. It does not inspect repository contents.
