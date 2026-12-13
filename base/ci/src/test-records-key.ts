/**
 * The personal key tool, in one command that finishes the job and two that
 * split it.
 *
 *   <command> setup
 *     Generates a delivery identity, dispatches the minting workflow —
 *     or prints the page to run it in a browser, which is the supported
 *     minimum of a read-only token — then watches until the run delivers
 *     and installs the key where test runs look for it.
 *     It waits as long as the run takes and stops on Ctrl-C; running it
 *     again resumes from wherever it got to. Pass --rotate to mint a
 *     replacement for the key installed here, or --everywhere to revoke
 *     the keys of every machine of the same person as well.
 *
 *   <command> request
 *     The first half alone: store the identity and dispatch the workflow.
 *
 *   <command> collect
 *     The second half alone: install the delivery of a finished run.
 *
 *   <command> uninstall
 *     Takes back everything setup put on the workstation: the key, the
 *     delivery identity, and any export of the key an earlier version of
 *     this tool added to the shell profiles and agent harnesses.
 *
 * With commit access every part is self-service. Without it, a team member
 * dispatches the minting workflow with the requester's recipient and login,
 * and the requester's own command collects the delivery as usual. The
 * minting workflow is the broker's (`KeyBroker`), which the repository
 * running this names along with the `<command>` its people type; one key
 * serves every repository that reports.
 */

import { delay } from "@std/async/delay";
import { exists } from "@std/fs";
import { dirname, join } from "@std/path";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  defaultSpoolRoot,
  type Environment,
  readEnv,
  RECORDS_KEY_FILE_VARIABLE,
  saAssertion,
  STORE_WRITE_SCOPE,
} from "@commonfabric/test-support/records";
import {
  generateIdentity,
  type KeyDeliveryIdentity,
  open as openSealed,
  recipientFingerprint,
  type SealedBox,
} from "./test-records-crypto.ts";
import {
  configDir,
  type KeyBroker,
  legacyConfigDir,
  movedKeyPath,
  parsePersonalKeyFile,
  parseRevocation,
  type PersonalKeyFile,
  type Revocation,
  revocationInput,
} from "./personal-key.ts";
import { type Json, objectOf } from "./json.ts";
import { readZip } from "./test-records-zip.ts";
import {
  type AgentConfigRemoval,
  type AgentConfigUpdate,
  reexportFromAgentConfigs,
  unexportFromAgentConfigs,
} from "./test-records-agent-config.ts";
import {
  reexportFromProfiles,
  unexportFromProfiles,
} from "./test-records-shell-config.ts";

const API = "https://api.github.com";

/** How often the watch asks GitHub what the minting run is doing. */
const POLL_INTERVAL_MS = 5_000;

/** Runs per listing page; a hundred is what the API will serve. */
const RUNS_PER_PAGE = 100;

/**
 * How far back a search looks when nothing narrower bounds it. A
 * delivery artifact is kept for seven days, and the extra day covers the
 * two clocks disagreeing.
 */
const DELIVERY_WINDOW_MS = 8 * 24 * 60 * 60 * 1_000;

/**
 * A failure whose message is the whole report. Everything a person can
 * hit — no token, a refused dispatch, a run that failed, a delivery that
 * expired — is raised as one of these and printed as a message; anything
 * else keeps its stack, because a stack is the report for a bug in this
 * tool.
 */
export class KeyToolError extends Error {
  override name = "KeyToolError";
}

/** A GitHub token, and where it was found. */
export interface GithubToken {
  /** What a person would look at to find it, such as `GH_TOKEN`. */
  source: string;
  token: string;
}

/** What the two commands reach outside the process through, injectable so
 * tests run them against stubs. */
export interface KeyToolDeps {
  /** Whose minting workflow mints the key. */
  broker: KeyBroker;

  env: Environment;
  fetchImpl: typeof fetch;

  /** Every GitHub token this workstation offers, in the order to try them. */
  githubTokens: () => Promise<GithubToken[]>;

  /** Waits out one polling interval. */
  pause: () => Promise<void>;
}

/** Runs a command for its output; injectable so tests run no commands. */
export type CommandRunner = (
  command: string,
  args: string[],
  env?: Record<string, string>,
) => Promise<{ code: number; stdout: Uint8Array }>;

/**
 * Runs a command with `env` added to its environment, collecting its
 * exit code and standard output and discarding its standard error.
 */
export const runCommand: CommandRunner = (command, args, env) =>
  new Deno.Command(command, {
    args,
    stdout: "piped",
    stderr: "null",
    ...(env !== undefined ? { env } : {}),
  }).output();

/** The variables that hold a GitHub token, in the order `gh` reads them. */
const TOKEN_VARIABLES = ["GH_TOKEN", "GITHUB_TOKEN"];

/**
 * The GitHub tokens to try: each variable's, then the one the `gh`
 * command line stores for github.com. `gh` is asked with those variables
 * emptied, because it answers with a variable's token whenever one is
 * set, and a stale token left in a variable would otherwise hide the
 * stored one. A token found twice is listed once.
 */
export async function defaultGithubTokens(
  env: Environment = Deno.env.get,
  run: CommandRunner = runCommand,
): Promise<GithubToken[]> {
  const tokens: GithubToken[] = [];
  const add = (source: string, token: string | undefined) => {
    const trimmed = token?.trim() ?? "";
    if (trimmed.length === 0) return;
    if (tokens.some((found) => found.token === trimmed)) return;
    tokens.push({ source, token: trimmed });
  };
  for (const name of TOKEN_VARIABLES) add(name, readEnv(name, env));
  try {
    const { code, stdout } = await run(
      "gh",
      ["auth", "token", "--hostname", "github.com"],
      Object.fromEntries(TOKEN_VARIABLES.map((name) => [name, ""])),
    );
    if (code === 0) {
      add("`gh auth token`", new TextDecoder().decode(stdout));
    }
  } catch {
    // A workstation without `gh` offers only what the variables hold.
  }
  return tokens;
}

/**
 * The wiring the command line runs against, minting through `broker` and
 * waiting out each polling interval through `wait`.
 */
