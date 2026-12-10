#!/usr/bin/env -S deno run -A

/**
 * The console surface: type a task, watch the harness work, open what it
 * built. One HTTP server holding one in-process
 * `HarnessInteractiveChatService`, one static page reading its events over
 * Server-Sent Events, and nothing else.
 *
 *   deno task --cwd runtime/cf-harness console
 *   open http://127.0.0.1:8100
 *
 * The server binds 127.0.0.1 and asks two things of a request: that it names
 * this server's own host, and, for an `/api/` route, that no browser marks it
 * as a navigation or as another site's request. A hostile name that resolves
 * to 127.0.0.1 would otherwise make these routes same-origin to a browser, and
 * that name is visible on the wire; a page an agent opened would otherwise
 * read a route by loading it. Nothing else is asked, and no client carries a
 * credential — a caller that reaches this socket is a caller the network
 * admitted. So the network is the boundary: run this where reaching it already
 * means being trusted, which on a shared host means a tailnet with an access
 * policy, and not behind a public address. A browser host's routes also take
 * the per-turn token their turn was given.
 *
 * What a task runs under is not decided here. This server resolves flags, the
 * environment and the request body into a `HarnessSessionConfig` — the same
 * description the batch CLI resolves argv into — and `src/session-assembly.ts`
 * turns that into the run. Where this surface takes a capability the CLI also
 * takes, it takes it by the CLI's name, and the tools a session offers are
 * derived from what it can back rather than listed by this file.
 *
 * The sandbox runtime is selected as the interactive entrypoints select it,
 * through the derivation every entrypoint shares. What names a runtime is the
 * environment alone, by the variables the CLI reads
 * (`CF_HARNESS_SANDBOX_RUNTIME` and its companions); the CLI's three
 * selection flags are refused rather than ignored, because `console:launch`
 * reads the same environment to describe the sandbox, and a flag it cannot
 * see would leave the launch and the server describing two different
 * sandboxes. Where the environment names none, a console takes its
 * platform's default, the native runtime on macOS (Apple silicon alone: any
 * other Mac is refused) and Linux, and is refused on every other platform.
 * On Linux a network that forwards host ports or names `bridge` needs
 * `pasta` and `setpriv` (and for root `unshare`), which any other network
 * does not, and a console that is not root needs unprivileged user
 * namespaces whatever the network
 * (`user.max_user_namespaces`, `kernel.unprivileged_userns_clone`,
 * `kernel.apparmor_restrict_unprivileged_userns`; a refusal names the
 * `sysctl -w`). All of that holds unless `host.sandboxRuntimeNamedBy` says
 * its caller must name one, as `console:launch` says for a console it
 * launches for a Loom instance, which is then refused on every platform
 * instead.
 *
 * The one piece of configuration this surface insists on is the fabric
 * session: `assign_slug` composes a piece's URL from its space, and finishing
 * with a link rather than a transcript is what this surface is for.
 */

import { readLoomAuthoringConfig } from "../src/loom-authoring.ts";
import { parseArgs } from "@std/cli/parse-args";
import type { PatternIndexClient } from "@commonfabric/pattern-index/client";
import {
  feedbackEventType,
  recordPatternFeedback,
} from "@commonfabric/pattern-index/feedback";
import {
  patternIndexFailure,
  patternIndexSearchRequest,
} from "@commonfabric/pattern-index/front";
import { legacySpaceDid } from "@commonfabric/identity";
import { type DID, isDID } from "@commonfabric/identity/did";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  dirname,
  extname,
  fromFileUrl,
  join,
  resolve,
  toFileUrl,
} from "@std/path";

const moduleDir = dirname(fromFileUrl(import.meta.url));
import {
  defaultHarnessCredentialStorePath,
  FileHarnessCredentialStore,
} from "../src/auth/credential-store.ts";
import {
  OpenAICodexAuthService,
  OpenAICodexCredentialResolver,
} from "../src/auth/openai-codex.ts";
import type { HarnessCredentialStatus } from "../src/auth/types.ts";
import {
  defaultHarnessProviderSettingsPath,
  FileHarnessProviderSettingsStore,
  resolveHarnessModelProviderPreference,
} from "../src/auth/provider-settings.ts";
import { harnessFabricSessionPostureBanner } from "../src/cfc-posture.ts";
import { parseHarnessForeignSpaces } from "../src/foreign-spaces.ts";
import {
  DEFAULT_HARNESS_MODEL,
  type HarnessFabricCfcEnforcementMode,
  type HarnessFabricCfcFlowLabelsMode,
  type HarnessFabricSessionConfig,
  type HarnessModelProviderId,
  resolveCfcEnforcementMode,
} from "../src/config.ts";
import type { CfcPosture } from "@commonfabric/runner";
import {
  isObjectNotArray,
  isObjectOrArray,
} from "@commonfabric/js-values/types";
import type {
  HarnessChatError,
  HarnessChatEventEnvelope,
  HarnessChatPolicy,
  HarnessChatResponse,
} from "../src/contracts/interactive-chat.ts";
import { HARNESS_CREDENTIAL_OWNER_REF_TYPE } from "../src/contracts/run-manifest.ts";
import { createCliPromptSlotBinding } from "../src/contracts/prompt-slot.ts";
import {
  checkHarnessClientProtocol,
  HARNESS_SUPPORTED_CLIENT_FEATURES,
  type HarnessClientFeature,
  harnessClientProtocolEcho,
  readHarnessClientProtocolDeclaration,
} from "../src/contracts/client-command.ts";
import type { HarnessInputCellSpec } from "../src/contracts/input-cells.ts";
import type { HarnessConnectorGrantSpec } from "../src/contracts/well-known-grants.ts";
import {
  connectorGrantLabel,
  connectorGrantName,
} from "../src/well-known-grants.ts";
import {
  DEFAULT_SUBAGENT_PROFILE,
  PATTERN_AUTHOR_SUBAGENT_PROFILE,
} from "../src/contracts/subagent.ts";
import {
  type HarnessTaskOutcome,
  readHarnessTaskOutcome,
} from "../src/contracts/task-outcome.ts";
import { parseHostMountSpecs } from "../src/host-mounts.ts";
import {
  argvHolds,
  flagUsageLines,
  HELP_SPELLINGS,
  isNameable,
  recordUndeclaredFlags,
  refuseFlagsWithoutValue,
  refuseUndeclaredFlags,
} from "../src/cli-flags.ts";
import {
  type CfHarnessSignalListeners,
  registerCfHarnessSignalHandler,
  signalExitCode,
} from "../src/cli.ts";
import { HarnessControlError } from "../src/control-errors.ts";
import {
  checkInputCellSpec,
  parseInputCellArgument,
} from "../src/input-cells.ts";
import type { HarnessPatternRefSpec } from "../src/contracts/pattern-refs.ts";
import {
  checkPatternRefSpec,
  MAX_HARNESS_PATTERN_REFS,
} from "../src/pattern-refs.ts";
import {
  harnessSessionChatPolicy,
  type HarnessSessionConfig,
  harnessSessionEngineOptions,
} from "../src/session-assembly.ts";
import { resolveHarnessSkillsRoot } from "../src/skills/root.ts";
import {
  createHarnessInteractiveChatService,
  type CreateHarnessInteractiveChatServiceOptions,
  type HarnessInteractiveChatEventListener,
  type HarnessInteractiveChatService,
} from "../src/interactive-chat-service.ts";
import { OpenAICodexResponsesClient } from "../src/model/openai-codex-responses.ts";
import {
  createHarnessPatternIndexClientFactory,
  type HarnessPatternIndexClientFactory,
} from "../src/pattern-index/factory.ts";
import {
  assertRunscCfcPolicyForMode,
  resolveRunscSandboxConfig,
  type RunscSandboxConfig,
} from "../src/sandbox/runsc.ts";
import type { CfcEnforcementMode } from "@commonfabric/runner/cfc";
import {
  describeSandboxRuntimeChoice,
  resolveSandboxRuntimeSelection,
  RUNSC_CFC_POLICY_ENV,
  SANDBOX_ROOTFS_ENV,
  SANDBOX_RUNTIME_ENV,
  type SandboxPlatform,
  type SandboxProcess,
  sandboxProcessOf,
  sandboxRuntimeChoiceReason,
  unnamedRuntimeMountNote,
} from "../src/sandbox/runtime-selection.ts";
import type { CreateHarnessPromptLoopOptions } from "../src/prompt-loop.ts";
import type { HarnessChatSessionStore } from "../src/session-store.ts";
import { ConsoleBrowserHost } from "./browser-host.ts";
import { parseConnectorGrants } from "./connector-grants.ts";
import {
  ConsoleHealth,
  type ConsoleHealthProbe,
  type ConsoleHealthRow,
  consoleHealthUrl,
  type ConsoleObservedLaunchHealth,
  type ConsoleResolvedValue,
} from "./health.ts";
import {
  consoleCodexAuthHealthProbe,
  consolePatternIndexHealthProbes,
  consoleRunscHealthProbe,
  consoleVmHealthProbe,
  consoleVmStore,
} from "./health-probes.ts";
import { type ConsolePolicyReport, consolePolicyReport } from "./policy.ts";
import { liveCanonicalRedirect } from "./src/mount.ts";
import {
  type ConsoleRunRoots,
  findConsoleRunRoot,
  listAllConsoleRuns,
  readConsoleRun,
  readConsoleRunArtifact,
  readConsoleRunFlow,
  readConsoleToolOutput,
} from "./run-store.ts";
import {
  type ConsoleSessionListing,
  summarizeConsoleSessions,
} from "./sessions.ts";
import {
  chatEventFrame,
  envelopesAfter,
  isUndelivered,
  parseAfterSequence,
  pingFrame,
} from "./sse.ts";
import {
  type ConsoleDisplayFit,
  ownerConsoleDisplay,
  publicConsoleDisplay,
} from "./display-ceiling.ts";
import { loadHarnessIdentity } from "../src/identity-key.ts";
import {
  type ConsoleTurnCompletedEvent,
  type ConsoleTurnResult,
  readConsoleTurnResult,
} from "./turn-result.ts";

/** Loopback only. See the module comment on what does and does not protect. */
const HOSTNAME = "127.0.0.1";

/**
 * The host names a request may address this server by: its own loopback
 * addresses at its own port, and the bare forms when the port is the one a
 * browser leaves out. Any other `Host` is a name that resolved here without
 * being this server, which is what a DNS rebinding attack looks like on the
 * wire.
 */
const allowedHosts = (port: number): readonly string[] => [
  `127.0.0.1:${port}`,
  `localhost:${port}`,
  ...(port === 80 ? ["127.0.0.1", "localhost"] : []),
];

/**
 * The paths served from the built page rather than from an API route: the page
 * itself, and the two directories felt emits into.
 */
const ASSET_PATH = /^\/(scripts\/|styles\/|build-manifest\.json$|$)/;

/**
 * The live pane's address, which names the session it shows. It is served the
 * same built page whatever session it names — the page reads the session out
 * of its own address — and it is one of the paths served from the build.
 */
const LIVE_PATH = /^\/live\/[^/]+\/?$/;

/**
 * What the page is allowed to load and where it may send what it holds.
 * Everything it needs comes from this origin, so `'self'` covers its script,
 * its stylesheet, its fetches and its event stream; `style-src` allows inline
 * as well because the run tree indents a row with a `style` attribute. The
 * page renders text a run produced — a model's words, a tool's output, a
 * pattern's source — and this is what keeps markup that reached it that way
 * from loading a script or sending a run's artifacts anywhere else.
 */
const CONTENT_SECURITY_POLICY = [
  "default-src 'self'",
  "style-src 'self' 'unsafe-inline'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
].join("; ");

const CONTENT_TYPES: Readonly<Record<string, string>> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".map": "application/json; charset=utf-8",
};

const contentType = (extension: string): string =>
  CONTENT_TYPES[extension] ?? "application/octet-stream";

const DEFAULT_PORT = 8100;
const DEFAULT_FABRIC_API_URL = "http://localhost:8000";

/**
 * The CFC posture a console session runs its fabric session under. This
 * surface exists to show CFC working, so the named bundle is on by default
 * rather than opted into: `max-enforcement` spreads
 * `MAX_ENFORCEMENT_CFC_OPTIONS` over the runtime `run_pattern` deploys into —
 * flow labels `persist`, write floor, policy evaluation, declared monotonicity
 * and label-metadata protection at `enforce`, trigger-read gating on, the
 * standard prompt-caveat policy, and public-only ceilings on the network-fetch
 * sinks. `--fabric-cfc-posture none` turns it off for a run that wants the
 * first-party default instead.
 *
 * The bundle names no enforcement mode, so the session keeps the core's
 * `enforce-strict` pin. Lowering to `enforce-explicit` is a deliberate
 * per-session move, so it has its own flag and no default here.
 */
const DEFAULT_FABRIC_CFC_POSTURE: CfcPosture = "max-enforcement";

/** How often the stream publishes a liveness tick, in milliseconds. */
export const PING_INTERVAL_MS = 15_000;

/**
 * The owner every credential this server reads is filed under. `local` is the
 * key the single-user local host writes, so a harness connected once through
 * `cf-harness config`/Loom Settings is connected here too.
 */
const CONSOLE_CREDENTIAL_OWNER = {
  type: HARNESS_CREDENTIAL_OWNER_REF_TYPE,
  version: 1,
  ownerKey: "local",
} as const;

/**
 * The index functions the Index view may reach through the proxy. Every one of
 * them reads: this surface inspects what the index holds and never writes to
 * it, so a caller that asked for `publishPattern` or `recordEvent` is refused
 * by name rather than by the index. `getPattern` is called without
 * `includeSource`, which is why a pattern's source cannot arrive at the page
 * whatever the page sends.
 *
 * Index writes have dedicated routes: `/api/index/feedback` composes a vote,
 * and `/api/index/retract` submits an owner retraction. Each composes its own
 * request under the console's signer; neither widens this read allowlist.
 */
const INDEX_FUNCTIONS = [
  "searchPatterns",
  "listPatterns",
  "getPattern",
] as const;

type IndexFunction = typeof INDEX_FUNCTIONS[number];

/** What a server with no pattern index tells a caller who wanted one. */
const NO_PATTERN_INDEX =
  "this server was started without a pattern index; restart it with --pattern-index-url or CF_HARNESS_PATTERN_INDEX_URL";

const isIndexFunction = (value: unknown): value is IndexFunction =>
  typeof value === "string" &&
  (INDEX_FUNCTIONS as readonly string[]).includes(value);

