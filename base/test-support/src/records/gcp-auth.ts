/**
 * Google Cloud access tokens without the gcloud command-line tool. A
 * service-account key's private key signs a JWT assertion that the token
 * endpoint exchanges for a short-lived access token; on GCE and GKE the
 * metadata server hands out the workload's own token instead, and no key is
 * stored anywhere. The RS256 signing underneath is exported for other services
 * that authenticate with a JWT signed by an RSA key, GitHub Apps among them.
 */

import {
  toUnpaddedBase64url,
  toUnpaddedBase64urlFromText,
} from "@commonfabric/bytes/base64url";

export interface ServiceAccountKey {
  client_email: string;

  /** PEM, PKCS#8. */
  private_key: string;

  /** The key's id in IAM, which an assertion names the key by. */
  private_key_id?: string;

  token_uri: string;
}

const METADATA = "http://metadata.google.internal/computeMetadata/v1";

/**
 * Imports `pem`, an RSA private key in PKCS#8 or in the PKCS#1 form GitHub
 * issues for its apps, as a Web Crypto key that signs RS256. Web Crypto reads
 * PKCS#8 alone, so a PKCS#1 key is first wrapped in the PKCS#8 structure that
 * names it as an RSA key.
 *
 * @throws when `pem` is not a PEM RSA private key.
 */