export function defaultDeps(
  broker: KeyBroker,
  wait: (ms: number) => Promise<void> = delay,
): KeyToolDeps {
  return {
    broker,
    env: Deno.env.get,
    fetchImpl: fetch,
    githubTokens: () => defaultGithubTokens(),
    pause: () => wait(POLL_INTERVAL_MS),
  };
}

/** The configuration directory, which a workstation with no home lacks. */
function keyDir(deps: KeyToolDeps): string {
  const dir = configDir(deps.broker.names, deps.env);
  if (dir === undefined) {
    throw new KeyToolError("Neither XDG_CONFIG_HOME nor HOME is set.");
  }
  return dir;
}

function identityPath(deps: KeyToolDeps): string {
  return join(keyDir(deps), deps.broker.names.identityFile);
}

function keyPath(deps: KeyToolDeps): string {
  return join(keyDir(deps), deps.broker.names.file);
}

/** Where a delivered key is written before it is put in place. */
function stagedKeyPath(deps: KeyToolDeps): string {
  return `${keyPath(deps)}.new`;
}

/**
 * The statuses GitHub answers a token with that may not do what was
 * asked: one that has expired, one that may only read, and one that
 * cannot see the repository.
 */
const REFUSALS = [401, 403, 404];

/**
 * Makes a GitHub API request with each of a person's tokens in turn,
 * going on to the next while GitHub refuses one, and answers with the
 * first response that is not a refusal, or with the last refusal. A
 * refused request did nothing, so asking again with another token cannot
 * do anything twice.
 */
async function github(
  deps: KeyToolDeps,
  tokens: readonly [string, ...string[]],
  method: string,
  path: string,
  body?: unknown,
): Promise<Response> {
  for (let index = 0;; index += 1) {
    let response: Response;
    try {
      response = await deps.fetchImpl(`${API}${path}`, {
        method,
        headers: {
          accept: "application/vnd.github+json",
          authorization: `Bearer ${tokens[index]}`,
          ...(body !== undefined ? { "content-type": "application/json" } : {}),
        },
        ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
      });
    } catch (error) {
      throw new KeyToolError(
        `Cannot reach ${API}: ${describeFailure(error)}`,
      );
    }
    if (index === tokens.length - 1 || !REFUSALS.includes(response.status)) {
      return response;
    }
    await response.text();
  }
}

/**
 * A mint this machine asked for whose key is not installed yet: the
 * identity the key is sealed to, and what the mint revokes first.
 *
 * Its file lasts until the key is installed, so any command run before
 * then takes up the same mint, asking for the same revocation. The next
 * mint gets an identity of its own. The one before it sat beside the key
 * being replaced, and whatever exposed the one may have exposed the
 * other.
 */
interface PendingMint {
  identity: KeyDeliveryIdentity;
  revocation: Revocation;
}

/** The stored mint; a file holding none is reported, never replaced. */
async function pendingMint(
  deps: KeyToolDeps,
): Promise<PendingMint | undefined> {
  const path = identityPath(deps);
  let stored: Json;
  try {
    stored = JSON.parse(await Deno.readTextFile(path));
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return undefined;
    throw new KeyToolError(`Cannot read ${path}: ${describeFailure(error)}`);
  }
  const { recipient, privateKey, revoke } = objectOf(stored) ?? {};
  if (typeof recipient !== "string" || typeof privateKey !== "string") {
    throw new KeyToolError(`${path} holds no delivery identity`);
  }
  // A file an earlier version wrote does not say what to revoke, and is
  // only taken up where there is no key to replace.
  const revocation = typeof revoke === "string"
    ? parseRevocation(revoke)
    : undefined;
  return {
    identity: { recipient, privateKey },
    revocation: revocation ?? "none",
  };
}

/** Starts a mint revoking `revocation`, for an identity of its own. */
async function newMint(
  deps: KeyToolDeps,
  revocation: Revocation,
): Promise<PendingMint> {
  const identity = await generateIdentity();
  const path = identityPath(deps);
  await Deno.mkdir(keyDir(deps), { recursive: true });
  await Deno.writeTextFile(
    path,
    JSON.stringify(
      { ...identity, revoke: revocationInput(revocation) },
      null,
      2,
    ) + "\n",
    { mode: 0o600 },
  );
  console.log(`Delivery identity stored: ${path}`);
  return { identity, revocation };
}

/**
 * The GitHub login of the first token GitHub accepts, and every token
 * here that belongs to that login, in the order found; or, when there is
 * none, what to tell the person.
 */
type SignIn =
  | { signedIn: true; login: string; tokens: [string, ...string[]] }
  | { signedIn: false; problem: string };

/**
 * Who this person is on GitHub. A token GitHub refuses, answering 401 or
 * a 403 that is not a rate limit, is passed over, being expired,
 * revoked, or unable to read a profile. Any other failure ends the
 * search while no login is known, since the next token could belong to
 * someone else; a token of another login is left out, so every token
 * kept acts for the same person.
 */
async function signIn(deps: KeyToolDeps): Promise<SignIn> {
  const refusals: string[] = [];
  let signedIn: { login: string; tokens: [string, ...string[]] } | undefined;
  for (const { source, token } of await deps.githubTokens()) {
    const who = await github(deps, [token], "GET", "/user");
    if (!who.ok) {
      await who.text();
      const limited = who.status === 429 ||
        who.headers.get("x-ratelimit-remaining") === "0";
      if (who.status === 401 || (who.status === 403 && !limited)) {
        refusals.push(`${source}: HTTP ${who.status}`);
      } else if (signedIn === undefined) {
        return {
          signedIn: false,
          problem: `Asking GitHub whose ${source} is failed: HTTP ` +
            `${who.status}${limited ? " (rate limited)" : ""}`,
        };
      }
      continue;
    }
    const { login: owner } = await who.json() as { login?: string };
    if (owner === undefined || owner.length === 0) {
      refusals.push(`${source}: no login in GitHub's answer`);
      continue;
    }
    if (signedIn === undefined) {
      signedIn = { login: owner, tokens: [token] };
    } else if (owner.toLowerCase() === signedIn.login.toLowerCase()) {
      signedIn.tokens.push(token);
    }
  }
  if (signedIn !== undefined) return { signedIn: true, ...signedIn };
  if (refusals.length === 0) {
    return {
      signedIn: false,
      problem: "No GitHub token was found. Sign in with `gh auth login`, " +
        "or set GH_TOKEN.",
    };
  }
  return {
    signedIn: false,
    problem: `GitHub would not say who you are with any token found here:

${refusals.map((refusal) => `    ${refusal}`).join("\n")}

HTTP 401 means the token has expired or been revoked; HTTP 403 means it
may not read your profile. Sign in again with \`gh auth login\`, and
unset GH_TOKEN or GITHUB_TOKEN if it holds such a token.`,
  };
}