/**
 * Dispatches one allowlisted read at the typed client. The request is rebuilt
 * field by field rather than forwarded, so what reaches the index is what this
 * server composed — a page cannot smuggle `includeSource`, or any other field,
 * past the allowlist by putting it in the body.
 */
const callPatternIndex = (
  client: PatternIndexClient,
  fn: IndexFunction,
  body: Readonly<Record<string, unknown>>,
): Promise<unknown> => {
  switch (fn) {
    case "searchPatterns":
      return client.searchPatterns(patternIndexSearchRequest(body));
    case "listPatterns":
      return client.listPatterns();
    case "getPattern":
      return client.getPattern({ patternId: body.patternId as string });
  }
};

/**
 * The input cells a `/api/task` body attaches to the turn it starts, each a
 * `{ name, ref }` pair. The name is what the model is told, the reference is
 * the cell it stands for, and neither the value nor the address ever reaches
 * the page — the run mints a token for the reference and the model works
 * through that.
 *
 * The grammar is the flag's, checked by the flag's own parser, so a spelling
 * the CLI refuses is refused here too. A body that names no cells yields
 * none, which is the ordinary task.
 *
 * A reference may also be a piece's NAME — `pattern:<space>/<slug>`, or a bare
 * slug meaning this console's own space — which is what a surface showing a
 * rendered piece holds. Each reference is held to this console's space as the
 * session's mint holds it, by the space's DID, by the legacy name it was
 * configured by if any, and with the foreign spaces the operator admitted. An
 * address or reference naming another space is refused here: the caller cannot
 * see which space this console runs against, so a mismatch is this side's to
 * explain. Whether the space holds the slug is the turn's to find out, like
 * every other reference that parses and may still not mint.
 *
 * @throws Error naming the defect, which the route answers 400 with.
 */
const parseTaskInputCells = (
  value: unknown,
  config: Pick<ConsoleConfig, "fabricSession" | "fabricSpaceDid">,
): readonly HarnessInputCellSpec[] => {
  if (value === undefined || value === null) {
    return [];
  }
  if (!Array.isArray(value)) {
    throw new Error("inputCells must be an array");
  }
  const { space, foreignSpaces } = config.fabricSession;
  const specs: HarnessInputCellSpec[] = [];
  const names = new Set<string>();
  for (const entry of value) {
    if (!isObjectOrArray(entry)) {
      throw new Error("each input cell must be an object");
    }
    const { name, ref } = entry as { name?: unknown; ref?: unknown };
    if (typeof name !== "string" || typeof ref !== "string") {
      throw new Error("each input cell needs a string name and ref");
    }
    // Checked through the flag's own parser, so the two surfaces cannot come
    // to accept different references under the same name.
    const spec = parseInputCellArgument(`${name}=${ref}`);
    // And then once more against this console's own space, which the flag's
    // parser cannot know. A reference or address into a space this session
    // does not admit is a caller mistake decidable from the text alone, so it
    // is answered now rather than spent on a turn; whether this space HOLDS
    // the slug is not decidable from the text, and the turn answers that one.
    checkInputCellSpec(
      spec,
      config.fabricSpaceDid,
      isDID(space) ? undefined : space,
      foreignSpaces,
    );
    if (names.has(spec.name)) {
      throw new Error(`inputCells names \`${spec.name}\` twice`);
    }
    names.add(spec.name);
    specs.push(spec);
  }
  return specs;
};

/**
 * Refuses a task whose input cells collide with the console's own connector
 * grants. Both reach the model as a name paired with a token, so two of the
 * same name is a prompt that says one word for two references — and the caller
 * cannot see the grants to avoid them, which is why the refusal names the
 * connection the grant came from rather than only the word.
 *
 * @throws Error naming both sides, which the route answers 400 with.
 */
const checkTaskInputCellNames = (
  inputCells: readonly HarnessInputCellSpec[],
  connectorGrants: readonly HarnessConnectorGrantSpec[],
): void => {
  for (const cell of inputCells) {
    const grant = connectorGrants.find((entry) => entry.name === cell.name);
    if (grant !== undefined) {
      throw new Error(
        `inputCells names \`${cell.name}\`, which is already this console's ` +
          `grant for the \`${grant.source.connection}\` connector handle`,
      );
    }
  }
};

/**
 * The pattern references a `/api/task` body attaches to the turn it starts,
 * each a `{ patternId }`. An id is the index's own — the content-addressed
 * identity of published source — so it names an entry the index holds or it
 * names nothing, and the reference is the whole of what the caller says.
 *
 * The grammar is the run's, checked by the run's own parser, so a spelling
 * the run refuses is refused here too, before a turn is spent on the read.
 * Whether the index holds the id is the run's to find out. A body that names
 * no patterns yields none, which is the ordinary task.
 *
 * @throws Error naming the defect, which the route answers 400 with.
 */
const parseTaskPatternRefs = (
  value: unknown,
): readonly HarnessPatternRefSpec[] => {
  if (value === undefined || value === null) {
    return [];
  }
  if (!Array.isArray(value)) {
    throw new Error("patternRefs must be an array");
  }
  if (value.length > MAX_HARNESS_PATTERN_REFS) {
    throw new Error(
      `patternRefs takes at most ${MAX_HARNESS_PATTERN_REFS} references`,
    );
  }
  const specs: HarnessPatternRefSpec[] = [];
  const ids = new Set<string>();
  for (const entry of value) {
    if (!isObjectOrArray(entry)) {
      throw new Error("each pattern reference must be an object");
    }
    const { patternId } = entry as { patternId?: unknown };
    if (typeof patternId !== "string") {
      throw new Error("each pattern reference needs a string patternId");
    }
    const spec = { patternId };
    checkPatternRefSpec(spec);
    if (ids.has(patternId)) {
      throw new Error(`patternRefs names \`${patternId}\` twice`);
    }
    ids.add(patternId);
    specs.push(spec);
  }
  return specs;
};

/**
 * Everything the server needs before it can serve a single request: the
 * session every task runs under, plus what belongs to this surface alone.
 *
 * The session half is {@link HarnessSessionConfig}, the same description the
 * batch CLI resolves argv into, so a capability configurable there is
 * configurable here by the same name. This surface adds only what an HTTP
 * server has and a command does not — a port, a durable session store, a
 * seeded system prompt.
 */
interface ConsoleConfig extends HarnessSessionConfig {
  port: number;
  harnessHome: string;

  /**
   * The agent runner's work root, whose `/ask` and `agent()` runs the Runs
   * list shows beside this console's own; absent for `none`.
   */
  agentRunsRoot?: string;

  /** Whether a task may declare a browser host (`--allow-browser-host`). */
  allowBrowserHost: boolean;

  /** Active configuration values and the source selected by this resolver. */
  healthFacts: readonly ConsoleResolvedValue[];

  /** A fabric session is required here; see `resolveConsoleConfig`. */
  fabricSession: HarnessFabricSessionConfig;

  /**
   * The DID of the session's space: the configured one, or the one a legacy
   * name resolves to, as the session opens it.
   */
  fabricSpaceDid: DID;

  sessionDbPath?: string;

  /**
   * The directory the built pages are served from: the felt build under this
   * module's `dist/` where absent.
   */
  pageRoot?: string;

  /**
   * System prompt seeded into every console session, read from the file named
   * by `--system-prompt-file`. Absent, a session runs with no system message,
   * which is this surface's default: the parent's only standing guidance is
   * its tool descriptors.
   */
  systemPrompt?: string;
}

/**
 * Reads the seeded system prompt off disk. A named file that is empty or
 * unreadable is a startup failure rather than a session that quietly runs
 * without the prompt the operator asked for — a variant measured against a
 * prompt that never loaded is a variant that measured nothing.
 */
const readSystemPromptFile = (path: string, cwd: string): string => {
  const resolved = resolve(cwd, path);
  let contents: string;
  try {
    contents = Deno.readTextFileSync(resolved);
  } catch (error) {
    throw new Error(
      `--system-prompt-file could not be read: ${resolved}: ${
        describeFailure(error)
      }`,
    );
  }
  if (contents.trim() === "") {
    throw new Error(`--system-prompt-file is empty: ${resolved}`);
  }
  return contents;
};

const nonEmpty = (value: string | undefined): string | undefined =>
  value === undefined || value.trim() === "" ? undefined : value.trim();

const requiredUrl = (value: string, flag: string): string => {
  try {
    new URL(value);
  } catch {
    throw new Error(`${flag} must be a valid URL: ${value}`);
  }
  return value;
};

/** A port to listen on: `0`, for one the system picks, up to 65535. */
const listenPort = (value: string, flag: string): number => {
  const parsed = Number(value);
  if (!Number.isInteger(parsed) || parsed < 0 || parsed > 65_535) {
    throw new Error(`${flag} must be a port from 0 to 65535: ${value}`);
  }
  return parsed;
};

const positiveInteger = (value: string, flag: string): number => {
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed) || parsed <= 0) {
    throw new Error(`${flag} must be a positive integer: ${value}`);
  }
  return parsed;
};

/**
 * The batch CLI's sandbox selection flags, each with the variable that selects
 * the same thing here.
 */
const BATCH_SANDBOX_FLAGS = [
  ["sandbox-runtime", SANDBOX_RUNTIME_ENV],
  ["sandbox-rootfs", SANDBOX_ROOTFS_ENV],
  ["sandbox-cfc-policy", RUNSC_CFC_POLICY_ENV],
] as const;

/**
 * Refuses the batch CLI's sandbox selection flags in any spelling, naming the
 * variable to set instead. The console and its launcher take a named runtime
 * from the environment alone: a flag one of them read and the other did not
 * would leave the launch and the console describing two different sandboxes.
 *
 * @throws Error when `parsed` holds any of the three flags.
 */
export const refuseBatchSandboxFlags = (
  parsed: Readonly<Record<string, unknown>>,
): void => {
  for (const [name, variable] of BATCH_SANDBOX_FLAGS) {
    if (parsed[name] !== undefined) {
      throw new Error(
        `--${name} is a flag of the batch CLI; the console selects its ` +
          `sandbox from the environment, as the interactive entrypoints do, ` +
          `so set ${variable} instead`,
      );
    }
  }
};

/** The flags the console takes that carry a value. */
export const CONSOLE_STRING_FLAGS = [
  "port",
  "workspace",
  "artifact-root",
  "agent-runs-root",
  "model",
  "reasoning-effort",
  "research-reasoning-effort",
  "loom-authoring-config",
  "fabric-api-url",
  "fabric-identity",
  "fabric-space",
  "fabric-foreign-spaces",
  "pattern-index-url",
  "skills-registry-url",
  "skills-root",
  "host-mount",
  "session-db",
  "space-db",
  "max-model-turns",
  "fabric-cfc-enforcement-mode",
  "fabric-cfc-flow-labels",
  "fabric-cfc-posture",
  "system-prompt-file",
] as const;

/** The console's switches. */
const CONSOLE_BOOLEAN_FLAGS = [
  "help",
  "no-child-composition-guidance",
  "no-pattern-index-publish",
  "pattern-index-publish-discoverable",
  "allow-skill-scripts",
  "allow-browser-host",
] as const;

/** Every flag the console takes, without its dashes. */
export const CONSOLE_FLAGS: readonly string[] = [
  ...CONSOLE_STRING_FLAGS,
  ...CONSOLE_BOOLEAN_FLAGS,
];

/** What `--help` prints. */
const CONSOLE_USAGE = [
  "Usage: deno task --cwd runtime/cf-harness console [flags]",
  "",
  "Serves the cf-harness console. Most flags have an environment variable",
  "that sets the same thing, and runtime/cf-harness/console/README.md",
  "describes both.",
  "",
  ...flagUsageLines(CONSOLE_STRING_FLAGS, CONSOLE_BOOLEAN_FLAGS),
].join("\n");

/**
 * The console's usage where `args` ask for it with `--help` or `-h`, whatever
 * else they hold, and otherwise `undefined`.
 */
export const consoleHelpText = (args: readonly string[]): string | undefined =>
  argvHolds(args, HELP_SPELLINGS) ? CONSOLE_USAGE : undefined;

/**
 * Parses the console's arguments. The batch CLI's sandbox selection flags are
 * refused first, each naming the variable to set instead, then a flag given
 * no value, then any other flag the console does not take, and then any
 * positional argument, since it takes none; what follows `--` is one.
 * `console:launch` checks the arguments it passes through with this before it
 * reads anything.
 *
 * @throws Error naming the first flag refused.
 */
export const parseConsoleArgs = (args: readonly string[]) => {
  const undeclared: string[] = [];
  const parsed = parseArgs([...args], {
    string: [...CONSOLE_STRING_FLAGS],
    boolean: [...CONSOLE_BOOLEAN_FLAGS],
    collect: ["host-mount"],
    alias: { h: "help" },
    unknown: recordUndeclaredFlags(undeclared),
  });
  refuseBatchSandboxFlags(parsed);
  refuseFlagsWithoutValue(args, CONSOLE_STRING_FLAGS);
  refuseUndeclaredFlags(undeclared, CONSOLE_FLAGS, "the console");
  const [positional] = parsed._;
  if (positional !== undefined) {
    // Only a word shaped like a flag is named, never a value.
    const flag = String(positional).split("=")[0];
    throw new HarnessControlError(
      "invalid-request",
      flag.startsWith("-") && isNameable(flag.replace(/^-+/, ""))
        ? `\`${flag}\` follows \`--\`, after which the console reads no ` +
          "flag; it takes no positional arguments."
        : "The console takes no positional arguments, and reads no flag " +
          "after `--`.",
    );
  }
  return parsed;
};

/**
 * What a console is told of where it runs. `platform` is the platform whose
 * default sandbox runtime applies where the environment names none, as
 * `Deno.build.os` writes it, which it is when absent, and `arch` and `uid`
 * describe the process that default is for. `sandboxRuntimeNamedBy`
 * is set for a console that takes no such default, and names whoever started
 * it and has to name the runtime: a console launched for a Loom instance
 * serves on the runtime Loom chose for that instance, or not at all.
 * `signals` is where the console's SIGINT and SIGTERM listeners go, and
 * `exit` ends the process once a signal has stopped the console; the running
 * process's own when absent.
 */
export interface ConsoleHost extends SandboxProcess {
  platform?: SandboxPlatform;
  sandboxRuntimeNamedBy?: string;
  signals?: CfHarnessSignalListeners;
  exit?: (code: number) => void;
}

/**
 * Resolves configuration from flags over environment over defaults. `host`
 * says what applies where `env` names no sandbox runtime.
 *
 * @throws HarnessControlError where `env` names no sandbox runtime and
 * `host` says its caller must name one; and where it names none on macOS or
 * Linux and the native runtime cannot be provided.
 */
