import {
  type AsBytes,
  isPrincipalDID,
  type PrincipalDID,
  type SignatureKind,
  signatureKindOf,
  VerifierIdentity,
} from "@commonfabric/identity";
import { hasPrincipalMethod } from "@commonfabric/identity/did";
import { sha256 } from "@commonfabric/content-hash";
import {
  fromBase64url,
  toUnpaddedBase64url,
} from "@commonfabric/bytes/base64url";

const textEncoder = new TextEncoder();

export type FirstPartyHttpSigner = {
  did(): string;
  /** The kind of signature `sign()` makes, which the proof names. */
  readonly signatureKind: SignatureKind;
  sign<T>(
    payload: AsBytes<T>,
  ):
    | PromiseLike<
      { ok: Uint8Array; error?: undefined } | { error: Error; ok?: undefined }
    >
    | { ok: Uint8Array; error?: undefined }
    | { error: Error; ok?: undefined };
};

export const FIRST_PARTY_HTTP_AUTH_VERSION = "CF1";
export const FIRST_PARTY_HTTP_PROOF_DOMAIN =
  "common-toolshed-first-party-request-v1";
export const FIRST_PARTY_USER_DID_HEADER = "CF-User-DID";
export const FIRST_PARTY_HTTP_AUTH_HEADERS = {
  auth: "CF-Request-Auth",
  proof: "CF-Request-Proof",
  bodySha256: "CF-Request-Body-SHA256",
  userDid: FIRST_PARTY_USER_DID_HEADER,
} as const;

/** A toolshed route whose requests carry a first-party proof. */
type FirstPartyRoute = {
  readonly methods: readonly string[];

  /**
   * The route's path. One ending in `/` stands for every longer path that
   * starts with it.
   */
  readonly path: string;

  /**
   * Whether only the runtime client signs requests to the route, for the
   * page's components, and the fetch builtins do not, for patterns: a pattern
   * then reaches the route only through a component, when the user acts on
   * it, rather than with the user's signature whenever it likes.
   */
  readonly componentOnly?: true;
};

/**
 * The routes that the runtime client signs requests to, and that the fetch
 * builtins sign requests to unless an entry is `componentOnly`.
 */
const PROTECTED_TOOLSHED_FIRST_PARTY_ROUTES: readonly FirstPartyRoute[] = [
  { methods: ["POST"], path: "/api/agent-tools/web-read" },
  { methods: ["POST"], path: "/api/agent-tools/web-search" },
  { methods: ["GET", "POST"], path: "/api/ai/img" },
  { methods: ["POST"], path: "/api/ai/voice/transcribe" },
  { methods: ["POST"], path: "/api/integrations/", componentOnly: true },
  { methods: ["GET"], path: "/api/link-preview/" },
  { methods: ["POST"], path: "/api/sandbox/exec" },
  { methods: ["POST"], path: "/api/webhooks", componentOnly: true },
  { methods: ["DELETE"], path: "/api/webhooks/", componentOnly: true },
];

const DEFAULT_VALID_FOR_SECONDS = 60;
const DEFAULT_MAX_PROOF_AGE_SECONDS = 300;
const DEFAULT_FUTURE_SKEW_SECONDS = 60;
const AUTH_FIELD_ISSUED_AT = "issued-at";
const AUTH_FIELD_VALID_UNTIL = "valid-until";
const AUTH_FIELD_PROOF_DID = "proof-did";
const AUTH_FIELD_PROOF_KIND = "proof-kind";

export class FirstPartyHttpAuthError extends Error {
  override name = "AuthorizationError";
}

function authError(message: string): FirstPartyHttpAuthError {
  return new FirstPartyHttpAuthError(message);
}

/**
 * Does the runtime sign a `method` request to `url`'s path, for a pattern, or
 * with `forComponent`, for one of the page's components?
 */
export function isProtectedToolshedFirstPartyRoute(
  url: URL,
  method: string,
  { forComponent = false }: { forComponent?: boolean } = {},
): boolean {
  const requested = method.toUpperCase();
  return PROTECTED_TOOLSHED_FIRST_PARTY_ROUTES.some((
    { methods, path, componentOnly },
  ) =>
    (forComponent || !componentOnly) &&
    methods.includes(requested) &&
    (path.endsWith("/")
      ? url.pathname.startsWith(path) && url.pathname.length > path.length
      : normalizeProtectedPath(url.pathname) === path)
  );
}