/** The name the workflow gives this recipient's sealed delivery. */
async function deliveryName(recipient: string): Promise<string> {
  return `test-records-key-${await recipientFingerprint(recipient)}`;
}

/** Where a browser runs the minting workflow by hand. */
function mintWorkflowUrl(broker: KeyBroker): string {
  return `https://github.com/${broker.repository}/actions/workflows/` +
    broker.mintWorkflow;
}

interface DispatchResult {
  /** The run GitHub started, when a token could dispatch. */
  runId?: number;

  /**
   * GitHub's clock at a refused dispatch. A run started by hand after the
   * refusal cannot have been created before it.
   */
  refusedAt?: number;
}

/**
 * Asks GitHub to run the minting workflow, with each of the person's
 * tokens until one may, asking it to revoke what `revocation` names
 * first.
 * Dispatching takes repository write access — that call is the
 * authorization check — so when every token can only read, the caller
 * falls back to the browser.
 */
async function dispatchMint(
  deps: KeyToolDeps,
  tokens: readonly [string, ...string[]],
  recipient: string,
  username: string,
  revocation: Revocation,
): Promise<DispatchResult> {
  const dispatched = await github(
    deps,
    tokens,
    "POST",
    `/repos/${deps.broker.repository}/actions/workflows/` +
      `${deps.broker.mintWorkflow}/dispatches`,
    {
      ref: deps.broker.ref,
      inputs: { recipient, username, revoke: revocationInput(revocation) },
      return_run_details: true,
    },
  );
  if (dispatched.status === 200) {
    const { workflow_run_id } = await dispatched.json() as {
      workflow_run_id?: unknown;
    };
    if (typeof workflow_run_id !== "number") {
      throw new KeyToolError(
        "Dispatching the minting workflow did not say which run it started",
      );
    }
    return { runId: workflow_run_id };
  }
  const body = await dispatched.text();
  // Anything but a refusal is the workflow or GitHub failing, which no
  // amount of clicking in a browser fixes.
  if (!REFUSALS.includes(dispatched.status)) {
    throw new KeyToolError(
      `Dispatching the minting workflow failed: HTTP ${dispatched.status} ` +
        `${body.slice(0, 200)}`,
    );
  }
  console.log(
    `No token here can dispatch the workflow (HTTP ${dispatched.status}).`,
  );
  const at = Date.parse(dispatched.headers.get("date") ?? "");
  return Number.isNaN(at) ? {} : { refusedAt: at };
}

/** What to print when the dispatch has to happen in a browser. */
function browserInstructions(
  broker: KeyBroker,
  recipient: string,
  revocation: Revocation,
): string {
  return `
Open the minting workflow and run it with your recipient, and with what
to revoke:

    ${mintWorkflowUrl(broker)}

    Recipient: ${recipient}
    Revoke: ${revocationInput(revocation)}

Dispatching the workflow takes repository write access — that click is
the authorization step. If you do not have commit access, send the
recipient, what to revoke, and your GitHub login to a team member, who
will run the workflow with all three filled in.`;
}

interface MintRun {
  id: number;
  status: string;
  conclusion?: string;
  html_url?: string;
  created_at?: string;
  actor?: { login?: string };
  display_title?: string;
  name?: string;
}

/** A minting run this requester's, and the delivery it published. */
interface RunMatch {
  run: MintRun;

  /** The delivery artifact, when one identified the run. */
  artifact?: number;
}

/** What a search for the requester's own minting run works from. */
interface RunSearch {
  tokens: readonly [string, ...string[]];
  recipient: string;
  artifactName: string;
  login: string;

  /**
   * GitHub's clock at the moment this attempt began, bounding how far
   * back a run can be and still be this attempt's. Unset examines every
   * run listed, which is what one collection wants and a repeating watch
   * does not.
   */
  notBefore?: number;

  /** The one run to examine, when this attempt knows which it is. */
  runId?: number;
}

interface RunSearchResult {
  match?: RunMatch;

  /** GitHub's clock at the listing, for bounding later searches. */
  serverDate?: number;
}

/**
 * The runs worth examining, newest first, over as many pages as the
 * window holds.
 */
async function listCandidateRuns(
  deps: KeyToolDeps,
  search: RunSearch,
): Promise<{ candidates: MintRun[]; serverDate?: number }> {
  if (search.runId !== undefined) {
    const res = await github(
      deps,
      search.tokens,
      "GET",
      `/repos/${deps.broker.repository}/actions/runs/${search.runId}`,
    );
    if (!res.ok) {
      await res.text();
      throw new KeyToolError(
        `Reading minting run ${search.runId} failed: HTTP ${res.status}`,
      );
    }
    return { candidates: [await res.json() as MintRun] };
  }
  // A delivery is kept for seven days, so a run older than that has
  // nothing left to collect; asking GitHub for that window keeps the
  // search to the runs that could still be answered, however many the
  // workflow has accumulated.
  const since = new Date(
    search.notBefore ?? Date.now() - DELIVERY_WINDOW_MS,
  ).toISOString();
  const candidates: MintRun[] = [];
  let serverDate: number | undefined;
  for (let page = 1;; page += 1) {
    const res = await github(
      deps,
      search.tokens,
      "GET",
      `/repos/${deps.broker.repository}/actions/workflows/` +
        `${deps.broker.mintWorkflow}/runs` +
        `?per_page=${RUNS_PER_PAGE}&page=${page}` +
        `&created=${encodeURIComponent(`>=${since}`)}`,
    );
    if (!res.ok) {
      await res.text();
      throw new KeyToolError(`Listing minting runs failed: HTTP ${res.status}`);
    }
    const listed = Date.parse(res.headers.get("date") ?? "");
    if (serverDate === undefined && !Number.isNaN(listed)) serverDate = listed;
    const runs = (await res.json() as { workflow_runs?: MintRun[] })
      .workflow_runs ?? [];
    for (const run of runs) {
      if (isCandidate(run, search)) candidates.push(run);
    }
    if (runs.length < RUNS_PER_PAGE) break;
  }
  return serverDate === undefined ? { candidates } : { candidates, serverDate };
}

