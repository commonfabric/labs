#!/usr/bin/env -S deno run --allow-read --allow-env --allow-net

/**
 * Registers a personal test-records key. Runs inside the dispatch-gated
 * minting workflow with the broker's federated token: dispatching a
 * workflow takes write access to the repository, so the ability to trigger
 * it is the authorization check. The workflow creates or revives the
 * person's service account, creates their submissions/local/<username>/
 * folders with a create-only grant, and gives the account the public half
 * of a key pair the person's machine made. It handles no private key.
 *
 * The environment gives the dispatch's inputs in MINT_CERTIFICATE,
 * MINT_USERNAME and MINT_REVOKE, and the broker's token in
 * TEST_RECORDS_GCP_TOKEN.
 */

import { delay } from "@std/async/delay";
import { decodeBase64, encodeBase64 } from "@std/encoding/base64";
// deno-lint-ignore no-external-import
import { X509Certificate } from "node:crypto";
import { toLongQuotedDebugString } from "@commonfabric/data-model";
import { type Environment, readEnv } from "@commonfabric/test-support/records";
import { keyIdOf, pemOf } from "@commonfabric/ci/records-certificate";
import { accountEmailFor, isRevocation } from "@commonfabric/ci/personal-key";
import {
  DATASET_PREFIXES,
  KEY_HOLDER_PROJECT,
  LABS_KEY_NAMES,
  LABS_STORE,
} from "./test-records-config.ts";

/**
 * GitHub login rules: up to 39 characters, alphanumeric or hyphen, no
 * leading, trailing, or doubled hyphen.
 */
export function isGitHubUsername(name: string): boolean {
  return /^[A-Za-z0-9](?:[A-Za-z0-9]|-(?=[A-Za-z0-9])){0,38}$/.test(name);
}

/** The display name the janitor reads the full username back from. */
export function displayNameFor(username: string): string {
  return `Test records key holder: ${username}`;
}

/** The username a display name carries, when it is one of ours. */
export function usernameOfDisplayName(displayName: string): string | undefined {
  const match = displayName.match(/^Test records key holder: (.+)$/);
  return match?.[1];
}

export interface GcpClient {
  token: string;
  fetchImpl: typeof fetch;

  /**
   * Waits out the window in which a just-created service account is not
   * yet visible to the services that name it, IAM's own key upload among
   * them.
   */
  awaitVisibility: () => Promise<void>;
}

/** How long a create is given to reach the services that consume it. */
const VISIBILITY_INTERVAL_MS = 5_000;

interface GcpAnswer {
  status: number;
  json: unknown;
}

/** What a request that succeeded returned; throws for one that did not. */
function requireOk({ status, json }: GcpAnswer, doing: string): unknown {
  if (status === 200) return json;
  throw new Error(
    `${doing} failed: HTTP ${status} ${toLongQuotedDebugString(json)}`,
  );
}

async function gcp(
  client: GcpClient,
  method: string,
  url: string,
  body?: unknown,
): Promise<GcpAnswer> {
  const res = await client.fetchImpl(url, {
    method,
    headers: {
      authorization: `Bearer ${client.token}`,
      ...(body !== undefined ? { "content-type": "application/json" } : {}),
    },
    ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
  });
  const text = await res.text();
  let json: unknown;
  try {
    json = text.length > 0 ? JSON.parse(text) : undefined;
  } catch {
    json = text;
  }
  return { status: res.status, json };
}

/**
 * Waits out the time a new account takes to reach the service `ask` asks,
 * named `service`, and throws, saying what was being done, when it refuses
 * for any other reason.
 *
 * An account exists in IAM the moment its create returns, and reaches the
 * services that name it, IAM's own key upload among them, some time after
 * that. Until then they answer that it does not exist, which is the one
 * answer this waits on. The wait has no bound, because the account does exist
 * and the request is going to work.
 */
async function onceVisible(
  client: GcpClient,
  email: string,
  service: string,
  doing: string,
  ask: () => Promise<GcpAnswer>,
): Promise<unknown> {
  for (;;) {
    const answer = await ask();
    if (!isAccountNotVisible(answer.status, answer.json, email)) {
      return requireOk(answer, doing);
    }
    console.log(`${email} has not reached ${service} yet; waiting`);
    await client.awaitVisibility();
  }
}