export function isToolshedApiOrigin(url: URL, apiBase: URL): boolean {
  return url.origin === apiBase.origin;
}

function normalizeProtectedPath(pathname: string): string {
  return pathname.length > 1 && pathname.endsWith("/")
    ? pathname.slice(0, -1)
    : pathname;
}

function requestPath(url: URL): string {
  return `${url.pathname}${url.search}`;
}

function authority(url: URL): string {
  return url.host.toLowerCase();
}

function isUnpaddedBase64url(encoded: string): boolean {
  return /^[A-Za-z0-9_-]*$/.test(encoded);
}

function sha256Base64url(bytes: Uint8Array): string {
  return toUnpaddedBase64url(sha256(bytes));
}

async function bodyBytesFromInit(
  body: BodyInit | null | undefined,
): Promise<Uint8Array | undefined> {
  if (body === undefined || body === null) return undefined;
  if (typeof body === "string") return textEncoder.encode(body);
  if (body instanceof Uint8Array) return body;
  if (body instanceof ArrayBuffer) return new Uint8Array(body);
  if (ArrayBuffer.isView(body)) {
    return new Uint8Array(body.buffer, body.byteOffset, body.byteLength);
  }
  if (body instanceof URLSearchParams) {
    return textEncoder.encode(body.toString());
  }
  if (body instanceof Blob) {
    return new Uint8Array(await body.arrayBuffer());
  }

  throw authError("unsupported authenticated request body type");
}

async function bodyBytesFromRequest(request: Request): Promise<Uint8Array> {
  try {
    return new Uint8Array(await request.clone().arrayBuffer());
  } catch {
    throw authError("could not read request body for authentication");
  }
}

function removeAuthHeaders(headers: Headers): void {
  headers.delete(FIRST_PARTY_HTTP_AUTH_HEADERS.auth);
  headers.delete(FIRST_PARTY_HTTP_AUTH_HEADERS.proof);
  headers.delete(FIRST_PARTY_HTTP_AUTH_HEADERS.bodySha256);
  headers.delete(FIRST_PARTY_HTTP_AUTH_HEADERS.userDid);
  headers.delete("Signature");
  headers.delete("Signature-Input");
  headers.delete("Content-Digest");
}

function encodeHeaderParam(value: string): string {
  return encodeURIComponent(value);
}

function decodeHeaderParam(value: string): string {
  try {
    return decodeURIComponent(value);
  } catch {
    throw authError("request auth metadata has invalid encoding");
  }
}

function authHeaderValue(params: {
  issuedAt: number;
  validUntil: number;
  did: string;
  proofKind: SignatureKind;
}): string {
  return `${FIRST_PARTY_HTTP_AUTH_VERSION} ${AUTH_FIELD_ISSUED_AT}=${params.issuedAt}; ${AUTH_FIELD_VALID_UNTIL}=${params.validUntil}; ${AUTH_FIELD_PROOF_DID}=${
    encodeHeaderParam(params.did)
  }; ${AUTH_FIELD_PROOF_KIND}=${params.proofKind}`;
}

function parseAuthHeader(headerValue: string): {
  issuedAt: number;
  validUntil: number;
  did: string;
  proofKind: string;
} {
  const prefix = `${FIRST_PARTY_HTTP_AUTH_VERSION} `;
  if (!headerValue.startsWith(prefix)) {
    throw authError("request auth metadata has an unknown version");
  }

  const rawParams = headerValue.slice(prefix.length);
  const params = new Map<string, string>();
  for (const rawPart of rawParams.split(";")) {
    const part = rawPart.trim();
    const separator = part.indexOf("=");
    if (separator <= 0 || separator === part.length - 1) {
      throw authError("request auth metadata is malformed");
    }

    const key = part.slice(0, separator);
    const value = part.slice(separator + 1);
    if (
      ![
        AUTH_FIELD_ISSUED_AT,
        AUTH_FIELD_VALID_UNTIL,
        AUTH_FIELD_PROOF_DID,
        AUTH_FIELD_PROOF_KIND,
      ].includes(key)
    ) {
      throw authError("request auth metadata has an unknown field");
    }
    if (params.has(key)) {
      throw authError("request auth metadata has a duplicate field");
    }
    params.set(key, value);
  }

  const issuedAt = Number(params.get(AUTH_FIELD_ISSUED_AT));
  const validUntil = Number(params.get(AUTH_FIELD_VALID_UNTIL));
  const didValue = params.get(AUTH_FIELD_PROOF_DID);
  const proofKind = params.get(AUTH_FIELD_PROOF_KIND);

  if (!Number.isInteger(issuedAt) || !Number.isInteger(validUntil)) {
    throw authError("request auth freshness fields must be integers");
  }
  if (!didValue || !proofKind) {
    throw authError("request auth metadata is missing required fields");
  }

  return {
    issuedAt,
    validUntil,
    did: decodeHeaderParam(didValue),
    proofKind,
  };
}