/** Whether a run could be the one this search is for. */
function isCandidate(run: MintRun, search: RunSearch): boolean {
  const mine = namesRecipient(run, search.recipient) ||
    run.actor?.login?.toLowerCase() === search.login.toLowerCase();
  if (!mine) return false;
  if (search.notBefore === undefined) return true;
  const created = Date.parse(run.created_at ?? "");
  return !Number.isNaN(created) && created >= search.notBefore;
}

/** Whether a run says which recipient it is minting for. */
function namesRecipient(run: MintRun, recipient: string): boolean {
  return `${run.display_title ?? ""}\n${run.name ?? ""}`.includes(recipient);
}

/**
 * The requester's own minting run, newest first, by three tests in
 * descending order of certainty. A run this attempt knows by its id, or
 * whose name carries the recipient, is minting for it. A completed run
 * that published this recipient's delivery minted for it, whatever its
 * name says — which is what a run from a workflow version that does not
 * name its recipient is found by.
 * Failing both, the newest run this person dispatched within this
 * attempt is the one they are waiting on, which is all that can be said
 * of a run that is still going and does not name what it is minting.
 * That last test needs the bound this attempt sets, so a search without
 * one answers only when it can identify the run outright.
 */
async function findMintRun(
  deps: KeyToolDeps,
  search: RunSearch,
): Promise<RunSearchResult> {
  const { candidates, serverDate } = await listCandidateRuns(deps, search);
  const result: RunSearchResult = {};
  if (serverDate !== undefined) result.serverDate = serverDate;

  for (const run of candidates) {
    const known = run.id === search.runId ||
      namesRecipient(run, search.recipient);
    if (run.status === "completed" && run.conclusion === "success") {
      const artifact = await deliveryArtifact(
        deps,
        search.tokens,
        run.id,
        search.artifactName,
      );
      if (artifact !== undefined) {
        return { ...result, match: { run, artifact } };
      }
      // A run known to be this recipient's that delivered nothing is
      // still the run to report on; any other is unidentifiable.
      if (known) return { ...result, match: { run } };
      continue;
    }
    if (known) return { ...result, match: { run } };
  }

  // Attributing a run by who started it and when takes a bound to be
  // safe: without one, a run this person started for some other
  // recipient, under a name that says nothing about what it is minting,
  // cannot be told from theirs.
  if (search.notBefore === undefined) return result;
  const attributed = candidates[0];
  return attributed === undefined
    ? result
    : { ...result, match: { run: attributed } };
}

/** The id of a run's sealed delivery, when it published an unexpired one. */
async function deliveryArtifact(
  deps: KeyToolDeps,
  tokens: readonly [string, ...string[]],
  runId: number,
  artifactName: string,
): Promise<number | undefined> {
  const res = await github(
    deps,
    tokens,
    "GET",
    `/repos/${deps.broker.repository}/actions/runs/${runId}/artifacts` +
      "?per_page=100",
  );
  if (!res.ok) {
    await res.text();
    throw new KeyToolError(
      `Listing the artifacts of run ${runId} failed: HTTP ${res.status}`,
    );
  }
  const artifacts = (await res.json() as {
    artifacts?: { id: number; name: string; expired?: boolean }[];
  }).artifacts ?? [];
  return artifacts.find((artifact) =>
    artifact.name === artifactName && artifact.expired !== true
  )?.id;
}

/**
 * Downloads one sealed delivery, opens it with the stored identity, and
 * installs the key file. Decrypting proves the delivery was sealed to
 * this identity, not that its content is a key worth installing:
 * validate the shape — which requires exactly Google's HTTPS token
 * endpoint, since the uploader authenticates wherever that URL points —
 * and require the key to be for whoever collects it.
 */
async function installDelivery(
  deps: KeyToolDeps,
  tokens: readonly [string, ...string[]],
  identity: KeyDeliveryIdentity,
  login: string,
  artifactId: number,
): Promise<string> {
  const download = await github(
    deps,
    tokens,
    "GET",
    `/repos/${deps.broker.repository}/actions/artifacts/${artifactId}/zip`,
  );
  if (!download.ok) {
    await download.text();
    throw new KeyToolError(
      `Downloading the delivery failed: HTTP ${download.status}`,
    );
  }
  const zip = new Uint8Array(await download.arrayBuffer());
  const members = await readZip(zip);
  const sealedMember = members.find((member) =>
    member.name.endsWith(".sealed")
  );
  if (sealedMember === undefined) {
    throw new KeyToolError("The delivery artifact holds no sealed key.");
  }
  const box = JSON.parse(
    new TextDecoder().decode(sealedMember.data),
  ) as SealedBox;
  let keyFile: Uint8Array;
  try {
    keyFile = await openSealed(identity, box);
  } catch (error) {
    throw new KeyToolError(
      `The delivery does not open with the identity at ` +
        `${identityPath(deps)}: ${describeFailure(error)}`,
    );
  }
  const keyText = new TextDecoder().decode(keyFile);
  const parsedKey = parsePersonalKeyFile(deps.broker.names, keyText);
  if (parsedKey === undefined) {
    throw new KeyToolError(
      "The delivery is not a personal test-records key file.",
    );
  }
  if (parsedKey.cf_username.toLowerCase() !== login.toLowerCase()) {
    throw new KeyToolError(
      `The delivered key was minted for ${parsedKey.cf_username}, but ` +
        `this token belongs to ${login}; refusing to install it`,
    );
  }
  await Deno.mkdir(keyDir(deps), { recursive: true });
  const path = keyPath(deps);
  // The key is written in full before the identity goes, so a failed
  // write can be collected again, and put in place only after, so the
  // identity is never left beside the key it delivered, to be taken for
  // that of the next mint.
  const staged = stagedKeyPath(deps);
  await Deno.writeTextFile(staged, keyText, { mode: 0o600 });
  await removeFile(identityPath(deps));
  await Deno.rename(staged, path);
  return path;
}