const IAM = "https://iam.googleapis.com/v1";
const ACCOUNTS = `${IAM}/projects/${KEY_HOLDER_PROJECT}/serviceAccounts`;
const STORAGE = "https://storage.googleapis.com/storage/v1";

/**
 * Creates or revives the account; returns its email. The id of a long
 * username's account is shortened, and can be what another username's
 * would be, so an account is only ever used for the username it was
 * created for.
 */
export async function ensureServiceAccount(
  client: GcpClient,
  username: string,
): Promise<string> {
  const email = await accountEmailFor(LABS_KEY_NAMES, username);
  const got = await gcp(client, "GET", `${ACCOUNTS}/${email}`);
  if (got.status === 404) {
    const created = await gcp(client, "POST", ACCOUNTS, {
      accountId: email.split("@")[0],
      serviceAccount: { displayName: displayNameFor(username) },
    });
    requireOk(created, `creating ${email}`);
    return email;
  }
  const account = requireOk(got, `reading ${email}`) as {
    disabled?: boolean;
    displayName?: string;
  };
  const holder = usernameOfDisplayName(account.displayName ?? "");
  if (holder?.toLowerCase() !== username.toLowerCase()) {
    throw new Error(
      `${email} is the account of ${holder ?? "nobody named"}, not ${username}`,
    );
  }
  if (account.disabled === true) {
    requireOk(
      await gcp(client, "POST", `${ACCOUNTS}/${email}:enable`, {}),
      `enabling ${email}`,
    );
  }
  return email;
}

/**
 * Creates the person's folder under one dataset prefix and grants their
 * account create-only access to it.
 */
export async function ensurePersonFolder(
  client: GcpClient,
  bucket: string,
  prefix: string,
  username: string,
  email: string,
): Promise<void> {
  const folder = `${prefix}/submissions/local/${username}/`;
  const folders = `${STORAGE}/b/${encodeURIComponent(bucket)}/managedFolders`;
  const created = await gcp(client, "POST", folders, { name: folder });
  if (created.status !== 409) requireOk(created, `creating folder ${folder}`);
  const iamUrl = `${folders}/${encodeURIComponent(folder)}/iam`;
  const policy = requireOk(
    await gcp(client, "GET", iamUrl),
    `reading IAM of ${folder}`,
  ) as { bindings?: { role: string; members: string[] }[]; etag?: string };
  const member = `serviceAccount:${email}`;
  const role = "roles/storage.objectCreator";
  const bindings = policy.bindings ?? [];
  const binding = bindings.find((candidate) => candidate.role === role);
  if (binding !== undefined && binding.members.includes(member)) return;
  if (binding !== undefined) {
    binding.members.push(member);
  } else {
    bindings.push({ role, members: [member] });
  }
  await onceVisible(
    client,
    email,
    "Cloud Storage",
    `granting ${role} on ${folder}`,
    () => gcp(client, "PUT", iamUrl, { bindings, etag: policy.etag }),
  );
}

/**
 * Whether a response comes from a service the account has not propagated
 * to yet, which answers a request that names it as though it did not exist.
 */
export function isAccountNotVisible(
  status: number,
  json: unknown,
  email: string,
): boolean {
  if (status !== 400 && status !== 404) return false;
  const text = typeof json === "string" ? json : JSON.stringify(json ?? "");
  return text.includes(email) && text.includes("does not exist");
}

/** How many user-managed keys IAM lets one service account hold. */
export const KEYS_PER_ACCOUNT = 10;

/**
 * Gives the account at `email` the key `certificate` certifies, and returns
 * the key's id. Each machine holds a key of its own, so this also revokes
 * what `revoke` names: the key this machine is replacing, every key made
 * before it (the response to a leak), or none (a machine with no key yet).
 *
 * A key the machine is replacing goes once the new one is added, so a
 * request that fails before that costs the machine nothing; the machine
 * still holds the old key, and installs the new one once Google refuses
 * the old. After a leak every key goes first, so that Google accepting the
 * new key shows they are gone, and asking again for a key the account
 * already holds does nothing, sparing keys made since. An account holds at
 * most `KEYS_PER_ACCOUNT` keys, so a full one first loses keys that are
 * going anyway, and then its oldest.
 */