export const resolveConsoleConfig = async (
  args: readonly string[],
  env: Record<string, string | undefined>,
  cwd: string,
  host: ConsoleHost = {},
): Promise<ConsoleConfig> => {
  const parsed = parseConsoleArgs(args);
  // A flag written with an empty value is refused rather than read as unset,
  // which would put the default in place of what was typed.
  const flag = (name: string): string | undefined => {
    const value = parsed[name];
    if (typeof value !== "string") return undefined;
    const given = nonEmpty(value);
    if (given === undefined) {
      throw new Error(`\`--${name}\` was given no value`);
    }
    return given;
  };

  // The one derivation every entrypoint shares, over this server's own
  // environment.
  const sandbox = await resolveSandboxRuntimeSelection(env, {}, {
    ...(host.sandboxRuntimeNamedBy !== undefined
      ? { namedBy: host.sandboxRuntimeNamedBy }
      : { platform: host.platform ?? Deno.build.os }),
    ...sandboxProcessOf(host),
    flags: false,
    cwd,
  });

  const loomAuthoring = await readLoomAuthoringConfig(
    flag("loom-authoring-config") ??
      nonEmpty(env.CF_HARNESS_LOOM_AUTHORING_CONFIG),
  );
  const systemPromptFile = flag("system-prompt-file") ??
    nonEmpty(env.CF_HARNESS_CONSOLE_SYSTEM_PROMPT_FILE);

  const port = flag("port") !== undefined
    ? listenPort(flag("port")!, "--port")
    : nonEmpty(env.CF_HARNESS_CONSOLE_PORT) !== undefined
    ? listenPort(env.CF_HARNESS_CONSOLE_PORT!, "CF_HARNESS_CONSOLE_PORT")
    : DEFAULT_PORT;

  const dataDir = resolve(
    cwd,
    nonEmpty(env.CF_HARNESS_CONSOLE_DIR) ?? ".cf-harness-console",
  );
  const workspacePath = resolve(
    cwd,
    flag("workspace") ?? nonEmpty(env.CF_HARNESS_CONSOLE_WORKSPACE) ??
      join(dataDir, "workspace"),
  );
  const artifactRoot = resolve(
    cwd,
    flag("artifact-root") ?? nonEmpty(env.CF_HARNESS_ARTIFACT_ROOT) ??
      join(dataDir, "runs"),
  );

  const identityKeyPath = flag("fabric-identity") ??
    nonEmpty(env.CF_HARNESS_FABRIC_IDENTITY);
  const space = flag("fabric-space") ?? nonEmpty(env.CF_HARNESS_FABRIC_SPACE);
  if (identityKeyPath === undefined || space === undefined) {
    throw new Error(
      "a fabric session is required: set --fabric-identity/CF_HARNESS_FABRIC_IDENTITY and --fabric-space/CF_HARNESS_FABRIC_SPACE",
    );
  }
  const posture = flag("fabric-cfc-posture") ??
    nonEmpty(env.CF_HARNESS_FABRIC_CFC_POSTURE);
  if (
    posture !== undefined && posture !== "none" && posture !== "max-enforcement"
  ) {
    throw new Error(
      `--fabric-cfc-posture must be max-enforcement or none: ${posture}`,
    );
  }
  const flowLabels = flag("fabric-cfc-flow-labels") ??
    nonEmpty(env.CF_HARNESS_FABRIC_CFC_FLOW_LABELS);
  if (
    flowLabels !== undefined &&
    !["off", "observe", "persist"].includes(flowLabels)
  ) {
    throw new Error(
      `--fabric-cfc-flow-labels must be off, observe, or persist: ${flowLabels}`,
    );
  }
  const fabricEnforcement = flag("fabric-cfc-enforcement-mode") ??
    nonEmpty(env.CF_HARNESS_FABRIC_CFC_ENFORCEMENT_MODE);
  if (
    fabricEnforcement !== undefined &&
    !["enforce-explicit", "enforce-strict"].includes(fabricEnforcement)
  ) {
    throw new Error(
      `--fabric-cfc-enforcement-mode must be enforce-explicit or enforce-strict: ${fabricEnforcement}`,
    );
  }
  const fabricSession: HarnessFabricSessionConfig = {
    apiUrl: requiredUrl(
      flag("fabric-api-url") ?? nonEmpty(env.CF_HARNESS_FABRIC_API_URL) ??
        DEFAULT_FABRIC_API_URL,
      "--fabric-api-url",
    ),
    identityKeyPath: resolve(cwd, identityKeyPath),
    space,
    foreignSpaces: parseHarnessForeignSpaces(
      flag("fabric-foreign-spaces") ??
        nonEmpty(env.CF_HARNESS_FABRIC_FOREIGN_SPACES),
    ),
    ...(posture === "none"
      ? {}
      : { cfcPosture: (posture ?? DEFAULT_FABRIC_CFC_POSTURE) as CfcPosture }),
    ...(flowLabels !== undefined
      ? { cfcFlowLabels: flowLabels as HarnessFabricCfcFlowLabelsMode }
      : {}),
    ...(fabricEnforcement !== undefined
      ? {
        cfcEnforcementMode:
          fabricEnforcement as HarnessFabricCfcEnforcementMode,
      }
      : {}),
  };
  const fabricSpaceDid = isDID(space) ? space : await legacySpaceDid(space);

  // The checkout's skills/ tree gives the pattern-author subagent its
  // preloaded pattern-dev + pattern-schema skills; without a skills root the
  // parent model authors patterns blind and burns turns on idiom errors. The
  // default is found the same way the CLI finds it, so the two surfaces scan
  // one tree.
  const skillsRootRecord = resolveHarnessSkillsRoot(
    flag("skills-root") ?? nonEmpty(env.CF_HARNESS_CONSOLE_SKILLS_ROOT),
  );

  const patternIndexUrl = flag("pattern-index-url") ??
    nonEmpty(env.CF_HARNESS_PATTERN_INDEX_URL);
  // Publishing posture reads exactly as it does on the CLI: on unless turned
  // off, and recorded-only unless discoverability is asked for.
  const patternIndexPublish = parsed["no-pattern-index-publish"] !== true &&
    nonEmpty(env.CF_HARNESS_PATTERN_INDEX_PUBLISH) !== "0";
  const patternIndexPublishDiscoverable =
    parsed["pattern-index-publish-discoverable"] === true ||
    nonEmpty(env.CF_HARNESS_PATTERN_INDEX_PUBLISH_DISCOVERABLE) === "1";
  const skillsRegistryUrl = flag("skills-registry-url") ??
    nonEmpty(env.CF_HARNESS_SKILLS_REGISTRY_URL);
  const sessionDb = flag("session-db") ??
    nonEmpty(env.CF_HARNESS_CONSOLE_SESSION_DB) ??
    join(dataDir, "sessions.sqlite");
  // Pattern-building sessions routinely spend a turn per author/run/fix
  // round; the interactive default of 8 strands a session mid-build.
  const maxModelTurns = flag("max-model-turns") ??
    nonEmpty(env.CF_HARNESS_CONSOLE_MAX_MODEL_TURNS) ?? "32";
  // Unset, a turn names no effort and the provider applies its own default.
  const reasoningEffort = flag("reasoning-effort") ??
    nonEmpty(env.CF_HARNESS_REASONING_EFFORT);
  const researchReasoningEffort = flag("research-reasoning-effort") ??
    nonEmpty(env.CF_HARNESS_RESEARCH_REASONING_EFFORT);

  const spaceDb = flag("space-db") ?? nonEmpty(env.CF_HARNESS_SPACE_DB);
  const spaceDbPath = spaceDb === undefined ? undefined : resolve(cwd, spaceDb);

  const harnessHome = resolve(
    nonEmpty(env.CF_HARNESS_HOME) ??
      join(nonEmpty(env.HOME) ?? cwd, ".cf-harness"),
  );
  // The agent runner's work root, which `cf agent` resolves from the same
  // `CF_HARNESS_HOME` this does, so a console started anywhere on the machine
  // lists the `/ask` and `agent()` runs without being told where they are.
  // `none` reads only this console's own runs.
  const agentRuns = flag("agent-runs-root") ??
    nonEmpty(env.CF_HARNESS_CONSOLE_AGENT_RUNS_ROOT) ??
    join(harnessHome, "agent-runs");

  const config: Omit<ConsoleConfig, "healthFacts"> = {
    port,
    workspace: workspacePath,
    artifactRoot,
    ...(agentRuns === "none" ? {} : { agentRunsRoot: resolve(cwd, agentRuns) }),
    ...sandbox,
    harnessHome,
    model: flag("model") ?? nonEmpty(env.CF_HARNESS_MODEL) ??
      DEFAULT_HARNESS_MODEL,
    ...(reasoningEffort !== undefined ? { reasoningEffort } : {}),
    ...(researchReasoningEffort !== undefined
      ? { researchReasoningEffort }
      : {}),
    fabricSession,
    fabricSpaceDid,
    ...(loomAuthoring !== undefined ? { loomAuthoring } : {}),
    ...(spaceDbPath !== undefined ? { spaceDbPath } : {}),
    ...(patternIndexUrl !== undefined
      ? {
        patternIndex: {
          baseUrl: requiredUrl(patternIndexUrl, "--pattern-index-url"),
          ...(patternIndexPublish ? {} : { publish: false }),
          ...(patternIndexPublishDiscoverable
            ? { publishDiscoverable: true }
            : {}),
        },
      }
      : {}),
    ...(skillsRegistryUrl !== undefined
      ? {
        skillsSh: {
          baseUrl: requiredUrl(
            skillsRegistryUrl,
            "--skills-registry-url",
          ),
        },
      }
      : {}),
    // `none` turns the durable store off and keeps sessions in memory, which
    // is what a throwaway run wants and what a machine without the SQLite
    // native library can still do.
    ...(sessionDb === "none" ? {} : { sessionDbPath: resolve(cwd, sessionDb) }),
    maxModelTurns: positiveInteger(maxModelTurns, "--max-model-turns"),
    ...(skillsRootRecord !== undefined
      ? { skillsRoot: skillsRootRecord.hostPath, skillsRootRecord }
      : {}),
    ...(systemPromptFile !== undefined
      ? { systemPrompt: readSystemPromptFile(systemPromptFile, cwd) }
      : {}),
    hostMounts: await parseHostMountSpecs(
      parsed["host-mount"] as string[] | undefined,
      cwd,
    ),
    // Whether a skill this console holds may have its scripts run in the
    // sandbox: the operator's one decision, taken at launch rather than per
    // task, since it is about the server rather than about the work.
    allowSkillScripts: parsed["allow-skill-scripts"] === true ||
      nonEmpty(env.CF_HARNESS_ALLOW_SKILL_SCRIPTS) === "1",
    // The rest of the session description this surface does not vary. Skills
    // are scanned rather than preloaded by name, no individual script is
    // named, no page is a destination for a handle's value, and a task's input
    // cells and pattern references arrive per task on `/api/task` rather than
    // at startup.
    skillNames: [],
    allowedSkillScripts: [],
    skillScriptExecutionTarget: "sandbox",
    handleValueOrigins: [],
    inputCells: [],
    // The exception: the connector handles the launcher resolved off the loom
    // instance behind this fabric. They belong to the console rather than to a
    // task, so every session it runs is granted them at start.
    connectorGrants: parseConnectorGrants(
      nonEmpty(env.CF_HARNESS_CONNECTOR_GRANTS),
    ),
    patternRefs: [],
    // The tool surface is left to the session's own backing rather than
    // listed here, so a tool the harness gains reaches this surface with it.
    allowedSubagentProfiles: [
      DEFAULT_SUBAGENT_PROFILE,
      PATTERN_AUTHOR_SUBAGENT_PROFILE,
    ],
    // Whether a task may declare a browser host is the operator's decision,
    // taken at launch like skill scripts. A turn with a host has browser
    // children to drive it; a session's other turns have none.
    allowBrowserHost: parsed["allow-browser-host"] === true ||
      nonEmpty(env.CF_HARNESS_ALLOW_BROWSER_HOST) === "1",
    // Stated only when it is being turned off: guidance is what the profile
    // ships with, so saying so restates a default rather than configuring one.
    ...(parsed["no-child-composition-guidance"] === true
      ? { subagentCompositionGuidance: false }
      : {}),
  };
  const source = (name: string, variable: string): string =>
    flag(name) !== undefined
      ? `--${name}`
      : nonEmpty(env[variable]) !== undefined
      ? variable
      : "console default";
  return {
    ...config,
    healthFacts: [{
      name: "port",
      value: String(port),
      source: source("port", "CF_HARNESS_CONSOLE_PORT"),
    }, {
      name: "space",
      value: space,
      source: source("fabric-space", "CF_HARNESS_FABRIC_SPACE"),
    }, {
      name: "store",
      value: spaceDbPath ?? nonEmpty(env.MEMORY_DIR) ?? "automatic discovery",
      source: spaceDbPath !== undefined
        ? source("space-db", "CF_HARNESS_SPACE_DB")
        : nonEmpty(env.MEMORY_DIR) !== undefined
        ? "MEMORY_DIR"
        : "space database discovery at read time",
    }, {
      name: "sandbox",
      value: sandbox.sandboxRuntimeChoice.runtime,
      // A default is the platform's, so its source says which platform chose
      // and, for the native runtime, the store it runs from.
      source: sandbox.sandboxRuntimeChoice.source === "default"
        ? `console ${sandboxRuntimeChoiceReason(sandbox.sandboxRuntimeChoice)}`
        : SANDBOX_RUNTIME_ENV,
    }, {
      name: "skill scripts",
      value: config.allowSkillScripts ? "run in the sandbox" : "not run",
      source: parsed["allow-skill-scripts"] === true
        ? "--allow-skill-scripts"
        : nonEmpty(env.CF_HARNESS_ALLOW_SKILL_SCRIPTS) === "1"
        ? "CF_HARNESS_ALLOW_SKILL_SCRIPTS"
        : "console default",
    }, {
      name: "browser host",
      value: config.allowBrowserHost ? "a task may declare one" : "refused",
      source: parsed["allow-browser-host"] === true
        ? "--allow-browser-host"
        : nonEmpty(env.CF_HARNESS_ALLOW_BROWSER_HOST) === "1"
        ? "CF_HARNESS_ALLOW_BROWSER_HOST"
        : "console default",
    }, {
      name: "index",
      value: patternIndexUrl ?? "not configured",
      source: source("pattern-index-url", "CF_HARNESS_PATTERN_INDEX_URL"),
    }, {
      name: "model",
      value: config.model ?? DEFAULT_HARNESS_MODEL,
      source: source("model", "CF_HARNESS_MODEL"),
    }, {
      name: "reasoning effort",
      value: reasoningEffort ?? "provider default",
      // An unnamed effort is the provider's choice rather than a console
      // default, so its source says so.
      source: reasoningEffort === undefined
        ? "provider default"
        : source("reasoning-effort", "CF_HARNESS_REASONING_EFFORT"),
    }, {
      name: "research reasoning effort",
      value: researchReasoningEffort ?? "provider default",
      source: researchReasoningEffort === undefined
        ? "provider default"
        : source(
          "research-reasoning-effort",
          "CF_HARNESS_RESEARCH_REASONING_EFFORT",
        ),
    }],
  };
};