/**
 * Says whether test runs here will report with the key at `path`. A run
 * uses the file CF_TEST_RECORDS_KEY_FILE names whenever that variable is
 * set, and the installed key only when it is not, so a variable naming
 * another file decides instead, and an empty one turns recording off.
 */
function reportKeyInUse(deps: KeyToolDeps, path: string): void {
  const named = readEnv(RECORDS_KEY_FILE_VARIABLE, deps.env);
  if (
    named === undefined ||
    (movedKeyPath(deps.broker.names, named) ?? named) === path
  ) {
    console.log("Test runs started from here report with this key.");
    return;
  }
  if (named.length === 0) {
    console.log(`
${RECORDS_KEY_FILE_VARIABLE} is empty here, which turns recording off.
Unset it, wherever it is set, for test runs to report with this key.`);
    return;
  }
  console.log(`
${RECORDS_KEY_FILE_VARIABLE} is set to "${named}" here, and test runs
use what it names instead of ${path}. Unset it, or point it at that
file, wherever it is set.`);
}

/** What one harness configuration's repointing says to a person. */
export function agentConfigReport(
  update: AgentConfigUpdate,
  path: string,
): string {
  switch (update.outcome) {
    case "repointed":
      return `${update.harness} now passes ${RECORDS_KEY_FILE_VARIABLE}=` +
        `${path} to what it runs (${update.path})`;
    case "changed":
      return `
${update.path} changed while this was writing, so ${update.harness} was
left as it stands. Run the command again.`;
    case "unreadable":
      return `
${update.path} does not parse as JSON, so ${update.harness} was left
alone. If its "env" sets ${RECORDS_KEY_FILE_VARIABLE}, point it at
${path} once the file is readable again.`;
  }
}

/** What one harness configuration's removal says to a person. */
export function agentRemovalReport(removal: AgentConfigRemoval): string {
  switch (removal.outcome) {
    case "removed":
      return `${removal.harness} no longer passes ` +
        `${RECORDS_KEY_FILE_VARIABLE} on (${removal.path})`;
    case "kept":
      return `
${removal.path} gives ${RECORDS_KEY_FILE_VARIABLE} to ${removal.harness} as

    ${removal.existing}

Left alone. It is not the key this tool installed.`;
    case "changed":
      return `
${removal.path} changed while this was writing, so ${removal.harness} was
left as it stands. Run the command again.`;
    case "unreadable":
      return `
${removal.path} does not parse as JSON, so ${removal.harness} was left
alone. Take ${RECORDS_KEY_FILE_VARIABLE} out of its "env" by hand.`;
  }
}

/**
 * What a mint started from this machine revokes: every key of the
 * person's with `everywhere`, none on a machine with no key, so the keys
 * of the person's other machines go on working, and otherwise the key
 * installed here, which the new one replaces. A key file that does not
 * say which key it holds could be any of them, so all of them go.
 */
function revocationFrom(
  existing: PersonalKeyFile | undefined,
  everywhere: boolean,
): Revocation {
  if (everywhere) return "all";
  if (existing === undefined) return "none";
  const keyId = existing.private_key_id;
  return keyId === undefined ? "all" : { keyId };
}

/** The key already installed on this workstation, when there is one. */
async function installedKey(
  deps: KeyToolDeps,
): Promise<{ path: string; key: PersonalKeyFile } | undefined> {
  const path = keyPath(deps);
  let text: string;
  try {
    text = await Deno.readTextFile(path);
  } catch {
    return undefined;
  }
  const parsed = parsePersonalKeyFile(deps.broker.names, text);
  return parsed === undefined ? undefined : { path, key: parsed };
}

/**
 * Whether Google still accepts the installed key, as far as asking can
 * tell: true where it does, false where it is refused, and undefined
 * where the question could not be put.
 *
 * A key file on disk is not the same thing as a key that works. A mint
 * revokes the key it replaces before it creates the new one, so a mint
 * that fails in between leaves this workstation holding a file that
 * names a key nothing will accept, and so does a mint from elsewhere
 * that revoked every key; every later test run would then ship nothing
 * while saying so only in a warning nobody reads.
 */
async function keyStillWorks(
  deps: KeyToolDeps,
  key: PersonalKeyFile,
): Promise<boolean | undefined> {
  let assertion: string;
  try {
    assertion = await saAssertion(
      key,
      Math.floor(Date.now() / 1000),
      STORE_WRITE_SCOPE,
    );
  } catch {
    // A key that cannot sign is a key nothing will accept, whatever the
    // endpoint would have said about it.
    return false;
  }
  let response: Response;
  try {
    response = await deps.fetchImpl(key.token_uri, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({
        grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
        assertion,
      }),
    });
  } catch {
    // The endpoint could not be reached, which says nothing about the
    // key; a workstation offline enough for this cannot mint either.
    return undefined;
  }
  await response.text();
  if (response.ok) return true;
  // A key that has been revoked, or an account that has been disabled,
  // is refused; anything else is the endpoint having a bad day.
  return response.status === 400 || response.status === 401 ? false : undefined;
}

export async function requestCommand(
  deps: KeyToolDeps,
): Promise<void> {
  await migrateLegacyInstall(deps);
  const installed = (await installedKey(deps))?.key;
  const pending = await pendingMint(deps);
  const { identity, revocation } = pending ??
    await newMint(deps, revocationFrom(installed, false));
  console.log(`Recipient: ${identity.recipient}`);
  console.log(`Revokes first: ${revocationInput(revocation)}`);

  const auth = await signIn(deps);
  if (!auth.signedIn) {
    console.log(auth.problem);
  } else {
    const found = pending === undefined ? undefined : (await findMintRun(deps, {
      tokens: auth.tokens,
      recipient: identity.recipient,
      artifactName: await deliveryName(identity.recipient),
      login: auth.login,
    })).match;
    if (
      found !== undefined &&
      (found.artifact !== undefined || found.run.status !== "completed")
    ) {
      console.log(
        `This mint already has a run: ${runUrl(deps.broker, found.run)}\n` +
          `Run \`${deps.broker.command} collect\` once it finishes.`,
      );
      return;
    }
    const dispatch = await dispatchMint(
      deps,
      auth.tokens,
      identity.recipient,
      auth.login,
      revocation,
    );
    if (dispatch.runId !== undefined) {
      console.log(
        `Minting workflow dispatched for ${auth.login}; ` +
          `run \`${deps.broker.command} collect\` once it finishes.`,
      );
      return;
    }
  }
  console.log(
    `${browserInstructions(deps.broker, identity.recipient, revocation)}

Once the run finishes:

    ${deps.broker.command} collect
`,
  );
}