export async function registerKey(
  client: GcpClient,
  email: string,
  certificate: Uint8Array,
  revoke: string,
): Promise<string> {
  const keyId = keyIdOf(certificate);
  const account = `${ACCOUNTS}/${email}`;
  const { keys = [] } = requireOk(
    await gcp(client, "GET", `${account}/keys?keyTypes=USER_MANAGED`),
    `listing the keys of ${email}`,
  ) as { keys?: { name: string; validAfterTime: string }[] };
  const isKey = (id: string) => ({ name }: { name: string }) =>
    name.endsWith(`/keys/${id}`);
  const held = keys.some(isKey(keyId));
  const everywhere = revoke === "all";
  if (held && everywhere) {
    console.log(`${email} already holds key ${keyId}`);
    return keyId;
  }
  const others = keys.filter((key) => !isKey(keyId)(key));
  // A request left waiting is not to take a key made since with it.
  const made = new Date(new X509Certificate(certificate).validFrom);
  const named = others.filter(
    everywhere
      ? ({ validAfterTime }) => new Date(validAfterTime) <= made
      : isKey(revoke),
  );
  const kept = others.filter((key) => !named.includes(key)).sort((a, b) =>
    a.validAfterTime.localeCompare(b.validAfterTime)
  );
  const room = held ? 0 : Math.max(keys.length - (KEYS_PER_ACCOUNT - 1), 0);
  const first = everywhere
    ? [...named, ...kept.slice(0, Math.max(room - named.length, 0))]
    : [...named, ...kept].slice(0, room);
  for (const { name } of first) await revokeKey(client, name);

  if (held) {
    console.log(`${email} already holds key ${keyId}`);
  } else {
    await uploadKey(client, email, certificate, keyId, made);
  }
  for (const { name } of named.filter((key) => !first.includes(key))) {
    await revokeKey(client, name);
  }
  for (const { name, validAfterTime } of kept) {
    if (!first.some((key) => key.name === name)) {
      console.log(`kept: ${name}, made ${validAfterTime}`);
    }
  }
  return keyId;
}

/** Revokes the key IAM names `name`. */
async function revokeKey(client: GcpClient, name: string): Promise<void> {
  const deleted = await gcp(client, "DELETE", `${IAM}/${name}`);
  if (deleted.status !== 200) {
    throw new Error(
      `revoking the superseded key ${name} failed: HTTP ${deleted.status}` +
        (deleted.status === 403
          ? "; the broker's role is missing " +
            "iam.serviceAccountKeys.delete, without which no key can be " +
            "rotated (infra: tofu/test-records)"
          : ""),
    );
  }
  console.log(`revoked: ${name}`);
}

/**
 * Uploads `certificate` to the account at `email`, and takes it back when
 * IAM names it other than `keyId`, which the machine holding it revokes it
 * by.
 */
async function uploadKey(
  client: GcpClient,
  email: string,
  certificate: Uint8Array,
  keyId: string,
  made: Date,
): Promise<void> {
  const { name } = await onceVisible(
    client,
    email,
    "IAM key upload",
    `uploading a key to ${email}`,
    () =>
      gcp(client, "POST", `${ACCOUNTS}/${email}/keys:upload`, {
        publicKeyData: encodeBase64(pemOf(certificate)),
      }),
  ) as { name?: string };
  if (name === undefined) {
    throw new Error(
      `IAM took the upload without naming the key; look in the keys of ${email} ` +
        `for one made ${made.toISOString()}, and delete it by hand`,
    );
  }
  if (!name.endsWith(`/keys/${keyId}`)) {
    const undone = await gcp(client, "DELETE", `${IAM}/${name}`);
    throw new Error(
      `IAM named the key ${name}, not ${keyId}, so the machine holding it ` +
        "could not revoke it; " +
        (undone.status === 200
          ? "the upload was taken back"
          : "taking the upload back failed, so delete that key by hand"),
    );
  }
}

