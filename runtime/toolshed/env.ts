import * as Path from "@std/path";

import { z } from "zod";
import { parseReleaseTime } from "@commonfabric/runner/pattern-release-time";
import {
  isLoopbackHostname,
  readHttpOrigin,
  readMemoryUrl,
} from "@commonfabric/runner/space-host";

// Parse CLI args for --port (needed because deno --watch doesn't pass env vars)
function parseCliArgs(args: readonly string[]): Record<string, string> {
  const overrides: Record<string, string> = {};
  for (const arg of args) {
    if (arg.startsWith("--port=")) {
      overrides.PORT = arg.split("=")[1];
    }
  }
  return overrides;
}

/**
 * Results in `true` (on), `false` (off), or `undefined` (default).
 */
function flagValue() {
  return z.string().default("default").transform((v) => {
    switch (v) {
      case "default":
        return undefined;
      case "false":
        return false;
      default:
        return true;
    }
  });
}

/**
 * Strict boolean env flag: only "true"/"1" enable; "false", unset, or anything
 * else disable. Avoids z.coerce.boolean()'s footgun where `Boolean("false")` is
 * `true`, which would turn a flag ON when the operator set it to "false".
 */
function boolFlag() {
  return z.string().default("false").transform((v) =>
    v === "true" || v === "1"
  );
}

/**
 * The origin `API_INTERNAL_URL=self` names: this process's own listener,
 * `HOST` and `PORT` as a loopback or literal address. A wildcard or loopback
 * bind is reached on the loopback literal of its family, since `localhost`
 * may resolve to the other one; any other address is itself.
 */
function selfApiOrigin(host: string, port: number): string {
  const bare = host.replace(/^\[|\]$/g, "");
  const name = bare === "0.0.0.0" || bare === "localhost" ||
      /^127(?:\.\d{1,3}){3}$/.test(bare)
    ? "127.0.0.1"
    : bare === "::" || bare === "::1"
    ? "[::1]"
    : bare.includes(":")
    ? `[${bare}]`
    : bare;
  return `http://${name}:${port}`;
}

/**
 * How far `TOOLSHED_RELEASED_AT` may run ahead of this host's clock: the
 * allowance for skew between the host that deploys and the hosts that run. A
 * deploy states the time it happens and starts its instances after it, so a
 * time further ahead is a clock or a typo. Every piece that adopted a release
 * stamped with it would read every correct release after it as earlier, and
 * stay where it is until a deploy stated a later time still.
 */
const RELEASED_AT_CLOCK_SKEW_MS = 5 * 60_000;

/** The values of ENV that mark a local development or test server. */
const TEST_ENVIRONMENTS = new Set(["development", "test"]);