/**
 * The prompt slot a console turn is bound under. The page's textarea is the
 * user typing the command themselves — the same standing the batch CLI's
 * prompt argument has, and what authorizes effectful tools under CFC enforce
 * modes.
 */
const CONSOLE_PROMPT_SLOT = createCliPromptSlotBinding({
  kernelName: "cf-harness",
  surface: "console-web",
  role: "direct-command",
});

/**
 * The provider binding, resolved the way the local single-user host resolves
 * it: the persisted preference names the provider. A Codex provider is bound
 * whether or not its credential is connected, to a client that reads the
 * credential store on each model call, so a credential `cf-harness auth`
 * writes while the console runs is used from the next turn on. A task is
 * refused while there is none; see `ConsoleServer`.
 */
export const resolveConsoleModelOptions = async (
  config: ConsoleConfig,
  env: Record<string, string | undefined>,
): Promise<CreateHarnessPromptLoopOptions> => {
  const providerSettingsStore = new FileHarnessProviderSettingsStore({
    path: defaultHarnessProviderSettingsPath(config.harnessHome),
  });
  const provider: HarnessModelProviderId =
    (await resolveHarnessModelProviderPreference({
      store: providerSettingsStore,
    })).provider;
  if (provider === "openai-compatible-gateway") {
    const apiKey = nonEmpty(env.CF_HARNESS_API_KEY) ??
      nonEmpty(env.OPENAI_API_KEY);
    const gatewayAuthMode = nonEmpty(env.CF_HARNESS_GATEWAY_AUTH_MODE) ===
        "none"
      ? "none" as const
      : "bearer" as const;
    return {
      modelProvider: provider,
      modelAuthSource: gatewayAuthMode === "none" ? "none" : "api-key",
      gatewayAuthMode,
      ...(nonEmpty(env.CF_HARNESS_GATEWAY_BASE_URL) !== undefined
        ? { gatewayBaseUrl: env.CF_HARNESS_GATEWAY_BASE_URL! }
        : {}),
      ...(apiKey !== undefined ? { apiKey } : {}),
    };
  }
  return {
    modelProvider: provider,
    modelAuthSource: "cf-harness-local-store",
    credentialOwner: CONSOLE_CREDENTIAL_OWNER,
    credentialOwnerKey: CONSOLE_CREDENTIAL_OWNER.ownerKey,
    modelClient: new OpenAICodexResponsesClient({
      credentialResolver: new OpenAICodexCredentialResolver({
        store: consoleCredentialStore(config),
        ownerKey: CONSOLE_CREDENTIAL_OWNER.ownerKey,
        credentialOwner: CONSOLE_CREDENTIAL_OWNER,
      }),
      credentialOwner: CONSOLE_CREDENTIAL_OWNER,
    }),
  };
};

/** The credential store under the console's harness home. */
const consoleCredentialStore = (
  config: ConsoleConfig,
): FileHarnessCredentialStore =>
  new FileHarnessCredentialStore({
    path: defaultHarnessCredentialStorePath(config.harnessHome),
  });

/**
 * Returns a read of the status of the Codex credential that turns built with
 * `modelOptions` use, or `undefined` for turns bound to another provider. Each
 * read asks the credential store afresh.
 */
const consoleCodexStatusReader = (
  config: ConsoleConfig,
  modelOptions: CreateHarnessPromptLoopOptions | undefined,
): (() => Promise<HarnessCredentialStatus>) | undefined =>
  modelOptions?.modelProvider === "openai-codex"
    ? () =>
      new OpenAICodexAuthService(
        consoleCredentialStore(config),
        CONSOLE_CREDENTIAL_OWNER.ownerKey,
      ).status()
    : undefined;

const openSessionStore = async (
  sessionDbPath: string,
): Promise<HarnessChatSessionStore> => {
  // The SQLite session store opens its native library as it loads, and only a
  // durable server needs it.
  // deno-lint-ignore cf-imports/no-inline-module-import
  const { openSqliteHarnessChatSessionStore } = await import(
    "../src/sqlite-session-store.ts"
  );
  return await openSqliteHarnessChatSessionStore({
    url: toFileUrl(sessionDbPath),
  });
};

/** Projects the active configuration and retained launch decisions for operators. */
export const consoleHealthRows = (
  config: ConsoleConfig,
  launch?: ConsoleObservedLaunchHealth,
  modelOptions?: CreateHarnessPromptLoopOptions,
  env: Record<string, string | undefined> = {},
): readonly ConsoleHealthRow[] => {
  const checkedAt = new Date().toISOString();
  const groups: Readonly<Record<string, string>> = {
    "skill scripts": "skills",
    index: "index",
    model: "model",
    sandbox: "sandbox",
  };
  const rows: ConsoleHealthRow[] = config.healthFacts.map((fact) => {
    // A server flag can override a launch value. Only an equal active value
    // retains the launch record as its source.
    const original = fact.source.startsWith("--")
      ? undefined
      : launch?.resolved.find((entry) =>
        entry.name === fact.name && entry.value === fact.value
      );
    return {
      id: `config.${fact.name.replaceAll(" ", "-")}`,
      group: groups[fact.name] ?? "console",
      label: fact.name.split(" ").map((word) =>
        word.charAt(0).toUpperCase() + word.slice(1)
      ).join(" "),
      value: fact.name === "index" && config.patternIndex !== undefined
        ? consoleHealthUrl(fact.value)
        : fact.value,
      source: original !== undefined
        ? "console launch record"
        : fact.source.startsWith("--")
        ? "console launch flag"
        : "console configuration",
      detail: original?.source ?? fact.source,
      state: fact.name === "store" && fact.value === "automatic discovery"
        ? "unknown"
        : fact.name === "index" && config.patternIndex === undefined
        ? "degraded"
        : "ok",
      checkedAt: original === undefined
        ? checkedAt
        : launch?.checkedAt ?? checkedAt,
      ...(fact.name === "index" && config.patternIndex === undefined
        ? {
          remedy:
            "Start the console with --pattern-index-url or CF_HARNESS_PATTERN_INDEX_URL.",
        }
        : {}),
    };
  });
  rows.unshift({
    id: "console.base",
    group: "console",
    label: "Console Address",
    value: `http://${HOSTNAME}:${config.port}`,
    source: "console listen configuration",
    state: "ok",
    checkedAt,
  });
  if (config.patternIndex === undefined) {
    for (const name of ["reachable", "enrolled"]) {
      rows.push({
        id: `index.${name}`,
        group: "index",
        label: name === "reachable"
          ? "Pattern Index Reachability"
          : "Pattern Index Enrollment",
        value: "not verified",
        source: "console index configuration",
        state: "unknown",
        checkedAt,
        reason: "No pattern index URL is configured.",
      });
    }
  }
  if (launch !== undefined && launch.connectors.length > 0) {
    for (const row of launch.connectors) {
      rows.push({ ...row, checkedAt: launch.checkedAt });
    }
  } else {
    rows.push({
      id: "connectors.inventory",
      group: "connectors",
      label: "Connector Inventory",
      state: "unknown",
      checkedAt,
      value: `${config.connectorGrants.length} explicit grants configured`,
      source: "console connector configuration",
      detail: "CF_HARNESS_CONNECTOR_GRANTS; no Loom launch decision record",
      reason:
        "Refused or uninjected connectors cannot be enumerated from the accepted grants alone.",
      remedy:
        "Launch the console for its Loom instance to retain the full connector decision report.",
    });
    for (const grant of config.connectorGrants) {
      rows.push({
        id: `connector.granted.${grant.name}`,
        group: "connectors",
        label: connectorGrantName(grant.source),
        value: `granted: ${connectorGrantLabel(grant)}`,
        source: "console connector configuration",
        detail: "CF_HARNESS_CONNECTOR_GRANTS",
        state: "ok",
        checkedAt,
      });
    }
  }
  if (modelOptions === undefined) {
    rows.push({
      id: "model.auth",
      group: "model",
      label: "Model Authentication",
      value: "not checked",
      source: "model credential preflight",
      state: "unknown",
      checkedAt: null,
    });
  } else {
    const provider = modelOptions.modelProvider ?? "openai-compatible-gateway";
    const missingKey = provider === "openai-compatible-gateway" &&
      modelOptions.gatewayAuthMode !== "none" &&
      modelOptions.apiKey === undefined;
    rows.push({
      id: "model.provider",
      group: "model",
      label: "Model Provider",
      value: provider,
      source: "harness provider settings",
      detail: defaultHarnessProviderSettingsPath(config.harnessHome),
      state: "ok",
      checkedAt,
    });
    // A Codex credential can be connected while the console runs, so its row
    // is an observation of the store, which `createConsoleHealth()` adds.
    if (provider !== "openai-codex") {
      rows.push({
        id: "model.auth",
        group: "model",
        label: "Model Authentication",
        value: missingKey
          ? "bearer API key not configured"
          : modelOptions.gatewayAuthMode === "none"
          ? "gateway authentication disabled"
          : "API key configured; provider acceptance not checked",
        source: "console environment",
        detail: modelOptions.gatewayAuthMode === "none"
          ? "CF_HARNESS_GATEWAY_AUTH_MODE"
          : missingKey
          ? "CF_HARNESS_API_KEY / OPENAI_API_KEY"
          : nonEmpty(env.CF_HARNESS_API_KEY) !== undefined
          ? "CF_HARNESS_API_KEY"
          : "OPENAI_API_KEY",
        state: missingKey ? "failed" : "ok",
        checkedAt,
        ...(missingKey
          ? {
            remedy:
              "Set CF_HARNESS_API_KEY for the configured model gateway, then restart the console.",
          }
          : {}),
      });
    }
  }
  return rows;
};

/**
 * The direct driver's configuration for this console's turns, resolved from
 * the options every turn is built with, as the engine resolves them, in the
 * environment `env` on `platform`, `Deno.build.os` where absent: on macOS an
 * unnamed rootfs is the kitchen-sink image of the store `CFC_VM_HOME` there
 * names, else of the one under its `HOME`; on Linux it is the unpacked
 * kitchen-sink image of the store under its `HOME`,
 * `.local/share/runsc-cfc/images/kitchensink`, which `CFC_VM_HOME` does not
 * move. Throws where a turn would be refused.
 */
const resolveConsoleRunscConfig = (
  config: ConsoleConfig,
  env: Record<string, string | undefined>,
  platform: SandboxPlatform | undefined,
): RunscSandboxConfig => {
  const options = harnessSessionEngineOptions(config);
  return resolveRunscSandboxConfig({
    workspaceHostPath: config.workspace,
    rootfs: options.sandboxRootfs,
    runscBinary: options.sandboxRunscBinary,
    cfcPolicyPath: options.sandboxCfcPolicy,
    networkMode: options.sandboxRunscNetworkMode,
    ...(options.sandboxRunscRootless === true ? { rootless: true } : {}),
    ...(options.sandboxRunscNetworkHelper !== undefined
      ? { networkHelper: options.sandboxRunscNetworkHelper }
      : {}),
    ...(options.sandboxRunscUnshare !== undefined
      ? { unshare: options.sandboxRunscUnshare }
      : {}),
    ...(options.sandboxRunscSetpriv !== undefined
      ? { setpriv: options.sandboxRunscSetpriv }
      : {}),
    forwardedHostPorts: options.sandboxRunscForwardedHostPorts,
    internet: options.sandboxRunscInternet,
    additionalMounts: options.additionalMounts,
    ...(platform !== undefined ? { platform } : {}),
    homeDir: env.HOME,
    cfcVmHome: env.CFC_VM_HOME,
    unnamedRuntimeNote: unnamedRuntimeMountNote(config.sandboxRuntimeChoice),
  });
};

/**
 * The CFC enforcement mode every turn of this console runs at, resolved the
 * way the engine resolves it from the options a turn is built from.
 */
export const consoleTurnEnforcementMode = (
  config: ConsoleConfig,
): CfcEnforcementMode =>
  resolveCfcEnforcementMode(harnessSessionEngineOptions(config));

/**
 * Whether the engine refuses every turn at `mode` of a console on the direct
 * runsc driver with no CFC policy, decided by the engine's own floor rather
 * than a copy of it. Where it does not refuse, commands run untracked.
 */
export const runscWithoutPolicyRefusesTurns = (
  mode: CfcEnforcementMode,
): boolean => {
  try {
    assertRunscCfcPolicyForMode(mode, {});
    return false;
  } catch {
    return true;
  }
};

/**
 * The VM row's probe for a console on the direct runsc driver whose runsc
 * keeps a macOS cfc-vm store, named by `env` as runsc names it, and otherwise
 * none. None too where the runsc configuration does not resolve, which the
 * runsc probe reports. `platform` replaces `Deno.build.os`.
 */
export const consoleVmHealthProbes = (
  config: ConsoleConfig,
  env: Record<string, string | undefined>,
  options: { platform?: SandboxPlatform } = {},
): ConsoleHealthProbe[] => {
  let rootfs: string;
  try {
    rootfs = resolveConsoleRunscConfig(config, env, options.platform).rootfs;
  } catch {
    return [];
  }
  const store = consoleVmStore(rootfs, env, options);
  return store === undefined ? [] : [consoleVmHealthProbe(store)];
};

/**
 * Helper for `createConsoleHealth()`, which describes how this console's
 * sandbox runtime was selected, for the runtime row's detail, or returns
 * `undefined` for a configuration that carries no selection.
 */
const consoleSandboxSelected = (config: ConsoleConfig): string | undefined =>
  config.sandboxRuntimeChoice === undefined
    ? undefined
    : describeSandboxRuntimeChoice(config.sandboxRuntimeChoice);