/**
 * Watches until the minting run delivers, printing what it is doing as
 * that changes. There is no bound on the wait: a run takes as long as it
 * takes, and Ctrl-C is how a person stops watching.
 */
async function awaitDelivery(
  deps: KeyToolDeps,
  search: RunSearch,
): Promise<number> {
  let said: string | undefined;
  const say = (line: string): void => {
    if (line === said) return;
    said = line;
    console.log(line);
  };
  for (;;) {
    const { match, serverDate } = await findMintRun(deps, search);
    // Once the first listing has said what time GitHub thinks it is,
    // every later one is bounded by it, so a watch left running does not
    // re-examine runs from before it started.
    if (search.notBefore === undefined && serverDate !== undefined) {
      search.notBefore = serverDate;
    }
    if (match === undefined) {
      say("Waiting for the minting run to appear...");
    } else if (match.artifact !== undefined) {
      say(`Minting run succeeded: ${runUrl(deps.broker, match.run)}`);
      return match.artifact;
    } else if (match.run.status !== "completed") {
      say(
        `Minting run ${match.run.status.replace("_", " ")}: ${
          runUrl(deps.broker, match.run)
        }`,
      );
    } else {
      throw new KeyToolError(emptyRunReport(deps.broker, match.run));
    }
    await deps.pause();
  }
}

/** What to say about a minting run that ended with nothing to collect. */
function emptyRunReport(broker: KeyBroker, run: MintRun): string {
  const what = run.conclusion === "success"
    ? `published no delivery for this recipient, or it has expired: ${
      runUrl(broker, run)
    }\nDeliveries are kept for seven days.`
    : run.conclusion === "cancelled"
    ? `was cancelled: ${runUrl(broker, run)}\nIt may have stopped part way.`
    : `finished as ${run.conclusion ?? "unfinished"}: ${
      runUrl(broker, run)
    }\n` +
      "Open it to see which step failed.";
  return `The minting run ${what} Run ` +
    `\`${broker.command} setup\` to ask for the same mint again.`;
}

function runUrl(broker: KeyBroker, run: MintRun): string {
  return run.html_url ??
    `https://github.com/${broker.repository}/actions/runs/${run.id}`;
}

/**
 * The whole opt-in: identity, dispatch, watch, install. Rerunning it
 * takes up the mint not installed yet, whatever became of its run.
 */
export async function setupCommand(
  deps: KeyToolDeps,
  options: { rotate?: "here" | "everywhere" } = {},
): Promise<number> {
  const { rotate } = options;
  await migrateLegacyInstall(deps);
  const existing = await installedKey(deps);

  // A mint not installed yet is this person's own earlier attempt: a
  // watch they stopped, or a dispatch from a browser. Taking it up is
  // what rerunning the command is for, and the key installed here settles
  // nothing while it is being replaced. A rotation everywhere is the
  // response to a leak, so it always starts a mint of its own: one asked
  // for earlier cannot have revoked a key made since.
  const pending = rotate === "everywhere" ? undefined : await pendingMint(deps);
  if (existing !== undefined && rotate === undefined && pending === undefined) {
    const works = await keyStillWorks(deps, existing.key);
    if (works === false) {
      console.log(`
The key installed at ${existing.path} is no longer accepted: a mint
from somewhere else revoked it, or one from here failed after revoking
it. Minting a replacement for this machine.`);
    } else {
      console.log(
        `A reporting key for ${existing.key.cf_username} is installed at ` +
          `${existing.path}`,
      );
      if (works === undefined) {
        console.log(
          "Whether the token endpoint still accepts it could not be asked " +
            "just now.",
        );
      }
      reportKeyInUse(deps, existing.path);
      console.log(`
To replace this machine's key, or every machine's after a leak:

    ${deps.broker.command} setup --rotate
    ${deps.broker.command} setup --everywhere
`);
      return 0;
    }
  }

  const auth = await signIn(deps);
  if (!auth.signedIn) throw new KeyToolError(auth.problem);
  const { tokens, login } = auth;

  const { identity, revocation } = pending ??
    await newMint(deps, revocationFrom(existing?.key, rotate === "everywhere"));
  console.log(`Recipient: ${identity.recipient}`);
  console.log(`Revokes first: ${revocationInput(revocation)}`);
  const watching: RunSearch = {
    tokens,
    recipient: identity.recipient,
    artifactName: await deliveryName(identity.recipient),
    login,
  };
  const found = pending === undefined
    ? undefined
    : (await findMintRun(deps, watching)).match;
  let artifact: number;
  if (found?.artifact !== undefined) {
    console.log(
      `An earlier run has the key waiting: ${runUrl(deps.broker, found.run)}`,
    );
    artifact = found.artifact;
  } else {
    if (found !== undefined && found.run.status !== "completed") {
      console.log(
        `A minting run for this recipient is already going: ${
          runUrl(deps.broker, found.run)
        }`,
      );
      watching.runId = found.run.id;
    } else {
      const dispatch = await dispatchMint(
        deps,
        tokens,
        identity.recipient,
        login,
        revocation,
      );
      if (dispatch.runId !== undefined) {
        console.log(`Minting workflow dispatched for ${login}`);
        watching.runId = dispatch.runId;
      } else {
        console.log(
          `${browserInstructions(deps.broker, identity.recipient, revocation)}

Waiting for that run — this command collects the key on its own once it
finishes. Ctrl-C stops watching; \`${deps.broker.command} setup\`
picks up where it left off.
`,
        );
        if (dispatch.refusedAt !== undefined) {
          watching.notBefore = dispatch.refusedAt;
        }
      }
    }
    artifact = await awaitDelivery(deps, watching);
  }
  const path = await installDelivery(deps, tokens, identity, login, artifact);
  console.log(`Key installed: ${path}`);
  reportKeyInUse(deps, path);
  return 0;
}