// NOTE: This is where we define the environment variable types and defaults.
// Exported so the parsing rules (e.g. OTEL_ENABLED) can be unit-tested without
// going through the module-level singleton below.
export const EnvSchema = z.object({
  ENV: z.string().default("development"),
  HOST: z.string().default("0.0.0.0"),
  PORT: z.coerce.number().default(8000),
  LOG_LEVEL: z.enum([
    "fatal",
    "error",
    "warn",
    "info",
    "debug",
    "trace",
    "silent",
  ]).default("info"),
  // Strict parse (see boolFlag): DISABLE_LOG_REQ_RES=false now means "log req/res",
  // matching operator intent. Previously z.coerce.boolean() turned "false" into true.
  DISABLE_LOG_REQ_RES: boolFlag(),
  CACHE_DIR: z.string().default("./cache"),

  //
  // OpenTelemetry Configuration
  //

  // Strict parse (see boolFlag): only "true"/"1" enable telemetry; "false"/unset
  // disable it. z.coerce.boolean() would wrongly enable on the string "false".
  OTEL_ENABLED: boolFlag(),
  OTEL_SERVICE_NAME: z.string().default("toolshed"),
  OTEL_EXPORTER_OTLP_ENDPOINT: z.string().default("http://localhost:4318"),
  // Wired into the provider in lib/otel.ts via samplerFromEnv(). The OTel JS SDK
  // does not auto-read these from the environment under Deno, so we build the
  // Sampler explicitly. Supported values: always_on (default), always_off,
  // traceidratio, parentbased_always_on, parentbased_always_off,
  // parentbased_traceidratio. OTEL_TRACES_SAMPLER_ARG is the ratio for the
  // *ratio variants. Defaults (always_on / 1.0) keep 100% sampling.
  // Trace-based distinct counts depend on full sampling: the active user count
  // reads the enduser.id attribute on the memory spans, and a ratio sampler
  // drops people from that count instead of thinning it proportionally.
  // See docs/features/active-user-counting.md.
  OTEL_TRACES_SAMPLER: z.string().default("always_on"),
  OTEL_TRACES_SAMPLER_ARG: z.string().default("1.0"),

  //
  // (/routes/ai/llm) Environment variables for LLM Providers
  //

  CFTS_AI_LLM_ANTHROPIC_API_KEY: z.string().default(""),
  CFTS_AI_LLM_GROQ_API_KEY: z.string().default(""),
  CFTS_AI_LLM_OPENAI_API_KEY: z.string().default(""),
  CFTS_AI_LLM_GOOGLE_APPLICATION_CREDENTIALS: z.string().default(""),
  CFTS_AI_LLM_GOOGLE_VERTEX_PROJECT: z.string().default(""),
  CFTS_AI_LLM_GOOGLE_VERTEX_LOCATION: z.string().default(""),
  // The gateway is reachable only on Tailscale; toolshed falls back cleanly
  // when the URL is unreachable (see `loadGatewayModels` in routes/ai/llm/models.ts).
  CFTS_AI_GATEWAY_URL: z.string().default("https://llm.stage.commontools.dev"),

  /**
   * FAL AI API Key
   *   * /routes/ai/img
   *   * /routes/ai/voice
   */
  FAL_API_KEY: z.string().default(""),

  /**
   * Jina API Key
   *   * /routes/agent-tools/web-read
   *   * /routes/link-preview
   */
  JINA_API_KEY: z.string().default(""),

  //
  // Memory Store
  //
  //  - MEMORY_DIR is used by toolshed to access sqlite files for common-memory
  //    (directory mode - default, backwards compatible)
  //  - DB_PATH is an optional absolute path to a single SQLite database file
  //    holding every space (single-file mode - takes precedence over MEMORY_DIR)
  //  - MEMORY_URL is used by toolshed to connect to memory endpoint
  //  - MEMORY_PUBLIC_URL is where this deployment's clients open Memory, for a
  //    deployment that puts a memory router in front of its toolsheds. It is
  //    published on /api/meta and in the shell page. MEMORY_URL is this
  //    server's own, host-internal address and is never published. Empty:
  //    clients open Memory on the API host. A value that is not an HTTP or
  //    HTTPS origin refuses startup, and an http:// one that is not loopback
  //    is warned about, since an https page cannot open its socket.
  //

  MEMORY_DIR: z.string().default(
    new URL(`./cache/memory/`, Path.toFileUrl(`${Deno.cwd()}/`)).href,
  ),
  DB_PATH: z.string().refine(
    (path) => !path || Path.isAbsolute(path),
    { message: "DB_PATH must be an absolute path" },
  ).optional(),
  MEMORY_URL: z.string().default("http://localhost:8000"),
  MEMORY_PUBLIC_URL: z.string().default("").transform((value, ctx) => {
    const read = readMemoryUrl(value);
    if ("refused" in read) {
      ctx.addIssue({
        code: "custom",
        message: `MEMORY_PUBLIC_URL must be an HTTP or HTTPS origin: ` +
          `${read.refused}`,
      });
      return z.NEVER;
    }
    const memoryUrl = read.memoryUrl;
    if (
      memoryUrl?.protocol === "http:" &&
      !isLoopbackHostname(memoryUrl.hostname)
    ) {
      console.warn(
        `MEMORY_PUBLIC_URL ${memoryUrl.origin} is http://: a shell served ` +
          `over https cannot open its Memory socket.`,
      );
    }
    return memoryUrl?.origin;
  }),

  GOOGLE_CLIENT_ID: z.string().default(""),
  GOOGLE_CLIENT_SECRET: z.string().default(""),

  //
  // Airtable Integration
  //
  //   * /routes/integrations/airtable-oauth
  //

  AIRTABLE_CLIENT_ID: z.string().default(""),
  AIRTABLE_CLIENT_SECRET: z.string().default(""),

  //
  // GitHub Integration
  //
  //   * /routes/integrations/github-oauth
  //

  GITHUB_CLIENT_ID: z.string().default(""),
  GITHUB_CLIENT_SECRET: z.string().default(""),

  //
  // Notion Integration
  //
  //   * /routes/integrations/notion-oauth
  //

  NOTION_CLIENT_ID: z.string().default(""),
  NOTION_CLIENT_SECRET: z.string().default(""),

  //
  // Linear Integration
  //
  //   * /routes/integrations/linear-oauth
  //

  LINEAR_CLIENT_ID: z.string().default(""),
  LINEAR_CLIENT_SECRET: z.string().default(""),

  //
  // Spotify Integration
  //
  //   * /routes/integrations/spotify-oauth
  //

  SPOTIFY_CLIENT_ID: z.string().default(""),
  SPOTIFY_CLIENT_SECRET: z.string().default(""),

  //
  // Discord OAuth Integration
  //
  //   * /routes/integrations/discord-oauth
  //

  DISCORD_CLIENT_ID: z.string().default(""),
  DISCORD_CLIENT_SECRET: z.string().default(""),

  //
  // Strava Integration
  //
  //   * /routes/integrations/strava-oauth
  //

  STRAVA_CLIENT_ID: z.string().default(""),
  STRAVA_CLIENT_SECRET: z.string().default(""),

  // The toolshed's public origin: the one clients dial, the audience every
  // signed invite and inbox request is checked against, the base of the
  // webhook and ingest URLs it returns, sandbox CF_API_URL when
  // SANDBOX_TOOLSHED_URL is unset, and what this process's runtimes record
  // as a space's host and address their own pattern-source, compile and API
  // requests to. API_INTERNAL_URL changes where those requests are sent, not
  // what they are addressed to.
  API_URL: z.string().default("http://localhost:8000"),

  // Where this process's own runtimes send the requests they address to
  // API_URL: pattern-source loads, compiles and HTTP API calls from the
  // serving runtimes and the webhook runtime. Unset, they go to API_URL,
  // which on a deployment leaves through the public path (tailscale serve,
  // nginx) and comes back in, once per fetch of a pattern load's many.
  // `self` is this process's own listener, HOST and PORT (so each instance
  // of a multi-instance host names itself from one shared .env); an HTTP or
  // HTTPS origin is a specific listener of this same process, such as a
  // private address it is bound to. It decides whose bytes this server
  // compiles, so at startup the server sends a probe carrying a one-time
  // token to the origin's /api/meta and refuses to run unless that request
  // arrives at its own listener. Only the transport changes: API_URL stays
  // what is recorded, compared and published (/api/meta, invite audiences,
  // webhook and ingest URLs), and the LLM client keeps calling API_URL
  // (docs/specs/server-side-execution/verification-coverage.md, OW55).
  // Anything but `self`, an origin or unset refuses startup.
  API_INTERNAL_URL: z.string().default("").transform((value, ctx) => {
    const source = value.trim();
    if (source === "") return undefined;
    if (source === "self") return "self" as const;
    const read = readHttpOrigin(source, "API_INTERNAL_URL");
    if ("refused" in read) {
      ctx.addIssue({
        code: "custom",
        message: `API_INTERNAL_URL must be "self" or an HTTP or HTTPS ` +
          `origin: ${read.refused}`,
      });
      return z.NEVER;
    }
    return read.origin.origin;
  }),

  // DEPRECATED: Identity signer passphrase for storage authentication. Unset,
  // a development server signs with a fixed development identity and any
  // other server needs IDENTITY (lib/identity.ts).
  IDENTITY_PASSPHRASE: z.string().default(""),

  // Path to an identity key.
  IDENTITY: z.string().default(""),

  // Space ACL enforcement on the memory v2 server: off | observe | enforce.
  // `observe` evaluates ordinary access and counts/logs would-denies; invalid
  // ACL state and fresh-space genesis violations still block. `enforce` also
  // denies access shortfalls. See runtime/memory/v2/server.ts.
  MEMORY_ACL_MODE: z.enum(["off", "observe", "enforce"]).default("enforce"),
  // Whether a `session.open` may present a UCAN proof chain, resolving the
  // session's capability from the chain's root issuer; on unless set to
  // "false" or "0", and any other spelling refuses startup rather than
  // enable it. See docs/development/EXPERIMENTAL_OPTIONS.md,
  // `sessionOpenProofs`.
  MEMORY_ACL_DELEGATIONS: z.enum(["true", "1", "false", "0"]).default("true")
    .transform((v) => v === "true" || v === "1"),
  // Whether this deployment's memory server offers `cid:` schema documents
  // by reference to clients that opt in (`syncCidReferencesV1`); on unless
  // set to "false" or "0", and any other spelling refuses startup. See
  // docs/development/EXPERIMENTAL_OPTIONS.md, `syncCidReferencesV1`.
  MEMORY_SYNC_CID_REFERENCES: z.enum(["true", "1", "false", "0"]).default(
    "true",
  ).transform((v) => v === "true" || v === "1"),
  // Whether this deployment's memory server respells, once per store as it
  // opens, every stored confidentiality label naming a principal by bare DID
  // as `User{subject}`: on unless set to "false" or "0", and any other
  // spelling refuses startup. See docs/development/EXPERIMENTAL_OPTIONS.md,
  // `MEMORY_RETIRE_BARE_DID_LABELS`.
  MEMORY_RETIRE_BARE_DID_LABELS: z.enum(["true", "1", "false", "0"]).default(
    "true",
  ).transform((v) => v === "true" || v === "1"),
  // Whether this deployment's memory server stores an admitted commit's reads
  // as a digest where nothing reads them afterward
  // (docs/specs/memory-v2/02-storage.md §3.3); on unless set to "false" or
  // "0", and any other spelling refuses startup. Turn it off before rolling
  // back to a version that predates digest-form rows.
  MEMORY_STORE_READS_DIGEST: z.enum(["true", "1", "false", "0"]).default(
    "true",
  ).transform((v) => v === "true" || v === "1"),
  // Whether this deployment's memory server gives up the thread between
  // slices of a watch set's walk, so that one large walk does not hold up
  // every other session; off unless set to "true" or "1", and any other
  // spelling refuses startup. See docs/development/EXPERIMENTAL_OPTIONS.md,
  // `MEMORY_WATCH_WALK_YIELD`.
  MEMORY_WATCH_WALK_YIELD: z.enum(["true", "1", "false", "0"]).default(
    "false",
  ).transform((v) => v === "true" || v === "1"),
  // Client retirement is disabled; reject settings that would enable it.
  MEMORY_MINIMUM_CLIENT_GENERATION: z.literal("0", {
    error:
      "Client retirement is disabled; leave `MEMORY_MINIMUM_CLIENT_GENERATION` unset or set it to `0`",
  }).default("0").transform(() => 0 as const),
  // A tracked private Mode A policy file. Empty leaves the endpoint disabled.
  MEMORY_ROUTER_CONFIG_FILE: z.string().default(""),

  // Bounds for each space's decoded-document cache on the memory v2 server
  // (runtime/memory/v2/engine.ts, DEFAULT_DOCUMENT_CACHE_BUDGET_BYTES): a
  // byte budget in encoded bytes and an entry cap. Unset means the engine's
  // defaults. Raise the budget when /api/health/stats `documentCaches` shows
  // `evictions` climbing for a space that is being read repeatedly. (`int()`
  // is a safe-integer check in zod 4, so a value past 2^53 fails here rather
  // than in the memory server.)
  MEMORY_DOCUMENT_CACHE_BUDGET_BYTES: z.coerce.number().int().positive()
    .optional(),
  MEMORY_DOCUMENT_CACHE_MAX_ENTRIES: z.coerce.number().int().positive()
    .optional(),
  // Bound across every space's document cache on the memory server this
  // process hosts (default DOCUMENT_CACHE_TOTAL_BUDGET_BYTES in
  // runtime/memory/v2/server.ts; one memory server per toolshed process, so
  // in deployment this is the process's bound).
  MEMORY_DOCUMENT_CACHE_TOTAL_BUDGET_BYTES: z.coerce.number().int()
    .positive().optional(),

  // The most slots one client message may stand for on the memory v2 server
  // (runtime/memory/v2.ts, MAX_UNTRUSTED_MESSAGE_SLOTS, default 1,000,000):
  // the places its values fill or leave absent, an array counting its length
  // and a record its members. It bounds the work one message can cost the
  // server. Raise it only for a bounded operation that needs more, such as
  // moving the source of a holder with thousands of members, and unset it
  // afterwards. It can only raise the default (env.test.ts holds the minimum
  // to the constant): a direct client sizes its staged watch-set parts by the
  // default, so a lower limit would refuse a set it sends in parts.
  MEMORY_UNTRUSTED_MESSAGE_SLOTS: z.coerce.number().int().min(1_000_000)
    .optional(),

  // Set ONLY when a trusted reverse proxy sits in front of this process and
  // overwrites X-Forwarded-For. Rate limiting keys on the real TCP peer by
  // default; behind a proxy every caller would otherwise collapse onto the
  // proxy's address and one client could starve everyone. Enabling it without a
  // proxy is worse than leaving it off: the header becomes client-controlled,
  // so a fresh value per request yields a fresh bucket and the limit vanishes.
  RATE_LIMIT_TRUST_FORWARDED_FOR: boolFlag(),

  // Whether `/api/health/collected-memory` answers: it runs a full garbage
  // collection on every thread it measures, pausing each, for whoever asks.
  // Off, the route answers 404. Every server exposes V8's collector at
  // startup either way, for the serving-worker pool to collect a worker
  // before it ends one for its heap. Local development servers and test servers
  // turn it on. On, ENV must be one of TEST_ENVIRONMENTS, so that a server
  // that declares itself staging or production refuses to start with it.
  EXPOSE_GC: boolFlag(),

  // Whether the main thread samples its heap from startup, for the profiles
  // SIGUSR2 writes (`lib/heap-profiles.ts`). Off by default: the sampler's
  // inspector session makes Deno hold each worker the main thread starts
  // about a second for a debugger. The serving workers sample either way.
  HEAP_PROFILE_MAIN_THREAD: boolFlag(),

  // The space this deployment keeps its ingest registry in: channel
  // registrations, their indexes, and Gmail mailbox bindings. Empty means the
  // space named by this deployment's own identity. A space named here must
  // exist already, with an access list naming this deployment's identity as
  // OWNER and nobody else. Pointing it somewhere new on a deployment that has
  // channels leaves them behind, since nothing reads the registry it left.
  INGEST_SERVICE_SPACE: z.string().default(""),

  // Gmail push ingest: POST /api/spaces/:space/ingest-push/gmail, which Cloud
  // Pub/Sub calls with each Gmail `users.watch` notification, and the mailbox
  // proof a mint on the ingest-channel control plane may carry. On only when
  // a service account is set. The service accounts,
  // comma-separated, are the ones a push token may be signed for. The
  // audience is the one the push subscriptions are configured to put on
  // their OIDC tokens; unset, it is the DID of the space the ingest registry
  // is kept in. See docs/features/gmail-push-ingest.md.
  INGEST_GMAIL_PUSH_AUDIENCE: z.string().default(""),
  INGEST_GMAIL_PUSH_SERVICE_ACCOUNTS: z.string().default(""),
  // The OAuth client ids, comma-separated, whose Google ID tokens a mint may
  // present as proof of a mailbox, in place of an access token. Unset, only
  // an access token proves a mailbox.
  INGEST_GMAIL_OAUTH_CLIENT_IDS: z.string().default(""),

  // Comma-separated DIDs with implicit OWNER on every space (e.g. the
  // background service operator identity).
  MEMORY_SERVICE_DIDS: z.string().default(""),

  // Comma-separated DIDs this toolshed admits as delegating peers in place of
  // the memory router directory's toolsheds: on a person's own toolshed, the
  // serving identities of the provider that person chose. They read, through
  // sessions bound to each space's owner or as themselves, and change nothing
  // here. Requires server execution, `MEMORY_ACL_MODE=enforce`, directory
  // storage and no `MEMORY_ROUTER_CONFIG_FILE`; each DID must be a principal's
  // DID that is neither this toolshed's own identity nor in
  // `MEMORY_SERVICE_DIDS`. See
  // docs/specs/memory-v2/04-protocol.md §4.3.13.
  MEMORY_DELEGATING_DIDS: z.string().default(""),

  //
  // State-inspector remote dump endpoint (`cf inspect --remote`).
  //
  // Exposes raw, read-only space SQLite snapshots over HTTP for offline
  // autopsy. This is a STAGING-ONLY debugging tool: it hard-refuses to mount
  // under ENV=production with no override (a productionized form is a separate,
  // access-controlled mechanism — not this endpoint). A space dump is the
  // entire contents of a space, so access is gated by CF1 first-party signature
  // auth + a DID allowlist, and every dump is audit-logged. See
  // routes/storage/memory/memory-dump.index.ts.
  //

  // Master switch. Unset/"false" => the endpoint 404s as if it did not exist.
  // Mounting ALSO requires ENV to be a recognized non-production value
  // (development | test | staging) — unknown/alias envs fail closed. See
  // routes/storage/memory/memory-dump-policy.ts.
  MEMORY_DUMP_ENABLED: flagValue(),
  // Comma-separated DIDs allowed to download dumps, in ADDITION to
  // MEMORY_SERVICE_DIDS. Empty => only MEMORY_SERVICE_DIDS may dump.
  MEMORY_DUMP_DIDS: z.string().default(""),

  // In development, you can optionally proxy the upstream SHELL
  SHELL_URL: z.string().optional(),

  // EXPERIMENTAL_* feature flags are no longer declared here: the runtime
  // construction site reads them through the canonical mapping
  // (`experimentalOptionsWithFollowedPosture` / EXPERIMENTAL_ENV_VARS in
  // @commonfabric/runner runtime-presets), shared with the CLI so the wirings
  // cannot drift (CT-1814), over EXPERIMENTAL_FOLLOWED_POSTURE when set.

  // Git SHA of the deployed commit. Set at deploy time; takes priority over
  // the build-baked SHA (see lib/build-info.ts).
  TOOLSHED_GIT_SHA: z.string().optional(),
  // Source-run build metadata fallback for /api/meta, mirroring the gitSha a
  // compiled binary reads from its baked COMPILED file.
  COMMIT_SHA: z.string().optional(),
  // When this deployment released what it serves, as an RFC 3339 date-time
  // (`@commonfabric/runner/pattern-release-time`), read as milliseconds since
  // the epoch. Set at deploy time to the time of that deploy. The patterns
  // route sends it beside every identity it advertises, which is what keeps a
  // piece from being moved to an earlier release of a system pattern. Empty:
  // identities go out alone, and nothing orders them.
  TOOLSHED_RELEASED_AT: z.string().default("").transform((value, ctx) => {
    if (value === "") return undefined;
    const releasedAt = parseReleaseTime(value);
    if (releasedAt === undefined) {
      ctx.addIssue({
        code: "custom",
        message: "TOOLSHED_RELEASED_AT must be an RFC 3339 date-time with an " +
          `offset, such as 2026-10-16T14:03:00Z: \`${value}\``,
      });
      return z.NEVER;
    }
    if (releasedAt > Date.now() + RELEASED_AT_CLOCK_SKEW_MS) {
      ctx.addIssue({
        code: "custom",
        message: "TOOLSHED_RELEASED_AT is more than five minutes ahead of " +
          `this host's clock, which no deploy that has happened is: \`${value}\``,
      });
      return z.NEVER;
    }
    return releasedAt;
  }),

  //
  // Sandbox Service
  //
  //   * /routes/sandbox/exec
  //

  SANDBOX_SERVICE_URL: z.string().default(
    "https://sandbox.stage.commontools.dev",
  ),

  // URL that sandboxes should use to reach the toolshed API (injected as
  // CF_API_URL into every sandbox exec). Defaults to API_URL if not set.
  // Anything but an HTTP or HTTPS origin, or nothing, refuses startup.
  SANDBOX_TOOLSHED_URL: z.string().default("").transform((value, ctx) => {
    const source = value.trim();
    if (source === "") return undefined;
    const read = readHttpOrigin(source, "SANDBOX_TOOLSHED_URL");
    if ("refused" in read) {
      ctx.addIssue({
        code: "custom",
        message: `SANDBOX_TOOLSHED_URL must be an HTTP or HTTPS origin: ` +
          read.refused,
      });
      return z.NEVER;
    }
    return read.origin.origin;
  }),
}).refine(
  (parsed) => !parsed.EXPOSE_GC || TEST_ENVIRONMENTS.has(parsed.ENV),
  {
    path: ["EXPOSE_GC"],
    message: "EXPOSE_GC=true needs ENV=development or ENV=test",
  },
).transform((parsed) => ({
  ...parsed,
  // Resolved here, where HOST and PORT (the `--port=` override included) are
  // known, so every reader sees a concrete origin or nothing.
  API_INTERNAL_URL: parsed.API_INTERNAL_URL === "self"
    ? selfApiOrigin(parsed.HOST, parsed.PORT)
    : parsed.API_INTERNAL_URL,
}));

export type env = z.infer<typeof EnvSchema>;

/**
 * Parses the server's environment from `variables`, with a `--port=` among
 * `args` overriding `PORT` (needed for `--watch`, which passes no
 * environment). An invalid environment is reported through `error`, field by
 * field, and ends the process through `exit` with status 1.
 */
export function loadEnv(
  variables: Record<string, string>,
  args: readonly string[],
  exit: (code: number) => never,
  error: (...data: unknown[]) => void = console.error,
): env {
  const parsed = EnvSchema.safeParse({ ...variables, ...parseCliArgs(args) });
  if (!parsed.success) {
    error("❌ Invalid env:");
    error(JSON.stringify(parsed.error.flatten().fieldErrors, null, 2));
    return exit(1);
  }
  return parsed.data;
}

const env = loadEnv(Deno.env.toObject(), Deno.args, Deno.exit);

export default env;