export async function importRsaSigningKey(pem: string): Promise<CryptoKey> {
  const label = /-----BEGIN ([A-Z ]+)-----/.exec(pem)?.[1];
  if (label !== "RSA PRIVATE KEY" && label !== "PRIVATE KEY") {
    throw new Error("expected a PEM RSA private key");
  }
  const bytes = Uint8Array.from(
    atob(pem.replace(/-----[^-]+-----/g, "").replace(/\s+/g, "")),
    (c) => c.charCodeAt(0),
  );
  return await crypto.subtle.importKey(
    "pkcs8",
    label === "PRIVATE KEY"
      ? bytes
      : der(0x30, PKCS8_RSA_PREFIX, der(0x04, bytes)),
    { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" },
    false,
    ["sign"],
  );
}

// The DER encoding of the PKCS#8 fields ahead of the key: version 0, then the
// algorithm identifier for `rsaEncryption` with its null parameters.
// deno-fmt-ignore
const PKCS8_RSA_PREFIX = new Uint8Array([
  0x02, 0x01, 0x00,
  0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01,
  0x05, 0x00,
]);

/** A DER value: its tag, the length of its contents, and the contents. */
export function der(
  tag: number,
  ...contents: Uint8Array[]
): Uint8Array<ArrayBuffer> {
  const body = contents.flatMap((part) => [...part]);
  return new Uint8Array([tag, ...derLength(body.length), ...body]);
}

/**
 * Encodes a length as DER writes it: a byte for one under 128, and otherwise
 * a byte counting the bytes that follow, which hold the length.
 */
function derLength(length: number): number[] {
  if (length < 0x80) return [length];
  const bytes: number[] = [];
  for (let rest = length; rest > 0; rest = Math.floor(rest / 256)) {
    bytes.unshift(rest % 256);
  }
  return [0x80 | bytes.length, ...bytes];
}

/**
 * Returns a JWT carrying `claims`, signed RS256 with `key`, which its header
 * names as `keyId` where there is one.
 */
export async function rs256Jwt(
  key: CryptoKey,
  claims: Readonly<Record<string, string | number>>,
  keyId?: string,
): Promise<string> {
  const enc = (o: unknown) => toUnpaddedBase64urlFromText(JSON.stringify(o));
  const header = { alg: "RS256", typ: "JWT", kid: keyId };
  const signed = `${enc(header)}.${enc(claims)}`;
  const sig = await crypto.subtle.sign(
    "RSASSA-PKCS1-v1_5",
    key,
    new TextEncoder().encode(signed),
  );
  return `${signed}.${toUnpaddedBase64url(new Uint8Array(sig))}`;
}

/**
 * The signed service-account assertion: a JWT claiming the given scope,
 * signed with the key's private key. `nowSec` is the current time in whole
 * seconds. Its signature can be verified with the public key, which is what
 * the tests do.
 */
export async function saAssertion(
  key: ServiceAccountKey,
  nowSec: number,
  scope: string,
): Promise<string> {
  return await rs256Jwt(await importRsaSigningKey(key.private_key), {
    iss: key.client_email,
    scope,
    aud: key.token_uri,
    iat: nowSec,
    exp: nowSec + 3600,
  }, key.private_key_id);
}

/**
 * Thrown where the token endpoint refuses a key, as it refuses one that has
 * been revoked or whose account has been disabled.
 */
export class KeyRefusedError extends Error {
  override name = "KeyRefusedError";
}

/**
 * Whether a token endpoint's answer refuses the key itself: Google answers
 * `invalid_grant` for a key revoked or unknown and for an account disabled.
 * It answers the same for a request signed at the wrong time, which
 * `clockSkew` tells apart. Any other answer says nothing about the key.
 */
export function refusesKey(status: number, body: string): boolean {
  if (status !== 400) return false;
  try {
    const { error } = JSON.parse(body);
    return error === "invalid_grant";
  } catch {
    return false;
  }
}

/**
 * How many minutes this machine's clock is fast (positive) or slow
 * (negative) by the time on an answer to a request made at `asked`, or 0
 * within five minutes either way. Reading an answer can come long after it
 * was sent, where the machine slept in between, so only a clock that was
 * ahead when it asked counts as fast.
 */
export function clockSkew(response: Response, asked: number): number {
  const date = response.headers.get("date");
  if (date === null) return 0;
  const sent = Date.parse(date);
  const fast = Math.round((asked - sent) / 60_000);
  const slow = Math.round((sent - Date.now()) / 60_000);
  return fast > 5 ? fast : slow > 5 ? -slow : 0;
}

/**
 * Exchanges a service-account assertion for an access token at the key's
 * token endpoint. One request, no retries.
 *
 * @throws KeyRefusedError where the endpoint refuses the key.
 */
export async function tokenFromKey(
  key: ServiceAccountKey,
  scope: string,
  fetchImpl: typeof fetch = fetch,
): Promise<string> {
  const asked = Date.now();
  const assertion = await saAssertion(key, Math.floor(asked / 1000), scope);
  const res = await fetchImpl(key.token_uri, {
    method: "POST",
    headers: { "content-type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({
      grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
      assertion,
    }),
    signal: AbortSignal.timeout(15_000),
  });
  const text = await res.text();
  if (!res.ok) {
    const skew = clockSkew(res, asked);
    if (skew !== 0) {
      throw new Error(
        `token exchange failed: this machine's clock is ${Math.abs(skew)} ` +
          `minutes ${skew > 0 ? "fast" : "slow"}`,
      );
    }
    if (refusesKey(res.status, text)) {
      throw new KeyRefusedError(
        `the token endpoint refused the key: HTTP ${res.status} invalid_grant`,
      );
    }
    throw new Error(`token exchange failed: HTTP ${res.status}`);
  }
  const json = JSON.parse(text) as { access_token?: unknown };
  if (
    typeof json.access_token !== "string" || json.access_token.length === 0
  ) {
    throw new Error("token exchange returned no access_token string");
  }
  return json.access_token;
}

/**
 * The metadata server's key for the workload's own access token. Pinned as
 * a constant because the segment is "service-accounts", plural, a singular
 * path 404s, and this is the only auth route in-cluster — so a typo here is
 * invisible everywhere except the one environment that depends on it.
 */
export const METADATA_TOKEN_URL =
  `${METADATA}/instance/service-accounts/default/token`;

/** Asks the metadata server for the workload's own access token. */
export async function tokenFromMetadata(
  fetchImpl: typeof fetch = fetch,
): Promise<string> {
  const res = await fetchImpl(METADATA_TOKEN_URL, {
    headers: { "metadata-flavor": "Google" },
    signal: AbortSignal.timeout(5_000),
  });
  if (!res.ok) throw new Error(`metadata token failed: HTTP ${res.status}`);
  const json = await res.json() as { access_token?: string };
  if (!json.access_token) {
    throw new Error("metadata server returned no access_token");
  }
  return json.access_token;
}
