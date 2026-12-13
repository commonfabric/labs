/**
 * Repository-owned constants for test-run recording and the personal keys
 * that let a person's runs report. The canonical repository name is a
 * constant rather than something derived from git remotes, because clones
 * and forks carry misleading remote names. This module reaches nothing of
 * the continuous-integration machinery but the record-store leaf, so the
 * test runners that record a run load none of the rest through it.
 */

import { basename, dirname, join } from "@std/path";
import { type Environment, readEnv } from "@commonfabric/test-support/records";
import { isObjectOrArray } from "@commonfabric/js-values/types";
import {
  commonfabricStore,
  type RecordsRepository,
  type RecordStore,
} from "@commonfabric/ci/record-store";

/** Canonical name of this repository in every record context. */
export const REPO = "commonfabric/labs";

/** The workflow, under `.github/workflows`, whose runs hold the lanes. */
export const CI_WORKFLOW = "deno.yml";

/**
 * GCP project holding the per-person service accounts, and nothing else:
 * the broker can manage accounts there and nowhere else (infra:
 * tofu/test-records).
 */
export const KEY_HOLDER_PROJECT = "cf-test-record-keys";

/** The minting workflow the key tool dispatches and collects from. */
export const MINT_WORKFLOW_FILE = "test-records-mint.yml";

/** The personal key file's name in the configuration directory. */
export const KEY_FILE_NAME = "test-records-key.json";

/**
 * The name, in the configuration directory, of the delivery identity of a
 * mint whose key is not installed yet. Installing the key deletes it.
 */
export const IDENTITY_FILE_NAME = "test-records-pending-identity.json";

/**
 * The name earlier versions of the key tool kept the delivery identity
 * under, for as long as the key it was minted for.
 */
export const KEPT_IDENTITY_FILE_NAME = "test-records-identity.json";

const CONFIG_DIR_NAME = "commonfabric";
const LEGACY_CONFIG_DIR_NAME = "common-fabric";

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
 * The per-user Common Fabric configuration directory, which holds the
 * personal key and the delivery identity. Undefined when neither
 * XDG_CONFIG_HOME nor HOME is set.
 */
export function configDir(
  env: Environment = Deno.env.get,
): string | undefined {
  return underConfigHome(CONFIG_DIR_NAME, env);
}

/**
 * Where the key tool installs the personal key, and where a test run
 * looks for it when CF_TEST_RECORDS_KEY_FILE is unset. Undefined when
 * neither XDG_CONFIG_HOME nor HOME is set.
 */
export function keyFilePath(
  env: Environment = Deno.env.get,
): string | undefined {
  const dir = configDir(env);
  return dir === undefined ? undefined : join(dir, KEY_FILE_NAME);
}

/**
 * The legacy configuration directory, where a workstation's key and
 * delivery identity can still be. The key tool moves what it finds there
 * into `configDir`.
 */
export function legacyConfigDir(
  env: Environment = Deno.env.get,
): string | undefined {
  // TODO(hixie): Remove this, `movedKeyPath`, and the key tool's move
  // once no workstation holds an install in the legacy directory.
  return underConfigHome(LEGACY_CONFIG_DIR_NAME, env);
}

/**
 * Where the key tool moves a key file named by a path in a legacy
 * configuration directory, or undefined for any other path. A shell
 * started before the move still names the legacy path.
 */
export function movedKeyPath(path: string): string | undefined {
  const dir = dirname(path);
  return basename(path) === KEY_FILE_NAME &&
      basename(dir) === LEGACY_CONFIG_DIR_NAME
    ? join(dirname(dir), CONFIG_DIR_NAME, KEY_FILE_NAME)
    : undefined;
}

/**
 * Every repository that reports test records (infra: `relay_repositories`
 * in tofu/test-records). A minted key can write a submissions/local/
 * <username>/ folder in each one's dataset, and pull requests in each keep
 * a key alive. A key gets its folders when it is minted, so a key minted
 * before a repository was added writes there only once its holder mints
 * again.
 */
export const REPORTING_REPOSITORIES = ["commonfabric/labs", "commonfabric/cfs"];

/** Where this repository keeps its test-identity aliases, from its root. */
export const ALIAS_DIRECTORY = "tasks/test-identity-aliases";

/** Where this repository's runs' records go. */
export const LABS_STORE: RecordStore = commonfabricStore(REPO);

/**
 * This repository, as the record tools see it. `LABS` spreads it, and a
 * script holding a write token is handed this alone, loading none of the
 * topology.
 */
export const LABS_RECORDS: RecordsRepository = {
  name: REPO,
  store: LABS_STORE,
  aliases: ALIAS_DIRECTORY,
};

/**
 * Dataset prefixes whose submissions/local/<username>/ folders in
 * `LABS_STORE`'s bucket a minted key can write: the records area of each of
 * `REPORTING_REPOSITORIES`, this repository's among them, so a minted key
 * can always write where its uploads go. The minting workflow creates the
 * key holder's folder under each prefix.
 */
export const DATASET_PREFIXES: readonly string[] = REPORTING_REPOSITORIES.map(
  (name) => commonfabricStore(name).records,
);

/**
 * A personal key file is the service-account key JSON with one extra
 * field: the GitHub username the minting workflow issued it for, which
 * names the holder's own submissions folder.
 */
export interface PersonalKeyFile {
  client_email: string;
  private_key: string;
  token_uri: string;
  cf_username: string;

  /** The key's id in IAM, which a mint replacing it names to revoke it. */
  private_key_id?: string;
}

/**
 * Which of an account's keys a mint revokes before it creates the new
 * one: every key, none, or the one key with this id, which is the key
 * the requesting machine holds and is replacing.
 */
export type Revocation = "all" | "none" | { keyId: string };

/** Whether a string is an IAM service-account key id. */
export function isKeyId(text: string): boolean {
  return /^[0-9a-f]{40}$/.test(text);
}

/** Reads a revocation as the minting workflow's input spells it. */
export function parseRevocation(text: string): Revocation | undefined {
  if (text === "all" || text === "none") return text;
  return isKeyId(text) ? { keyId: text } : undefined;
}

/** A revocation as the minting workflow's input spells it. */
export function revocationInput(revocation: Revocation): string {
  return typeof revocation === "string" ? revocation : revocation.keyId;
}

/**
 * The one token endpoint a personal key may name. The uploader sends a
 * signed assertion wherever this field points, so the parser accepts
 * exactly Google's HTTPS endpoint — the value every minted key carries —
 * and nothing else.
 */
export const KEY_TOKEN_URI = "https://oauth2.googleapis.com/token";

/** Parses a personal key file, returning undefined when it is not one. */
export function parsePersonalKeyFile(
  text: string,
): PersonalKeyFile | undefined {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return undefined;
  }
  if (!isObjectOrArray(value)) return undefined;
  const key = value as Record<string, unknown>;
  if (
    typeof key.client_email !== "string" ||
    typeof key.private_key !== "string" ||
    key.token_uri !== KEY_TOKEN_URI
  ) {
    return undefined;
  }
  let username = key.cf_username;
  if (typeof username !== "string" || username.length === 0) {
    const match = key.client_email.match(/^test-records-gh-([^@]+)@/);
    if (!match) return undefined;
    username = match[1]!;
  }
  return {
    client_email: key.client_email,
    private_key: key.private_key,
    token_uri: KEY_TOKEN_URI,
    cf_username: username as string,
    ...(typeof key.private_key_id === "string" && isKeyId(key.private_key_id)
      ? { private_key_id: key.private_key_id }
      : {}),
  };
}