export async function collectCommand(
  deps: KeyToolDeps,
): Promise<number> {
  await migrateLegacyInstall(deps);
  const pending = await pendingMint(deps);
  if (pending === undefined) {
    throw new KeyToolError(
      `No delivery identity at ${identityPath(deps)}, so no mint is ` +
        `waiting to be collected; \`${deps.broker.command} setup\` ` +
        "says whether a key is installed, and mints one if not",
    );
  }
  const { identity } = pending;
  // The collector's login is read first: the delivered key must be for
  // whoever collects it.
  const auth = await signIn(deps);
  if (!auth.signedIn) throw new KeyToolError(auth.problem);
  const { tokens, login } = auth;
  const { match } = await findMintRun(deps, {
    tokens,
    recipient: identity.recipient,
    artifactName: await deliveryName(identity.recipient),
    login,
  });
  if (match === undefined) {
    throw new KeyToolError(
      "No minting run for this recipient; dispatch one with " +
        `\`${deps.broker.command} setup\`.`,
    );
  }
  if (match.artifact === undefined) {
    if (match.run.status !== "completed") {
      console.log(
        `The minting run is ${match.run.status.replace("_", " ")}: ${
          runUrl(deps.broker, match.run)
        }\nRun this command again once it has finished, or wait for it ` +
          `with \`${deps.broker.command} setup\`.`,
      );
      return 1;
    }
    throw new KeyToolError(emptyRunReport(deps.broker, match.run));
  }
  const artifact = match.artifact;
  const path = await installDelivery(deps, tokens, identity, login, artifact);
  console.log(`Key installed: ${path}`);
  reportKeyInUse(deps, path);
  return 0;
}

/** Deletes a file, saying whether there was one. */
async function removeFile(path: string): Promise<boolean> {
  try {
    await Deno.remove(path);
    return true;
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw new KeyToolError(`Cannot remove ${path}: ${describeFailure(error)}`);
  }
}

/** The spools waiting under a root, of which there may be none. */
async function spoolCount(root: string): Promise<number | undefined> {
  try {
    let count = 0;
    for await (const entry of Deno.readDir(root)) {
      if (entry.isDirectory) count += 1;
    }
    return count;
  } catch {
    return undefined;
  }
}

/** Whether two paths name the same file, neither through a link. */
async function sameFile(a: string, b: string): Promise<boolean> {
  const [first, second] = await Promise.all([Deno.lstat(a), Deno.lstat(b)]);
  return first.isFile && second.isFile && first.ino !== null &&
    first.ino === second.ino && first.dev === second.dev;
}

/**
 * Moves a file to a path nothing is at yet. A file already at the
 * destination is left where it is, and so is the one that would have
 * replaced it.
 */
async function moveFile(from: string, to: string): Promise<void> {
  try {
    if (!await exists(from)) return;
    await Deno.mkdir(dirname(to), { recursive: true });
    try {
      await Deno.link(from, to);
    } catch (error) {
      if (!(error instanceof Deno.errors.AlreadyExists)) throw error;
      // A move stopped between the link and the removal leaves both
      // names on one file, which finishing the move resolves.
      if (!await sameFile(from, to)) {
        console.log(`Both ${from} and ${to} exist; ${from} was left alone.`);
        return;
      }
    }
    await Deno.remove(from);
  } catch (error) {
    throw new KeyToolError(
      `Cannot move ${from} to ${to}: ${describeFailure(error)}\n` +
        "Move it there yourself and run the command again.",
    );
  }
  console.log(`Moved ${from} to ${to}`);
}

/**
 * Moves an installation out of the legacy configuration directory and
 * into the shared one, and points what this tool exported at the legacy
 * key at the shared one. Every command starts with this, so the move
 * happens the first time a person runs any of them, and each step does
 * nothing when it has already been done. A shell started before the
 * move names the legacy path, which the uploader follows to the key's
 * new place.
 */
async function migrateLegacyInstall(deps: KeyToolDeps): Promise<void> {
  const { names } = deps.broker;
  const legacy = legacyConfigDir(names, deps.env);
  if (names.legacy === undefined || legacy === undefined) return;
  const legacyKey = join(legacy, names.file);
  const key = keyPath(deps);
  await moveFile(legacyKey, key);
  // An identity an earlier version kept beside an installed key is that
  // key's, and serves nothing; without one, it is that of a mint whose
  // key is not installed yet.
  const installed = await exists(key);
  for (const dir of [keyDir(deps), legacy]) {
    const kept = join(dir, names.legacy.identityFile);
    if (!installed) await moveFile(kept, identityPath(deps));
    else if (await removeFile(kept)) console.log(`Removed ${kept}`);
  }
  // The directory goes only when the move leaves it empty.
  await Deno.remove(legacy).catch(() => {});
  const profiles = await reexportFromProfiles(
    RECORDS_KEY_FILE_VARIABLE,
    legacyKey,
    key,
    deps.env,
  );
  for (const path of profiles.repointed) {
    console.log(`${path} now exports ${RECORDS_KEY_FILE_VARIABLE}=${key}`);
  }
  for (const path of profiles.stuck) {
    // A test run follows the old path to the key, so this costs nothing
    // until the key is removed, when uninstall names the file again.
    console.log(
      `${path} exports ${RECORDS_KEY_FILE_VARIABLE} at the key's old place ` +
        "and cannot be rewritten; test runs still find the key through it.",
    );
  }
  const configs = await reexportFromAgentConfigs(
    RECORDS_KEY_FILE_VARIABLE,
    legacyKey,
    key,
    deps.env,
  );
  for (const config of configs) console.log(agentConfigReport(config, key));
}

/**
 * Takes this workstation back to where it was before `setup`: the key,
 * the delivery identity, and the export are removed, and the recording
 * every task entry point does turns itself off with them.
 */