function requestProofBase(params: {
  method: string;
  authority: string;
  path: string;
  headers: Headers;
  userDid: string;
  issuedAt: number;
  validUntil: number;
  proofKind: string;
}): string {
  const lines = [
    FIRST_PARTY_HTTP_PROOF_DOMAIN,
    `method: ${params.method.toUpperCase()}`,
    `authority: ${params.authority}`,
    `path: ${params.path}`,
    `user-did: ${params.userDid}`,
    `issued-at: ${params.issuedAt}`,
    `valid-until: ${params.validUntil}`,
    `proof-kind: ${params.proofKind}`,
  ];

  const bodySha256 = params.headers.get(
    FIRST_PARTY_HTTP_AUTH_HEADERS.bodySha256,
  );
  if (bodySha256 !== null) {
    lines.push(`body-sha256: ${bodySha256}`);
  }

  return lines.join("\n");
}

function parseProofHeader(headerValue: string): Uint8Array {
  if (!isUnpaddedBase64url(headerValue)) {
    throw authError("request proof is not valid unpadded base64url");
  }

  try {
    return fromBase64url(headerValue);
  } catch {
    throw authError("request proof is not valid unpadded base64url");
  }
}

function assertFresh(params: {
  issuedAt: number;
  validUntil: number;
  nowSeconds: number;
  maxProofAgeSeconds: number;
  futureSkewSeconds: number;
}) {
  if (params.validUntil <= params.issuedAt) {
    throw authError("request auth validUntil must be after issuedAt");
  }
  if (params.validUntil - params.issuedAt > params.maxProofAgeSeconds) {
    throw authError("request auth lifetime is too long");
  }
  if (params.issuedAt > params.nowSeconds + params.futureSkewSeconds) {
    throw authError("request auth issuedAt is too far in the future");
  }
  if (params.validUntil < params.nowSeconds) {
    throw authError("request auth has expired");
  }
}

function assertBodySha256(
  headers: Headers,
  bodyBytes: Uint8Array,
) {
  const bodySha256 = headers.get(FIRST_PARTY_HTTP_AUTH_HEADERS.bodySha256);
  if (!bodySha256 && bodyBytes.length > 0) {
    throw authError("request body must have a body SHA-256 header");
  }
  if (!bodySha256) return;

  const expected = sha256Base64url(bodyBytes);
  if (bodySha256 !== expected) {
    throw authError("body SHA-256 does not match request body");
  }
}

export async function signFirstPartyHttpRequest(params: {
  url: URL;
  method: string;
  headers?: HeadersInit;
  body?: BodyInit | null;
  signer: FirstPartyHttpSigner;
  nowSeconds?: number;
  validForSeconds?: number;
}): Promise<Headers> {
  const headers = new Headers(params.headers);
  removeAuthHeaders(headers);

  const userDid = params.signer.did();
  if (!hasPrincipalMethod(userDid)) {
    throw authError(
      "first-party HTTP authentication requires a principal's DID as signer",
    );
  }

  headers.set(FIRST_PARTY_HTTP_AUTH_HEADERS.userDid, userDid);

  const bodyBytes = await bodyBytesFromInit(params.body);
  if (bodyBytes !== undefined) {
    headers.set(
      FIRST_PARTY_HTTP_AUTH_HEADERS.bodySha256,
      sha256Base64url(bodyBytes),
    );
  }

  const issuedAt = params.nowSeconds ?? Math.floor(Date.now() / 1000);
  const validUntil = issuedAt +
    (params.validForSeconds ?? DEFAULT_VALID_FOR_SECONDS);
  const proofKind = params.signer.signatureKind;
  headers.set(
    FIRST_PARTY_HTTP_AUTH_HEADERS.auth,
    authHeaderValue({ issuedAt, validUntil, did: userDid, proofKind }),
  );

  const base = requestProofBase({
    method: params.method,
    authority: authority(params.url),
    path: requestPath(params.url),
    headers,
    userDid,
    issuedAt,
    validUntil,
    proofKind,
  });
  const payload = textEncoder.encode(base) as unknown as AsBytes<string>;
  const signed = await params.signer.sign(payload);
  if (signed.error) throw signed.error;

  headers.set(
    FIRST_PARTY_HTTP_AUTH_HEADERS.proof,
    toUnpaddedBase64url(signed.ok),
  );
  return headers;
}

