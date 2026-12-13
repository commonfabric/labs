/**
 * The personal key that lets a person's local test runs report: where it
 * is kept, what a key file holds, whose account it signs in as, and the
 * broker that registers one. Every repository that records
 * local runs shares one key file, whose folders cover each of them. This
 * module reaches nothing of the continuous-integration machinery, so the
 * test runners that record a run load none of it through it.
 */

import { encodeHex } from "@std/encoding/hex";
import { basename, dirname, join } from "@std/path";
import { type Environment, readEnv } from "@commonfabric/test-support/records";
import { isObjectOrArray } from "@commonfabric/js-values/types";

/**
 * The service that registers personal keys: a repository of the broker's
 * whose workflow, dispatched with a key's `certificate`, the `username` of
 * a GitHub login and which of that login's keys to `revoke` first
 * (`isRevocation()`), gives the key's public half to the login's account.
 */
export interface KeyBroker {
  /** The repository the minting workflow is in, as `owner/name`. */
  repository: string;

  /** The minting workflow's file name, under `.github/workflows`. */
  mintWorkflow: string;

  /** The branch of `repository` whose minting workflow runs. */
  ref: string;

  /**
   * The command a person types to run the key tool in the repository
   * naming this broker, which the tool's messages repeat.
   */
  command: string;

  /** Where the keys this broker registers live, and whose they are. */
  names: KeyNames;
}

/**
 * Where a workstation keeps a personal key, and how the broker's accounts
 * are named. Every repository
 * that records local runs reads the one key file these name.
 */
export interface KeyNames {
  /** The directory, under the per-user configuration home, for the key. */
  dir: string;

  // TODO(hixie): Remove this, `movedKeyPath`, and the key tool's move
  // once no workstation holds an install earlier versions made.
  /** What an install earlier versions of the key tool made can still hold. */
  legacy?: {
    /**
     * A directory beside `dir` the install can be in, which the key tool
     * moves into `dir`.
     */
    dir: string;

    /**
     * The names, in either directory, of files that the delivery of a key
     * made elsewhere used. Nothing is delivered, and the key tool removes
     * them.
     */
    deliveryFiles: string[];
  };

  /** The key file's name in `dir`. */
  file: string;

  /**
   * What begins the address of every account the broker registers a key
   * for, before its holder's username, which is how a key file that names
   * no holder is read as its holder's.
   */
  accountPrefix: string;

  /** The Google Cloud project the accounts are in. */
  accountProject: string;
}

/** The longest id Google Cloud lets a service account have. */
const ACCOUNT_ID_LIMIT = 30;

/**
 * The address of the account holding a username's keys. Its id is the prefix
 * and the lowercased username where they fit the limit, and a truncation with
 * a six-digit digest suffix where they do not, so long usernames stay
 * deterministic and distinct.
 */
export async function accountEmailFor(
  names: KeyNames,
  username: string,
): Promise<string> {
  const lowered = username.toLowerCase();
  let id = names.accountPrefix + lowered;
  if (id.length > ACCOUNT_ID_LIMIT || id.endsWith("-")) {
    const digest = encodeHex(
      await crypto.subtle.digest("SHA-256", new TextEncoder().encode(lowered)),
    ).slice(0, 6);
    id = `${id.slice(0, ACCOUNT_ID_LIMIT - 7).replace(/-+$/, "")}-${digest}`;
  }
  return `${id}@${names.accountProject}.iam.gserviceaccount.com`;
}

/** `name` under the per-user configuration home, where there is one. */
function underConfigHome(
  name: string,
  env: Environment,
): string | undefined {
  const xdg = readEnv("XDG_CONFIG_HOME", env);
  if (xdg !== undefined && xdg.length > 0) return join(xdg, name);
  const home = readEnv("HOME", env) ?? readEnv("USERPROFILE", env);
  return home !== undefined && home.length > 0
    ? join(home, ".config", name)
    : undefined;
}

/**
 * The per-user configuration directory `names` places the personal key in.
 * Undefined when neither XDG_CONFIG_HOME nor HOME (nor, on Windows,
 * USERPROFILE) is set.
 */