export async function uninstallCommand(
  deps: KeyToolDeps,
): Promise<number> {
  await migrateLegacyInstall(deps);
  const key = keyPath(deps);
  const identity = identityPath(deps);
  const { names } = deps.broker;

  // What names the key comes apart before the key itself. A removal
  // that fails part way then leaves a workstation that still records,
  // rather than one pointing every shell at a file that is gone.
  // A profile the legacy move could not rewrite still names the key's
  // old place, so that line comes out too.
  const legacy = legacyConfigDir(names, deps.env);
  const removals = await unexportFromProfiles(
    RECORDS_KEY_FILE_VARIABLE,
    legacy === undefined ? [key] : [key, join(legacy, names.file)],
    deps.env,
  );
  for (const removal of removals) {
    if (removal.outcome === "removed") {
      console.log(
        `${RECORDS_KEY_FILE_VARIABLE} no longer exported from ${removal.path}`,
      );
    } else if (removal.outcome === "inaccessible") {
      // It may still export the key, and would then name a file that is
      // gone, so the key stays until the profile can be changed.
      throw new KeyToolError(
        `${removal.path} cannot be read or rewritten, so the key was ` +
          "kept. Make it writable and run the command again.",
      );
    } else {
      console.log(`
${removal.path} sets ${RECORDS_KEY_FILE_VARIABLE} in a line this tool did
not write:

    ${removal.existing}

Left alone. Recording continues from whatever key that names.`);
    }
  }

  const configs = await unexportFromAgentConfigs(
    RECORDS_KEY_FILE_VARIABLE,
    key,
    deps.env,
  );
  for (const config of configs) console.log(agentRemovalReport(config));

  // What the legacy directory still holds is what could not move
  // beside a file already in the shared one.
  const files = [
    key,
    identity,
    stagedKeyPath(deps),
  ];
  if (names.legacy !== undefined && legacy !== undefined) {
    files.push(
      join(keyDir(deps), names.legacy.identityFile),
      join(legacy, names.file),
      join(legacy, names.legacy.identityFile),
    );
  }
  let removedFile = false;
  for (const file of files) {
    if (!await removeFile(file)) continue;
    console.log(`Removed ${file}`);
    removedFile = true;
  }
  // A directory goes only when this tool leaves it empty; anything
  // else in there belongs to something other than test records.
  await Deno.remove(keyDir(deps)).catch(() => {});
  if (legacy !== undefined) await Deno.remove(legacy).catch(() => {});

  const removed = removedFile ||
    removals.some((removal) => removal.outcome === "removed") ||
    configs.some((config) => config.outcome === "removed");
  if (!removed) {
    console.log("Nothing to remove; this workstation was not recording.");
    return 0;
  }
  // What somebody else set stays, and so does whatever it points at, so
  // saying recording has stopped would be saying something untrue.
  const kept = removals.some((removal) => removal.outcome !== "removed") ||
    configs.some((config) => config.outcome !== "removed");

  const root = defaultSpoolRoot(deps.env);
  const spools = root === undefined ? undefined : await spoolCount(root);
  if (spools !== undefined && spools > 0) {
    const runs = spools === 1 ? "One run's" : `${spools} runs'`;
    console.log(`
${runs} records were never shipped, and are still spooled in

    ${root}

A later key ships them; remove that directory to throw them away.`);
  }

  console.log(`
${
    kept
      ? "What this tool could take back is gone."
      : "Test runs here record nothing."
  } Two things this does not do.

The key still exists. This stops the machine using it, and the service
account and the key itself are untouched; a key that has leaked stops
working only when a mint revokes it, which any machine can do with

    ${deps.broker.command} setup --everywhere

Records already shipped stay in the store. They carry no personal
material, and nothing there can be changed or removed by any key this
tool installs.`);
  return 0;
}

function usage(deps: KeyToolDeps): number {
  console.error(
    `usage: ${deps.broker.command} ` +
      "<setup [--rotate] [--everywhere]|request|collect|uninstall>",
  );
  return 2;
}

/** Where a watch registers for the signal a person stops it with. */
export interface InterruptSignals {
  addSignalListener(signal: "SIGINT", handler: () => void): void;
  removeSignalListener(signal: "SIGINT", handler: () => void): void;
}

/**
 * Reports a stop as a stop rather than as a stack, saying how to resume
 * with `command` and exiting with `exit`, and returns the call that takes
 * the listener back off: a live signal listener holds the event loop open,
 * so the command would not end on its own with one still registered.
 */
export function watchForInterrupt(
  command: string,
  signals: InterruptSignals = Deno,
  exit: (code: number) => never = Deno.exit,
): () => void {
  const stop = () => {
    console.log(`
Stopped watching. The minting run carries on; pick the key up with

    ${command} setup
`);
    exit(130);
  };
  try {
    signals.addSignalListener("SIGINT", stop);
  } catch {
    // A platform without SIGINT delivery stops the way it always did.
    return () => {};
  }
  return () => signals.removeSignalListener("SIGINT", stop);
}

/**
 * Runs one command line and returns the status the process exits with.
 * A failure a person can hit arrives here as a KeyToolError, whose
 * message is the whole report; anything else keeps its stack, because a
 * stack is the report for a bug in this tool.
 */
export async function main(
  args: readonly string[],
  deps: KeyToolDeps,
): Promise<number> {
  const [command, ...rest] = args;
  try {
    if (command === "setup") {
      if (
        rest.some((argument) =>
          !["--rotate", "--everywhere"].includes(argument)
        )
      ) {
        return usage(deps);
      }
      // Revoking every machine's key is a kind of rotation, so
      // --everywhere implies --rotate.
      const rotate = rest.includes("--everywhere")
        ? "everywhere"
        : rest.includes("--rotate")
        ? "here"
        : undefined;
      const stopWatching = watchForInterrupt(deps.broker.command);
      try {
        return await setupCommand(deps, rotate === undefined ? {} : { rotate });
      } finally {
        stopWatching();
      }
    }
    if (command === "request") {
      if (rest.length > 0) return usage(deps);
      await requestCommand(deps);
      return 0;
    }
    if (command === "collect") {
      if (rest.length > 0) return usage(deps);
      return await collectCommand(deps);
    }
    if (command === "uninstall") {
      if (rest.length > 0) return usage(deps);
      return await uninstallCommand(deps);
    }
    return usage(deps);
  } catch (error) {
    if (!(error instanceof KeyToolError)) throw error;
    console.error(`\n${error.message}\n`);
    return 1;
  }
}