/**
 * Combines retained decisions with independently cached host probes. The
 * sandbox probe is the direct runsc driver's, judged at the enforcement mode
 * its turns resolve from the options each is built with, in `env`. On macOS
 * it also asks the VM that driver runs in, from the store `env` names. `env`
 * is the process's environment unless given, since that is the one runsc
 * runs with. `host.platform` replaces `Deno.build.os`. For turns bound to
 * Codex by `modelOptions`, the Model Authentication row is an observation of
 * the credential store.
 */
export const createConsoleHealth = (
  config: ConsoleConfig,
  launch?: ConsoleObservedLaunchHealth,
  modelOptions?: CreateHarnessPromptLoopOptions,
  env: Record<string, string | undefined> = Deno.env.toObject(),
  indexFactory?: HarnessPatternIndexClientFactory,
  host: { platform?: SandboxPlatform } = {},
): ConsoleHealth => {
  const readCodexStatus = consoleCodexStatusReader(config, modelOptions);
  return new ConsoleHealth(
    consoleHealthRows(config, launch, modelOptions, env),
    [
      ...(readCodexStatus !== undefined
        ? [consoleCodexAuthHealthProbe(
          readCodexStatus,
          defaultHarnessCredentialStorePath(config.harnessHome),
        )]
        : []),
      consoleRunscHealthProbe(
        () => resolveConsoleRunscConfig(config, env, host.platform),
        consoleTurnEnforcementMode(config),
        undefined,
        undefined,
        consoleSandboxSelected(config),
      ),
      ...consoleVmHealthProbes(config, env, host),
      ...(indexFactory !== undefined && config.patternIndex !== undefined
        ? consolePatternIndexHealthProbes(
          config.patternIndex.baseUrl,
          indexFactory,
        )
        : []),
    ],
  );
};

/**
 * One connected browser. `deliveredSequence` is what it has been written so
 * far, and `pending` holds envelopes that arrived while its backfill was still
 * being read — a stream is registered before its backfill is fetched, so no
 * event can fall between the two, and the sequence check makes the overlap
 * harmless.
 */
interface StreamClient {
  controller: ReadableStreamDefaultController<Uint8Array>;
  sessionId?: string;
  deliveredSequence: number;
  ready: boolean;
  pending: HarnessChatEventEnvelope[];
}

const encoder = new TextEncoder();

/**
 * The events that close a turn. The run behind one is settled on disk once it
 * is emitted, and the page re-reads the run when it arrives.
 */
const TERMINAL_TURN_EVENT_KINDS: ReadonlySet<string> = new Set([
  "turn_completed",
  "turn_failed",
  "turn_canceled",
]);

/**
 * The largest body a browser host route reads: a screenshot's encoding, at
 * the most an attachment may be, with room for the rest of its result.
 */
const MAX_BROWSER_HOST_BODY_BYTES = 32 * 1024 * 1024;

/**
 * `request`'s body as text, or `undefined` once it runs past `limit` bytes,
 * which stops reading it there.
 */
const boundedBodyText = async (
  request: Request,
  limit: number,
): Promise<string | undefined> => {
  if (request.body === null) {
    return "";
  }
  const decoder = new TextDecoder();
  let text = "";
  let bytes = 0;
  for await (const chunk of request.body) {
    bytes += chunk.byteLength;
    if (bytes > limit) {
      return undefined;
    }
    text += decoder.decode(chunk, { stream: true });
  }
  return text + decoder.decode();
};

/** The answer to a request for a stream once the server has ended them. */
const stoppingResponse = (): Response =>
  Response.json({ error: "the console is stopping" }, { status: 503 });

/** The live event fan-out, and the routes that read and write through it. */
export class ConsoleServer {
  readonly #clients = new Set<StreamClient>();

  /** Each running turn's browser host channel, by turn id. */
  readonly #browserHosts = new Map<string, ConsoleBrowserHost>();
  /** Whether {@link endStreams} has run, after which no stream opens. */
  #streamsEnded = false;
  readonly #config: ConsoleConfig;
  /** The client features this console serves, as launched. */
  readonly #clientFeatures: readonly HarnessClientFeature[];
  readonly #service: HarnessInteractiveChatService;
  readonly #health: ConsoleHealth;
  readonly #patternIndexClientFactory:
    | HarnessPatternIndexClientFactory
    | undefined;

  /**
   * Reads the status of the Codex credential this console's turns are bound
   * to, or `undefined` for turns bound to another provider.
   */
  readonly #readCodexStatus:
    | (() => Promise<HarnessCredentialStatus>)
    | undefined;

  /**
   * The tail of the fan-out a terminal event is holding, or `undefined` when
   * nothing is waiting — which is the ordinary case, and the one where an
   * envelope reaches the streams on the call that broadcast it.
   */
  #heldFanOut: Promise<void> | undefined;

  /**
   * What the console may show its owner, once the identity its fabric session
   * signs as has been read.
   */
  #ownerDisplay: Promise<ConsoleDisplayFit> | undefined;

  #beats = 0;

