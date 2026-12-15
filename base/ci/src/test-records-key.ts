/**
 * The personal key tool, in one command that finishes the job and two that
 * split it.
 *
 *   <command> setup
 *     Makes a key pair on this machine, dispatches the minting workflow
 *     with the public half — or prints the page to run it in a browser,
 *     which is the supported minimum of a read-only token — then watches
 *     until Google accepts the key and installs it where test runs look
 *     for it. It waits as long as that takes and stops on Ctrl-C; running
 *     it again resumes from wherever it got to. Pass --rotate to replace
 *     the key installed here, or --everywhere to revoke the keys of every
 *     machine of the same person as well.
 *
 *   <command> request
 *     The first half alone: make the key pair and dispatch the workflow.
 *
 *   <command> collect
 *     The second half alone: install the key once Google accepts it.
 *
 *   <command> uninstall
 *     Takes back everything setup put on the workstation: the key, one
 *     still waiting to be accepted, and any export of the key an earlier
 *     version of this tool added to the shell profiles and agent harnesses.
 *
 * The private half never leaves the machine, so no step sends a secret
 * anywhere. With commit access every part is self-service. Without it, a
 * team member dispatches the minting workflow with the requester's
 * certificate and login. The minting workflow is the broker's
 * (`KeyBroker`), which the repository running this names along with the
 * `<command>` its people type; one key serves every repository that
 * reports.
 */

import { delay } from "@std/async/delay";
import { decodeBase64, encodeBase64 } from "@std/encoding/base64";
// deno-lint-ignore no-external-import
import { X509Certificate } from "node:crypto";
import { exists } from "@std/fs";
import { dirname, join } from "@std/path";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  defaultSpoolRoot,
  type Environment,
  importRsaSigningKey,
  readEnv,
  RECORDS_KEY_FILE_VARIABLE,
  saAssertion,
  STORE_WRITE_SCOPE,
} from "@commonfabric/test-support/records";
import {
  accountEmailFor,
  configDir,
  KEY_TOKEN_URI,
  type KeyBroker,
  legacyConfigDir,
  movedKeyPath,
  parsePersonalKeyFile,
  type PersonalKeyFile,
} from "./personal-key.ts";
import {
  type AgentConfigRemoval,
  type AgentConfigUpdate,
  reexportFromAgentConfigs,
  unexportFromAgentConfigs,
} from "./test-records-agent-config.ts";
import { replaceFile } from "./test-records-atomic-write.ts";
import { keyIdOf, makeMachineKey } from "./test-records-certificate.ts";
import {
  reexportFromProfiles,
  unexportFromProfiles,
} from "./test-records-shell-config.ts";

const API = "https://api.github.com";

/** How often the watch asks whether the key is accepted yet. */
const POLL_INTERVAL_MS = 5_000;

/**
 * A failure whose message is the whole report. Everything a person can
 * hit — no token, a refused dispatch, a run that failed — is raised as one
 * of these and printed as a message; anything else keeps its stack,
 * because a stack is the report for a bug in this tool.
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
  /** Whose minting workflow registers the key. */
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
 * The wiring the command line runs against, registering through `broker` and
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

function keyPath(deps: KeyToolDeps): string {
  return join(keyDir(deps), deps.broker.names.file);
}

/** Where a key waits until Google accepts it and it is put in place. */
function pendingPath(deps: KeyToolDeps): string {
  return `${keyPath(deps)}.pending`;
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
    const asked = Date.now();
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
    requireClock(response, asked);
    if (index === tokens.length - 1 || !REFUSALS.includes(response.status)) {
      return response;
    }
    await response.text();
  }
}

/**
 * Stops where a response says this machine's clock is wrong. Google refuses
 * a good key asked about at the wrong time just as it refuses a revoked one,
 * and the date in a key's certificate says which keys are older than it.
 * `asked` is when the request was made.
 *
 * @throws KeyToolError when the clock is off by more than five minutes.
 */
function requireClock(response: Response, asked: number): void {
  const date = response.headers.get("date");
  if (date === null) return;
  // Reading the answer can come long after it was sent, where the machine
  // slept in between, so only a clock ahead when it asked is fast.
  const sent = Date.parse(date);
  const fast = Math.round((asked - sent) / 60_000);
  const slow = Math.round((sent - Date.now()) / 60_000);
  if (Math.max(fast, slow) <= 5) return;
  throw new KeyToolError(
    `This machine's clock is ${Math.max(fast, slow)} minutes ` +
      `${fast > slow ? "fast" : "slow"}. Set it, then run this command again.`,
  );
}