/**
 * Whether the URL hostname `hostname` is `localhost` or an IP address: a name
 * that no site can make resolve to another server's address.
 */
function isAddressHostname(hostname: string): boolean {
  return hostname === "localhost" || hostname.startsWith("[") ||
    /^\d+\.\d+\.\d+\.\d+$/.test(hostname);
}

export async function verifyFirstPartyHttpRequest(params: {
  request: Request;

  /**
   * The origins the server is reached at, such as its public origin and its
   * own listener. When given, a request is refused unless its hostname is one
   * of theirs, `localhost`, or an IP address, and a proof may name the
   * authority of any of them in place of the one the request was sent to.
   * The two differ when a request addressed to the public origin is sent to
   * the server's own listener.
   */
  servedOrigins?: readonly URL[];
  nowSeconds?: number;
  maxProofAgeSeconds?: number;
  futureSkewSeconds?: number;
}): Promise<{ userDid: PrincipalDID }> {
  const { request, servedOrigins } = params;
  const url = new URL(request.url);
  if (
    servedOrigins !== undefined && !isAddressHostname(url.hostname) &&
    !servedOrigins.some((origin) => origin.hostname === url.hostname)
  ) {
    throw authError("request names a host this server does not serve");
  }

  const authHeader = request.headers.get(FIRST_PARTY_HTTP_AUTH_HEADERS.auth);
  const proofHeader = request.headers.get(FIRST_PARTY_HTTP_AUTH_HEADERS.proof);
  if (!authHeader || !proofHeader) {
    throw authError("request is missing first-party auth headers");
  }

  const parsedAuth = parseAuthHeader(authHeader);
  if (!isPrincipalDID(parsedAuth.did)) {
    throw authError("first-party auth DID must be a principal's DID");
  }

  const userDid = request.headers.get(FIRST_PARTY_USER_DID_HEADER);
  if (!userDid || userDid !== parsedAuth.did) {
    throw authError("proof user DID does not match request auth DID");
  }

  const nowSeconds = params.nowSeconds ?? Math.floor(Date.now() / 1000);
  assertFresh({
    issuedAt: parsedAuth.issuedAt,
    validUntil: parsedAuth.validUntil,
    nowSeconds,
    maxProofAgeSeconds: params.maxProofAgeSeconds ??
      DEFAULT_MAX_PROOF_AGE_SECONDS,
    futureSkewSeconds: params.futureSkewSeconds ??
      DEFAULT_FUTURE_SKEW_SECONDS,
  });

  const bodyBytes = await bodyBytesFromRequest(request);
  assertBodySha256(request.headers, bodyBytes);

  const verifier = await VerifierIdentity.fromDid(parsedAuth.did);
  const proof = parseProofHeader(proofHeader);
  if (parsedAuth.proofKind !== signatureKindOf(proof)) {
    throw authError("request proof is not of the kind it names");
  }
  const verify = (origin: URL) =>
    verifier.verify({
      payload: textEncoder.encode(requestProofBase({
        method: request.method,
        authority: authority(origin),
        path: requestPath(url),
        headers: request.headers,
        userDid,
        issuedAt: parsedAuth.issuedAt,
        validUntil: parsedAuth.validUntil,
        proofKind: parsedAuth.proofKind,
      })),
      signature: proof,
    });

  let verified = await verify(url);
  for (const origin of servedOrigins ?? []) {
    if (!verified.error) break;
    verified = await verify(origin);
  }
  if (verified.error) throw verified.error;

  return { userDid: userDid as PrincipalDID };
}