  /**
   * The service is built here rather than handed in because it is built
   * around this server's own fan-out: `onEvent` is where a turn's events
   * become the page's feed, and the two have no order to be constructed in
   * otherwise. This is the seam the NDJSON stdio transport keeps for the same
   * reason.
   *
   * The index client is the other way round: it reads the fabric identity from
   * disk to sign with, so it is built lazily, afresh for each use (it carries
   * the member's chain as of its building; each run's engine keeps its own
   * for the run), and handed in by a test that has no keyfile to read.
   *
   * `readCodexStatus` is given for a console whose turns are bound to Codex,
   * and reads the credential's status; a task is refused while it reads
   * anything but connected.
   */
  constructor(
    config: ConsoleConfig,
    createService: (
      onEvent: HarnessInteractiveChatEventListener,
    ) => HarnessInteractiveChatService,
    patternIndexClientFactory?: HarnessPatternIndexClientFactory,
    health?: ConsoleHealth,
    readCodexStatus?: () => Promise<HarnessCredentialStatus>,
  ) {
    this.#config = config;
    this.#readCodexStatus = readCodexStatus;
    this.#clientFeatures = config.allowBrowserHost
      ? [...HARNESS_SUPPORTED_CLIENT_FEATURES, "browser_host"]
      : HARNESS_SUPPORTED_CLIENT_FEATURES;
    this.#service = createService((envelope) => this.broadcast(envelope));
    const factory = patternIndexClientFactory ??
      (config.patternIndex !== undefined
        ? createHarnessPatternIndexClientFactory(
          config.patternIndex,
          config.fabricSession.identityKeyPath,
        )
        : undefined);
    // Not cached for the console's life: a client carries the member's chain
    // as of its building, and the console outlives a chain's renewal, a
    // join, and a root move. Each run's engine keeps its own for the run.
    this.#patternIndexClientFactory = factory;
    this.#health = health ?? createConsoleHealth(
      config,
      undefined,
      undefined,
      undefined,
      this.#patternIndexClientFactory,
    );
  }

  /** The chat service this server fronts, for startup and shutdown. */
  get service(): HarnessInteractiveChatService {
    return this.#service;
  }

  /**
   * Writes one envelope to every stream that has not already seen it.
   *
   * The event that closes a turn carries the turn's result, which is read
   * from the run's artifacts, so that event is held while the read runs.
   * Nothing of the turn waits behind the event that closes it, and an
   * envelope broadcast while one is held queues behind it, so the stream
   * stays in sequence order — which is the order it delivers in or not at
   * all.
   */
  broadcast(envelope: HarnessChatEventEnvelope): Promise<void> {
    if (
      TERMINAL_TURN_EVENT_KINDS.has(envelope.event.kind) &&
      envelope.turnId !== undefined
    ) {
      this.#closeBrowserHost(envelope.turnId);
    }
    if (
      !TERMINAL_TURN_EVENT_KINDS.has(envelope.event.kind) &&
      this.#heldFanOut === undefined
    ) {
      this.#fanOut(envelope);
      return Promise.resolve();
    }
    // An envelope queues behind the one before it however that one's read
    // went: a failure is its own caller's to report, and holds back nothing
    // broadcast after it.
    const fanOut = () => this.#fanOutConsoleEnvelope(envelope);
    const held = (this.#heldFanOut ?? Promise.resolve()).then(fanOut, fanOut);
    this.#heldFanOut = held;
    const release = () => {
      if (this.#heldFanOut === held) {
        this.#heldFanOut = undefined;
      }
    };
    void held.then(release, release);
    return held;
  }

  /**
   * Writes `envelope` to the streams, and rejects, for the caller to report,
   * when a completed turn's result cannot be read. The streams are told the
   * turn ended all the same: a page told nothing would show the turn running
   * until it was reloaded.
   */
  async #fanOutConsoleEnvelope(
    envelope: HarnessChatEventEnvelope,
  ): Promise<void> {
    const { sent, failure } = await this.#consoleEnvelope(envelope);
    this.#fanOut(sent);
    if (failure !== undefined) throw failure.error;
  }

  /**
   * What the streams are sent for `envelope`: a completed turn's with its
   * result attached. Where that result cannot be read, `failure` says why,
   * and the envelope still ends the turn, with a result saying that there is
   * no more to show.
   */
  async #consoleEnvelope(
    envelope: HarnessChatEventEnvelope,
  ): Promise<{ sent: HarnessChatEventEnvelope; failure?: { error: unknown } }> {
    if (envelope.event.kind !== "turn_completed") {
      return { sent: envelope };
    }
    const completed = envelope.event;
    const closing = (
      result: ConsoleTurnResult,
      outcome: HarnessTaskOutcome,
    ): HarnessChatEventEnvelope => {
      const event: ConsoleTurnCompletedEvent = {
        ...completed,
        ...outcome,
        result,
      };
      return { ...envelope, event };
    };
    const resultBase = {
      sessionId: envelope.sessionId,
      continuable: this.#sessionContinuable(envelope.sessionId),
      pieces: [],
      looms: [],
      spaceName: this.#config.fabricSession.space,
      finalText: completed.finalText ?? "",
    };
    try {
      const result = await this.#readTurnResult(
        envelope.sessionId,
        completed.turnId,
      ) ?? {
        ...(completed.outcome === "question"
          ? { outcome: "question" as const, question: completed.question }
          : completed.outcome === "gave-up"
          ? { outcome: "gave-up" as const, reason: completed.reason }
          : completed.outcome === "completed"
          ? {
            outcome: "completed" as const,
            ...(completed.answer !== undefined
              ? { answer: completed.answer }
              : {}),
            ...(completed.actions !== undefined
              ? { actions: completed.actions }
              : {}),
          }
          : { outcome: "completed" as const }),
        ...resultBase,
      };
      const taskOutcome = readHarnessTaskOutcome(result);
      if (taskOutcome === undefined) {
        throw new Error("console result contains an invalid task outcome");
      }
      return { sent: closing(result, taskOutcome) };
    } catch (error) {
      const unread: HarnessTaskOutcome = {
        outcome: "gave-up",
        reason: `the console could not read this turn's result: ${
          describeFailure(error)
        }`,
      };
      return {
        sent: closing({ ...unread, ...resultBase }, unread),
        failure: { error },
      };
    }
  }

  #sessionContinuable(sessionId: string): boolean {
    const [session] = this.#service.status(sessionId).sessions;
    return session?.status === "idle" && session.reusable;
  }

  async #readTurnResult(
    sessionId: string,
    turnId: string,
  ): Promise<ConsoleTurnResult | undefined> {
    const [session] = this.#service.status(sessionId).sessions;
    const turns = await this.#service.listTurnsForReplay({ sessionId });
    const turn = turns.turns.find((entry) => entry.turn.turnId === turnId);
    const originLoomId = turn?.input.loomId;
    return await readConsoleTurnResult({
      sessionId,
      continuable: this.#sessionContinuable(sessionId),
      ...(originLoomId !== undefined ? { originLoomId } : {}),
      artifactRoot: session?.artifactRoot ?? this.#config.artifactRoot,
      turnId,
      spaceName: this.#config.fabricSession.space,
      timing: turn?.turn,
      display: await this.#display(),
    });
  }

  /**
   * What the console may show its owner: the display ceiling of the identity
   * its fabric session signs as. A console that cannot read that identity
   * shows only what names no one.
   */
  #display(): Promise<ConsoleDisplayFit> {
    this.#ownerDisplay ??= loadHarnessIdentity(
      this.#config.fabricSession.identityKeyPath,
    ).then(
      (identity) => ownerConsoleDisplay(identity.did()),
      () => publicConsoleDisplay,
    );
    return this.#ownerDisplay;
  }

  #fanOut(envelope: HarnessChatEventEnvelope): void {
    for (const client of this.#clients) {
      if (
        client.sessionId !== undefined &&
        client.sessionId !== envelope.sessionId
      ) {
        continue;
      }
      if (!client.ready) {
        client.pending.push(envelope);
        continue;
      }
      this.#write(client, envelope);
    }
  }

  /**
   * Ends every event stream and browser host channel, and answers any later
   * request for one with 503. A server stopping waits for its responses to
   * finish, and a stream left open would hold it for as long as its page
   * stayed open, including one a request read just before stopping opens.
   */
  endStreams(): void {
    this.#streamsEnded = true;
    for (const client of this.#clients) {
      client.controller.close();
    }
    this.#clients.clear();
    for (const turnId of [...this.#browserHosts.keys()]) {
      this.#closeBrowserHost(turnId);
    }
  }

  /** Publishes a liveness tick so a quiet session still reads as alive. */
  ping(): void {
    const frame = encoder.encode(pingFrame(++this.#beats));
    for (const client of this.#clients) {
      this.#enqueue(client, frame);
    }
    for (const host of this.#browserHosts.values()) {
      host.ping(this.#beats);
    }
  }

  async handle(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const refusal = this.#refuse(request, url);
    if (refusal !== undefined) {
      return refusal;
    }
    // The live pane's assets are written relative to `/live/<sessionId>`
    // (`./src/mount.ts`), so the trailing-slash form is sent to the
    // canonical one rather than served with a stylesheet that cannot load.
    // Relative `Location`: it resolves under any host prefix on the client.
    // The query rides along: `?turn=` and `?piecesBase=` are the address.
    const canonical = request.method === "GET"
      ? liveCanonicalRedirect(url.pathname, url.search)
      : undefined;
    if (canonical !== undefined) {
      return new Response(null, {
        status: 308,
        headers: { location: canonical },
      });
    }
    if (request.method === "GET" && url.pathname === "/api/health") {
      return Response.json({
        ok: true,
        fabricApiUrl: this.#config.fabricSession.apiUrl,
        fabricSession: "unverified",
      });
    }
    if (request.method === "GET" && url.pathname === "/api/health/detail") {
      return Response.json(this.#health.snapshot());
    }
    if (
      request.method === "GET" &&
      (ASSET_PATH.test(url.pathname) || LIVE_PATH.test(url.pathname))
    ) {
      const response = await this.#asset(url.pathname);
      response.headers.set(
        "content-security-policy",
        CONTENT_SECURITY_POLICY,
      );
      return response;
    }
    if (request.method === "POST" && url.pathname === "/api/task") {
      return await this.#startTask(request);
    }
    if (
      request.method === "POST" && url.pathname === "/api/browser-host/stream"
    ) {
      return await this.#browserHostStream(request);
    }
    if (
      request.method === "POST" && url.pathname === "/api/browser-host/result"
    ) {
      return await this.#browserHostResult(request);
    }
    if (request.method === "POST" && url.pathname === "/api/index/call") {
      return await this.#indexCall(request);
    }
    // Retirement (2026-10-09): The labs console-feedback cleanup PR removes
    // this route after supported Weaver clients use CFS `index.feedback`
    // from cfs #7564.
    if (request.method === "POST" && url.pathname === "/api/index/feedback") {
      return await this.#indexFeedback(request);
    }
    if (request.method === "POST" && url.pathname === "/api/index/retract") {
      return await this.#indexRetract(request);
    }
    if (request.method === "POST" && url.pathname === "/api/cancel") {
      return await this.#cancel(request);
    }
    if (request.method === "POST" && url.pathname === "/api/client-actions") {
      return await this.#resolveClientAction(request);
    }
    if (request.method === "GET" && url.pathname === "/api/sessions") {
      return Response.json(await this.#sessions());
    }
    if (request.method === "GET" && url.pathname === "/api/status") {
      return Response.json({
        artifactRoot: this.#config.artifactRoot,
        protocol: harnessClientProtocolEcho(this.#clientFeatures),
        ...this.#service.status(url.searchParams.get("sessionId") ?? undefined),
      });
    }
    if (request.method === "GET" && url.pathname === "/api/policy") {
      return Response.json(this.#policy());
    }
    if (
      request.method === "GET" && url.pathname.startsWith("/api/turns/")
    ) {
      return await this.#turnResult(url);
    }
    if (request.method === "GET" && url.pathname === "/api/events") {
      return this.#events(url);
    }
    if (request.method === "GET" && url.pathname === "/api/runs") {
      return Response.json({
        runs: await listAllConsoleRuns(this.#runRoots()),
      });
    }
    if (request.method === "GET" && url.pathname.startsWith("/api/runs/")) {
      return await this.#run(url);
    }
    return new Response("not found", { status: 404 });
  }

  /**
   * What stands between this socket and the rest of the web, or nothing when
   * the request may proceed. One gate, covering every route including the
   * page: a request that arrived under another name was addressed to somewhere
   * else, whatever it asks for.
   */
  #refuse(request: Request, url: URL): Response | undefined {
    const port = this.#config.port;
    // The `Host` header is what an HTTP/1.1 client addressed; an HTTP/2 client
    // sends `:authority` instead, which is the authority the request URL was
    // built from.
    const host = request.headers.get("host") ?? url.host;
    if (!allowedHosts(port).includes(host)) {
      return new Response("forbidden", { status: 403 });
    }
    if (!url.pathname.startsWith("/api/")) {
      return undefined;
    }
    // A route is called by the console's own page, or by a client that is no
    // browser. A browser marks a navigation, and a request another site's
    // page made, so a page an agent opened can neither read a route by
    // loading it nor reach one from elsewhere.
    const fetchSite = request.headers.get("sec-fetch-site");
    if (
      request.headers.get("sec-fetch-mode") === "navigate" ||
      (fetchSite !== null && fetchSite !== "same-origin" &&
        fetchSite !== "none")
    ) {
      return new Response("forbidden", { status: 403 });
    }
    if (
      request.method === "POST" &&
      !(request.headers.get("content-type") ?? "").startsWith(
        "application/json",
      )
    ) {
      return new Response("unsupported media type", { status: 415 });
    }
    return undefined;
  }

  /**
   * One turn's durable external result, or where the turn stands instead.
   * The answer follows the turn's status: a turn still running is 409, and a
   * poller asks again; a completed turn is its result, or 404 when the
   * artifacts cannot supply one; a failed or canceled turn is 410, because
   * its result will never exist. A poller stops on anything but 409.
   */
  async #turnResult(url: URL): Promise<Response> {
    const match = /^\/api\/turns\/([^/]+)\/result$/.exec(url.pathname);
    if (match === null) {
      return new Response("not found", { status: 404 });
    }
    let turnId: string;
    try {
      turnId = decodeURIComponent(match[1]);
    } catch {
      return new Response("not found", { status: 404 });
    }
    const turns = await this.#service.listTurnsForReplay({});
    const turn = turns.turns.find((entry) => entry.turn.turnId === turnId);
    if (turn === undefined) {
      return Response.json({
        code: "turn_not_found",
        error: `turn ${turnId} was not found`,
      }, { status: 404 });
    }
    switch (turn.turn.status) {
      case "running":
      case "canceling":
        return Response.json({
          code: "turn_not_completed",
          error: `turn ${turnId} has not completed`,
        }, { status: 409 });
      case "failed":
        return Response.json({
          code: "turn_failed",
          error: `turn ${turnId} failed`,
          ...(turn.turn.error !== undefined ? { detail: turn.turn.error } : {}),
        }, { status: 410 });
      case "canceled":
        return Response.json({
          code: "turn_canceled",
          error: `turn ${turnId} was canceled`,
          ...(turn.turn.cancelReason !== undefined
            ? { detail: turn.turn.cancelReason }
            : {}),
        }, { status: 410 });
      case "completed":
        break;
    }
    const result = await this.#readTurnResult(turn.sessionId, turnId);
    return result === undefined
      ? Response.json({
        code: "turn_result_unavailable",
        error: `result for turn ${turnId} is unavailable`,
      }, { status: 404 })
      : Response.json(result);
  }

  /** Where the Runs list and every per-run route read runs from. */
  #runRoots(): ConsoleRunRoots {
    return {
      console: this.#config.artifactRoot,
      ...(this.#config.agentRunsRoot !== undefined
        ? { agentRuns: this.#config.agentRunsRoot }
        : {}),
    };
  }

  /**
   * One run's artifacts: the run whole, one named artifact of it, or one tool
   * output. The path is read rather than pattern-matched because a run id is
   * a path segment and the store is what decides whether it is a legal one —
   * a name this cannot resolve is a 404 rather than a read of somewhere else.
   * The run is read from whichever root holds it, the console's own or one of
   * the agent runner's.
   */
  async #run(url: URL): Promise<Response> {
    let segments: string[];
    try {
      segments = url.pathname
        .slice("/api/runs/".length)
        .split("/")
        .map(decodeURIComponent);
    } catch {
      return new Response("not found", { status: 404 });
    }
    const [runId, kind, name, ...rest] = segments;
    if (runId === undefined || runId === "" || rest.length > 0) {
      return new Response("not found", { status: 404 });
    }
    const found = await findConsoleRunRoot(this.#runRoots(), runId);
    if (found === undefined) {
      return new Response("not found", { status: 404 });
    }
    const root = found.artifactRoot;
    if (kind === undefined || kind === "") {
      const detail = await readConsoleRun(root, runId, await this.#display());
      return detail === undefined
        ? new Response("not found", { status: 404 })
        : Response.json(detail);
    }
    // `flow` takes no name, so a trailing segment is a URL this server does
    // not serve rather than one to answer anyway.
    if (kind === "flow") {
      const flow = name === undefined
        ? await readConsoleRunFlow(root, runId)
        : undefined;
      return flow === undefined
        ? new Response("not found", { status: 404 })
        : Response.json(flow);
    }
    if (name === undefined || name === "") {
      return new Response("not found", { status: 404 });
    }
    const text = kind === "artifacts"
      ? await readConsoleRunArtifact(root, runId, name)
      : kind === "tool-outputs"
      ? await readConsoleToolOutput(root, runId, name)
      : undefined;
    return text === undefined
      ? new Response("not found", { status: 404 })
      : new Response(text, {
        headers: { "content-type": "application/json; charset=utf-8" },
      });
  }

  /**
   * One file of the built pages. They are a felt build under `dist/`, so a
   * server started before `deno task console:build` has nothing to serve and
   * says which command produces it rather than answering an empty 404.
   *
   * `pathname` is a parsed URL's, whose dot segments the parser has already
   * resolved, encoded or not, and which is read as written, not decoded: an
   * encoded `/` stays part of a file name. So the path it names cannot climb
   * out of the page root.
   */
  async #asset(pathname: string): Promise<Response> {
    const live = LIVE_PATH.test(pathname);
    const page = pathname === "/" || live;
    const relativePath = pathname === "/"
      ? "index.html"
      : live
      ? "live.html"
      : pathname.slice(1);
    const path = join(
      this.#config.pageRoot ?? join(moduleDir, "dist"),
      relativePath,
    );
    try {
      const body = await Deno.readFile(path);
      return new Response(body, {
        headers: { "content-type": contentType(extname(path)) },
      });
    } catch {
      return new Response(
        page
          ? "the console page is not built; run `deno task --cwd runtime/cf-harness console:build`"
          : "not found",
        {
          status: 404,
          headers: { "content-type": "text/plain; charset=utf-8" },
        },
      );
    }
  }

  /**
   * Every session this server knows, described well enough to choose one from.
   * The turns are read for replay so a session recovered from the store on
   * startup is named by the task it was given rather than by its identifier.
   */
  async #sessions(): Promise<ConsoleSessionListing> {
    const turns = await this.#service.listTurnsForReplay({});
    return summarizeConsoleSessions(this.#service.status(), turns.turns);
  }

  /**
   * The policy every new session here is started with. One expression rather
   * than two because `/api/policy` answers for the sessions `/api/task`
   * creates, and a client that acts on the answer is owed the same object the
   * next session actually gets.
   */
  #sessionPolicy(): HarnessChatPolicy {
    return harnessSessionChatPolicy(this.#config, CONSOLE_PROMPT_SLOT);
  }

  /**
   * What a new session would run under. The seeded system prompt crosses as a
   * digest, so a client can check that this console holds the prompt it was
   * told to measure without the prompt's text leaving the process.
   */
  #policy(): ConsolePolicyReport {
    return consolePolicyReport({
      policy: this.#sessionPolicy(),
      fabricSpace: this.#config.fabricSession.space,
      artifactRoot: this.#config.artifactRoot,
      ...(this.#config.systemPrompt !== undefined
        ? { systemPrompt: this.#config.systemPrompt }
        : {}),
      ...(this.#config.sessionDbPath !== undefined
        ? { sessionDbPath: this.#config.sessionDbPath }
        : {}),
    });
  }

  /**
   * Starts a turn, in the session the request names or in a new one. One
   * request rather than two because a session with no turn is not a thing
   * anyone asked for, and the page needs both identifiers before it can
   * subscribe or cancel. A named session that cannot take another turn — it
   * was closed, or its transcript did not survive a restart — is the service's
   * refusal to report, not this server's to anticipate.
   */
  async #startTask(request: Request): Promise<Response> {
    let parsed: unknown;
    try {
      parsed = await request.json();
    } catch {
      return Response.json({ error: "request body is not JSON" }, {
        status: 400,
      });
    }
    const body: {
      text?: unknown;
      sessionId?: unknown;
      inputCells?: unknown;
      patternRefs?: unknown;
      loomId?: unknown;
      browserHost?: unknown;
      clientActions?: unknown;
      protocol?: unknown;
    } = isObjectOrArray(parsed) ? parsed : {};
    // The host's protocol is checked before anything else is read, so a host
    // this console cannot serve learns that, and nothing starts.
    if (body.protocol !== undefined) {
      const protocolDeclaration = readHarnessClientProtocolDeclaration(
        body.protocol,
      );
      if (protocolDeclaration === undefined) {
        return Response.json({
          error:
            "protocol must be { protocolVersion: integer, requires: feature names }",
        }, { status: 400 });
      }
      const check = checkHarnessClientProtocol(
        protocolDeclaration,
        this.#clientFeatures,
      );
      if (!check.ok) {
        const { message, ...mismatch } = check.mismatch;
        return Response.json({ error: message, ...mismatch }, { status: 409 });
      }
    }
    if (
      body.clientActions !== undefined &&
      typeof body.clientActions !== "boolean"
    ) {
      return Response.json({ error: "clientActions must be a boolean" }, {
        status: 400,
      });
    }
    const clientActions = body.clientActions === true;
    if (
      body.loomId !== undefined &&
      (typeof body.loomId !== "string" ||
        !/^loom-[a-f0-9]{16}$/.test(body.loomId))
    ) {
      return Response.json({
        error: "loomId must be a canonical Loom identifier",
      }, { status: 400 });
    }
    const text = body.text;
    if (typeof text !== "string" || text.trim() === "") {
      return Response.json({ error: "text is required" }, { status: 400 });
    }
    if (body.sessionId !== undefined && typeof body.sessionId !== "string") {
      return Response.json({ error: "sessionId must be a string" }, {
        status: 400,
      });
    }
    let inputCells: readonly HarnessInputCellSpec[];
    let patternRefs: readonly HarnessPatternRefSpec[];
    try {
      inputCells = parseTaskInputCells(body.inputCells, this.#config);
      checkTaskInputCellNames(inputCells, this.#config.connectorGrants);
      patternRefs = parseTaskPatternRefs(body.patternRefs);
    } catch (error) {
      return Response.json({
        error: describeFailure(error),
      }, { status: 400 });
    }
    let browserHost: ConsoleBrowserHost | undefined;
    let browserHostToken: string | undefined;
    if (body.browserHost !== undefined && body.browserHost !== null) {
      if (!this.#config.allowBrowserHost) {
        return Response.json({
          error:
            "this console takes no browser host; an operator allows one with --allow-browser-host",
        }, { status: 403 });
      }
      // The declaration is an object so it can grow; nothing in it is read
      // yet, and a field this console does not know is left alone.
      if (!isObjectNotArray(body.browserHost)) {
        return Response.json({ error: "browserHost must be an object" }, {
          status: 400,
        });
      }
      browserHostToken = crypto.randomUUID();
      browserHost = new ConsoleBrowserHost(browserHostToken);
    }
    const unconnected = await this.#codexRefusal();
    if (unconnected !== undefined) {
      return unconnected;
    }
    let sessionId = body.sessionId;
    if (sessionId === undefined) {
      const session = await this.#service.startSession(crypto.randomUUID(), {
        workspace: { hostPath: this.#config.workspace },
        model: this.#config.model,
        artifactRoot: this.#config.artifactRoot,
        policy: this.#sessionPolicy(),
        ...(clientActions ? { clientActions } : {}),
      });
      if (!session.ok) {
        return chatErrorResponse(session);
      }
      sessionId = session.result.sessionId;
    }
    // The channel is registered under the turn's id before the turn starts,
    // so nothing the turn does can reach its end before the channel exists.
    const turnId = crypto.randomUUID();
    if (browserHost !== undefined) {
      this.#browserHosts.set(turnId, browserHost);
    }
    const turn = await this.#service.startTurn(
      crypto.randomUUID(),
      {
        turnId,
        sessionId,
        ...(clientActions ? { clientActions } : {}),
        input: {
          text,
          ...(typeof body.loomId === "string" ? { loomId: body.loomId } : {}),
        },
        ...(body.inputCells !== undefined && body.inputCells !== null
          ? { inputCells }
          : {}),
        ...(patternRefs.length > 0 ? { patternRefs } : {}),
      },
      browserHost !== undefined ? { browserHost } : {},
    ).catch((error: unknown) => {
      this.#closeBrowserHost(turnId);
      throw error;
    });
    if (!turn.ok) {
      this.#closeBrowserHost(turnId);
      return chatErrorResponse(turn);
    }
    return Response.json({
      sessionId,
      turnId: turn.result.turnId,
      ...(browserHostToken !== undefined ? { browserHostToken } : {}),
      protocol: harnessClientProtocolEcho(this.#clientFeatures),
    });
  }

  /**
   * The refusal of a task while the Codex credential this console's turns are
   * bound to is not connected, or its status could not be read, and otherwise
   * `undefined`. The store is read for each task, so a credential connected
   * while the console runs is taken by the next one, and a turn is never
   * started, nor the page told it has, only to fail at its first model call.
   */
  async #codexRefusal(): Promise<Response | undefined> {
    if (this.#readCodexStatus === undefined) {
      return undefined;
    }
    let status: HarnessCredentialStatus;
    try {
      status = await this.#readCodexStatus();
    } catch (error) {
      return chatErrorJson({
        code: "provider-unavailable",
        message: `cf-harness Codex credential status could not be read: ${
          describeFailure(error)
        }`,
      });
    }
    return status.status === "connected" ? undefined : chatErrorJson({
      code: "provider-auth-required",
      message:
        `cf-harness Codex is ${status.status}; connect it with \`cf-harness auth\``,
    });
  }

  /**
   * Reads a browser host request body: the turn it names and the token that
   * proves the caller is that turn's host. Returns the channel, or the
   * response refusing the request.
   */
  async #browserHostRequest(
    request: Request,
  ): Promise<
    | {
      host: ConsoleBrowserHost;
      body: Record<string, unknown>;
      refusal?: undefined;
    }
    | { host?: undefined; body?: undefined; refusal: Response }
  > {
    const text = await boundedBodyText(request, MAX_BROWSER_HOST_BODY_BYTES);
    if (text === undefined) {
      return {
        refusal: Response.json({
          error:
            `request body is larger than ${MAX_BROWSER_HOST_BODY_BYTES} bytes`,
        }, { status: 413 }),
      };
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      return {
        refusal: Response.json({ error: "request body is not JSON" }, {
          status: 400,
        }),
      };
    }
    if (!isObjectNotArray(parsed) || typeof parsed.turnId !== "string") {
      return {
        refusal: Response.json({ error: "turnId is required" }, {
          status: 400,
        }),
      };
    }
    const host = this.#browserHosts.get(parsed.turnId);
    // A turn with no channel and a token that does not match are answered
    // alike, so the route says nothing about which turns have hosts.
    if (host === undefined || !host.admits(parsed.token)) {
      return {
        refusal: Response.json({ error: "no browser host for that turn" }, {
          status: 404,
        }),
      };
    }
    return { host, body: parsed };
  }

  /**
   * `POST /api/browser-host/stream`: the host's end of its turn's channel, as
   * Server-Sent Events. A POST because the body carries the token, which a
   * query string would leave in every log between the two.
   */
  async #browserHostStream(request: Request): Promise<Response> {
    const read = await this.#browserHostRequest(request);
    if (read.refusal !== undefined) {
      return read.refusal;
    }
    if (this.#streamsEnded) {
      return stoppingResponse();
    }
    const stream = read.host.attach();
    if (stream === undefined) {
      return Response.json({
        error: "that turn's browser host is already attached, or has ended",
      }, { status: 409 });
    }
    return new Response(stream, {
      headers: {
        "content-type": "text/event-stream",
        "cache-control": "no-store",
      },
    });
  }

  /** `POST /api/browser-host/result`: the host's answer to one operation. */
  async #browserHostResult(request: Request): Promise<Response> {
    const read = await this.#browserHostRequest(request);
    if (read.refusal !== undefined) {
      return read.refusal;
    }
    switch (read.host.acceptResult(read.body.id, read.body.result)) {
      case "accepted":
        return Response.json({ ok: true });
      case "unknown":
        return Response.json({
          error: "no operation with that id is waiting for a result",
        }, { status: 404 });
      case "invalid":
        return Response.json({
          error: "result is not a browser host result",
        }, { status: 400 });
    }
  }

  #closeBrowserHost(turnId: string): void {
    this.#browserHosts.get(turnId)?.close();
    this.#browserHosts.delete(turnId);
  }

  /**
   * Cancels a session's active turn, or only the named turn when the request
   * names one. The caller says what stopped the turn in `reason`, which becomes
   * the reason on the turn's `turn_canceled` event and is quoted in its run's
   * outcome. A request without one records only that the cancel came through
   * this route, since nothing in the request says who sent it.
   */
  async #cancel(request: Request): Promise<Response> {
    let body: { sessionId?: unknown; turnId?: unknown; reason?: unknown };
    try {
      body = await request.json();
    } catch {
      return Response.json({ error: "request body is not JSON" }, {
        status: 400,
      });
    }
    if (typeof body.sessionId !== "string") {
      return Response.json({ error: "sessionId is required" }, { status: 400 });
    }
    if (body.turnId !== undefined && typeof body.turnId !== "string") {
      return Response.json({ error: "turnId, when given, must be a string" }, {
        status: 400,
      });
    }
    if (
      body.reason !== undefined &&
      (typeof body.reason !== "string" || body.reason.trim() === "")
    ) {
      return Response.json({
        error: "reason, when given, must be a non-empty string",
      }, { status: 400 });
    }
    const response = await this.#service.cancelTurn(
      crypto.randomUUID(),
      body.sessionId,
      body.turnId,
      body.reason ?? "canceled by a request to the console",
    );
    return response.ok
      ? Response.json(response.result)
      : chatErrorResponse(response);
  }

  /**
   * Takes the person's answer to one action the model asked their client to
   * perform: a final action's outcome, or a typed command's settlement. The
   * route is the stdio `resolve_client_action` request under HTTP: the body
   * goes to the same service method, which reads it with the same reader, so
   * the two cannot disagree. Its errors carry the code in an `error` object,
   * as the Weaver reads them.
   */
  async #resolveClientAction(request: Request): Promise<Response> {
    let parsed: unknown;
    try {
      parsed = await request.json();
    } catch {
      return Response.json({ error: "request body is not JSON" }, {
        status: 400,
      });
    }
    const response = await this.#service.resolveClientAction(
      crypto.randomUUID(),
      parsed,
    );
    if (response.ok) return Response.json({ ok: true });
    const { code, message } = response.error;
    return Response.json({ error: { code, message } }, {
      status: CHAT_ERROR_STATUS[code],
    });
  }

  /**
   * One read of the pattern index, signed with this server's fabric identity.
   * The page holds no key and reaches no other host: it names a function from
   * `INDEX_FUNCTIONS` and this composes the request, so what the index sees is
   * the operator's own identity and nothing the page could have addressed
   * elsewhere. The route sits under `/api/`, so the `Host` gate has already
   * refused a request that addressed this server by another name.
   */
  async #indexCall(request: Request): Promise<Response> {
    const factory = this.#patternIndexClientFactory;
    if (factory === undefined) {
      return Response.json({ error: NO_PATTERN_INDEX }, { status: 404 });
    }
    let parsed: unknown;
    try {
      parsed = await request.json();
    } catch {
      return Response.json({ error: "request body is not JSON" }, {
        status: 400,
      });
    }
    const envelope: { fn?: unknown; body?: unknown } = isObjectOrArray(parsed)
      ? parsed
      : {};
    if (!isIndexFunction(envelope.fn)) {
      return Response.json({
        error: `fn must be one of ${INDEX_FUNCTIONS.join(", ")}`,
      }, { status: 400 });
    }
    const body: Record<string, unknown> = isObjectOrArray(envelope.body)
      ? envelope.body as Record<string, unknown>
      : {};
    if (envelope.fn === "getPattern" && typeof body.patternId !== "string") {
      return Response.json({ error: "patternId is required" }, { status: 400 });
    }
    try {
      const client = await factory();
      return Response.json(await callPatternIndex(client, envelope.fn, body));
    } catch (error) {
      return this.#indexFailure(error, "index proxy");
    }
  }

  /**
   * One vote on a pattern, recorded against the index under this server's
   * fabric identity. The caller supplies a pattern id and a verdict and
   * nothing else: the event is composed here, from the same verdict mapping
   * the `record_feedback` tool records through, so the two surfaces cannot
   * come to vote differently.
   *
   * This dedicated write route leaves `#indexCall`'s allowlist read-only.
   */
  async #indexFeedback(request: Request): Promise<Response> {
    const factory = this.#patternIndexClientFactory;
    if (factory === undefined) {
      return Response.json({ error: NO_PATTERN_INDEX }, { status: 503 });
    }
    let parsed: unknown;
    try {
      parsed = await request.json();
    } catch {
      return Response.json({ error: "request body is not JSON" }, {
        status: 400,
      });
    }
    const { patternId, verdict } = (isObjectOrArray(parsed) ? parsed : {}) as {
      patternId?: unknown;
      verdict?: unknown;
    };
    if (typeof patternId !== "string" || patternId === "") {
      return Response.json({ error: "patternId is required" }, { status: 400 });
    }
    const eventType = feedbackEventType(verdict);
    if (eventType === undefined) {
      return Response.json({ error: 'verdict must be "up" or "down"' }, {
        status: 400,
      });
    }
    try {
      const client = await factory();
      const recorded = await recordPatternFeedback(client, {
        patternId,
        eventType,
      });
      return recorded.ok
        ? Response.json({ patternId, eventType, recordedBy: client.did })
        : Response.json({ error: recorded.message }, { status: 502 });
    } catch (error) {
      return this.#indexFailure(error, "index feedback");
    }
  }

  /**
   * Retracts one owned generation through the index's existing authorization
   * and successor checks. Identity and timestamps come from the signed call
   * and index receipt, while the caller supplies only the two ids and reason.
   */
  async #indexRetract(request: Request): Promise<Response> {
    const factory = this.#patternIndexClientFactory;
    if (factory === undefined) {
      return Response.json({ error: NO_PATTERN_INDEX }, { status: 503 });
    }
    let parsed: unknown;
    try {
      parsed = await request.json();
    } catch {
      return Response.json({ error: "request body is not JSON" }, {
        status: 400,
      });
    }
    const { patternId, successorPatternId, reason } =
      (isObjectOrArray(parsed) ? parsed : {}) as {
        patternId?: unknown;
        successorPatternId?: unknown;
        reason?: unknown;
      };
    if (typeof patternId !== "string" || patternId.trim() === "") {
      return Response.json({ error: "patternId is required" }, { status: 400 });
    }
    if (
      typeof successorPatternId !== "string" || successorPatternId.trim() === ""
    ) {
      return Response.json({
        error:
          "successorPatternId is required: retraction needs an existing same-owner direct successor; standalone deletion is not supported",
      }, {
        status: 400,
      });
    }
    if (typeof reason !== "string" || reason.trim() === "") {
      return Response.json({ error: "reason is required" }, { status: 400 });
    }
    try {
      const client = await factory();
      return Response.json(
        await client.retractPattern({
          patternId,
          successorPatternId,
          reason,
        }),
      );
    } catch (error) {
      return this.#indexFailure(error, "index retraction");
    }
  }

  /**
   * Renders one failed index call for whoever asked. The index's own status is
   * passed through when it named a fault in the request — a pattern that is
   * not there, an identity it will not take — and anything else reads as this
   * server failing to reach it.
   *
   * Only the typed index error's stable message crosses the wire. A
   * `PatternIndexError`'s detail is the index's body, which is not what an
   * operator page renders; and a host-side failure — an unreadable identity
   * keyfile among them — can name paths this machine's operator configured,
   * which the caller has no business reading. `where` says which route was
   * being served, for the log alone.
   */
  #indexFailure(error: unknown, where: string): Response {
    const failure = patternIndexFailure(error);
    if (failure !== undefined) {
      return Response.json({ error: failure.error }, {
        status: failure.status,
      });
    }
    // The generic answer promises the log carries the detail, so it must.
    console.error(`${where} failed host-side:`, error);
    return Response.json(
      { error: "the index request failed on this server; see its log" },
      { status: 502 },
    );
  }

  /**
   * Opens one event stream. The backfill is read after the stream is
   * registered, so an envelope emitted in between is buffered rather than
   * lost, and written in sequence order once the backfill has been sent.
   */
  #events(url: URL): Response {
    if (this.#streamsEnded) {
      return stoppingResponse();
    }
    const sessionId = url.searchParams.get("sessionId") ?? undefined;
    let afterSequence: number | undefined;
    try {
      afterSequence = parseAfterSequence(url.searchParams.get("afterSequence"));
    } catch (error) {
      return Response.json({
        error: describeFailure(error),
      }, { status: 400 });
    }
    const resumeFrom = afterSequence ?? 0;
    let client: StreamClient | undefined;
    const stream = new ReadableStream<Uint8Array>({
      start: (controller) => {
        client = {
          controller,
          ...(sessionId !== undefined ? { sessionId } : {}),
          deliveredSequence: resumeFrom,
          ready: false,
          pending: [],
        };
        this.#clients.add(client);
        controller.enqueue(encoder.encode(": connected\n\n"));
        this.#backfill(client, sessionId, resumeFrom);
      },
      cancel: () => {
        if (client !== undefined) {
          this.#clients.delete(client);
        }
      },
    });
    return new Response(stream, {
      headers: {
        "content-type": "text/event-stream",
        "cache-control": "no-cache",
      },
    });
  }

  #backfill(
    client: StreamClient,
    sessionId: string | undefined,
    afterSequence: number,
  ): void {
    this.#service.listEventsForReplay({
      ...(sessionId !== undefined ? { sessionId } : {}),
      afterSequence,
    }).then(async (replay) => {
      // A result that cannot be read is reported, and the page is told the
      // turn ended all the same, as it is live: ending the stream instead
      // would end it again for every reconnection, before any later event.
      const write = async (envelope: HarnessChatEventEnvelope) => {
        const { sent, failure } = await this.#consoleEnvelope(envelope);
        if (failure !== undefined) {
          console.error(describeFailure(failure.error));
        }
        this.#write(client, sent);
      };
      for (const envelope of envelopesAfter(replay.events, afterSequence)) {
        await write(envelope);
      }
      for (const envelope of envelopesAfter(client.pending, afterSequence)) {
        await write(envelope);
      }
      client.pending.length = 0;
      client.ready = true;
    }).catch((error: unknown) => {
      this.#clients.delete(client);
      // A stream the browser closed first takes the error without throwing,
      // and reports it to no one.
      client.controller.error(error);
    });
  }

  #write(client: StreamClient, envelope: HarnessChatEventEnvelope): void {
    if (!isUndelivered(envelope, client.deliveredSequence)) {
      return;
    }
    if (this.#enqueue(client, encoder.encode(chatEventFrame(envelope)))) {
      client.deliveredSequence = envelope.sequence;
    }
  }

  #enqueue(client: StreamClient, frame: Uint8Array): boolean {
    try {
      client.controller.enqueue(frame);
      return true;
    } catch {
      // A dead controller is dropped rather than retried, so the set of
      // clients cannot grow without bound.
      this.#clients.delete(client);
      return false;
    }
  }
}