/**
 * A key made on this machine that is not installed yet, and what is to be
 * revoked when its public half is registered.
 *
 * Its file is a whole key file with the revocation beside the key, written
 * before anything is asked for, so any command run before the key is
 * installed takes up the same key. Asking again for a key already
 * registered changes nothing.
 */
type PendingKey = PersonalKeyFile & { certificate: string; revoke: string };

/**
 * The key waiting to be installed, or undefined when there is none.
 *
 * @throws KeyToolError when its file cannot be read or holds no such key.
 */
async function pendingKey(deps: KeyToolDeps): Promise<PendingKey | undefined> {
  const path = pendingPath(deps);
  const text = await readIfThere(path);
  if (text === undefined) return undefined;
  const key = parsePersonalKeyFile(text);
  // A key that cannot sign is never accepted, so waiting for it would never
  // end. The id is the certificate's, whatever the file says.
  const signs = key === undefined ||
    await importRsaSigningKey(key.private_key).then(() => true, () => false);
  const certificate = key?.certificate;
  const keyId = idOfCertificate(certificate);
  if (
    certificate === undefined || keyId === undefined ||
    key?.revoke === undefined || !signs
  ) {
    throw new KeyToolError(
      `${path} holds no key made here; remove it and run ` +
        `\`${deps.broker.command} setup\` again`,
    );
  }
  return {
    ...key,
    private_key_id: keyId,
    certificate,
    revoke: key.revoke,
  };
}

/** The id of the key a base64 certificate certifies, if it is one. */
function idOfCertificate(certificate: string | undefined): string | undefined {
  if (certificate === undefined) return undefined;
  try {
    const der = decodeBase64(certificate);
    return new X509Certificate(der).raw.length > 0 ? keyIdOf(der) : undefined;
  } catch {
    return undefined;
  }
}

/** A file's text, or undefined when there is no file. */
async function readIfThere(path: string): Promise<string | undefined> {
  try {
    return await Deno.readTextFile(path);
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return undefined;
    throw new KeyToolError(`Cannot read ${path}: ${describeFailure(error)}`);
  }
}

/**
 * Makes a key for `login` whose registration is to revoke `revoke`.
 * Only a revocation of every key replaces one already waiting, since it
 * covers whatever that one was to revoke.
 */
async function newKey(
  deps: KeyToolDeps,
  login: string,
  revoke: string,
): Promise<PendingKey> {
  const username = login.toLowerCase();
  const { privateKeyPem, certificate } = makeMachineKey(username);
  const key = {
    client_email: await accountEmailFor(deps.broker.names, username),
    private_key: privateKeyPem,
    private_key_id: keyIdOf(certificate),
    token_uri: KEY_TOKEN_URI,
    cf_username: username,
    certificate: encodeBase64(certificate),
    revoke,
  };
  const path = pendingPath(deps);
  await Deno.mkdir(keyDir(deps), { recursive: true });
  const text = JSON.stringify(key, null, 2) + "\n";
  if (revoke === "all") {
    await replaceFile(path, text, { secret: true });
  } else {
    try {
      await Deno.writeTextFile(path, text, { mode: 0o600, createNew: true });
    } catch (error) {
      if (!(error instanceof Deno.errors.AlreadyExists)) throw error;
      throw new KeyToolError(
        `Another command just made a key at ${path}; run this one again to ` +
          "take that key up",
      );
    }
  }
  console.log(`Key made on this machine: ${path}`);
  return key;
}

/** Refuses a key here that is for a login other than the one signed in. */
function requireHolder(path: string, key: PersonalKeyFile, login: string) {
  if (key.cf_username.toLowerCase() === login.toLowerCase()) return;
  throw new KeyToolError(
    `The key at ${path} is for ${key.cf_username}, but this token belongs ` +
      `to ${login}. Sign in as ${key.cf_username}, or take the key off this ` +
      "machine with uninstall first.",
  );
}

/**
 * The key to have registered for `login`: the one waiting here, or else
 * one made now to replace the one installed. With `everywhere` it is
 * always made now, to replace every key of theirs, even where a file here
 * holds no key.
 */