export function configDir(
  names: KeyNames,
  env: Environment = Deno.env.get,
): string | undefined {
  return underConfigHome(names.dir, env);
}

/**
 * Where the key tool installs the personal key, and where a test run
 * looks for it when CF_TEST_RECORDS_KEY_FILE is unset. Undefined where
 * `configDir` is.
 */
export function keyFilePath(
  names: KeyNames,
  env: Environment = Deno.env.get,
): string | undefined {
  const dir = configDir(names, env);
  return dir === undefined ? undefined : join(dir, names.file);
}

/**
 * The legacy configuration directory, where a workstation's key can still
 * be. Undefined where `configDir` is, and
 * where `names` has none.
 */
export function legacyConfigDir(
  names: KeyNames,
  env: Environment = Deno.env.get,
): string | undefined {
  return names.legacy === undefined
    ? undefined
    : underConfigHome(names.legacy.dir, env);
}

/**
 * Where the key tool moves a key file named by a path in a legacy
 * configuration directory, or undefined for any other path. A shell
 * started before the move still names the legacy path.
 */
export function movedKeyPath(
  names: KeyNames,
  path: string,
): string | undefined {
  const dir = dirname(path);
  return basename(path) === names.file && basename(dir) === names.legacy?.dir
    ? join(dirname(dir), names.dir, names.file)
    : undefined;
}

/**
 * A personal key file is the service-account key JSON with one extra
 * field: the GitHub username it was registered for, which names the
 * holder's own submissions folder.
 */
export interface PersonalKeyFile {
  client_email: string;
  private_key: string;
  token_uri: string;
  cf_username: string;

  /** The key's id in IAM, which a key replacing it names to revoke it. */
  private_key_id?: string;

  /**
   * The certificate, base64 DER, the key's public half was registered as.
   * Only a key made on the machine holding it has one; a key made
   * elsewhere reached the machine in a delivery.
   */
  certificate?: string;

  /** What registering the key is to revoke, until it is installed. */
  revoke?: string;
}

/** Whether a string is an IAM service-account key id. */
function isKeyId(text: string): boolean {
  return /^[0-9a-f]{40}$/.test(text);
}

/**
 * Whether a string says which of an account's keys the broker revokes before
 * it registers a new one: `all`, `none`, or the id of the one key the
 * requesting machine holds and is replacing.
 */
export function isRevocation(text: unknown): text is string {
  return typeof text === "string" &&
    (text === "all" || text === "none" || isKeyId(text));
}

/**
 * The one token endpoint a personal key may name. The uploader sends a
 * signed assertion wherever this field points, so the parser accepts
 * exactly Google's HTTPS endpoint — the value every key carries —
 * and nothing else.
 */
export const KEY_TOKEN_URI = "https://oauth2.googleapis.com/token";

/**
 * Parses a personal key file whose accounts `names` describes, returning
 * undefined when it is not one.
 */
export function parsePersonalKeyFile(
  names: KeyNames,
  text: string,
): PersonalKeyFile | undefined {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return undefined;
  }
  if (!isObjectOrArray(value)) return undefined;
  const {
    client_email,
    private_key,
    token_uri,
    cf_username,
    private_key_id,
    certificate,
    revoke,
  } = value;
  if (
    typeof client_email !== "string" || typeof private_key !== "string" ||
    token_uri !== KEY_TOKEN_URI
  ) {
    return undefined;
  }
  const prefix = names.accountPrefix;
  const at = client_email.indexOf("@");
  const username = typeof cf_username === "string" && cf_username.length > 0
    ? cf_username
    : client_email.startsWith(prefix) && at > prefix.length
    ? client_email.slice(prefix.length, at)
    : undefined;
  return username === undefined ? undefined : {
    client_email,
    private_key,
    token_uri: KEY_TOKEN_URI,
    cf_username: username,
    ...(typeof private_key_id === "string" && isKeyId(private_key_id)
      ? { private_key_id }
      : {}),
    ...(typeof certificate === "string" ? { certificate } : {}),
    ...(isRevocation(revoke) ? { revoke } : {}),
  };
}