const CHAT_ERROR_STATUS: Readonly<Record<HarnessChatError["code"], number>> = {
  invalid_request: 400,
  unknown_action: 404,
  action_resolved: 409,
  protocol_mismatch: 409,
  session_exists: 409,
  session_not_found: 404,
  turn_exists: 409,
  turn_not_found: 404,
  turn_already_running: 409,
  turn_canceled: 409,
  session_closed: 409,
  incomplete_transcript: 409,
  browser_access_required: 409,
  policy_denied: 403,
  "provider-configuration-required": 503,
  "provider-auth-required": 503,
  "provider-mismatch": 409,
  "provider-unavailable": 503,
  internal_error: 500,
};

/** The response carrying `error`, with the status its code maps to. */
const chatErrorJson = (error: HarnessChatError): Response =>
  Response.json(
    { error: error.message, code: error.code },
    { status: CHAT_ERROR_STATUS[error.code] },
  );

const chatErrorResponse = (response: HarnessChatResponse): Response =>
  response.ok ? Response.json(response.result) : chatErrorJson(response.error);

/**
 * Carries resolved console configuration into each interactive chat session.
 */
export const createConsoleInteractiveServiceOptions = (
  config: ConsoleConfig,
  modelOptions: CreateHarnessPromptLoopOptions,
  onEvent: HarnessInteractiveChatEventListener,
  sessionStore?: HarnessChatSessionStore,
): CreateHarnessInteractiveChatServiceOptions => ({
  basePromptLoopOptions: {
    ...harnessSessionEngineOptions(config),
    ...modelOptions,
  },
  ...(config.systemPrompt !== undefined
    ? { systemPrompt: config.systemPrompt }
    : {}),
  ...(modelOptions.credentialOwner !== undefined
    ? { credentialOwner: modelOptions.credentialOwner }
    : {}),
  ...(sessionStore !== undefined ? { sessionStore } : {}),
  // Console turn ids are process-generated UUIDs and name the durable run
  // directory that its result route reads. Other interactive transports keep
  // their existing run-id policy.
  runIdForTurn: (_sessionId, turnId) => turnId,
  onEvent,
});