/** The smallest RSA key, in bits, this registers. */
const MINIMUM_KEY_BITS = 2048;

/**
 * The certificate a requester's tool printed, as its bytes.
 *
 * @throws when `text` is not the base64 of one self-signed RSA certificate
 * of at least `MINIMUM_KEY_BITS` that names `username`, whose account it is
 * to be registered with. Line breaks and spaces, which copying can add, are
 * passed over.
 */
export function readCertificate(text: string, username: string): Uint8Array {
  const damaged = "the certificate input is not a certificate, whole and " +
    "unaltered; copy all of the value that the key tool printed";
  let bytes: Uint8Array;
  let certificate: X509Certificate;
  try {
    bytes = decodeBase64(text.replace(/\s+/g, ""));
    certificate = new X509Certificate(bytes);
  } catch {
    throw new Error(damaged);
  }
  // The key's id is a digest of these bytes in PEM, so they are to be the
  // certificate and nothing else: a DER sequence of the length it gives.
  // Four bytes of tag and length open one of any size a certificate has.
  const opening = new DataView(bytes.buffer, bytes.byteOffset).getUint32(0);
  if (
    opening !== 0x3082_0000 + bytes.length - 4 ||
    !certificate.verify(certificate.publicKey)
  ) throw new Error(damaged);
  const { asymmetricKeyType, asymmetricKeyDetails } = certificate.publicKey;
  const bits = asymmetricKeyDetails?.modulusLength ?? 0;
  if (asymmetricKeyType !== "rsa" || bits < MINIMUM_KEY_BITS) {
    throw new Error(
      `the certificate is not of an RSA key of ${MINIMUM_KEY_BITS} bits or more`,
    );
  }
  if (certificate.subject !== `CN=${username}`) {
    throw new Error(
      `the certificate was made for ${certificate.subject}, not CN=${username}; ` +
        "fill in the username the key tool printed with it",
    );
  }
  return bytes;
}

/**
 * The whole minting run: validates the inputs `env` gives, provisions the
 * account and folders, and registers the key. Between attempts on an account
 * not yet visible, it waits `VISIBILITY_INTERVAL_MS` through `wait`.
 */
export async function runMint(
  env: Environment = Deno.env.get,
  fetchImpl: typeof fetch = fetch,
  wait: (ms: number) => Promise<void> = delay,
): Promise<void> {
  const input = (name: string): string => {
    const value = readEnv(name, env);
    if (value === undefined || value.length === 0) {
      throw new Error(`${name} is not set`);
    }
    return value;
  };
  const client: GcpClient = {
    token: input("TEST_RECORDS_GCP_TOKEN"),
    fetchImpl,
    awaitVisibility: () => wait(VISIBILITY_INTERVAL_MS),
  };
  // Not trimmed: the workflow names its concurrency group with the login as
  // typed, so a login with stray spaces would mint outside the group its
  // account's other mints share.
  const login = input("MINT_USERNAME");
  if (!isGitHubUsername(login)) {
    throw new Error(`not a GitHub username: ${login}`);
  }
  const revoke = input("MINT_REVOKE").trim();
  if (!isRevocation(revoke)) {
    throw new Error(`not all, none or a key id to revoke: ${revoke}`);
  }
  // GitHub logins are case-insensitive, so the login is canonicalized to
  // lowercase before it names anything: the account id, the folder, the
  // display name, and the name in the certificate all agree however the person
  // typed it into the dispatch form.
  const username = login.toLowerCase();
  const certificate = readCertificate(input("MINT_CERTIFICATE"), username);
  const email = await ensureServiceAccount(client, username);
  console.log(`service account: ${email}`);
  for (const dataset of DATASET_PREFIXES) {
    await ensurePersonFolder(
      client,
      LABS_STORE.bucket,
      dataset,
      username,
      email,
    );
    console.log(`folder ready: ${dataset}/submissions/local/${username}/`);
  }
  const keyId = await registerKey(client, email, certificate, revoke);
  console.log(`key registered: ${keyId}`);
}

if (import.meta.main) await runMint();