async function keyToRegister(
  deps: KeyToolDeps,
  login: string,
  everywhere = false,
): Promise<PendingKey> {
  if (everywhere) {
    for (const path of [pendingPath(deps), keyPath(deps)]) {
      const text = await readIfThere(path) ?? "";
      const key = parsePersonalKeyFile(text);
      if (key !== undefined) requireHolder(path, key, login);
    }
    return await newKey(deps, login, "all");
  }
  const pending = await pendingKey(deps);
  if (pending !== undefined) {
    requireHolder(pendingPath(deps), pending, login);
    return pending;
  }
  const existing = await installedKey(deps);
  if (existing !== undefined) requireHolder(keyPath(deps), existing, login);
  // No key here means none to revoke, so the keys of the person's other
  // machines go on working. A key file that does not say which key it holds
  // could be any of them, so all of them go.
  const revoke = existing === undefined
    ? "none"
    : existing.private_key_id ?? "all";
  return await newKey(deps, login, revoke);
}

/**
 * The GitHub login of the first token GitHub accepts, and every token here
 * that belongs to that login, in the order found.
 */
interface SignIn {
  login: string;
  tokens: [string, ...string[]];
}

/**
 * Who this person is on GitHub. A token GitHub refuses, answering 401 or
 * a 403 that is not a rate limit, is passed over, being expired,
 * revoked, or unable to read a profile. Any other failure ends the
 * search while no login is known, since the next token could belong to
 * someone else; a token of another login is left out, so every token
 * kept acts for the same person.
 *
 * @throws KeyToolError when no token says.
 */