/**
 * The lines naming what a turn's sandbox depends on, printed at startup for
 * the same reason the posture is. The first names the driver and whether the
 * environment named it or the platform defaulted to it.
 *
 * The rest is the `runsc` binary, the rootfs and the CFC policy the
 * selection settled on; for a named `runsc`, an unnamed binary is looked for
 * on `PATH`, and an unnamed rootfs is the driver's own default, when a turn
 * resolves them.
 */
export const consoleSandboxBanner = (
  config: ConsoleConfig,
): readonly string[] => [
  `  sandbox:    ${consoleSandboxLine(config)}`,
  `  runsc:      ${config.sandboxRunscBinary ?? "runsc, on PATH"}`,
  `  rootfs:     ${config.sandboxRootfs ?? "(the driver's default)"}`,
  `  policy:     ${
    config.sandboxCfcPolicy ??
      (runscWithoutPolicyRefusesTurns(consoleTurnEnforcementMode(config))
        ? `(none: every turn is refused at ${
          consoleTurnEnforcementMode(config)
        })`
        : "(none: runsc runs without --cfc)")
  }`,
];

/**
 * Helper for `consoleSandboxBanner()`, which names the driver a console's
 * turns run on and how it was selected: named in the environment, or the
 * platform's default. A configuration that carries no selection names the
 * driver alone.
 */
const consoleSandboxLine = (config: ConsoleConfig): string => {
  const driver = "runsc, the direct driver";
  return config.sandboxRuntimeChoice === undefined
    ? driver
    : `${driver}; ${sandboxRuntimeChoiceReason(config.sandboxRuntimeChoice)}`;
};

/**
 * The directories the server creates before it serves: the workspace and the
 * artifact root.
 */
export const consoleDataDirectories = (
  config: Pick<ConsoleConfig, "workspace" | "artifactRoot">,
): readonly string[] => [config.workspace, config.artifactRoot];

/**
 * What the server prints once it is listening: its address, the fabric it
 * runs against, the index and registry, the posture, what a turn's sandbox
 * depends on ({@link consoleSandboxBanner}), and where its state lives.
 */
export const consoleStartupBanner = (
  config: ConsoleConfig,
): readonly string[] => [
  `\n  cf-harness console: http://${HOSTNAME}:${config.port}`,
  `  space:      ${config.fabricSession.space}`,
  `  fabric:     ${config.fabricSession.apiUrl}`,
  `  index:      ${config.patternIndex?.baseUrl ?? "(not configured)"}`,
  `  skills:     ${config.skillsSh?.baseUrl ?? "(not configured)"}`,
  ...harnessFabricSessionPostureBanner(config.fabricSession),
  ...consoleSandboxBanner(config),
  `  workspace:  ${config.workspace}`,
  `  artifacts:  ${config.artifactRoot}`,
  `  agent runs: ${config.agentRunsRoot ?? "(not read)"}\n`,
];

/** A console that is serving, as {@link startConsoleServer} returns it. */
export interface ConsoleServing {
  /** Where it listens: the port the system picked, for a port of `0`. */
  readonly addr: Deno.NetAddr;

  /**
   * Stops serving, and resolves once {@link closeConsole} has canceled every
   * running turn, let it settle, released its Fabric runtimes, and closed the
   * session store. SIGINT and SIGTERM stop serving the same way, and then end
   * the process with the signal's exit status.
   */
  shutdown(): Promise<void>;
}

/**
 * Cancels every running turn, the way a person's cancel does, reporting a
 * cancel that fails rather than rejecting.
 */
const cancelRunningTurns = async (
  service: Pick<HarnessInteractiveChatService, "status" | "cancelTurn">,
): Promise<void> => {
  const canceled = await Promise.allSettled(
    service.status().sessions.flatMap((session) =>
      session.status === "turn_running"
        ? [
          service.cancelTurn(
            "console-shutdown",
            session.sessionId,
            session.activeTurnId,
            "process_interrupted",
          ),
        ]
        : []
    ),
  );
  for (const outcome of canceled) {
    if (outcome.status === "rejected") {
      console.error(describeFailure(outcome.reason));
    }
  }
};

/**
 * What a console does once it has stopped serving. Every running turn is
 * canceled and settles first, since a turn writes to the session store as it
 * ends; then the sessions' Fabric runtimes, which hold sessions open with the
 * fabric, are released, and only then is the store closed. A cancel, a
 * release or a store close that fails is reported, as a request that fails
 * is, rather than thrown at a caller that may not be waiting for it.
 */
export const closeConsole = async (
  service: Pick<
    HarnessInteractiveChatService,
    "status" | "cancelTurn" | "releaseFabricRuntimes"
  >,
  sessionStore?: Pick<HarnessChatSessionStore, "close">,
): Promise<void> => {
  // A turn left running would hold the store open for as long as it ran.
  await cancelRunningTurns(service);
  for (
    const close of [
      () => service.releaseFabricRuntimes(),
      () => sessionStore?.close?.(),
    ]
  ) {
    try {
      await close();
    } catch (error) {
      console.error(describeFailure(error));
    }
  }
};

/**
 * Answers `request` with the server `ready` settles on, or refuses it once
 * `ready` says there will be none. The refusal is quiet: the failed start is
 * its caller's to report, once, rather than once per request that waited.
 */
export const answerWhenReady = async (
  ready: Promise<Pick<ConsoleServer, "handle"> | undefined>,
  request: Request,
): Promise<Response> =>
  await (await ready)?.handle(request) ??
    new Response("the console did not start", { status: 503 });

/**
 * Builds the service and starts serving. The fabric session and the pattern
 * index reach the engine as resolved configuration on the base prompt-loop
 * options: `CreateHarnessPromptLoopOptions` extends the engine's options,
 * which extend the config resolver's, and the interactive service spreads this
 * object into every turn — so what is set here holds for the whole session,
 * and the engine builds both lazily-cached client factories from it. A flag
 * that takes a value but was given none is refused first, so `--port --help`
 * throws; only then, where `args` ask for help, it prints the usage instead
 * and serves nothing. `host` says what applies where `env` names no sandbox
 * runtime, as it does for `resolveConsoleConfig()`.
 *
 * Returns the console it serves, or `undefined` where it printed the usage
 * instead.
 */
export const startConsoleServer = async (
  args: readonly string[] = Deno.args,
  env: Record<string, string | undefined> = Deno.env.toObject(),
  cwd: string = Deno.cwd(),
  launchHealth?: ConsoleObservedLaunchHealth,
  host: ConsoleHost = {},
): Promise<ConsoleServing | undefined> => {
  // A flag with no value first: the `-h` it leaves behind is not a question.
  refuseFlagsWithoutValue(args, CONSOLE_STRING_FLAGS);
  const help = consoleHelpText(args);
  if (help !== undefined) {
    console.log(help);
    return undefined;
  }
  const resolved = await resolveConsoleConfig(args, env, cwd, host);
  for (const directory of consoleDataDirectories(resolved)) {
    await Deno.mkdir(directory, { recursive: true });
  }
  const modelOptions = await resolveConsoleModelOptions(resolved, env);

  // The server binds before anything else starts, so that the port a server
  // given port 0 listens on is the one its host gate, health report and
  // banner name. A request that arrives while the session store is still
  // being read waits for the server that is to answer it, and is refused if
  // there is to be none: the start's failure is its caller's to report.
  const ready = Promise.withResolvers<ConsoleServer | undefined>();
  const httpServer = Deno.serve({
    hostname: HOSTNAME,
    port: resolved.port,
    // The banner below says where it listens, once it can answer.
    onListen: () => {},
    onError: (error) => {
      console.error(describeFailure(error));
      return new Response("internal error", { status: 500 });
    },
  }, (request) => answerWhenReady(ready.promise, request));
  const { port } = httpServer.addr;
  const config = {
    ...resolved,
    port,
    healthFacts: resolved.healthFacts.map((fact) =>
      fact.name === "port" ? { ...fact, value: String(port) } : fact
    ),
  };
  let sessionStore: HarnessChatSessionStore | undefined;
  let server: ConsoleServer;
  try {
    sessionStore = config.sessionDbPath === undefined
      ? undefined
      : await openSessionStore(config.sessionDbPath);
    // Built afresh per use, as in the constructor: see there.
    const indexFactory = config.patternIndex === undefined
      ? undefined
      : createHarnessPatternIndexClientFactory(
        config.patternIndex,
        config.fabricSession.identityKeyPath,
      );
    server = new ConsoleServer(
      config,
      (onEvent) =>
        createHarnessInteractiveChatService(
          createConsoleInteractiveServiceOptions(
            config,
            modelOptions,
            onEvent,
            sessionStore,
          ),
        ),
      indexFactory,
      createConsoleHealth(
        config,
        launchHealth,
        modelOptions,
        env,
        indexFactory,
        host,
      ),
      consoleCodexStatusReader(config, modelOptions),
    );
    await server.service.initializeFromStore();
  } catch (error) {
    ready.resolve(undefined);
    await httpServer.shutdown();
    await sessionStore?.close?.();
    throw error;
  }
  ready.resolve(server);
  for (const line of consoleStartupBanner(config)) {
    console.log(line);
  }

  const beat = setInterval(() => server.ping(), PING_INTERVAL_MS);
  // New connections are refused first, so no stream opens after the open
  // ones are ended. Running turns are canceled before the streams end, since
  // ending them closes the browser hosts a turn may be acting through; a turn
  // that a request still being answered starts is canceled once serving has
  // finished.
  const stop = async () => {
    const stopping = httpServer.shutdown();
    const canceling = cancelRunningTurns(server.service);
    server.endStreams();
    await Promise.all([stopping, canceling]);
  };
  // Ctrl-C, or a supervisor's SIGTERM, stops serving as `shutdown()` does,
  // so the session store is closed rather than abandoned, and then ends the
  // process as the signal would have. The listeners go at once, so that a
  // second signal, sent because shutting down takes too long, ends the
  // process the way it would have without them.
  const exit = host.exit ?? ((code: number) => Deno.exit(code));
  const unregisterSignals = registerCfHarnessSignalHandler(
    ["SIGINT", "SIGTERM"],
    async (signal) => {
      unregisterSignals();
      try {
        await stop();
        await closed;
      } finally {
        exit(signalExitCode(signal));
      }
    },
    host.signals,
  );
  const closed = httpServer.finished.then(() => {
    clearInterval(beat);
    unregisterSignals();
    return closeConsole(server.service, sessionStore);
  });
  return {
    addr: httpServer.addr,
    shutdown: async () => {
      await stop();
      await closed;
    },
  };
};

// Running the file serves; importing it (the tests do) serves nothing.
if (import.meta.main) {
  try {
    await startConsoleServer();
  } catch (error) {
    // A misconfigured server is an operator's problem to fix, and the message
    // is the whole of what they need; the stack behind it is noise.
    console.error(describeFailure(error));
    Deno.exit(1);
  }
}
