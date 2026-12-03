/**
 * The OAuth2 `state` parameter a login hands its callback through the
 * provider: encrypted and authenticated with a key every server sharing the
 * toolshed's identity derives, so that the callback needs no server-side
 * store, and nobody without the key can read the PKCE verifier in it or
 * write a state of their own.
 */

import {
  fromBase64url,
  toUnpaddedBase64url,
} from "@commonfabric/bytes/base64url";
import { sha256 } from "@commonfabric/content-hash";
import type { Identity } from "@commonfabric/identity";

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

/** The length of the AES-GCM nonce that starts a sealed state. */
const IV_BYTES = 12;

/** How long after a login its state is accepted at the callback. */
export const OAUTH_STATE_LIFETIME_MS = 15 * 60 * 1000;

/** What a login hands its callback. */
export interface OAuthState {
  /** The serialized link to the auth cell the callback writes. */
  authCellId: string;

  /** The PKCE verifier for the authorization code the provider issues. */
  codeVerifier: string;

  /** The scopes the login asked for, when it named any. */
  scopes?: string[];

  /** The verified DID of the user who started the login. */
  callerDid: string;

  /**
   * The random value the login set as a cookie in the browser that started
   * it, which the callback requires that browser to present.
   */
  browserNonce: string;

  /** When the callback stops accepting the state, in epoch milliseconds. */
  expiresAt: number;
}

/** `OAuthState` as it is sealed, with single-letter field names. */
interface SealedFields {
  a: string;
  v: string;
  s?: string[];
  d: string;
  n: string;
  x: number;
}

/**
 * Derives the key `sealOAuthState()` and `openOAuthState()` use from
 * `identity`. Ed25519 signatures are deterministic, so every server holding
 * the same identity derives the same key.
 */
export async function oauthStateKey(identity: Identity): Promise<CryptoKey> {
  const { ok: signature, error } = await identity.sign(
    textEncoder.encode("toolshed oauth2 state key"),
  );
  if (error) throw error;
  return await crypto.subtle.importKey(
    "raw",
    new Uint8Array(sha256(signature)),
    "AES-GCM",
    false,
    ["encrypt", "decrypt"],
  );
}

/**
 * Returns `state` sealed under `key` for the callback of `provider`, as
 * unpadded base64url. Single-letter field names keep it short enough for
 * providers that limit the length of the authorization URL.
 */
export async function sealOAuthState(
  key: CryptoKey,
  provider: string,
  state: OAuthState,
): Promise<string> {
  const fields: SealedFields = {
    a: state.authCellId,
    v: state.codeVerifier,
    s: state.scopes,
    d: state.callerDid,
    n: state.browserNonce,
    x: state.expiresAt,
  };
  const plaintext = textEncoder.encode(JSON.stringify(fields));
  const iv = crypto.getRandomValues(new Uint8Array(IV_BYTES));
  const ciphertext = new Uint8Array(
    await crypto.subtle.encrypt(
      { name: "AES-GCM", iv, additionalData: textEncoder.encode(provider) },
      key,
      plaintext,
    ),
  );
  const sealed = new Uint8Array(IV_BYTES + ciphertext.length);
  sealed.set(iv);
  sealed.set(ciphertext, IV_BYTES);
  return toUnpaddedBase64url(sealed);
}

/**
 * Returns the state `sealed` carries, or `null` when it is not one
 * `sealOAuthState()` sealed under `key` for `provider`, or when it expired
 * by `now`.
 */
export async function openOAuthState(
  key: CryptoKey,
  provider: string,
  sealed: string,
  now: number = Date.now(),
): Promise<OAuthState | null> {
  let fields: SealedFields;
  try {
    const bytes = fromBase64url(sealed);
    const plaintext = await crypto.subtle.decrypt(
      {
        name: "AES-GCM",
        iv: bytes.slice(0, IV_BYTES),
        additionalData: textEncoder.encode(provider),
      },
      key,
      bytes.slice(IV_BYTES),
    );
    fields = JSON.parse(textDecoder.decode(plaintext));
  } catch {
    return null;
  }
  if (!(fields.x > now)) return null;
  return {
    authCellId: fields.a,
    codeVerifier: fields.v,
    scopes: fields.s,
    callerDid: fields.d,
    browserNonce: fields.n,
    expiresAt: fields.x,
  };
}