async function signIn(deps: KeyToolDeps): Promise<SignIn> {
  const refusals: string[] = [];
  let signedIn: SignIn | undefined;
  for (const { source, token } of await deps.githubTokens()) {
    const who = await github(deps, [token], "GET", "/user");
    if (!who.ok) {
      await who.text();
      const limited = who.status === 429 ||
        who.headers.get("x-ratelimit-remaining") === "0";
      if (who.status === 401 || (who.status === 403 && !limited)) {
        refusals.push(`${source}: HTTP ${who.status}`);
      } else if (signedIn === undefined) {
        throw new KeyToolError(
          `Asking GitHub whose ${source} is failed: HTTP ` +
            `${who.status}${limited ? " (rate limited)" : ""}`,
        );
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
  if (signedIn !== undefined) return signedIn;
  if (refusals.length === 0) {
    throw new KeyToolError(
      "No GitHub token was found. Sign in with `gh auth login`, or set GH_TOKEN.",
    );
  }
  throw new KeyToolError(
    `GitHub would not say who you are with any token found here:

${refusals.map((refusal) => `    ${refusal}`).join("\n")}

HTTP 401 means the token has expired or been revoked; HTTP 403 means it
may not read your profile. Sign in again with \`gh auth login\`, and
unset GH_TOKEN or GITHUB_TOKEN if it holds such a token.`,
  );
}

/** Where a browser runs the minting workflow by hand. */
function mintWorkflowUrl(broker: KeyBroker): string {
  return `https://github.com/${broker.repository}/actions/workflows/` +
    broker.mintWorkflow;
}

/** Where a browser shows a minting run. */
function mintRunUrl(broker: KeyBroker, run: number): string {
  return `https://github.com/${broker.repository}/actions/runs/${run}`;
}

/**
 * What the minting workflow names each run, followed by the login it
 * registers a key for. A run started in a browser is found by it.
 */
export const MINT_RUN_TITLE = "Register reporting key for ";

/**
 * Asks GitHub to run the minting workflow for a key, with each of the
 * person's tokens until one may, and returns the run it started.
 * Dispatching takes repository write access — that call is the
 * authorization check — so when every token can only read, this prints how
 * to run the workflow in a browser and returns undefined.
 */
async function dispatchMint(
  deps: KeyToolDeps,
  tokens: readonly [string, ...string[]],
  { certificate, cf_username: username, revoke }: PendingKey,
): Promise<number | undefined> {
  console.log(`Revokes: ${revoke}`);
  const dispatched = await github(
    deps,
    tokens,
    "POST",
    `/repos/${deps.broker.repository}/actions/workflows/` +
      `${deps.broker.mintWorkflow}/dispatches`,
    {
      ref: deps.broker.ref,
      inputs: { certificate, username, revoke },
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
    console.log(
      `Minting workflow dispatched for ${username}: ` +
        mintRunUrl(deps.broker, workflow_run_id),
    );
    return workflow_run_id;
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
    `No token here can dispatch the workflow (HTTP ${dispatched.status}).

Open the minting workflow and run it with these three values:

    ${mintWorkflowUrl(deps.broker)}

    Certificate: ${certificate}
    Username: ${username}
    Revoke: ${revoke}

Dispatching the workflow takes repository write access — that click is
the authorization step. If you do not have commit access, send the three
values to a team member, who will run the workflow with them once sure
that ${username} is your own GitHub login. None of them is secret.
`,
  );
  return undefined;
}

interface MintRun {
  status: string;
  conclusion?: string;
}

/** The newest run a search for runs found, or why there is no answer. */
interface Found {
  run?: number | undefined;
  problem?: string;
}

/**
 * The newest minting run for `username` started since `since`: the one
 * somebody started in a browser for the key waiting here, or the last of
 * several when a run failed and was started again. A run another machine
 * of the same person asked for at the same time is found as readily.
 */
async function findRun(
  deps: KeyToolDeps,
  tokens: readonly [string, ...string[]],
  username: string,
  since: string,
): Promise<Found> {
  const title = `${MINT_RUN_TITLE}${username}`.toLowerCase();
  // Newest first, a page at a time, until one is this login's.
  for (let page = 1;; page += 1) {
    const res = await github(
      deps,
      tokens,
      "GET",
      `/repos/${deps.broker.repository}/actions/workflows/` +
        `${deps.broker.mintWorkflow}/runs?event=workflow_dispatch&created=` +
        encodeURIComponent(`>=${since}`) + `&per_page=100&page=${page}`,
    );
    if (!res.ok) {
      await res.text();
      return { problem: `Listing minting runs failed: HTTP ${res.status}` };
    }
    const { workflow_runs = [] } = await res.json() as {
      workflow_runs?: { id: number; display_title: string }[];
    };
    const run = workflow_runs.find((found) =>
      found.display_title.toLowerCase() === title
    );
    if (run !== undefined || workflow_runs.length < 100) {
      return { run: run?.id };
    }
  }
}

/** What GitHub says a minting run is doing. */
async function readRun(
  deps: KeyToolDeps,
  tokens: readonly [string, ...string[]],
  id: number,
): Promise<MintRun> {
  const res = await github(
    deps,
    tokens,
    "GET",
    `/repos/${deps.broker.repository}/actions/runs/${id}`,
  );
  if (!res.ok) {
    await res.text();
    throw new KeyToolError(
      `Reading minting run ${id} failed: HTTP ${res.status}`,
    );
  }
  return await res.json() as MintRun;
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
 * The key already installed on this workstation, or undefined when there
 * is none.
 *
 * @throws KeyToolError when its file cannot be read or holds no key.
 */
async function installedKey(
  deps: KeyToolDeps,
): Promise<PersonalKeyFile | undefined> {
  const path = keyPath(deps);
  const text = await readIfThere(path);
  if (text === undefined) return undefined;
  const key = parsePersonalKeyFile(text);
  if (key === undefined) {
    throw new KeyToolError(
      `${path} holds no reporting key, so there is no telling which key to ` +
        `revoke. If the key that was here may have leaked, run ` +
        `\`${deps.broker.command} setup --everywhere\`, which revokes the ` +
        "keys of your other machines as well. If not, remove the file and " +
        `run \`${deps.broker.command} setup\`.`,
    );
  }
  return key;
}

/** What Google says about a key. */
interface Standing {
  /**
   * Whether it accepts the key, as far as asking can tell: true where it
   * does, false where it refuses, and undefined where the question could
   * not be put.
   */
  works: boolean | undefined;

  /** Why not, where it does not. */
  reason: string;
}

/**
 * Asks Google whether it accepts a key.
 *
 * A key file on disk is not the same thing as a key that works. A key just
 * made here works only once its public half is registered, and a key that
 * worked can have been revoked from another machine; every later test run
 * would then ship nothing while saying so only in a warning nobody reads.
 * Google accepting a key shows that it was added, not that what it replaces
 * was revoked, which only the run succeeding shows.
 */
async function keyStanding(
  deps: KeyToolDeps,
  key: PersonalKeyFile,
): Promise<Standing> {
  const asked = Date.now();
  let assertion: string;
  try {
    assertion = await saAssertion(
      key,
      Math.floor(asked / 1000),
      STORE_WRITE_SCOPE,
    );
  } catch (error) {
    // A key that cannot sign is a key nothing will accept, whatever the
    // endpoint would have said about it.
    return { works: false, reason: describeFailure(error) };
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
  } catch (error) {
    // The endpoint could not be reached, which says nothing about the key.
    return { works: undefined, reason: describeFailure(error) };
  }
  const answer = await response.text();
  requireClock(response, asked);
  if (response.ok) return { works: true, reason: "" };
  // A key that has been revoked, or an account that has been disabled,
  // is refused; anything else is the endpoint having a bad day.
  return {
    works: response.status === 400 || response.status === 401
      ? false
      : undefined,
    reason: `HTTP ${response.status} ${answer.slice(0, 200)}`.trim(),
  };
}

/**
 * Puts a key Google accepts where test runs look for it. The key waiting
 * may by now be another, which a second command made and goes on waiting
 * for.
 */
async function install(deps: KeyToolDeps, pending: PendingKey): Promise<void> {
  const { revoke: _, ...key } = pending;
  const path = keyPath(deps);
  await replaceFile(path, JSON.stringify(key, null, 2) + "\n", {
    secret: true,
  });
  const waiting = await pendingKey(deps);
  if (waiting?.private_key_id === key.private_key_id) {
    await removeFile(pendingPath(deps));
  }
  console.log(`Key installed: ${path}`);
  reportKeyInUse(deps, path);
}

/**
 * Whether the keys here leave nothing to ask for: one waiting that is
 * registered by now, which this installs, or, with none waiting, one
 * installed that is to stay.
 *
 * A key not installed yet is this person's own earlier attempt: a watch they
 * stopped, or a dispatch from a browser. Taking it up is what running a
 * command again is for, and the key installed here settles nothing while it
 * is being replaced.
 */
async function settled(deps: KeyToolDeps, rotate = false): Promise<boolean> {
  const pending = await pendingKey(deps);
  if (pending !== undefined) {
    if ((await registered(deps, pending)).works !== true) return false;
    await install(deps, pending);
    return true;
  }
  if (rotate) return false;
  const existing = await installedKey(deps);
  return existing !== undefined && await keepsKey(deps, existing);
}

export async function requestCommand(deps: KeyToolDeps): Promise<void> {
  await migrateLegacyInstall(deps);
  if (await settled(deps)) return;
  const { login, tokens } = await signIn(deps);
  await dispatchMint(deps, tokens, await keyToRegister(deps, login));
  console.log(`
Once the run finishes:

    ${deps.broker.command} collect
`);
}

/** Where the run registering a key has got to, and how to say so. */
interface RunState {
  outcome: "none" | "going" | "succeeded" | "failed";
  line: string;
}

/**
 * Where the run registering `key` has got to: `started`, where this command
 * started one, and otherwise the newest run for the login since the key was
 * made, which a person starts in a browser and starts again when it fails.
 * Clocks can differ by up to five minutes, which the tool checks.
 */
async function runState(
  deps: KeyToolDeps,
  tokens: readonly [string, ...string[]],
  key: PendingKey,
  started: number | undefined,
): Promise<RunState> {
  const made = Date.parse(
    new X509Certificate(decodeBase64(key.certificate)).validFrom,
  );
  const since = new Date(made - 5 * 60_000).toISOString().slice(0, 19) + "Z";
  const { run, problem } = started === undefined
    ? await findRun(deps, tokens, key.cf_username, since)
    : { run: started };
  if (problem !== undefined) {
    return {
      outcome: "none",
      line: `Waiting for the minting run to start. ${problem}`,
    };
  }
  if (run === undefined) {
    return { outcome: "none", line: "Waiting for the minting run to start." };
  }
  const { status, conclusion } = await readRun(deps, tokens, run);
  const url = mintRunUrl(deps.broker, run);
  if (status !== "completed") {
    return {
      outcome: "going",
      line: `Minting run ${status.replace("_", " ")}: ${url}`,
    };
  }
  if (conclusion === "success") {
    return {
      outcome: "succeeded",
      line: `Minting run succeeded: ${url}\nWaiting for Google to accept ` +
        "the key, which can take a few minutes. If another machine has " +
        "revoked it meanwhile, it never will; " +
        `\`${deps.broker.command} setup\` then asks for it again.`,
    };
  }
  return {
    outcome: "failed",
    line: `The minting run finished as ${conclusion}: ${url}\n` +
      "Open it to see which step failed. " +
      (started === undefined
        ? "Then start it again with the same three values."
        : `Run \`${deps.broker.command} setup\` to ask again.`),
  };
}

/**
 * Whether `key` is registered: Google accepts it, and refuses the key it
 * replaces. A key replacing every other, after a leak, is added only once
 * they are revoked, and a key replacing none has nothing to wait for. A key
 * replacing this machine's own is added first, so the machine, which holds
 * the old one, asks after both.
 */
async function registered(
  deps: KeyToolDeps,
  key: PendingKey,
): Promise<Standing> {
  const { works, reason } = await keyStanding(deps, key);
  // Until a key is registered, and for a while after, Google refuses it as
  // it would any key it does not know, which says nothing new.
  if (works !== true) {
    return {
      works,
      reason: works === false
        ? NOT_YET
        : `Google could not be asked: ${reason}`,
    };
  }
  if (["all", "none"].includes(key.revoke)) return { works, reason };
  const replaced = await installedKey(deps);
  if (replaced?.private_key_id !== key.revoke) return { works, reason };
  const old = await keyStanding(deps, replaced);
  if (old.works === false) return { works, reason };
  return old.works === undefined
    ? {
      works: undefined,
      reason: "Google could not be asked about the key it replaces, " +
        `${key.revoke}: ${old.reason}`,
    }
    : {
      works: false,
      reason: "Google accepts the key, and still accepts the one it " +
        `replaces, ${key.revoke}, which the minting run revokes next.`,
    };
}

/** What `registered` says of a key Google refuses. */
const NOT_YET = "Google does not accept the key yet.";

/**
 * Watches until `key` is registered, printing what is happening as that
 * changes. There is no bound on the
 * wait: a run takes as long as it takes, Google can take a minute or more
 * to start accepting a key, and Ctrl-C is how a person stops watching.
 *
 * A run this command started that fails ends the wait. A run started in a
 * browser that fails is reported, and the wait goes on for the person to
 * start it again.
 */
async function awaitAcceptance(
  deps: KeyToolDeps,
  tokens: readonly [string, ...string[]],
  key: PendingKey,
  started: number | undefined,
): Promise<void> {
  let said: string | undefined;
  const say = (text: string): void => {
    if (text === said) return;
    said = text;
    console.log(wrap(text));
  };
  // A run this command started is not read again once it has succeeded.
  let succeeded: RunState | undefined;
  for (;;) {
    const { works, reason } = await registered(deps, key);
    if (works === true) return;
    const state = succeeded ?? await runState(deps, tokens, key, started);
    const waiting = await pendingKey(deps);
    if (waiting?.private_key_id !== key.private_key_id) {
      throw new KeyToolError(
        "Another command replaced or removed the key this one was waiting " +
          `for. Run \`${deps.broker.command} setup\` to see what is here now.`,
      );
    }
    if (state.outcome === "succeeded" && started !== undefined) {
      succeeded = state;
    }
    if (state.outcome === "failed" && started !== undefined) {
      throw new KeyToolError(state.line);
    }
    say(reason === NOT_YET ? state.line : `${state.line}\n${reason}`);
    await deps.pause();
  }
}

/**
 * Text as a terminal shows it best: each line longer than 72 columns broken
 * between words, apart from an indented line, which is a value to copy.
 */
export function wrap(text: string): string {
  return text.split("\n").map((line) => {
    if (line.length <= 72 || line.startsWith(" ")) return line;
    const lines: string[] = [];
    let current = "";
    for (const word of line.split(" ")) {
      if (current !== "" && current.length + 1 + word.length > 72) {
        lines.push(current);
        current = word;
      } else {
        current = current === "" ? word : `${current} ${word}`;
      }
    }
    lines.push(current);
    return lines.join("\n");
  }).join("\n");
}

/**
 * The whole opt-in: make a key, have it registered, watch, install.
 * Rerunning it takes up the key not installed yet, whatever became of its
 * run.
 */
export async function setupCommand(
  deps: KeyToolDeps,
  { rotate = false, everywhere = false } = {},
): Promise<void> {
  await migrateLegacyInstall(deps);

  // A rotation everywhere is the response to a leak, so it always makes a
  // key of its own and revokes every other, whatever is stored here.
  if (!everywhere && await settled(deps, rotate)) return;

  const { login, tokens } = await signIn(deps);
  const wanted = await keyToRegister(deps, login, everywhere);
  const run = await dispatchMint(deps, tokens, wanted);
  if (run === undefined) {
    console.log(
      `Waiting for that run — this command installs the key on its own once it
finishes. Ctrl-C stops watching; \`${deps.broker.command} setup\`
picks up where it left off.
`,
    );
  }
  await awaitAcceptance(deps, tokens, wanted, run);
  await install(deps, wanted);
}

/**
 * Whether the key installed here is to stay, saying why or why not. One
 * that could not be asked about stays.
 */
async function keepsKey(
  deps: KeyToolDeps,
  existing: PersonalKeyFile,
): Promise<boolean> {
  const path = keyPath(deps);
  const { works, reason } = await keyStanding(deps, existing);
  if (works === false) {
    console.log(`
The key installed at ${path} is no longer accepted: ${reason}
Making a replacement for this machine.`);
    return false;
  }
  if (works === true && existing.certificate === undefined) {
    console.log(`
The key installed at ${path} was made elsewhere and delivered here. Making
one on this machine to replace it.`);
    return false;
  }
  console.log(
    `A reporting key for ${existing.cf_username} is installed at ${path}`,
  );
  if (works === undefined) {
    console.log(
      `Whether it is still accepted could not be asked just now: ${reason}`,
    );
  }
  reportKeyInUse(deps, path);
  console.log(`
To replace this machine's key, or every machine's after a leak:

    ${deps.broker.command} setup --rotate
    ${deps.broker.command} setup --everywhere
`);
  return true;
}

/**
 * Installs the key `request` left waiting, once it is registered: Google
 * accepts it and refuses the key it replaces, as `registered` asks. It does
 * not wait, and needs no GitHub sign-in.
 */
export async function collectCommand(deps: KeyToolDeps): Promise<void> {
  await migrateLegacyInstall(deps);
  const pending = await pendingKey(deps);
  if (pending === undefined) {
    throw new KeyToolError(
      `No key is waiting at ${pendingPath(deps)}; ` +
        `\`${deps.broker.command} setup\` says whether one is installed, and ` +
        "makes one if not",
    );
  }
  const { works, reason } = await registered(deps, pending);
  if (works !== true) {
    throw new KeyToolError(
      reason +
        "\nRun this command again once the minting run has finished. If the " +
        "run failed, or another machine has revoked the key since, " +
        `\`${deps.broker.command} setup\` asks for it again and waits for it.`,
    );
  }
  await install(deps, pending);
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
  for (const dir of [keyDir(deps), legacy]) {
    for (const name of names.legacy.deliveryFiles) {
      const path = join(dir, name);
      if (await removeFile(path)) {
        console.log(`Removed ${path}, which no key is delivered to`);
      }
    }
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
 * Takes this workstation back to where it was before `setup`: the key, one
 * still waiting to be accepted, and the export are removed, and the
 * recording every task entry point does turns itself off with them.
 */
export async function uninstallCommand(deps: KeyToolDeps): Promise<void> {
  await migrateLegacyInstall(deps);
  const key = keyPath(deps);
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
  const files = [key, pendingPath(deps)];
  if (legacy !== undefined) files.push(join(legacy, names.file));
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
    return;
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
Stopped watching. A minting run already started carries on; pick the key
up with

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
  const [command, ...flags] = args;
  const known = command === "setup" ? ["--rotate", "--everywhere"] : [];
  if (flags.some((flag) => !known.includes(flag))) return usage(deps);
  try {
    switch (command) {
      case "setup": {
        const stopWatching = watchForInterrupt(deps.broker.command);
        try {
          await setupCommand(deps, {
            rotate: flags.includes("--rotate"),
            everywhere: flags.includes("--everywhere"),
          });
        } finally {
          stopWatching();
        }
        return 0;
      }
      case "request":
        await requestCommand(deps);
        return 0;
      case "collect":
        await collectCommand(deps);
        return 0;
      case "uninstall":
        await uninstallCommand(deps);
        return 0;
      default:
        return usage(deps);
    }
  } catch (error) {
    if (!(error instanceof KeyToolError)) throw error;
    console.error(`\n${wrap(error.message)}\n`);
    return 1;
  }
}
